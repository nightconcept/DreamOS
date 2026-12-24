//! One sandbox: a QuickJS runtime and context of its own, with a memory
//! limit (in the allocator), a time limit (in the interrupt handler) and
//! the glue (`glue.js`) run first. Nothing outlives it.

use std::cell::Cell;
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use drsh::sys::{self, APP_CAPS, Code, SysError};
use drsh::{
    AppError, AppInfo, AppKind, Cap, Env, Handler, NO_ABI, Param, ParamType, Value, Version,
};
use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::context::EvalOptions;
use rquickjs::object::Property;
use rquickjs::{
    Array, BigInt, Coerced, Constructor, Ctx, Error, Function, IntoJs, Object, Runtime,
    String as JsString,
};
use serde_json::Value as Json;

use crate::clock::{Deadline, Pause};
use crate::compile::Compiled;
use crate::port::{self, Caller, Port, Request};

/// The glue, run first in every sandbox.
const GLUE: &str = include_str!("glue.js");

/// The deepest stack a script may use: past it QuickJS throws a `RangeError`
/// the app can catch, well before the thread's stack ends (see `lib.rs`).
/// Depths differ by platform, so the builds do not match (docs/decisions/0014).
#[cfg(not(target_family = "wasm"))]
const MAX_STACK: usize = 1024 * 1024;
/// The same, for `engine.wasm`: QuickJS counts the shadow stack in linear
/// memory, where `wasm/stack.h` makes every C frame count, so deep C
/// recursion stops before the browser's own stack ends. The depths differ
/// from the native build's (docs/decisions/0014).
#[cfg(target_family = "wasm")]
const MAX_STACK: usize = 170 * 1024;

/// The largest safe integer in JS (2^53 - 1).
const MAX_SAFE: i64 = 9_007_199_254_740_991;

/// The name of the app's script, in stack traces.
const APP_FILE: &str = "app.js";

pub struct Sandbox {
    context: rquickjs::Context,
    stopped: Rc<Cell<bool>>,
    refused: Rc<Cell<bool>>,
    syscalls: Syscalls,
    // Dropped after the context.
    _runtime: Runtime,
}

/// What the sandbox reads from `main.ts`, or the value of a call.
enum Want {
    Info,
    Call {
        args: Value,
        input: Value,
        handler: Handler,
    },
}

/// What came back.
pub enum Got {
    Info(AppInfo),
    Value(Value),
}

impl Sandbox {
    /// A new sandbox for `env`. It stops at its time limit, or at its next
    /// bytecode once `stop` is set (the caller left it, or Ctrl-C).
    pub fn new(
        env: &Env,
        stop: Arc<AtomicBool>,
        pause: &Pause,
        port: Option<Arc<dyn Port>>,
    ) -> Result<Sandbox, AppError> {
        let refused = Rc::new(Cell::new(false));
        let allocator = Limited {
            used: 0,
            limit: env.limits.memory,
            refused: Rc::clone(&refused),
        };
        let failed = |e: Error| match e {
            Error::Allocation => AppError::MemoryLimit,
            e => AppError::Crashed(e.to_string()),
        };
        let runtime = Runtime::new_with_alloc(allocator).map_err(failed)?;
        runtime.set_max_stack_size(MAX_STACK);
        let stopped = Rc::new(Cell::new(false));
        let deadline = Deadline::after(env.limits.time, pause);
        let syscalls = Syscalls {
            port,
            env: *env,
            stop: Arc::clone(&stop),
            deadline: deadline.clone(),
            pause: pause.clone(),
        };
        let flag = Rc::clone(&stopped);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let over = stop.load(Ordering::SeqCst) || deadline.passed();
            if over {
                flag.set(true);
            }
            over
        })));
        // The standard globals, and no host functions. `performance` reads
        // the host clock, and the glue deletes it first.
        let context = rquickjs::Context::full(&runtime).map_err(failed)?;
        if refused.get() {
            return Err(AppError::MemoryLimit);
        }
        Ok(Sandbox {
            context,
            stopped,
            refused,
            syscalls,
            _runtime: runtime,
        })
    }

    /// Read the app's definition.
    pub fn info(&self, app: &Compiled, env: &Env) -> Result<AppInfo, AppError> {
        match self.run(app, env, Want::Info)? {
            Got::Info(info) => Ok(info),
            Got::Value(_) => Err(AppError::Crashed("no definition".to_owned())),
        }
    }

    /// Run the app's `handler`: `run(args, input)`, `init()`,
    /// `update(args, input)` or `view(args)`.
    pub fn call(
        &self,
        app: &Compiled,
        env: &Env,
        handler: Handler,
        args: Value,
        input: Value,
    ) -> Result<Value, AppError> {
        match self.run(
            app,
            env,
            Want::Call {
                args,
                input,
                handler,
            },
        )? {
            Got::Value(value) => Ok(value),
            Got::Info(_) => Err(AppError::Crashed("no value".to_owned())),
        }
    }

    fn run(&self, app: &Compiled, env: &Env, want: Want) -> Result<Got, AppError> {
        let stopped = Rc::clone(&self.stopped);
        let refused = Rc::clone(&self.refused);
        let syscalls = self.syscalls.clone();
        self.context.with(|ctx| {
            let result = steps(&ctx, app, env, want, syscalls);
            result.map_err(|e| {
                if stopped.get() {
                    let _ = ctx.catch();
                    return AppError::TimeLimit;
                }
                // Once an allocation was refused, the failure is the memory
                // limit, whatever QuickJS threw: when it runs out of memory
                // while it builds the out-of-memory error, it throws `null`.
                // (So a later failure of the same call reads as the memory
                // limit too, even if the app caught the first one.)
                if refused.get() {
                    let _ = ctx.catch();
                    return AppError::MemoryLimit;
                }
                match e {
                    Step::Js(Error::Allocation) => AppError::MemoryLimit,
                    Step::Js(Error::Exception) => thrown(&ctx, app),
                    Step::Js(e) => AppError::Crashed(e.to_string()),
                    Step::App(e) => e,
                }
            })
        })
    }
}

/// Why a step failed: in QuickJS, or with an error for the app.
enum Step {
    Js(Error),
    App(AppError),
}

impl From<Error> for Step {
    fn from(e: Error) -> Step {
        Step::Js(e)
    }
}

#[derive(Clone)]
struct Syscalls {
    port: Option<Arc<dyn Port>>,
    env: Env,
    stop: Arc<AtomicBool>,
    deadline: Deadline,
    pause: Pause,
}

impl Syscalls {
    fn answer(&self, text: &str) -> String {
        port::answer_text(self.make(text))
    }

    fn make(&self, text: &str) -> Result<Value, SysError> {
        let request = port::parse(text)?;
        let Some(port) = &self.port else {
            return Err(SysError::new(
                Code::Ended,
                "no app call runs: syscalls work only inside `run`, not while main.ts loads",
            ));
        };
        let reading = matches!(request, Request::Kernel(sys::Call::TermRead));
        if reading {
            self.pause.begin();
        }
        let stopped = || self.stop.load(Ordering::SeqCst);
        let caller = Caller {
            env: self.env,
            left: self.deadline.left(),
            stopped: &stopped,
        };
        let answer = port.call(request, &caller);
        if reading {
            self.pause.end();
            if answer.is_ok() {
                self.pause.new_turn();
            }
        }
        answer
    }
}

fn steps(
    ctx: &Ctx<'_>,
    app: &Compiled,
    env: &Env,
    want: Want,
    syscalls: Syscalls,
) -> Result<Got, Step> {
    let host = Function::new(ctx.clone(), move |text: String| syscalls.answer(&text))?;
    let glue = glue(ctx, env, host)?;
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = true;
    options.filename = Some(APP_FILE.to_owned());
    let _: rquickjs::Value = ctx.eval_with_options(app.js.as_str(), options)?;
    let describe: Function = glue.get("describe")?;
    let text: String = describe.call(())?;
    let info = info(&text)?;
    match want {
        Want::Info => Ok(Got::Info(info)),
        Want::Call {
            args,
            input,
            handler,
        } => {
            let types = Types {
                filesize: glue.get("Filesize")?,
                duration: glue.get("Duration")?,
                datetime: glue.get("Datetime")?,
                float: glue.get("Float")?,
            };
            let args = to_js(ctx, &types, &args)?;
            let input = to_js(ctx, &types, &input)?;
            let call: Function = glue.get("call")?;
            let text: String = call.call((args, input, handler.name()))?;
            Ok(Got::Value(value(&text)?))
        }
    }
}

fn glue<'js>(ctx: &Ctx<'js>, env: &Env, host: Function<'js>) -> Result<Object<'js>, Step> {
    let snapshot = serde_json::json!({
        "now_ms": env.now.unix_ms,
        "offset_min": env.now.offset_min,
        "seed": env.seed & 0xffff_ffff,
        // The largest value an app may return, as wire text: the same
        // limit as its input.
        "max_text": drsh::MAX_INPUT,
    });
    let script = format!(
        "(function (snapshot) {{ return function (hostSys) {{\n{GLUE}\n}}; }})({snapshot})"
    );
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = true;
    options.filename = Some("dream:glue".to_owned());
    let make: Function = ctx.eval_with_options(script, options)?;
    Ok(make.call((host,))?)
}

fn definition(message: impl Into<String>) -> Step {
    Step::App(AppError::Definition {
        message: message.into(),
        at: None,
    })
}

/// The definition from `describe`'s JSON text.
fn info(text: &str) -> Result<AppInfo, Step> {
    let json = parse(text)
        .map_err(|e| Step::App(AppError::Crashed(format!("bad definition text: {e}"))))?;
    if let Some(message) = json["error"].as_str() {
        return Err(definition(message));
    }
    let ok = &json["ok"];
    let text = |key: &str| ok[key].as_str().unwrap_or_default().to_owned();
    let mut params = Vec::new();
    for p in ok["params"].as_array().into_iter().flatten() {
        let name = p["name"].as_str().unwrap_or_default().to_owned();
        let kind_name = p["type"].as_str().unwrap_or_default();
        let Some(kind) = ParamType::from_name(kind_name) else {
            return Err(definition(format!(
                "the param `{name}` has the type `{kind_name}`; a type is one of {}",
                ParamType::names()
            )));
        };
        let default = match p.get("default") {
            Some(wire) => Some(
                Value::from_json(&wire["value"])
                    .map_err(|e| definition(format!("the default of `{name}`: {e}")))?,
            ),
            None => None,
        };
        let param = Param {
            name,
            kind,
            default,
            description: p["description"].as_str().unwrap_or_default().to_owned(),
        };
        drsh::check_default(&param).map_err(definition)?;
        params.push(param);
    }
    Ok(AppInfo {
        name: text("name"),
        description: text("description"),
        params,
        abi: abi(ok["abi"].as_str().unwrap_or_default())?,
        caps: caps(&ok["caps"])?,
        kind: serde_json::from_value::<AppKind>(ok["kind"].clone()).unwrap_or_default(),
    })
}

fn abi(text: &str) -> Result<Version, Step> {
    if text.is_empty() {
        return Ok(NO_ABI);
    }
    let parsed = text
        .split_once('.')
        .and_then(|(major, minor)| Some(Version::new(major.parse().ok()?, minor.parse().ok()?)));
    parsed.ok_or_else(|| {
        definition(format!(
            "`abi` is \"{text}\"; it must be the syscall ABI the app needs, like \"1.1\""
        ))
    })
}

fn caps(json: &Json) -> Result<Vec<Cap>, Step> {
    let names = || {
        APP_CAPS
            .iter()
            .map(|c| format!("\"{}\"", c.name()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut caps = Vec::new();
    for name in json.as_array().into_iter().flatten() {
        let name = name.as_str().unwrap_or_default();
        let cap = Cap::from_name(name).filter(|c| APP_CAPS.contains(c));
        let Some(cap) = cap else {
            return Err(definition(format!(
                "`caps` has \"{name}\", which is not a capability an app may declare; one is {}",
                names()
            )));
        };
        if !caps.contains(&cap) {
            caps.push(cap);
        }
    }
    Ok(caps)
}

/// Parse wire text. Each level of a value is up to three levels of JSON
/// (`{"record": [["k", …]]}`), so a value as deep as drsh allows (128
/// levels) passes serde_json's default limit of 128. The glue stops at 128
/// levels, so the depth is still bounded, and the thread's stack is large.
fn parse(text: &str) -> Result<Json, serde_json::Error> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader.disable_recursion_limit();
    let json = serde::Deserialize::deserialize(&mut reader)?;
    reader.end()?;
    Ok(json)
}

/// The value from `call`'s wire text.
fn value(text: &str) -> Result<Value, Step> {
    let json =
        parse(text).map_err(|e| Step::App(AppError::Crashed(format!("bad value text: {e}"))))?;
    if let Some(what) = json["unsupported"].as_str() {
        return Err(Step::App(AppError::BadValue(what.to_owned())));
    }
    if json["too_big"].as_bool() == Some(true) {
        return Err(Step::App(AppError::TooBig));
    }
    if let Some(message) = json["error"].as_str() {
        return Err(definition(message));
    }
    Value::from_json(&json["value"]).map_err(|e| Step::App(AppError::BadValue(e)))
}

/// The value types of the glue, to build values with.
struct Types<'js> {
    filesize: Constructor<'js>,
    duration: Constructor<'js>,
    datetime: Constructor<'js>,
    float: Constructor<'js>,
}

/// A whole number for JS: a number when it is safe, else a BigInt.
fn whole<'js>(ctx: &Ctx<'js>, n: i64) -> Result<rquickjs::Value<'js>, Error> {
    if (-MAX_SAFE..=MAX_SAFE).contains(&n) {
        (n as f64).into_js(ctx)
    } else {
        Ok(BigInt::from_i64(ctx.clone(), n)?.into_value())
    }
}

/// A new own property, defined, so no setter on a prototype runs.
fn put<'js>(object: &Object<'js>, key: &str, value: rquickjs::Value<'js>) -> Result<(), Error> {
    object.prop(
        key,
        Property::from(value).writable().enumerable().configurable(),
    )
}

fn put_index<'js>(array: &Array<'js>, i: usize, value: rquickjs::Value<'js>) -> Result<(), Error> {
    array.as_object().prop(
        i as u32,
        Property::from(value).writable().enumerable().configurable(),
    )
}

/// A fresh JS copy of `value`. The recursion is bounded by drsh's value
/// depth limit (128 levels).
fn to_js<'js>(
    ctx: &Ctx<'js>,
    types: &Types<'js>,
    value: &Value,
) -> Result<rquickjs::Value<'js>, Error> {
    Ok(match value {
        Value::Nothing => rquickjs::Value::new_null(ctx.clone()),
        Value::Bool(b) => b.into_js(ctx)?,
        Value::Int(n) => whole(ctx, *n)?,
        Value::Float(f) => {
            if f.is_finite() && f.fract() == 0.0 && !(*f == 0.0 && f.is_sign_negative()) {
                types.float.construct((*f,))?
            } else {
                f.into_js(ctx)?
            }
        }
        Value::String(s) => JsString::from_str(ctx.clone(), s)?.into_value(),
        Value::Filesize(n) => types.filesize.construct((whole(ctx, *n)?,))?,
        Value::Duration(n) => types.duration.construct((whole(ctx, *n)?,))?,
        Value::Datetime(t) => types.datetime.construct((t.unix_ms as f64, t.offset_min))?,
        Value::List(items) => {
            let array = Array::new(ctx.clone())?;
            for (i, item) in items.iter().enumerate() {
                put_index(&array, i, to_js(ctx, types, item)?)?;
            }
            array.into_value()
        }
        Value::Record(fields) => {
            let object = Object::new(ctx.clone())?;
            for (key, v) in fields {
                put(&object, key, to_js(ctx, types, v)?)?;
            }
            object.into_value()
        }
        Value::Table { columns, rows } => {
            let array = Array::new(ctx.clone())?;
            for (i, row) in rows.iter().enumerate() {
                let object = Object::new(ctx.clone())?;
                for (key, v) in columns.iter().zip(row) {
                    put(&object, key, to_js(ctx, types, v)?)?;
                }
                put_index(&array, i, object.into_value())?;
            }
            array.into_value()
        }
    })
}

/// The pending exception as an [`AppError`], at its place in `main.ts`.
fn thrown(ctx: &Ctx<'_>, app: &Compiled) -> AppError {
    let value = ctx.catch();
    let read = |object: &Object<'_>, key: &str| {
        object
            .get::<_, Option<Coerced<String>>>(key)
            .ok()
            .flatten()
            .map(|s| s.0)
            .unwrap_or_default()
    };
    if let Some(object) = value.as_object()
        && value.is_error()
        && read(object, "name") == "SysError"
    {
        return AppError::Sys {
            code: one_line(&read(object, "code")),
            message: one_line(&read(object, "message")),
            at: place(&read(object, "stack"), app),
        };
    }
    let (message, stack) = match value.as_object() {
        Some(object) if value.is_error() => {
            let name = read(object, "name");
            let message = read(object, "message");
            let text = match (name.is_empty(), message.is_empty()) {
                (true, _) => message,
                (false, true) => name,
                (false, false) => format!("{name}: {message}"),
            };
            (text, read(object, "stack"))
        }
        // Any other thrown value, as JS `String(value)` shows it.
        _ => (
            value
                .get::<Coerced<String>>()
                .map_or_else(|_| "a value that cannot be shown".to_owned(), |s| s.0),
            String::new(),
        ),
    };
    let message = if message.is_empty() {
        "an empty error".to_owned()
    } else {
        message
    };
    // QuickJS rejects some TypeScript that oxc accepts (decorators,
    // `accessor` fields) when it parses the script, before any app code
    // runs. Its stack is then only the place (`    at app.js:3:5`), with no
    // function: a SyntaxError that app code throws has one
    // (`at <eval> (app.js:…)`, `at run (app.js:…)`).
    let parse_time = stack
        .lines()
        .next()
        .is_some_and(|line| line.trim_start().starts_with(&format!("at {APP_FILE}:")));
    if parse_time && message.starts_with("SyntaxError") {
        let message = one_line(&message);
        return AppError::Syntax {
            at: place(&stack, app),
            message: message
                .strip_prefix("SyntaxError: ")
                .unwrap_or(&message)
                .to_owned(),
        };
    }
    AppError::Thrown {
        at: place(&stack, app),
        message: one_line(&message),
    }
}

/// The first place in the app's own script in a stack trace, like
/// `    at run (app.js:12:9)`, mapped back to `main.ts`.
fn place(stack: &str, app: &Compiled) -> Option<drsh::Place> {
    let needle = format!("{APP_FILE}:");
    stack.lines().find_map(|line| {
        let at = line.find(&needle)? + needle.len();
        let rest = &line[at..];
        let mut parts = rest.split(|c: char| !c.is_ascii_digit());
        let line_no: u32 = parts.next()?.parse().ok()?;
        let column: u32 = parts.next().and_then(|c| c.parse().ok()).unwrap_or(1);
        app.place(line_no, column)
    })
}

/// The first line of `text`, at most 300 characters, with control
/// characters shown as `?`.
fn one_line(text: &str) -> String {
    let first = text.lines().next().unwrap_or("");
    let mut out: String = first
        .chars()
        .take(300)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if first.chars().nth(300).is_some() {
        out.push('…');
    }
    out
}

/// QuickJS's allocator, with the sandbox's memory limit. It refuses an
/// allocation that would pass the limit and records that it did, so that a
/// failure after it reads as the memory limit, whatever QuickJS throws.
/// (QuickJS's own limit cannot report this: past it, QuickJS sometimes
/// throws `null`, the same as an app that throws `null`.)
struct Limited {
    /// Bytes in use, as [`RustAllocator::usable_size`] counts them.
    used: usize,
    limit: usize,
    refused: Rc<Cell<bool>>,
}

impl Limited {
    /// May `size` more bytes be allocated?
    fn admit(&mut self, size: usize) -> bool {
        let ok = self
            .used
            .checked_add(size)
            .is_some_and(|total| total <= self.limit);
        if !ok {
            self.refused.set(true);
        }
        ok
    }

    /// Count a new allocation (a null pointer is a failed one).
    fn count(&mut self, ptr: *mut u8) -> *mut u8 {
        if ptr.is_null() {
            self.refused.set(true);
        } else {
            // SAFETY: `ptr` came from `RustAllocator` and is live.
            self.used += unsafe { RustAllocator::usable_size(ptr) };
        }
        ptr
    }
}

// SAFETY: every block comes from `RustAllocator`, which meets the trait's
// rules; this type only counts bytes and refuses requests, returning null.
unsafe impl Allocator for Limited {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if size == 0 || !self.admit(size) {
            return ptr::null_mut();
        }
        let block = RustAllocator.alloc(size);
        self.count(block)
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        let Some(total) = count.checked_mul(size) else {
            self.refused.set(true);
            return ptr::null_mut();
        };
        if total == 0 || !self.admit(total) {
            return ptr::null_mut();
        }
        let block = RustAllocator.calloc(count, size);
        self.count(block)
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        // SAFETY: the caller passes a live block from this allocator.
        unsafe {
            self.used = self.used.saturating_sub(RustAllocator::usable_size(ptr));
            RustAllocator.dealloc(ptr);
        }
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        if ptr.is_null() {
            return self.alloc(new_size);
        }
        // SAFETY: the caller passes a live block from this allocator.
        unsafe {
            if new_size == 0 {
                self.dealloc(ptr);
                return ptr::null_mut();
            }
            let old = RustAllocator::usable_size(ptr);
            if new_size > old && !self.admit(new_size - old) {
                return ptr::null_mut();
            }
            let block = RustAllocator.realloc(ptr, new_size);
            if block.is_null() {
                // The old block is still live and still counted.
                self.refused.set(true);
                return block;
            }
            self.used = self.used.saturating_sub(old) + RustAllocator::usable_size(block);
            block
        }
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        // SAFETY: the caller passes a live block from this allocator.
        unsafe { RustAllocator::usable_size(ptr) }
    }
}
