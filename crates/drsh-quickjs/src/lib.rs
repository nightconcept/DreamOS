//! The native app engine of drsh: TypeScript apps on QuickJS (through
//! rquickjs), with types stripped by oxc. The supervisor runs it for the
//! shell's app calls ([`QuickJs::load`], [`App::call`]). drsh itself has no
//! JS engine, so it builds for `wasm32`; only this crate needs QuickJS's C
//! code.
//!
//! Each [`Engine::load`] and each [`Loaded::call`] runs on a thread of its
//! own, with a large stack ([`STACK`]), in a fresh sandbox (`sandbox.rs`):
//!
//! - a QuickJS runtime and context of its own, with no modules and no I/O:
//!   its one host function makes the app's syscalls, through the [`Port`]
//!   the supervisor gives the call, which the kernel checks;
//! - a memory limit, in the allocator, and a time limit, in the interrupt
//!   handler;
//! - the recorded clock, a seeded `Math.random`, and no `performance`.
//!
//! A panic on that thread (a bug in the compiler or here) stops the call
//! with an error; the session goes on.
//!
//! QuickJS calls its interrupt handler only between bytecodes, so a long
//! native built-in (`"a".repeat(8e6).indexOf(…)`) runs past the time
//! limit. The caller therefore waits at most the time limit and
//! [`GRACE`]; then the call fails with the time limit, and its thread is
//! left to end on its own: it holds no lock and nothing shared, and the
//! interrupt handler stops it at its next bytecode. At most [`MAX_STUCK`]
//! such threads may run in the process; while that many do, a new call
//! fails at once with [`AppError::Busy`]. Ctrl-C ([`Interrupt`]) stops a
//! call the same way.

#[allow(
    clippy::disallowed_methods,
    reason = "the supervisor's clock: the one place this crate reads the time"
)]
mod clock;
mod compile;
mod fault;
mod inert;
#[cfg(feature = "module")]
mod module;
pub mod nesting;
mod port;
mod sandbox;

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc::{self, RecvTimeoutError};
#[cfg(not(target_family = "wasm"))]
use std::sync::{Mutex, PoisonError};
#[cfg(not(target_family = "wasm"))]
use std::thread;
use std::time::Duration;

use drsh::{AppError, AppInfo, AppSource, Env, Handler, Ran, Value};

#[cfg(not(target_family = "wasm"))]
use crate::clock::Deadline;
use crate::clock::Pause;
use crate::compile::Compiled;
pub use crate::inert::inert;
pub use crate::port::{Caller, Port, Request, Syscalls, run_app};
use crate::sandbox::Sandbox;

/// The stack of the thread that compiles and runs an app. oxc recurses once
/// for each level of nesting in `main.ts`, and `main.ts` may have at most
/// [`drsh::MAX_SOURCE`] bytes, so this is far more than the deepest source
/// needs. It is only reserved: the pages are used as needed.
#[cfg(not(target_family = "wasm"))]
const STACK: usize = 256 * 1024 * 1024;

/// How long past its time limit the caller waits for a call, which may be
/// inside a long native built-in, before it fails the call and leaves its
/// thread.
pub const GRACE: Duration = Duration::from_millis(500);

/// How long the caller waits for a call that Ctrl-C stopped to end, before
/// it leaves its thread.
#[cfg(not(target_family = "wasm"))]
const STOP_GRACE: Duration = Duration::from_millis(100);

/// The most threads of calls that the caller left ([`GRACE`]) and that
/// still run, in the process. Each one uses a core and up to its memory
/// limit until its built-in returns.
pub const MAX_STUCK: usize = 4;

/// The threads of calls that the caller left and that still run.
#[cfg(not(target_family = "wasm"))]
static STUCK: AtomicUsize = AtomicUsize::new(0);

/// How often the caller checks for Ctrl-C while it waits.
#[cfg(not(target_family = "wasm"))]
const POLL: Duration = Duration::from_millis(20);

/// Ctrl-C for the app calls of one session. The session raises it when
/// the user presses Ctrl-C while a line runs; a call that is running, or
/// that starts while it is raised, stops with [`AppError::Interrupted`].
#[derive(Clone, Debug, Default)]
pub struct Interrupt(Arc<InterruptState>);

#[derive(Debug, Default)]
struct InterruptState {
    raised: AtomicBool,
    /// A call stopped because of it.
    used: AtomicBool,
}

impl Interrupt {
    /// Ctrl-C was pressed.
    pub fn raise(&self) {
        self.0.raised.store(true, Ordering::SeqCst);
    }

    /// Lower it, and say whether it stopped a call since the last reset.
    pub fn reset(&self) -> bool {
        self.0.raised.store(false, Ordering::SeqCst);
        self.0.used.swap(false, Ordering::SeqCst)
    }

    fn is_raised(&self) -> bool {
        self.0.raised.load(Ordering::SeqCst)
    }

    fn mark_used(&self) {
        self.0.used.store(true, Ordering::SeqCst);
    }
}

/// QuickJS, the native app engine, for one session. The time its calls
/// wait for the terminal (`term.read`) is not app time.
#[derive(Clone, Debug, Default)]
pub struct QuickJs {
    interrupt: Interrupt,
    pause: Pause,
}

impl QuickJs {
    /// The engine of a session whose Ctrl-C is `interrupt`.
    pub fn new(interrupt: Interrupt) -> QuickJs {
        QuickJs {
            interrupt,
            pause: Pause::default(),
        }
    }

    /// Compile `main.ts` (types stripped), run it in a sandbox, and read
    /// its definition. A syscall while it loads fails.
    pub fn load(&self, app: &AppSource, env: Env) -> Result<App, AppError> {
        let text = app.text.clone();
        let pause = self.pause.clone();
        let (compiled, info) = on_thread(&env, &self.interrupt, &self.pause, move |stop| {
            fault::hit(&text);
            let compiled = compile::compile(&text)?;
            let info = Sandbox::new(&env, stop, &pause, None)?.info(&compiled, &env)?;
            Ok((compiled, info))
        })?;
        Ok(App {
            compiled: Arc::new(compiled),
            info,
            interrupt: self.interrupt.clone(),
            pause: self.pause.clone(),
        })
    }
}

/// An app, compiled, and its definition.
pub struct App {
    compiled: Arc<Compiled>,
    info: AppInfo,
    interrupt: Interrupt,
    pause: Pause,
}

impl App {
    pub fn info(&self) -> &AppInfo {
        &self.info
    }

    /// Run its `handler` in a fresh sandbox, with copies of `args` and
    /// `input` (see [`drsh::Loaded::call`]), and give a copy of its value.
    /// Its `sys` calls go to `port`; with none, each one fails.
    pub fn call(
        &self,
        handler: Handler,
        args: &Value,
        input: &Value,
        env: Env,
        port: Option<Arc<dyn Port>>,
    ) -> Ran {
        let compiled = Arc::clone(&self.compiled);
        let (args, input) = (args.clone(), input.clone());
        let pause = self.pause.clone();
        let waited_before = self.pause.total();
        let turns_before = self.pause.turns();
        let value = on_thread(&env, &self.interrupt, &self.pause, move |stop| {
            Sandbox::new(&env, stop, &pause, port)?.call(&compiled, &env, handler, args, input)
        });
        let waited = self.pause.total().saturating_sub(waited_before);
        let ms = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        Ran {
            value,
            waited_ms: ms(waited),
            turn_ms: self.pause.since_turn(turns_before).map(ms),
        }
    }
}

/// Where the thread of a call is: running, left by its caller, or done.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Running,
    Left,
    Done,
}

/// Run `work` on a new thread with a [`STACK`]-sized stack, and wait for
/// it: at most its time limit and [`GRACE`], and only until Ctrl-C. A
/// panic is an [`AppError::Crashed`]. `work` gets a flag that stops the
/// sandbox at its next bytecode.
#[cfg(not(target_family = "wasm"))]
fn on_thread<T: Send + 'static>(
    env: &Env,
    interrupt: &Interrupt,
    pause: &Pause,
    work: impl FnOnce(Arc<AtomicBool>) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    if interrupt.is_raised() {
        interrupt.mark_used();
        return Err(AppError::Interrupted);
    }
    let stuck = STUCK.load(Ordering::SeqCst);
    if stuck >= MAX_STUCK {
        return Err(AppError::Busy { stuck });
    }
    let stop = Arc::new(AtomicBool::new(false));
    let fate = Arc::new(Mutex::new(Fate::Running));
    let (send, receive) = mpsc::sync_channel(1);
    let thread_stop = Arc::clone(&stop);
    let thread_fate = Arc::clone(&fate);
    thread::Builder::new()
        .name("drsh-app".to_owned())
        .stack_size(STACK)
        .spawn(move || {
            let result = match catch_unwind(AssertUnwindSafe(|| work(thread_stop))) {
                Ok(result) => result,
                Err(panic) => Err(AppError::Crashed(panic_text(&*panic))),
            };
            // The caller may be gone; then nobody wants the result.
            let _ = send.send(result);
            let mut fate = thread_fate.lock().unwrap_or_else(PoisonError::into_inner);
            if *fate == Fate::Left {
                STUCK.fetch_sub(1, Ordering::SeqCst);
            }
            *fate = Fate::Done;
        })
        .map_err(|e| AppError::Crashed(format!("cannot start the app's thread: {e}")))?;
    let deadline = Deadline::after(env.limits.time + GRACE, pause);
    loop {
        if deadline.passed() {
            return leave(&receive, &fate, &stop, AppError::TimeLimit);
        }
        if interrupt.is_raised() {
            interrupt.mark_used();
            stop.store(true, Ordering::SeqCst);
            // A call in JS code stops at once; one in a built-in is left.
            return match receive.recv_timeout(STOP_GRACE) {
                Ok(_) => Err(AppError::Interrupted),
                Err(_) => leave(&receive, &fate, &stop, AppError::Interrupted),
            };
        }
        match receive.recv_timeout(POLL.min(deadline.left())) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(AppError::Crashed(
                    "the app's thread ended with no result".to_owned(),
                ));
            }
        }
    }
}

/// Run `work` on the caller's thread: a WASM build has no threads. The
/// sandbox's own time limit stops JS code; the host stops a long native
/// built-in by ending the whole module (docs/decisions/0014).
#[cfg(target_family = "wasm")]
fn on_thread<T>(
    _env: &Env,
    interrupt: &Interrupt,
    _pause: &Pause,
    work: impl FnOnce(Arc<AtomicBool>) -> Result<T, AppError>,
) -> Result<T, AppError> {
    if interrupt.is_raised() {
        interrupt.mark_used();
        return Err(AppError::Interrupted);
    }
    match catch_unwind(AssertUnwindSafe(|| work(Arc::new(AtomicBool::new(false))))) {
        Ok(result) => result,
        Err(panic) => Err(AppError::Crashed(panic_text(&*panic))),
    }
}

/// Fail a call with `error`, and leave its thread to end on its own. It is
/// counted in [`STUCK`] until it ends.
#[cfg(not(target_family = "wasm"))]
fn leave<T>(
    receive: &mpsc::Receiver<Result<T, AppError>>,
    fate: &Mutex<Fate>,
    stop: &AtomicBool,
    error: AppError,
) -> Result<T, AppError> {
    stop.store(true, Ordering::SeqCst);
    let mut fate = fate.lock().unwrap_or_else(PoisonError::into_inner);
    match *fate {
        // It ended just now: its result is there.
        Fate::Done => match receive.try_recv() {
            Ok(result) if error != AppError::Interrupted => result,
            _ => Err(error),
        },
        _ => {
            *fate = Fate::Left;
            STUCK.fetch_add(1, Ordering::SeqCst);
            Err(error)
        }
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    let text = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".to_owned());
    format!("panic: {text}")
}
