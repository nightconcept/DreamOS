use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use dream_kernel::boot::{OldApp, Outcome};
use dream_kernel::host::{Clock, Store, StoreError, Terminals};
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
    clock: SupervisorClock,
    terminals: Arc<dyn Terminals>,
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
    pub fn new(store: Box<dyn Store>, terminals: Arc<dyn Terminals>) -> HostSide {
        HostSide {
            store,
            clock: SupervisorClock,
            terminals,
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
            &data.clock,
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
    module: Module,
    linker: Linker<HostSide>,
}

impl Runtime {
    fn start(&self, side: HostSide) -> Result<Instance, String> {
        let mut store = vm::store(&self.engine, side)?;
        let instance = self
            .linker
            .instantiate(&mut store, &self.module)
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

/// The DreamKernel of one computer, shared by its sessions.
pub struct Shared {
    runtime: Runtime,
    instance: Mutex<Option<Instance>>,
    turn: Condvar,
}

impl Shared {
    /// Start the kernel `module` and boot the computer on `side`, for a
    /// shell that needs the syscall ABI `shell_abi`.
    pub fn boot(
        engine: &Engine,
        module: Module,
        side: HostSide,
        shell_abi: Version,
        old_apps: Option<Vec<OldApp>>,
    ) -> Result<(Shared, Option<Vec<Outcome>>), BootFailure> {
        let runtime = Runtime {
            linker: linker(engine).map_err(BootFailure::Kernel)?,
            engine: engine.clone(),
            module,
        };
        let mut instance = runtime.start(side).map_err(BootFailure::Kernel)?;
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
            instance: Mutex::new(Some(instance)),
            turn: Condvar::new(),
        };
        Ok((shared, booted.moved))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Instance>> {
        self.instance.lock().unwrap_or_else(|poisoned| {
            self.instance.clear_poison();
            let mut instance = poisoned.into_inner();
            self.take_over(&mut instance);
            instance
        })
    }

    fn take_over(&self, slot: &mut Option<Instance>) {
        let Some(old) = slot.take() else {
            return;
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
        let mut instance = match self.runtime.start(side) {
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
                *slot = Some(instance);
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
        let mut guard = self.lock();
        loop {
            let Some(instance) = guard.as_mut() else {
                return Err(Stop::Lost);
            };
            let fuel = if fault::take(Point::KernelFuel) {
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
                    guard = self.turn.wait(guard).unwrap_or_else(|poisoned| {
                        self.instance.clear_poison();
                        let mut instance = poisoned.into_inner();
                        self.take_over(&mut instance);
                        instance
                    });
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
        let up = self.lock().is_some();
        self.turn.notify_all();
        up
    }
}
