use std::time::Duration;

use drsh::sys::{self, Code, SysError};
use drsh::{Env, Value};
use serde_json::Value as Json;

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
