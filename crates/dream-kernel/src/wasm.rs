use std::cell::RefCell;
use std::sync::Arc;

use serde_json::Value as Json;

use crate::host::{self, HostCalls};
use crate::session::Kernel;
use crate::vm::{self, HostCall, KernelCall, Probed, RemoteClock, RemoteStore, RemoteTerminals};

#[link(wasm_import_module = "dream_host")]
unsafe extern "C" {
    fn call(at: *const u8, len: usize) -> usize;
    fn take(at: *mut u8);
    fn panicked(at: *const u8, len: usize);
}

thread_local! {
    static KERNEL: RefCell<Option<Kernel>> = const { RefCell::new(None) };
    static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn host_call(request: &HostCall) -> Json {
    let bytes = serde_json::to_vec(request).expect("a host call is plain data, so it is JSON");
    // SAFETY: `bytes` is live for the call, and the supervisor only reads
    // `bytes.len()` bytes from its start.
    let len = unsafe { call(bytes.as_ptr(), bytes.len()) };
    let mut answer = vec![0u8; len];
    // SAFETY: `answer` has room for the `len` bytes that the supervisor
    // said its answer has, and it writes exactly those.
    unsafe { take(answer.as_mut_ptr()) };
    crate::wire::from_slice(&answer).expect("the supervisor answers a host call in JSON")
}

fn probe(boundary: host::Boundary<'_>) {
    host_call(&HostCall::Probe {
        boundary: Probed::of(boundary),
    });
}

fn calls(version: crate::Version) -> HostCalls {
    HostCalls {
        version,
        store: Box::new(RemoteStore(host_call)),
        clock: Arc::new(RemoteClock(host_call)),
        terminals: Arc::new(RemoteTerminals(host_call)),
        probe,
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

/// Run the [`KernelCall`] in the `len` bytes at `at`, which `dream_alloc`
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
    let request: KernelCall =
        crate::wire::from_slice(&bytes).expect("the supervisor makes calls in JSON");
    let answer = KERNEL.with(|kernel| vm::serve(&mut kernel.borrow_mut(), request, calls));
    let answer = serde_json::to_vec(&answer).expect("an answer is plain data, so it is JSON");
    ANSWER.with(|kept| {
        let mut kept = kept.borrow_mut();
        *kept = answer;
        let place = u64::try_from(kept.as_ptr() as usize).unwrap_or(0);
        let len = u64::try_from(kept.len()).unwrap_or(0);
        place << 32 | len
    })
}
