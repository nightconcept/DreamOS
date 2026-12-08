use std::sync::Arc;

use dream_kernel::Version;
use dream_kernel::wire::SysCall;
use drsh::vm::{AppCall, AppLoaded, ShellCall, Updated};
use drsh::{Fault, Input, Ran};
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
        AppCall::Call {
            handle,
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
            let ran: Ran = loaded.call(&args, &input, env, port);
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

/// The shell module, ready to start an instance for each session.
pub struct ShellModule {
    engine: Engine,
    pre: InstancePre<ShellSide>,
    abi: Version,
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
        };
        let mut probe = shell.start(0, None, QuickJs::new(Interrupt::default()), None)?;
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

    /// Start an instance of the shell for `session`, with its app engine.
    pub fn start(
        &self,
        session: u64,
        kernel: Option<Arc<Shared>>,
        engine: QuickJs,
        console: Option<Arc<Console>>,
    ) -> Result<ShellVm, String> {
        let side = ShellSide {
            session,
            kernel,
            engine,
            console,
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
        let fuel = if fault.is_none() && fault::take(Point::ShellFuel) {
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
}
