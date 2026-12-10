use std::sync::Arc;
use std::time::Duration;

use drsh::sys::{self, Code, Reply, SysError};
use drsh::{Env, Limits, Value};
use serde_json::Value as Json;

use crate::QuickJs;
use crate::clock::Stopwatch;

/// One syscall of an app, as its `sys` call made it.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A syscall that the kernel serves, or checks for the supervisor.
    Kernel(sys::Call),
    /// `sys.app.run(name, args, input)`: run another app, with `args` as a
    /// record of params by name.
    RunApp {
        name: String,
        args: Value,
        input: Value,
    },
}

/// The sandbox that makes a syscall: its recorded clock and limits, the
/// time it has left, and whether it was stopped (Ctrl-C, or its caller
/// left it).
pub struct Caller<'a> {
    pub env: Env,
    pub left: Duration,
    pub stopped: &'a dyn Fn() -> bool,
}

/// Where an app's syscalls go: the supervisor, which passes them to the
/// kernel as the app's process. It is shared with the call's sandbox
/// thread, which may outlive the call (a stuck call); every call it makes
/// after the call ended fails.
pub trait Port: Send + Sync {
    fn call(&self, request: Request, caller: &Caller<'_>) -> Result<Value, SysError>;
}

fn bad(message: impl Into<String>) -> SysError {
    SysError::new(Code::BadArgument, message)
}

/// The request in the JSON text that the glue's `sys` builds.
pub fn parse(text: &str) -> Result<Request, SysError> {
    let json: Json =
        serde_json::from_str(text).map_err(|e| bad(format!("a syscall that is not JSON: {e}")))?;
    let name = json["call"].as_str().unwrap_or_default().to_owned();
    if name == "app.run" {
        let value = |key: &str| {
            Value::from_json(&json[key]["value"]).map_err(|e| bad(format!("`{key}`: {e}")))
        };
        return Ok(Request::RunApp {
            name: json["name"].as_str().unwrap_or_default().to_owned(),
            args: value("args")?,
            input: value("input")?,
        });
    }
    let call: sys::Call = serde_json::from_value(json).map_err(|e| {
        bad(format!(
            "`{name}` is not a syscall, or its arguments are wrong: {e}"
        ))
    })?;
    if call.schema().internal {
        return Err(bad(format!(
            "`{name}` is not a syscall that an app may make"
        )));
    }
    Ok(Request::Kernel(call))
}

/// The JSON text the glue reads: `{"ok": <wire>}`, or `{"error": {code,
/// message}}`.
pub fn answer_text(answer: Result<Value, SysError>) -> String {
    let json = match answer {
        Ok(value) => serde_json::json!({ "ok": value.to_json() }),
        Err(e) => serde_json::json!({ "error": { "code": e.code.name(), "message": e.message } }),
    };
    json.to_string()
}

/// The kernel side of one app process, for [`run_app`]: its syscalls, and
/// the port of a child process it spawned.
pub trait Syscalls {
    /// Make `call` as the process, through the kernel.
    fn ask(&self, call: sys::Call) -> Result<Reply, SysError>;
    /// The port of the child process `pid`.
    fn child(&self, pid: u64) -> Arc<dyn Port>;
}

fn unexpected(reply: &Reply) -> SysError {
    SysError::new(
        Code::Ended,
        format!("the kernel answered with {reply:?}, which this call does not take"),
    )
}

/// `sys.app.run(name, args, input)` of the process `parent`: load the
/// app `name` on `engine`, run it as a child process with the time the
/// caller has left, and give its value.
pub fn run_app(
    engine: &QuickJs,
    parent: &dyn Syscalls,
    name: String,
    args: Value,
    input: Value,
    caller: &Caller<'_>,
) -> Result<Value, SysError> {
    let started = Stopwatch::start();
    let source = match parent.ask(sys::Call::AppRun { name: name.clone() })? {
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
    let app = engine.load(&source, env(caller.left)).map_err(failed)?;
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
    let args = drsh::bind_record(info, args).map_err(|e| SysError::new(Code::BadArgument, e))?;
    if let Some(size) = drsh::input_too_big(&args, &input) {
        return Err(SysError::new(
            Code::Limit,
            format!(
                "the args and input of `{name}` are {size} bytes as JSON, and an app call may get at most {}",
                drsh::MAX_INPUT
            ),
        ));
    }
    let spawn = sys::Call::AppSpawn {
        name: name.clone(),
        caps: info.caps.clone(),
        abi: info.abi,
    };
    let pid = match parent.ask(spawn)? {
        Reply::Spawned(pid) => pid,
        other => return Err(unexpected(&other)),
    };
    let ran = app.call(
        drsh::Handler::Run,
        &args,
        &input,
        env(caller.left.saturating_sub(started.elapsed())),
        Some(parent.child(pid)),
    );
    let _ = parent.ask(sys::Call::AppExit { pid });
    ran.value.map_err(|e| match e {
        drsh::AppError::Sys { code, message, .. } => {
            let code = serde_json::from_value(Json::String(code)).unwrap_or(Code::AppFailed);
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
