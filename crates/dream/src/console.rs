use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use drsh::sys::{Code, MAX_READ, SysError};
use tokio::sync::Notify;

#[derive(Default)]
struct Keys {
    capturing: bool,
    buffer: String,
    closed: bool,
}

/// One session's terminal, as its apps see it.
#[derive(Default)]
pub struct Console {
    keys: Mutex<Keys>,
    typed: Condvar,
    out: Mutex<Vec<String>>,
    /// Text is waiting in [`Console::take_output`].
    pub wrote: Notify,
}

const POLL: Duration = Duration::from_millis(20);

impl Console {
    fn keys(&self) -> MutexGuard<'_, Keys> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Write `text` to the terminal now, without the control sequences
    /// that a terminal could answer ([`drsh_quickjs::inert`]). The first text of
    /// an app call starts on a line of its own, below the line that runs
    /// the app.
    pub fn write(&self, text: &str) {
        let text = drsh_quickjs::inert(text);
        let first = !std::mem::replace(&mut self.keys().capturing, true);
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        if first {
            out.push("\r\n".to_owned());
        }
        out.push(text);
        drop(out);
        self.wrote.notify_one();
    }

    /// The text written since the last take.
    pub fn take_output(&self) -> Vec<String> {
        std::mem::take(&mut *self.out.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The next keys typed, at most [`MAX_READ`] bytes. It waits until
    /// keys come, the call is `stopped` (Ctrl-C), or the terminal closes.
    pub fn read(&self, stopped: &dyn Fn() -> bool) -> Result<String, SysError> {
        let mut keys = self.keys();
        if !keys.capturing {
            keys.capturing = true;
            self.out
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push("\r\n".to_owned());
            self.wrote.notify_one();
        }
        loop {
            if !keys.buffer.is_empty() {
                let mut end = keys.buffer.len().min(MAX_READ);
                while !keys.buffer.is_char_boundary(end) {
                    end = end.saturating_sub(1);
                }
                return Ok(keys.buffer.drain(..end).collect());
            }
            if keys.closed {
                return Err(SysError::new(
                    Code::Ended,
                    "the terminal closed, or its session was killed",
                ));
            }
            if stopped() {
                return Err(SysError::new(
                    Code::Interrupted,
                    "the read was stopped (Ctrl-C, or the call's limit)",
                ));
            }
            keys = self
                .typed
                .wait_timeout(keys, POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Put back `keys` that a read took, before the keys typed since, for
    /// the next read: the read failed after it had them.
    pub fn give_back(&self, keys: String) {
        let mut held = self.keys();
        held.buffer.insert_str(0, &keys);
        self.typed.notify_all();
    }

    /// Give `keys` from the socket to the app that reads the terminal, if
    /// one does: `false` if the shell gets them.
    pub fn offer(&self, keys: &str) -> bool {
        let mut held = self.keys();
        if !held.capturing {
            return false;
        }
        held.buffer.push_str(keys);
        self.typed.notify_all();
        true
    }

    /// The app call ended: the shell gets the keys again.
    pub fn release(&self) {
        let mut keys = self.keys();
        keys.capturing = false;
        keys.buffer.clear();
    }

    /// The terminal closed, or its session was killed: a read ends.
    pub fn close(&self) {
        self.keys().closed = true;
        self.typed.notify_all();
    }
}
