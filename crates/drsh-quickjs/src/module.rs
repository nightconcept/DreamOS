use std::cell::{Cell, RefCell};
use std::sync::Arc;

use drsh::sys::{self, Code, Reply, SysError};
use drsh::vm::{AppCall, AppLoaded};
use drsh::{AppError, Ran, Value};
use serde::{Deserialize, Serialize};

use crate::{App, Caller, Interrupt, Port, QuickJs, Request, Syscalls, run_app};

#[link(wasm_import_module = "dream_engine")]
unsafe extern "C" {
    fn syscall(at: *const u8, len: usize) -> usize;
    fn write(at: *const u8, len: usize);
    fn take(at: *mut u8);
}

thread_local! {
    static ENGINE: QuickJs = QuickJs::new(Interrupt::default());
    static APPS: RefCell<Vec<App>> = const { RefCell::new(Vec::new()) };
    static WROTE: Cell<bool> = const { Cell::new(false) };
    static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[derive(Deserialize)]
enum Refused {
    Busy,
    Lost,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Asked<'a> {
    Syscall { pid: u64, call: &'a sys::Call },
    ReadDone { pid: u64, keys: bool },
}

const NO_KEYS: &str = "Dream in the browser cannot wait for keys inside an app call, so `term.read` and `term.readLine` need the native `dream`";

struct WebPort {
    pid: u64,
}

impl WebPort {
    fn kernel(&self, asked: &Asked<'_>) -> Result<Reply, SysError> {
        let request = serde_json::to_vec(asked).expect("a syscall is plain data, so it is JSON");
        // SAFETY: `request` is live for the call, and the host only reads
        // `request.len()` bytes from its start.
        let len = unsafe { syscall(request.as_ptr(), request.len()) };
        let mut answer = vec![0u8; len];
        // SAFETY: `answer` has room for the `len` bytes that the host said
        // its answer has, and it writes exactly those.
        unsafe { take(answer.as_mut_ptr()) };
        let called: Result<sys::Answer, Refused> =
            serde_json::from_slice(&answer).unwrap_or(Err(Refused::Lost));
        match called {
            Ok(answer) => answer,
            Err(Refused::Busy | Refused::Lost) => Err(SysError::new(
                Code::Ended,
                "the kernel restarted, so the app's call has ended",
            )),
        }
    }

    fn term_write(&self, text: String) -> Result<Value, SysError> {
        self.ask(sys::Call::TermWrite { text: text.clone() })?;
        let mut shown = crate::inert(&text);
        if !WROTE.with(|wrote| wrote.replace(true)) {
            shown.insert_str(0, "\r\n");
        }
        // SAFETY: `shown` is live for the call, and the host only reads
        // `shown.len()` bytes from its start.
        unsafe { write(shown.as_ptr(), shown.len()) };
        Ok(Value::Nothing)
    }

    fn term_read(&self) -> Result<Value, SysError> {
        self.ask(sys::Call::TermRead)?;
        self.kernel(&Asked::ReadDone {
            pid: self.pid,
            keys: false,
        })?;
        Err(SysError::new(Code::NoTerminal, NO_KEYS))
    }
}

impl Syscalls for WebPort {
    fn ask(&self, call: sys::Call) -> Result<Reply, SysError> {
        self.kernel(&Asked::Syscall {
            pid: self.pid,
            call: &call,
        })
    }

    fn child(&self, pid: u64) -> Arc<dyn Port> {
        Arc::new(WebPort { pid })
    }
}

impl Port for WebPort {
    fn call(&self, request: Request, caller: &Caller<'_>) -> Result<Value, SysError> {
        match request {
            Request::Kernel(sys::Call::TermWrite { text }) => self.term_write(text),
            Request::Kernel(sys::Call::TermRead) => self.term_read(),
            Request::Kernel(call) => self.ask(call).map(drsh::reply_value),
            Request::RunApp { name, args, input } => {
                ENGINE.with(|engine| run_app(engine, self, name, args, input, caller))
            }
        }
    }
}

fn json<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("an answer is plain data, so it is JSON")
}

fn serve(call: AppCall) -> Vec<u8> {
    match call {
        AppCall::Load { app, env } => {
            let loaded: Result<AppLoaded, AppError> =
                ENGINE.with(|engine| engine.load(&app, env)).map(|loaded| {
                    let info = loaded.info().clone();
                    APPS.with(|apps| {
                        let mut apps = apps.borrow_mut();
                        let handle = u32::try_from(apps.len()).unwrap_or(u32::MAX);
                        apps.push(loaded);
                        AppLoaded { handle, info }
                    })
                });
            json(&loaded)
        }
        AppCall::Call {
            handle,
            handler,
            args,
            input,
            env,
            process,
        } => {
            WROTE.with(|wrote| wrote.set(false));
            let port = process.map(|pid| Arc::new(WebPort { pid }) as Arc<dyn Port>);
            let ran = APPS.with(|apps| {
                let apps = apps.borrow();
                match usize::try_from(handle).ok().and_then(|at| apps.get(at)) {
                    Some(app) => app.call(handler, &args, &input, env, port),
                    None => Ran {
                        value: Err(AppError::Crashed(
                            "no app was loaded with this handle".to_owned(),
                        )),
                        waited_ms: 0,
                        turn_ms: None,
                    },
                }
            });
            json(&ran)
        }
        AppCall::Supervise { .. } => json(&Err::<(), &str>(
            "the app engine does not supervise modules; the host answers this call",
        )),
    }
}

/// Room for `len` bytes of a call, which `dream_call` takes over.
#[unsafe(no_mangle)]
pub extern "C" fn dream_alloc(len: usize) -> *mut u8 {
    let mut room = std::mem::ManuallyDrop::new(Vec::<u8>::with_capacity(len));
    room.as_mut_ptr()
}

/// Forget the apps that the loads of the last update gave: a new update
/// of the shell starts with none, as the native supervisor's does.
#[unsafe(no_mangle)]
pub extern "C" fn dream_reset() {
    APPS.with(|apps| apps.borrow_mut().clear());
}

/// Run the [`AppCall`] in the `len` bytes at `at`, which `dream_alloc`
/// gave, and give the place and length of the answer.
///
/// # Safety
///
/// `at` came from `dream_alloc(len)`, and holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dream_call(at: *mut u8, len: usize) -> u64 {
    // SAFETY: the caller got `at` from `dream_alloc(len)`, a vector with a
    // capacity of `len`, and wrote `len` bytes to it.
    let bytes = unsafe { Vec::from_raw_parts(at, len, len) };
    let mut reader = serde_json::Deserializer::from_slice(&bytes);
    reader.disable_recursion_limit();
    let call = AppCall::deserialize(&mut reader).expect("the host makes app calls in JSON");
    let answer = serve(call);
    ANSWER.with(|kept| {
        let mut kept = kept.borrow_mut();
        *kept = answer;
        let place = u64::try_from(kept.as_ptr() as usize).unwrap_or(0);
        let len = u64::try_from(kept.len()).unwrap_or(0);
        place << 32 | len
    })
}
