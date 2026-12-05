//! The native app engine of drsh: TypeScript apps on QuickJS (through
//! rquickjs), with types stripped by oxc. It implements [`drsh::Engine`].
//! drsh itself has no JS engine, so it builds for `wasm32`; only this crate
//! needs QuickJS's C code.
//!
//! Each [`Engine::load`] and each [`Loaded::call`] runs on a thread of its
//! own, with a large stack ([`STACK`]), in a fresh sandbox (`sandbox.rs`):
//!
//! - a QuickJS runtime and context of its own, with no host functions, no
//!   modules and no I/O;
//! - a memory limit, in the allocator, and a time limit, in the interrupt
//!   handler;
//! - the recorded clock, a seeded `Math.random`, and no `performance`.
//!
//! A panic on that thread (a bug in the compiler or here) stops the call
//! with an error; the session goes on.

mod compile;
mod sandbox;

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;

use drsh::{AppError, AppInfo, AppSource, Engine, Env, Loaded, Value};

use crate::compile::Compiled;
use crate::sandbox::Sandbox;

/// The stack of the thread that compiles and runs an app. oxc recurses once
/// for each level of nesting in `main.ts`, and `main.ts` may have at most
/// [`drsh::MAX_SOURCE`] bytes, so this is far more than the deepest source
/// needs. It is only reserved: the pages are used as needed.
const STACK: usize = 256 * 1024 * 1024;

/// QuickJS, the native app engine.
#[derive(Clone, Copy, Debug, Default)]
pub struct QuickJs;

impl Engine for QuickJs {
    fn load(&self, app: &AppSource, env: Env) -> Result<Box<dyn Loaded>, AppError> {
        let text = app.text.clone();
        let (compiled, info) = on_thread(move || {
            let compiled = compile::compile(&text)?;
            let info = Sandbox::new(&env)?.info(&compiled, &env)?;
            Ok((compiled, info))
        })?;
        Ok(Box::new(App {
            compiled: Arc::new(compiled),
            info,
        }))
    }
}

/// An app, compiled, and its definition.
struct App {
    compiled: Arc<Compiled>,
    info: AppInfo,
}

impl Loaded for App {
    fn info(&self) -> &AppInfo {
        &self.info
    }

    fn call(&self, args: &Value, input: &Value, env: Env) -> Result<Value, AppError> {
        let compiled = Arc::clone(&self.compiled);
        let (args, input) = (args.clone(), input.clone());
        on_thread(move || Sandbox::new(&env)?.call(&compiled, &env, args, input))
    }
}

/// Run `work` on a new thread with a [`STACK`]-sized stack, and wait for
/// it. A panic is an [`AppError::Crashed`].
fn on_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let handle = thread::Builder::new()
        .name("drsh-app".to_owned())
        .stack_size(STACK)
        .spawn(move || catch_unwind(AssertUnwindSafe(work)))
        .map_err(|e| AppError::Crashed(format!("cannot start the app's thread: {e}")))?;
    match handle.join() {
        Ok(Ok(result)) => result,
        Ok(Err(panic)) | Err(panic) => Err(AppError::Crashed(panic_text(&*panic))),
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
