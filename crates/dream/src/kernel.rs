use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use dream_kernel::boot::{OldApp, Outcome};
use dream_kernel::host::{Clock, Store, StoreError, Terminals};
use dream_kernel::swap::{Handover, Info};
use dream_kernel::vm::{Booted, Finished, HostCall, KernelCall, serve_host};
use dream_kernel::wire::{SysCall, SysReply};
use dream_kernel::{Adopted, BootError, Called, Left, Opened, Refused, Version};
use drsh::{Client, Fault, Input, Time};
use serde::de::DeserializeOwned;
use wasmtime::{Caller, Engine, Linker, Module};

use crate::clock;
use crate::fault::{self, Point, Probe};
use crate::vm::{self, Guest, Limited, Stopped};

pub use dream_kernel::proc::Full;

/// The version of the host calls that this supervisor implements.
pub const HOST_CALLS: Version = Version::new(1, 0);

/// Why a kernel call gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The kernel lost the update the call was part of: it restarted since
    /// the update began, or it is down.
    Lost,
    /// The kernel stopped in this call (and restarted), or a host call in
    /// it failed the line: the update fails with this fault.
    Fault(Fault),
}

struct SupervisorClock;

impl Clock for SupervisorClock {
    fn now(&self) -> Time {
        clock::now()
    }

    fn monotonic_ms(&self) -> u64 {
        clock::monotonic_ms()
    }
}

/// What the kernel module's host calls reach: the supervisor's store,
/// clock and terminals.
pub struct HostSide {
    store: Box<dyn Store>,
    clock: Arc<dyn Clock>,
    terminals: Arc<dyn Terminals>,
    shadow: bool,
    answer: Vec<u8>,
    panic: Option<String>,
    fail_line: bool,
    limits: wasmtime::StoreLimits,
}

impl Limited for HostSide {
    fn limits(&mut self) -> &mut wasmtime::StoreLimits {
        &mut self.limits
    }
}

impl HostSide {
    /// The host calls of a shadow kernel (a shadow replay, PRD §10): its
    /// own `store`, `clock` and `terminals`, and no fault injection, so it
    /// has no real effects.
    pub fn shadow(
        store: Box<dyn Store>,
        clock: Arc<dyn Clock>,
        terminals: Arc<dyn Terminals>,
    ) -> HostSide {
        HostSide {
            clock,
            shadow: true,
            ..HostSide::new(store, terminals)
        }
    }

    pub fn new(store: Box<dyn Store>, terminals: Arc<dyn Terminals>) -> HostSide {
        HostSide {
            store,
            clock: Arc::new(SupervisorClock),
            terminals,
            shadow: false,
            answer: Vec::new(),
            panic: None,
            fail_line: false,
            limits: vm::limits(),
        }
    }
}

fn host_call(mut caller: Caller<'_, HostSide>, at: u32, len: u32) -> wasmtime::Result<u32> {
    let request: HostCall = vm::parse(&vm::read(&mut caller, at, len)?)?;
    let data = caller.data_mut();
    let answer = match request {
        HostCall::Probe { .. } if data.shadow => serde_json::Value::Null,
        HostCall::Probe { boundary } => {
            match fault::probe(boundary.boundary()) {
                Probe::Go => {}
                Probe::FailLine => data.fail_line = true,
                Probe::Trap => return Err(wasmtime::Error::msg("DREAM_FAULT: a test trap")),
            }
            serde_json::Value::Null
        }
        other => serve_host(
            other,
            data.store.as_mut(),
            data.clock.as_ref(),
            data.terminals.as_ref(),
        )
        .unwrap_or_default(),
    };
    data.answer = vm::answer(&answer);
    Ok(u32::try_from(data.answer.len())?)
}

fn linker(engine: &Engine) -> Result<Linker<HostSide>, String> {
    let mut linker = Linker::new(engine);
    let link = |e: wasmtime::Error| format!("cannot link the kernel's host calls: {e}");
    linker
        .func_wrap("dream_host", "call", host_call)
        .map_err(link)?;
    linker
        .func_wrap(
            "dream_host",
            "take",
            |mut caller: Caller<'_, HostSide>, at: u32| {
                let answer = std::mem::take(&mut caller.data_mut().answer);
                vm::write(&mut caller, at, &answer)
            },
        )
        .map_err(link)?;
    linker
        .func_wrap(
            "dream_host",
            "panicked",
            |mut caller: Caller<'_, HostSide>, at: u32, len: u32| {
                let message = vm::read(&mut caller, at, len)?;
                caller.data_mut().panic = Some(String::from_utf8_lossy(&message).into_owned());
                Ok(())
            },
        )
        .map_err(link)?;
    Ok(linker)
}

struct Instance {
    store: wasmtime::Store<HostSide>,
    guest: Guest,
    sessions: BTreeMap<u64, Adopted>,
    booted_ms: u64,
}

struct Runtime {
    engine: Engine,
    linker: Linker<HostSide>,
}

impl Runtime {
    fn start(&self, module: &Module, side: HostSide) -> Result<Instance, String> {
        let mut store = vm::store(&self.engine, side)?;
        let instance = self
            .linker
            .instantiate(&mut store, module)
            .map_err(|e| format!("it does not start: {e}"))?;
        let guest = Guest::of(&mut store, &instance)?;
        Ok(Instance {
            store,
            guest,
            sessions: BTreeMap::new(),
            booted_ms: 0,
        })
    }
}

/// Why the kernel did not boot.
pub enum BootFailure {
    /// The kernel module cannot start: why.
    Kernel(String),
    /// The store failed.
    Store(String),
    /// Dream's filesystem does not have the layout it must have.
    Layout(String),
}

struct Slot {
    instance: Option<Instance>,
    active: Module,
    good: Option<Module>,
    fallback: Option<Module>,
    watched_until_ms: Option<u64>,
    swapping: bool,
}

/// What became of a watched kernel that stopped: the supervisor went back
/// to the last known good kernel, why, and what runs now. It is called
/// while the kernel is locked, so it must not call the kernel.
pub type OnRollback = Box<dyn Fn(String, Runs) + Send + Sync>;

/// Which kernel modules run and are kept, read in one go.
pub struct Runs {
    /// The kernel that runs.
    pub active: Module,
    /// The kernel a rollback goes back to.
    pub good: Option<Module>,
    /// The kernel that is good after a rollback in the watch window.
    pub fallback: Option<Module>,
    /// Is the kernel that runs in its watch window?
    pub watching: bool,
}

/// A reservation of the kernel ([`Shared::reserve`]): new updates wait
/// until it is dropped, also when the thread that holds it panics.
pub struct Reservation {
    kernel: Arc<Shared>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.kernel.lock().swapping = false;
        self.kernel.turn.notify_all();
    }
}

/// The DreamKernel of one computer, shared by its sessions.
pub struct Shared {
    runtime: Runtime,
    slot: Mutex<Slot>,
    turn: Condvar,
    shadow: bool,
    on_rollback: std::sync::OnceLock<OnRollback>,
}

fn unhealthy(e: &wasmtime::Error, panic: Option<String>, when: &str) -> String {
    match Stopped::after(e, panic) {
        Stopped::Fuel => format!("it ran out of fuel {when}"),
        Stopped::Trap(why) => format!("it stopped {when}: {why}"),
    }
}

fn until(window: std::time::Duration) -> u64 {
    clock::monotonic_ms().saturating_add(u64::try_from(window.as_millis()).unwrap_or(u64::MAX))
}

/// What a module says about itself before it boots ([`KernelCall::Info`]).
pub fn info(engine: &Engine, module: &Module) -> Result<Info, String> {
    let runtime = Runtime {
        linker: linker(engine)?,
        engine: engine.clone(),
    };
    let side = HostSide::shadow(
        Box::new(crate::swap::MemStore::default()),
        Arc::new(crate::swap::StillClock),
        Arc::new(crate::swap::NoTerminals),
    );
    let mut instance = runtime.start(module, side)?;
    instance
        .guest
        .invoke(&mut instance.store, &KernelCall::Info, vm::KERNEL_FUEL)
        .map_err(|e| {
            let panic = instance.store.data_mut().panic.take();
            unhealthy(&e, panic, "when asked what it serves")
        })
}

impl Shared {
    /// Start the kernel `module` and boot the computer on `side`, for a
    /// shell that needs the syscall ABI `shell_abi`. `good` is the kernel
    /// a rollback goes back to, if any.
    pub fn boot(
        engine: &Engine,
        module: Module,
        good: Option<Module>,
        side: HostSide,
        shell_abi: Version,
        old_apps: Option<Vec<OldApp>>,
    ) -> Result<(Shared, Option<Vec<Outcome>>), BootFailure> {
        let runtime = Runtime {
            linker: linker(engine).map_err(BootFailure::Kernel)?,
            engine: engine.clone(),
        };
        let shadow = side.shadow;
        let mut instance = runtime.start(&module, side).map_err(BootFailure::Kernel)?;
        let request = KernelCall::Boot {
            host_calls: HOST_CALLS,
            shell_abi,
            old_apps,
        };
        let booted: Result<Booted, BootError> = instance
            .guest
            .invoke(&mut instance.store, &request, vm::KERNEL_FUEL)
            .map_err(|e| {
                let panic = instance.store.data_mut().panic.take();
                BootFailure::Kernel(match Stopped::after(&e, panic) {
                    Stopped::Fuel => "it ran out of fuel at boot".to_owned(),
                    Stopped::Trap(why) => format!("it stopped at boot: {why}"),
                })
            })?;
        let booted = booted.map_err(|e| match e {
            BootError::Version(why) => BootFailure::Kernel(why),
            BootError::Store(why) => BootFailure::Store(why),
            BootError::Layout(why) => BootFailure::Layout(why),
        })?;
        instance.booted_ms = booted.booted_ms;
        let shared = Shared {
            runtime,
            slot: Mutex::new(Slot {
                instance: Some(instance),
                active: module,
                good,
                fallback: None,
                watched_until_ms: None,
                swapping: false,
            }),
            turn: Condvar::new(),
            shadow,
            on_rollback: std::sync::OnceLock::new(),
        };
        Ok((shared, booted.moved))
    }

    /// Start the kernel `module` and let it take over the computer from
    /// the kernel of the supervisor that a supervisor upgrade replaced
    /// (F9-06): it migrates that kernel's `handover`, loads the computer
    /// from the store's last commit, and adopts its sessions, with their
    /// ids and their lines that wait. `good` is as for [`Shared::boot`].
    pub fn resume(
        engine: &Engine,
        module: Module,
        good: Option<Module>,
        side: HostSide,
        shell_abi: Version,
        handover: &Handover,
    ) -> Result<Shared, BootFailure> {
        let served = info(engine, &module).map_err(BootFailure::Kernel)?;
        if !served
            .abi
            .iter()
            .any(|v| v.major == shell_abi.major && shell_abi.minor <= v.minor)
        {
            return Err(BootFailure::Kernel(format!(
                "it does not serve the shell's syscall ABI {shell_abi}"
            )));
        }
        let shared = Shared {
            runtime: Runtime {
                linker: linker(engine).map_err(BootFailure::Kernel)?,
                engine: engine.clone(),
            },
            slot: Mutex::new(Slot {
                instance: None,
                active: module.clone(),
                good,
                fallback: None,
                watched_until_ms: None,
                swapping: false,
            }),
            turn: Condvar::new(),
            shadow: side.shadow,
            on_rollback: std::sync::OnceLock::new(),
        };
        let mut instance = shared
            .migrate(&module, side, handover)
            .map_err(|failed| BootFailure::Kernel(failed.1))?;
        instance.sessions = handover
            .sessions
            .iter()
            .map(|s| (s.id, s.clone()))
            .collect();
        instance.booted_ms = handover.booted_ms;
        shared.lock().instance = Some(instance);
        Ok(shared)
    }

    /// The kernel's state at an event boundary (after
    /// [`Shared::reserve`]), for a supervisor upgrade: wait at most
    /// `within` for the updates that run to end, while new ones wait.
    /// Nothing changes: [`Shared::fence`] then stops the kernel.
    pub fn export(
        &self,
        _reserved: &Reservation,
        within: std::time::Duration,
    ) -> Result<Handover, String> {
        let deadline = clock::monotonic_ms()
            .saturating_add(u64::try_from(within.as_millis()).unwrap_or(u64::MAX));
        let (guard, handover) = self.at_boundary(self.lock(), deadline);
        drop(guard);
        self.turn.notify_all();
        handover
    }

    /// Stop the kernel for good, as a supervisor upgrade hands the
    /// computer to the new supervisor: its instance is dropped, so it can
    /// never run or commit again. Every later call is [`Stop::Lost`].
    pub fn fence(&self, _reserved: &Reservation) {
        let old = self.lock().instance.take();
        drop(old);
        self.turn.notify_all();
    }

    /// Call `hook` after each automatic rollback of a watched kernel.
    pub fn on_rollback(&self, hook: OnRollback) {
        let _ = self.on_rollback.set(hook);
    }

    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|poisoned| {
            self.slot.clear_poison();
            let mut slot = poisoned.into_inner();
            self.take_over(&mut slot);
            slot
        })
    }

    fn wait<'a>(&self, guard: MutexGuard<'a, Slot>) -> MutexGuard<'a, Slot> {
        self.turn.wait(guard).unwrap_or_else(|poisoned| {
            self.slot.clear_poison();
            let mut slot = poisoned.into_inner();
            self.take_over(&mut slot);
            slot
        })
    }

    fn watching(slot: &Slot) -> bool {
        slot.good.is_some()
            && slot
                .watched_until_ms
                .is_some_and(|until| clock::monotonic_ms() < until)
    }

    fn runs(slot: &Slot) -> Runs {
        Runs {
            active: slot.active.clone(),
            good: slot.good.clone(),
            fallback: slot.fallback.clone(),
            watching: Self::watching(slot),
        }
    }

    /// Which kernel runs, and which are kept for a rollback, now.
    pub fn what_runs(&self) -> Runs {
        Self::runs(&self.lock())
    }

    fn take_over(&self, slot: &mut Slot) {
        let Some(old) = slot.instance.take() else {
            return;
        };
        let rolled_back = if Self::watching(slot)
            && let Some(good) = slot.good.take()
        {
            slot.active = good;
            slot.good = slot.fallback.take();
            slot.watched_until_ms = None;
            true
        } else {
            false
        };
        let Instance {
            store,
            sessions,
            booted_ms,
            ..
        } = old;
        let mut side = store.into_data();
        side.answer.clear();
        side.panic = None;
        side.fail_line = false;
        side.limits = vm::limits();
        let mut instance = match self.runtime.start(&slot.active, side) {
            Ok(instance) => instance,
            Err(why) => {
                eprintln!("dream: the DreamKernel cannot restart: {why}");
                return;
            }
        };
        let request = KernelCall::Recover {
            host_calls: HOST_CALLS,
            booted_ms,
            sessions: sessions.values().cloned().collect(),
        };
        let recovered: wasmtime::Result<Result<(), BootError>> =
            instance
                .guest
                .invoke(&mut instance.store, &request, vm::KERNEL_FUEL);
        match recovered {
            Ok(Ok(())) => {
                instance.sessions = sessions;
                instance.booted_ms = booted_ms;
                slot.instance = Some(instance);
                if rolled_back {
                    eprintln!(
                        "dream: the new DreamKernel stopped in its watch window; Dream went back to the last known good kernel"
                    );
                    if let Some(hook) = self.on_rollback.get() {
                        hook(
                            "it stopped in its watch window".to_owned(),
                            Self::runs(slot),
                        );
                    }
                }
            }
            Ok(Err(e)) => eprintln!("dream: the DreamKernel cannot restart: {e:?}"),
            Err(e) => eprintln!("dream: the DreamKernel cannot restart: {e}"),
        }
    }

    fn call<T: DeserializeOwned>(
        &self,
        request: &KernelCall,
        after: impl Fn(&mut Instance, &T),
    ) -> Result<T, Stop> {
        let waits_for_a_swap = matches!(
            request,
            KernelCall::Begin { replay: false, .. } | KernelCall::Open { .. }
        );
        let mut guard = self.lock();
        loop {
            if waits_for_a_swap && guard.swapping {
                guard = self.wait(guard);
                continue;
            }
            let Some(instance) = guard.instance.as_mut() else {
                return Err(Stop::Lost);
            };
            let fuel = if !self.shadow && fault::take(Point::KernelFuel) {
                vm::LITTLE_FUEL
            } else {
                vm::KERNEL_FUEL
            };
            let answer: wasmtime::Result<Called<T>> =
                instance.guest.invoke(&mut instance.store, request, fuel);
            match answer {
                Ok(Ok(done)) => {
                    after(instance, &done);
                    let failed = std::mem::take(&mut instance.store.data_mut().fail_line);
                    drop(guard);
                    self.turn.notify_all();
                    return if failed {
                        Err(Stop::Fault(Fault::Shell))
                    } else {
                        Ok(done)
                    };
                }
                Ok(Err(Refused::Lost)) => return Err(Stop::Lost),
                Ok(Err(Refused::Busy)) => {
                    guard = self.wait(guard);
                }
                Err(e) => {
                    let panic = instance.store.data_mut().panic.take();
                    let fault = match Stopped::after(&e, panic) {
                        Stopped::Fuel => {
                            eprintln!("dream: the DreamKernel ran out of fuel; it restarts");
                            Fault::KernelFuel
                        }
                        Stopped::Trap(why) => {
                            eprintln!("dream: the DreamKernel stopped ({why}); it restarts");
                            Fault::Kernel
                        }
                    };
                    self.take_over(&mut guard);
                    drop(guard);
                    self.turn.notify_all();
                    return Err(Stop::Fault(fault));
                }
            }
        }
    }

    /// Hold back every new update (a session's next input, a new session)
    /// until the [`Reservation`] is dropped, so that the kernel reaches an
    /// event boundary. `None` if a swap is already under way.
    pub fn reserve(self: &Arc<Self>) -> Option<Reservation> {
        let mut slot = self.lock();
        if slot.swapping {
            return None;
        }
        slot.swapping = true;
        Some(Reservation {
            kernel: self.clone(),
        })
    }

    /// Swap the kernel for `module` at an event boundary (after
    /// [`Shared::reserve`]): wait at most `within` for the updates that
    /// run to end, while new ones wait, then take the old kernel's state
    /// ([`KernelCall::Export`]), fence the old kernel (its instance is
    /// dropped, so it can never run or commit again), and let `module`
    /// migrate the state and take over. If the migration fails, the old
    /// kernel takes over again, and nothing changed. `watch` is how long
    /// a trap rolls back to the old kernel; `None` drops the old kernel
    /// (a rollback, to the kernel a swap replaced). New updates are still
    /// held back after it: dropping the [`Reservation`] lets them run, once
    /// the supervisor has recorded what the swap did.
    pub fn swap(
        &self,
        _reserved: &Reservation,
        module: &Module,
        within: std::time::Duration,
        watch: Option<std::time::Duration>,
    ) -> Result<(), String> {
        let deadline = clock::monotonic_ms()
            .saturating_add(u64::try_from(within.as_millis()).unwrap_or(u64::MAX));
        let (mut guard, handover) = self.at_boundary(self.lock(), deadline);
        let swapped =
            handover.and_then(|handover| self.hand_over(&mut guard, module, &handover, watch));
        drop(guard);
        self.turn.notify_all();
        swapped
    }

    /// Roll back from `from` to the good kernel at an event boundary (after
    /// [`Shared::reserve`]), if `from` still runs then: the good kernel is
    /// the one kept at that moment. `Some` is the kernel that runs after
    /// it; `None` means nothing changed, because `from` no longer runs or
    /// there is no good kernel.
    pub fn roll_back(
        &self,
        _reserved: &Reservation,
        from: &Module,
        within: std::time::Duration,
    ) -> Result<Option<Module>, String> {
        let deadline = clock::monotonic_ms()
            .saturating_add(u64::try_from(within.as_millis()).unwrap_or(u64::MAX));
        let guard = self.lock();
        if !Module::same(&guard.active, from) || guard.good.is_none() {
            return Ok(None);
        }
        let (mut guard, handover) = self.at_boundary(guard, deadline);
        let rolled = handover.and_then(|handover| {
            let good = match &guard.good {
                Some(good) if Module::same(&guard.active, from) => good.clone(),
                _ => return Ok(None),
            };
            self.hand_over(&mut guard, &good, &handover, None)
                .map(|()| Some(good))
        });
        drop(guard);
        self.turn.notify_all();
        rolled
    }

    fn at_boundary<'a>(
        &self,
        mut guard: MutexGuard<'a, Slot>,
        deadline: u64,
    ) -> (MutexGuard<'a, Slot>, Result<Handover, String>) {
        loop {
            let Some(instance) = guard.instance.as_mut() else {
                return (guard, Err("the DreamKernel is down".to_owned()));
            };
            let exported: wasmtime::Result<Called<Handover>> =
                instance
                    .guest
                    .invoke(&mut instance.store, &KernelCall::Export, vm::KERNEL_FUEL);
            match exported {
                Ok(Ok(handover)) => return (guard, Ok(handover)),
                Ok(Err(Refused::Lost)) => {
                    return (guard, Err("the DreamKernel lost its state".to_owned()));
                }
                Ok(Err(Refused::Busy)) => {
                    let now = clock::monotonic_ms();
                    if now >= deadline {
                        return (
                            guard,
                            Err("a line still ran when the wait for an event boundary ended; nothing changed".to_owned()),
                        );
                    }
                    let left = std::time::Duration::from_millis(deadline.saturating_sub(now));
                    guard = self
                        .turn
                        .wait_timeout(guard, left)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                Err(e) => {
                    let panic = instance.store.data_mut().panic.take();
                    let why = unhealthy(&e, panic, "when it handed over its state");
                    self.take_over(&mut guard);
                    return (guard, Err(why));
                }
            }
        }
    }

    fn hand_over(
        &self,
        guard: &mut MutexGuard<'_, Slot>,
        module: &Module,
        handover: &Handover,
        watch: Option<std::time::Duration>,
    ) -> Result<(), String> {
        let Some(old) = guard.instance.take() else {
            return Err("the DreamKernel is down".to_owned());
        };
        let sessions = old.sessions;
        let booted_ms = old.booted_ms;
        let mut side = old.store.into_data();
        side.answer.clear();
        side.panic = None;
        side.fail_line = false;
        side.limits = vm::limits();
        let (mut instance, outcome) = match self.migrate(module, side, handover) {
            Ok(instance) => (instance, Ok(())),
            Err(failed) => {
                let (side, why) = *failed;
                match self.migrate(&guard.active, side, handover) {
                    Ok(instance) => (instance, Err(why)),
                    Err(again) => {
                        let (_, again) = *again;
                        return Err(format!(
                            "{why}; and the old kernel could not take over again ({again})"
                        ));
                    }
                }
            }
        };
        instance.sessions = sessions;
        instance.booted_ms = booted_ms;
        guard.instance = Some(instance);
        outcome?;
        let in_its_window = Self::watching(guard);
        let old = std::mem::replace(&mut guard.active, module.clone());
        match watch {
            Some(window) => {
                guard.fallback = guard.good.replace(old);
                guard.watched_until_ms = Some(until(window));
            }
            None => {
                guard.good = if in_its_window {
                    guard.fallback.take()
                } else {
                    None
                };
                guard.fallback = None;
                guard.watched_until_ms = None;
            }
        }
        Ok(())
    }

    fn migrate(
        &self,
        module: &Module,
        side: HostSide,
        handover: &Handover,
    ) -> Result<Instance, Box<(HostSide, String)>> {
        let mut store = wasmtime::Store::new(&self.runtime.engine, side);
        store.limiter(|data| data.limits());
        if let Err(e) = store.set_fuel(vm::START_FUEL) {
            return Err(Box::new((
                store.into_data(),
                format!("cannot give it its start-up fuel: {e}"),
            )));
        }
        let started = self
            .runtime
            .linker
            .instantiate(&mut store, module)
            .map_err(|e| format!("it does not start: {e}"))
            .and_then(|instance| Guest::of(&mut store, &instance));
        let guest = match started {
            Ok(guest) => guest,
            Err(why) => return Err(Box::new((store.into_data(), why))),
        };
        let request = KernelCall::Migrate {
            host_calls: HOST_CALLS,
            handover: handover.clone(),
        };
        let migrated: wasmtime::Result<Result<(), BootError>> =
            guest.invoke(&mut store, &request, vm::KERNEL_FUEL);
        let why = match migrated {
            Ok(Ok(())) => {
                return Ok(Instance {
                    store,
                    guest,
                    sessions: BTreeMap::new(),
                    booted_ms: 0,
                });
            }
            Ok(Err(BootError::Version(why) | BootError::Store(why) | BootError::Layout(why))) => {
                format!("its migration failed: {why}")
            }
            Err(e) => {
                let panic = store.data_mut().panic.take();
                unhealthy(&e, panic, "in its migration")
            }
        };
        let mut side = store.into_data();
        side.answer.clear();
        side.panic = None;
        side.limits = vm::limits();
        Err(Box::new((side, why)))
    }

    /// The health check of the kernel in its watch window
    /// ([`KernelCall::Health`]). A trap in it rolls back as any trap in
    /// the window does.
    pub fn health(&self) -> Result<(), String> {
        let checked: Result<Result<(), String>, Stop> = self.call(&KernelCall::Health, |_, _| {});
        match checked {
            Ok(answer) => answer,
            Err(Stop::Lost) => Err("the DreamKernel is down".to_owned()),
            Err(Stop::Fault(fault)) => Err(format!("it stopped in its health check ({fault:?})")),
        }
    }

    /// Is a kernel in its watch window now, and until when (monotonic
    /// milliseconds)?
    pub fn watched_until_ms(&self) -> Option<u64> {
        let slot = self.lock();
        Self::watching(&slot)
            .then_some(slot.watched_until_ms)
            .flatten()
    }

    /// End the watch window of `module`, if it still runs: it stays, and
    /// a trap only restarts it. `false` if it no longer runs.
    pub fn end_watch_of(&self, module: &Module) -> bool {
        let mut slot = self.lock();
        if !Module::same(&slot.active, module) {
            return false;
        }
        slot.watched_until_ms = None;
        slot.fallback = None;
        true
    }

    /// Watch the kernel that runs again for `window`, as a kernel just
    /// swapped in, after a restart cut its watch window short: a trap in
    /// it goes back to the good kernel, and `fallback` is then the good
    /// one.
    pub fn resume_watch(&self, fallback: Option<Module>, window: std::time::Duration) {
        let mut slot = self.lock();
        if slot.good.is_some() {
            slot.fallback = fallback;
            slot.watched_until_ms = Some(until(window));
        }
    }

    /// The kernel module a rollback goes back to, if there is one.
    pub fn good(&self) -> Option<Module> {
        self.lock().good.clone()
    }

    /// The kernel module that runs.
    pub fn active(&self) -> Module {
        self.lock().active.clone()
    }
}

impl Shared {
    /// [`dream_kernel::Kernel::open`].
    pub fn open(
        &self,
        key: Option<&str>,
        fresh_key: String,
        kind: Client,
    ) -> Result<Result<Opened, Full>, Stop> {
        let request = KernelCall::Open {
            key: key.map(str::to_owned),
            fresh_key,
            kind,
        };
        self.call(&request, |instance, opened: &Result<Opened, Full>| {
            if let Ok(opened) = opened {
                let adopted = Adopted {
                    id: opened.id,
                    key: opened.key.clone(),
                    kind,
                    started: opened.started,
                    saved_count: u64::try_from(opened.history.len()).unwrap_or(u64::MAX),
                    saved_cwd: opened.cwd.clone(),
                    parked: None,
                    waiting: None,
                };
                instance.sessions.insert(opened.id, adopted);
            }
        })
    }

    /// [`dream_kernel::Kernel::close`].
    pub fn close(&self, session: u64) {
        let _ = self.call(&KernelCall::Close { session }, |instance, (): &()| {
            instance.sessions.remove(&session);
        });
    }

    /// [`dream_kernel::Kernel::touched`].
    pub fn touched(&self, session: u64) {
        let _: Result<(), Stop> = self.call(&KernelCall::Touched { session }, |_, _| {});
    }

    /// [`dream_kernel::Kernel::killed_by`].
    pub fn killed_by(&self, session: u64) -> Option<u64> {
        self.call(&KernelCall::KilledBy { session }, |_, _| {})
            .ok()
            .flatten()
    }

    /// [`dream_kernel::Kernel::begin`].
    pub fn begin(
        &self,
        session: u64,
        input: &Input,
        replay: bool,
    ) -> Result<Result<u64, StoreError>, Stop> {
        let request = KernelCall::Begin {
            session,
            input: input.clone(),
            replay,
        };
        self.call(&request, |_, _| {})
    }

    /// [`dream_kernel::Kernel::syscall`].
    pub fn syscall(&self, session: u64, call: SysCall) -> Result<SysReply, Stop> {
        self.call(&KernelCall::Syscall { session, call }, |_, _| {})
    }

    /// [`dream_kernel::Kernel::app_syscall`].
    pub fn app_syscall(
        &self,
        session: u64,
        pid: u64,
        call: dream_kernel::sys::Call,
    ) -> Result<dream_kernel::sys::Answer, Stop> {
        self.call(&KernelCall::AppSyscall { session, pid, call }, |_, _| {})
    }

    /// [`dream_kernel::Kernel::app_read_done`].
    pub fn app_read_done(
        &self,
        session: u64,
        pid: u64,
        keys: bool,
    ) -> Result<dream_kernel::sys::Answer, Stop> {
        self.call(&KernelCall::AppReadDone { session, pid, keys }, |_, _| {})
    }

    /// [`dream_kernel::Kernel::abort`].
    pub fn abort(&self, session: u64) -> Result<(), Stop> {
        self.call(&KernelCall::Abort { session }, |_, _| {})
    }

    /// [`dream_kernel::Kernel::finish`].
    pub fn finish(&self, session: u64, left: &Left) -> Result<Result<(), StoreError>, Stop> {
        let request = KernelCall::Finish {
            session,
            left: left.clone(),
        };
        let finished: Finished = self.call(&request, |instance, finished: &Finished| {
            if let Some(saved) = &finished.saved {
                instance.sessions.insert(session, saved.clone());
            }
        })?;
        Ok(finished.done)
    }

    /// After a panic in an update: let a new kernel take over if one must.
    /// `true` if the computer goes on from its last commit.
    pub fn recover(&self) -> bool {
        let up = self.lock().instance.is_some();
        self.turn.notify_all();
        up
    }
}
