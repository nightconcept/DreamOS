use std::cell::RefCell;

use dream_kernel::wire::{Remote, SysCall, SysReply};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

use crate::app::{AppError, AppInfo, Env, Handler, Loaded, Ran};
use crate::vm::{AppCall, AppLoaded, ShellCall, Updated};
use crate::{ABI, AppSource, Drsh, Engine, State, Value};

#[link(wasm_import_module = "dream_shell")]
unsafe extern "C" {
    fn syscall(at: *const u8, len: usize) -> usize;
    fn app(at: *const u8, len: usize) -> usize;
    fn take(at: *mut u8);
    fn panicked(at: *const u8, len: usize);
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn ask<T: DeserializeOwned>(
    request: &impl Serialize,
    import: unsafe extern "C" fn(*const u8, usize) -> usize,
) -> T {
    let bytes = serde_json::to_vec(request).expect("a call is plain data, so it is JSON");
    // SAFETY: `bytes` is live for the call, and the supervisor only reads
    // `bytes.len()` bytes from its start.
    let len = unsafe { import(bytes.as_ptr(), bytes.len()) };
    let mut answer = vec![0u8; len];
    // SAFETY: `answer` has room for the `len` bytes that the supervisor
    // said its answer has, and it writes exactly those.
    unsafe { take(answer.as_mut_ptr()) };
    dream_kernel::wire::from_slice(&answer).expect("the supervisor answers in JSON")
}

fn send(call: SysCall) -> SysReply {
    ask(&call, syscall)
}

struct Apps;

struct App {
    handle: u32,
    info: AppInfo,
}

impl Engine for Apps {
    fn load(&self, source: &AppSource, env: Env) -> Result<Box<dyn Loaded>, AppError> {
        let request = AppCall::Load {
            app: source.clone(),
            env,
        };
        let loaded: Result<AppLoaded, AppError> = ask(&request, app);
        loaded.map(|loaded| {
            Box::new(App {
                handle: loaded.handle,
                info: loaded.info,
            }) as Box<dyn Loaded>
        })
    }

    fn supervise(
        &self,
        call: &dream_kernel::swap::Supervise,
    ) -> Result<dream_kernel::swap::Supervised, String> {
        ask(&AppCall::Supervise { call: call.clone() }, app)
    }
}

impl Loaded for App {
    fn info(&self) -> &AppInfo {
        &self.info
    }

    fn call(
        &self,
        handler: Handler,
        args: &Value,
        input: &Value,
        env: Env,
        process: Option<u64>,
    ) -> Ran {
        let request = AppCall::Call {
            handle: self.handle,
            handler,
            args: args.clone(),
            input: input.clone(),
            env,
            process,
        };
        ask(&request, app)
    }
}

fn serve(request: ShellCall) -> Json {
    match request {
        ShellCall::Abi => serde_json::to_value(ABI).unwrap_or(Json::Null),
        ShellCall::Start { history, cwd } => {
            STATE.with(|state| *state.borrow_mut() = Some(Drsh::first(history, cwd)));
            Json::Null
        }
        ShellCall::Update {
            input,
            since,
            fault,
        } => {
            let state = STATE
                .with(|state| state.borrow_mut().take())
                .unwrap_or_else(Drsh::init);
            let mut host = Remote::new(send, &Apps as &dyn Engine);
            let (state, effects) = match fault {
                Some(fault) => Drsh::update_failed(state, input, &mut host, fault),
                None => Drsh::update(state, input, &mut host),
            };
            let left = state.left(since);
            STATE.with(|kept| *kept.borrow_mut() = Some(state));
            serde_json::to_value(Updated { effects, left }).unwrap_or(Json::Null)
        }
        ShellCall::Export => {
            let handover = STATE.with(|state| state.borrow().as_ref().and_then(State::handover));
            serde_json::to_value(handover).unwrap_or(Json::Null)
        }
        ShellCall::Park => {
            let parked = STATE.with(|state| state.borrow().as_ref().and_then(State::park));
            serde_json::to_value(parked).unwrap_or(Json::Null)
        }
        ShellCall::Adopt { handover } => {
            STATE.with(|state| *state.borrow_mut() = Some(Drsh::adopt(handover)));
            Json::Null
        }
    }
}

fn on_panic(info: &std::panic::PanicHookInfo<'_>) {
    let message = info.to_string();
    // SAFETY: `message` is live for the call, and the supervisor only reads
    // `message.len()` bytes from its start.
    unsafe { panicked(message.as_ptr(), message.len()) };
}

/// Room for `len` bytes of a call, which `dream_call` takes over.
#[unsafe(no_mangle)]
pub extern "C" fn dream_alloc(len: usize) -> *mut u8 {
    let mut room = std::mem::ManuallyDrop::new(Vec::<u8>::with_capacity(len));
    room.as_mut_ptr()
}

/// Run the [`ShellCall`] in the `len` bytes at `at`, which `dream_alloc`
/// gave, and give the place and length of the answer.
///
/// # Safety
///
/// `at` came from `dream_alloc(len)`, and holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dream_call(at: *mut u8, len: usize) -> u64 {
    std::panic::set_hook(Box::new(on_panic));
    // SAFETY: the caller got `at` from `dream_alloc(len)`, a vector with a
    // capacity of `len`, and wrote `len` bytes to it.
    let bytes = unsafe { Vec::from_raw_parts(at, len, len) };
    let request: ShellCall =
        dream_kernel::wire::from_slice(&bytes).expect("the supervisor makes calls in JSON");
    let answer =
        serde_json::to_vec(&serve(request)).expect("an answer is plain data, so it is JSON");
    ANSWER.with(|kept| {
        let mut kept = kept.borrow_mut();
        *kept = answer;
        let place = u64::try_from(kept.as_ptr() as usize).unwrap_or(0);
        let len = u64::try_from(kept.len()).unwrap_or(0);
        place << 32 | len
    })
}
