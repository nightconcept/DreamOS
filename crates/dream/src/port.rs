use std::sync::Arc;

use drsh::Value;
use drsh::sys::{Call, Code, Reply, SysError};
use drsh_quickjs::{Caller, Port, QuickJs, Request, Syscalls, run_app};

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
}

impl Syscalls for SysPort {
    fn ask(&self, call: Call) -> Result<Reply, SysError> {
        SysPort::ask(self, call)
    }

    fn child(&self, pid: u64) -> Arc<dyn Port> {
        Arc::new(SysPort {
            kernel: self.kernel.clone(),
            session: self.session,
            pid,
            engine: self.engine.clone(),
            console: self.console.clone(),
        })
    }
}

impl Port for SysPort {
    fn call(&self, request: Request, caller: &Caller<'_>) -> Result<Value, SysError> {
        match request {
            Request::Kernel(call) => self.kernel_call(call, caller),
            Request::RunApp { name, args, input } => {
                run_app(&self.engine, self, name, args, input, caller)
            }
        }
    }
}
