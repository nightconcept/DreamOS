use std::sync::Arc;
use std::time::Duration;

use drsh::sys::{Call, Code, Reply, SysError};
use drsh::{Env, Limits, Value};
use drsh_quickjs::{Caller, Port, QuickJs, Request};

use crate::clock;
use crate::console::Console;
use crate::kernel::{Shared, Stop};

/// The syscalls of one app process.
pub struct SysPort {
    pub kernel: Arc<Shared>,
    pub session: u64,
    pub pid: u64,
    pub engine: QuickJs,
    pub console: Option<Arc<Console>>,
}

fn unexpected(reply: &Reply) -> SysError {
    SysError::new(
        Code::Ended,
        format!("the kernel answered with {reply:?}, which this call does not take"),
    )
}

impl SysPort {
    fn ask(&self, call: Call) -> Result<Reply, SysError> {
        match self.kernel.app_syscall(self.session, self.pid, call) {
            Ok(answer) => answer,
            Err(Stop::Lost | Stop::Fault(_)) => Err(Self::ended_by_the_kernel()),
        }
    }

    fn console(&self) -> Result<&Console, SysError> {
        self.console.as_deref().ok_or_else(|| {
            SysError::new(
                Code::NoTerminal,
                "this session has no terminal (an agent's session): `term.read` and `term.write` need one",
            )
        })
    }

    fn ended_by_the_kernel() -> SysError {
        SysError::new(
            Code::Ended,
            "the kernel restarted, so the app's call has ended",
        )
    }

    fn read(&self, caller: &Caller<'_>) -> Result<Value, SysError> {
        self.ask(Call::TermRead)?;
        let read = self
            .console()
            .and_then(|console| console.read(caller.stopped));
        match self
            .kernel
            .app_read_done(self.session, self.pid, read.is_ok())
        {
            Ok(Ok(_)) => read.map(Value::String),
            Ok(Err(e)) => {
                if let (Ok(keys), Some(console)) = (read, &self.console) {
                    console.give_back(keys);
                }
                Err(e)
            }
            Err(Stop::Lost | Stop::Fault(_)) => Err(Self::ended_by_the_kernel()),
        }
    }

    fn kernel_call(&self, call: Call, caller: &Caller<'_>) -> Result<Value, SysError> {
        match call {
            Call::TermWrite { text } => {
                self.ask(Call::TermWrite { text: text.clone() })?;
                self.console()?.write(&text);
                Ok(Value::Nothing)
            }
            Call::TermRead => self.read(caller),
            call => self.ask(call).map(drsh::reply_value),
        }
    }

    fn run_app(
        &self,
        name: String,
        args: Value,
        input: Value,
        caller: &Caller<'_>,
    ) -> Result<Value, SysError> {
        let started = clock::monotonic_ms();
        let source = match self.ask(Call::AppRun { name: name.clone() })? {
            Reply::Source(source) => source,
            other => return Err(unexpected(&other)),
        };
        if drsh::is_taken_name(&name) {
            return Err(SysError::new(
                Code::NotAnApp,
                format!(
                    "`{name}` is a builtin, a keyword or a topic of the shell, not an app: `sys.app.run` runs the apps in /apps"
                ),
            ));
        }
        let env = |left: Duration| Env {
            now: caller.env.now,
            seed: caller.env.seed.wrapping_add(1),
            limits: Limits {
                time: left,
                memory: caller.env.limits.memory,
            },
        };
        let failed = |e| SysError::new(Code::AppFailed, drsh::app_error_text(e, &source));
        let app = self
            .engine
            .load(&source, env(caller.left))
            .map_err(failed)?;
        let info = app.info();
        if info.name != name {
            return Err(SysError::new(
                Code::AppFailed,
                format!(
                    "the app in {} calls itself `{}`, but its folder is `{name}`",
                    source.path, info.name
                ),
            ));
        }
        let args =
            drsh::bind_record(info, args).map_err(|e| SysError::new(Code::BadArgument, e))?;
        if let Some(size) = drsh::input_too_big(&args, &input) {
            return Err(SysError::new(
                Code::Limit,
                format!(
                    "the args and input of `{name}` are {size} bytes as JSON, and an app call may get at most {}",
                    drsh::MAX_INPUT
                ),
            ));
        }
        let spawn = Call::AppSpawn {
            name: name.clone(),
            caps: info.caps.clone(),
            abi: info.abi,
        };
        let pid = match self.ask(spawn)? {
            Reply::Spawned(pid) => pid,
            other => return Err(unexpected(&other)),
        };
        let child = SysPort {
            kernel: self.kernel.clone(),
            session: self.session,
            pid,
            engine: self.engine.clone(),
            console: self.console.clone(),
        };
        let spent = Duration::from_millis(clock::monotonic_ms().saturating_sub(started));
        let ran = app.call(
            drsh::Handler::Run,
            &args,
            &input,
            env(caller.left.saturating_sub(spent)),
            Some(Arc::new(child)),
        );
        let _ = self.ask(Call::AppExit { pid });
        ran.value.map_err(|e| match e {
            drsh::AppError::Sys { code, message, .. } => {
                let code = serde_json::from_value(serde_json::Value::String(code))
                    .unwrap_or(Code::AppFailed);
                SysError::new(code, message)
            }
            e => {
                let code = match e {
                    drsh::AppError::Interrupted => Code::Interrupted,
                    drsh::AppError::TimeLimit => Code::Limit,
                    _ => Code::AppFailed,
                };
                SysError::new(code, drsh::app_error_text(e, &source))
            }
        })
    }
}

impl Port for SysPort {
    fn call(&self, request: Request, caller: &Caller<'_>) -> Result<Value, SysError> {
        match request {
            Request::Kernel(call) => self.kernel_call(call, caller),
            Request::RunApp { name, args, input } => self.run_app(name, args, input, caller),
        }
    }
}
