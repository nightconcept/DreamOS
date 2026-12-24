use std::sync::Arc;

use dream_kernel::Version;
use dream_kernel::swap::{Supervise, Supervised};
use dream_kernel::wire::SysCall;
use drsh::vm::{AppCall, AppLoaded, ShellCall, Updated};
use drsh::{Client, Fault, Handover, Input, Ran};
use drsh_quickjs::{App, Interrupt, Port, QuickJs};
use wasmtime::{Caller, Engine, InstancePre, Linker};

use crate::console::Console;
use crate::fault::{self, Point};
use crate::kernel::{Shared, Stop};
use crate::port::SysPort;
use crate::vm::{self, Guest, Limited, Snapshot, Stopped};

/// What a shell instance's imports reach: its session in the kernel, and
/// its app engine.
pub struct ShellSide {
    session: u64,
    kind: Client,
    supervisor: Option<Arc<dyn Supervisor>>,
    shadow: bool,
    kernel: Option<Arc<Shared>>,
    engine: QuickJs,
    console: Option<Arc<Console>>,
    apps: Vec<App>,
    answer: Vec<u8>,
    stop: Option<Fault>,
    panic: Option<String>,
    limits: wasmtime::StoreLimits,
}

impl Limited for ShellSide {
    fn limits(&mut self) -> &mut wasmtime::StoreLimits {
        &mut self.limits
    }
}

fn stopped(side: &mut ShellSide, fault: Fault) -> wasmtime::Error {
    side.stop = Some(fault);
    wasmtime::Error::msg("the line stopped")
}

fn syscall(mut caller: Caller<'_, ShellSide>, at: u32, len: u32) -> wasmtime::Result<u32> {
    let call: SysCall = vm::parse(&vm::read(&mut caller, at, len)?)?;
    let side = caller.data_mut();
    let Some(kernel) = side.kernel.clone() else {
        return Err(stopped(side, Fault::Restarted));
    };
    match kernel.syscall(side.session, call) {
        Ok(reply) => side.answer = vm::answer(&reply),
        Err(Stop::Lost) => return Err(stopped(side, Fault::Restarted)),
        Err(Stop::Fault(fault)) => return Err(stopped(side, fault)),
    }
    Ok(u32::try_from(side.answer.len())?)
}

fn app(mut caller: Caller<'_, ShellSide>, at: u32, len: u32) -> wasmtime::Result<u32> {
    let call: AppCall = vm::parse(&vm::read(&mut caller, at, len)?)?;
    let side = caller.data_mut();
    side.answer = match call {
        AppCall::Load { app, env } => {
            let loaded = side.engine.load(&app, env).map(|loaded| {
                let handle = u32::try_from(side.apps.len()).unwrap_or(u32::MAX);
                let info = loaded.info().clone();
                side.apps.push(loaded);
                AppLoaded { handle, info }
            });
            vm::answer(&loaded)
        }
        AppCall::Supervise { call } => {
            let answer: Result<Supervised, String> = match &side.supervisor {
                Some(supervisor) => supervisor.supervise(side.session, side.kind, &call),
                None => Err("no supervisor runs this shell (a shadow replay)".to_owned()),
            };
            vm::answer(&answer)
        }
        AppCall::Call {
            handle,
            handler,
            args,
            input,
            env,
            process,
        } => {
            let loaded = usize::try_from(handle)
                .ok()
                .and_then(|handle| side.apps.get(handle))
                .ok_or_else(|| wasmtime::Error::msg("no app was loaded with this handle"))?;
            let port = match (process, &side.kernel) {
                (Some(pid), Some(kernel)) => Some(Arc::new(SysPort {
                    kernel: kernel.clone(),
                    session: side.session,
                    pid,
                    engine: side.engine.clone(),
                    console: side.console.clone(),
                }) as Arc<dyn Port>),
                _ => None,
            };
            let ran: Ran = loaded.call(handler, &args, &input, env, port);
            if let Some(console) = &side.console {
                console.release();
            }
            vm::answer(&ran)
        }
    };
    Ok(u32::try_from(side.answer.len())?)
}

fn linker(engine: &Engine) -> Result<Linker<ShellSide>, String> {
    let mut linker = Linker::new(engine);
    let link = |e: wasmtime::Error| format!("cannot link the shell's imports: {e}");
    linker
        .func_wrap("dream_shell", "syscall", syscall)
        .map_err(link)?;
    linker.func_wrap("dream_shell", "app", app).map_err(link)?;
    linker
        .func_wrap(
            "dream_shell",
            "take",
            |mut caller: Caller<'_, ShellSide>, at: u32| {
                let answer = std::mem::take(&mut caller.data_mut().answer);
                vm::write(&mut caller, at, &answer)
            },
        )
        .map_err(link)?;
    linker
        .func_wrap(
            "dream_shell",
            "panicked",
            |mut caller: Caller<'_, ShellSide>, at: u32, len: u32| {
                let message = vm::read(&mut caller, at, len)?;
                caller.data_mut().panic = Some(String::from_utf8_lossy(&message).into_owned());
                Ok(())
            },
        )
        .map_err(link)?;
    Ok(linker)
}

/// What a shell asks the supervisor about the modules it runs
/// (`kernel status`, `kernel rollback`), for the session `session` of
/// `kind`.
pub trait Supervisor: Send + Sync {
    fn supervise(&self, session: u64, kind: Client, call: &Supervise)
    -> Result<Supervised, String>;
}

/// How an instance of the shell reaches the system: the kernel of its
/// session, the supervisor, and the session's console.
pub struct Reach {
    pub session: u64,
    pub kind: Client,
    pub kernel: Option<Arc<Shared>>,
    pub supervisor: Option<Arc<dyn Supervisor>>,
    pub console: Option<Arc<Console>>,
    /// A shadow replay: no fault injection.
    pub shadow: bool,
}

/// The shell module, ready to start an instance for each session.
pub struct ShellModule {
    engine: Engine,
    pre: InstancePre<ShellSide>,
    abi: Version,
    sha256: String,
}

impl ShellModule {
    /// Compile the shell `bytes`, and read the syscall ABI it needs.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<ShellModule, String> {
        let module = vm::compile(engine, bytes)?;
        let pre = linker(engine)?
            .instantiate_pre(&module)
            .map_err(|e| format!("cannot link the shell: {e}"))?;
        let mut shell = ShellModule {
            engine: engine.clone(),
            pre,
            abi: Version::new(0, 0),
            sha256: crate::swap::sha256(bytes),
        };
        let mut probe = shell.start(
            Reach {
                session: 0,
                kind: Client::Browser,
                kernel: None,
                supervisor: None,
                console: None,
                shadow: true,
            },
            QuickJs::new(Interrupt::default()),
        )?;
        shell.abi = probe
            .guest
            .invoke(&mut probe.store, &ShellCall::Abi, vm::SHELL_FUEL)
            .map_err(|e| format!("the shell does not say its ABI: {e}"))?;
        Ok(shell)
    }

    /// The syscall ABI the shell needs.
    pub fn abi(&self) -> Version {
        self.abi
    }

    /// The SHA-256 of its `.wasm` bytes, in hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Start an instance of the shell that reaches the system through
    /// `reach`, with its app engine.
    pub fn start(&self, reach: Reach, engine: QuickJs) -> Result<ShellVm, String> {
        let side = ShellSide {
            session: reach.session,
            kind: reach.kind,
            supervisor: reach.supervisor,
            shadow: reach.shadow,
            kernel: reach.kernel,
            engine,
            console: reach.console,
            apps: Vec::new(),
            answer: Vec::new(),
            stop: None,
            panic: None,
            limits: vm::limits(),
        };
        let mut store = vm::store(&self.engine, side)?;
        let instance = self
            .pre
            .instantiate(&mut store)
            .map_err(|e| format!("the shell does not start: {e}"))?;
        let guest = Guest::of(&mut store, &instance)?;
        Ok(ShellVm {
            store,
            guest,
            snapshot: Snapshot::default(),
        })
    }
}

/// One session's instance of the shell.
pub struct ShellVm {
    store: wasmtime::Store<ShellSide>,
    guest: Guest,
    snapshot: Snapshot,
}

impl ShellVm {
    /// Make the session's first state.
    pub fn start(&mut self, history: Vec<String>, cwd: Option<String>) -> Result<(), String> {
        let request = ShellCall::Start { history, cwd };
        let started: wasmtime::Result<serde_json::Value> =
            self.guest.invoke(&mut self.store, &request, vm::SHELL_FUEL);
        started
            .map(|_| ())
            .map_err(|e| format!("the shell does not start: {e}"))
    }

    /// Apply `input`. `since` is how many lines the history had at the
    /// last commit. With `fault`, the input runs again as a failed line,
    /// on the instance as it was before the update that stopped. A update
    /// that stops gives why.
    pub fn update(
        &mut self,
        input: Input,
        since: u64,
        fault: Option<Fault>,
    ) -> Result<Updated, Fault> {
        let side = self.store.data_mut();
        side.apps.clear();
        side.stop = None;
        side.panic = None;
        let fuel = if fault.is_none() && !side.shadow && fault::take(Point::ShellFuel) {
            vm::LITTLE_FUEL
        } else {
            vm::SHELL_FUEL
        };
        if fault.is_none() {
            self.guest.save(&mut self.store, &mut self.snapshot);
        }
        let request = ShellCall::Update {
            input,
            since,
            fault,
        };
        let updated = self.guest.invoke(&mut self.store, &request, fuel);
        self.store.data_mut().apps.clear();
        updated.map_err(|e| {
            let side = self.store.data_mut();
            if let Some(fault) = side.stop.take() {
                return fault;
            }
            match Stopped::after(&e, side.panic.take()) {
                Stopped::Fuel => Fault::ShellFuel,
                Stopped::Trap(why) => {
                    eprintln!("dream: the shell stopped ({why}); its line failed");
                    Fault::Shell
                }
            }
        })
    }

    /// Put the instance back as it was before the last update.
    pub fn restore(&mut self) -> Result<(), String> {
        self.guest.restore(&mut self.store, &self.snapshot)
    }

    /// The session's state for another build of the shell; `None` while a
    /// line runs or waits.
    pub fn export(&mut self) -> Option<Handover> {
        let exported: wasmtime::Result<Option<Handover>> =
            self.guest
                .invoke(&mut self.store, &ShellCall::Export, vm::SHELL_FUEL);
        exported.ok().flatten()
    }

    /// The session's state to park for a supervisor upgrade, with its
    /// line that waits; the state a shell swap hands over if this build
    /// of the shell cannot park. `None` if it has neither.
    pub fn park(&mut self) -> Option<Handover> {
        let parked: wasmtime::Result<Option<Handover>> =
            self.guest
                .invoke(&mut self.store, &ShellCall::Park, vm::SHELL_FUEL);
        parked.ok().flatten().or_else(|| self.export())
    }

    /// Go on from the state another build of the shell exported.
    pub fn adopt(&mut self, handover: Handover) -> Result<(), String> {
        let adopted: wasmtime::Result<serde_json::Value> = self.guest.invoke(
            &mut self.store,
            &ShellCall::Adopt { handover },
            vm::SHELL_FUEL,
        );
        adopted
            .map(|_| ())
            .map_err(|e| format!("the shell does not take the session over: {e}"))
    }
}

/// The shell module that sessions run, and the one a rollback goes back
/// to. A swap takes effect in each session at its next event boundary:
/// the session's state moves to an instance of the new module
/// ([`ShellVm::export`], [`ShellVm::adopt`]).
pub struct Shells {
    current: std::sync::RwLock<(u64, Arc<ShellModule>)>,
    good: std::sync::Mutex<Option<Arc<ShellModule>>>,
    fallback: std::sync::Mutex<Option<Arc<ShellModule>>>,
    watched_until_ms: std::sync::Mutex<Option<u64>>,
}

fn locked<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn until(window: std::time::Duration) -> u64 {
    crate::clock::monotonic_ms()
        .saturating_add(u64::try_from(window.as_millis()).unwrap_or(u64::MAX))
}

impl Shells {
    pub fn new(current: ShellModule, good: Option<ShellModule>) -> Shells {
        Shells {
            current: std::sync::RwLock::new((0, Arc::new(current))),
            good: std::sync::Mutex::new(good.map(Arc::new)),
            fallback: std::sync::Mutex::new(None),
            watched_until_ms: std::sync::Mutex::new(None),
        }
    }

    /// The module that sessions run now, and its generation: it changes
    /// at each swap.
    pub fn current(&self) -> (u64, Arc<ShellModule>) {
        let current = self
            .current
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (current.0, current.1.clone())
    }

    /// The module a rollback goes back to.
    pub fn good(&self) -> Option<Arc<ShellModule>> {
        self.good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Make `module` the shell; `watch` keeps the old one to roll back to
    /// for that long. `None` is a rollback: in the watch window the good
    /// shell's own good one becomes the good one, after it there is none.
    pub fn swap(&self, module: Arc<ShellModule>, watch: Option<std::time::Duration>) {
        let in_its_window = self.watched_until_ms().is_some();
        let mut current = self
            .current
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = std::mem::replace(&mut current.1, module);
        current.0 = current.0.saturating_add(1);
        let mut good = locked(&self.good);
        let mut fallback = locked(&self.fallback);
        let mut ends = locked(&self.watched_until_ms);
        match watch {
            Some(window) => {
                *fallback = good.replace(old);
                *ends = Some(until(window));
            }
            None => {
                *good = if in_its_window { fallback.take() } else { None };
                *fallback = None;
                *ends = None;
            }
        }
    }

    /// Watch the shell that runs again for `window`, after a restart cut
    /// its watch window short; `fallback` is the good one after a
    /// rollback in it.
    pub fn resume_watch(&self, fallback: Option<ShellModule>, window: std::time::Duration) {
        if locked(&self.good).is_none() {
            return;
        }
        *locked(&self.fallback) = fallback.map(Arc::new);
        *locked(&self.watched_until_ms) = Some(until(window));
    }

    /// The end of the watch window of a shell just swapped in, if it is
    /// in one.
    pub fn watched_until_ms(&self) -> Option<u64> {
        let until = *self
            .watched_until_ms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        until.filter(|until| crate::clock::monotonic_ms() < *until)
    }

    /// End the watch window.
    pub fn end_watch(&self) {
        *locked(&self.watched_until_ms) = None;
        *locked(&self.fallback) = None;
    }
}
