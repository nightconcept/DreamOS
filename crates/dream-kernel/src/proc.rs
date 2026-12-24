//! The process and session table: the open sessions, each a process of
//! the computer with an id (from 1 in each run), a kind, a key to its saved
//! state and its capabilities. `ps` lists it, and `kill` ends
//! one of them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::abi::{Caps, Client, Proc, Time};

/// The most sessions open at once. One more is refused with [`Full`].
pub const MAX_SESSIONS: usize = 64;

/// [`MAX_SESSIONS`] are open: a new session is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Full;

/// Is this a session key that a supervisor could have made: 32 lowercase
/// hex digits?
pub fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct Open {
    key: String,
    kind: Client,
    caps: Caps,
    started: Time,
    last_input_ms: u64,
    killed_by: Option<u64>,
}

/// One session to add to the table.
pub struct NewProc {
    pub key: String,
    pub kind: Client,
    pub caps: Caps,
    pub started: Time,
    pub now_ms: u64,
}

/// The table of open sessions.
#[derive(Default)]
pub struct ProcTable {
    next: u64,
    open: BTreeMap<u64, Open>,
}

impl ProcTable {
    /// Are [`MAX_SESSIONS`] open?
    pub fn is_full(&self) -> bool {
        self.open.len() >= MAX_SESSIONS
    }

    /// Does an open session use the saved session `key`?
    pub fn uses_key(&self, key: &str) -> bool {
        self.open.values().any(|o| o.key == key)
    }

    /// Add a session, and give its id; [`Full`] if [`MAX_SESSIONS`] are
    /// open.
    pub fn add(&mut self, new: NewProc) -> Result<u64, Full> {
        if self.is_full() {
            return Err(Full);
        }
        self.next = self.next.saturating_add(1);
        let id = self.next;
        self.adopt(id, new);
        Ok(id)
    }

    /// A new process id, for a process that is not a session (an app
    /// call). Ids are never reused in a run.
    pub fn reserve(&mut self) -> u64 {
        self.next = self.next.saturating_add(1);
        self.next
    }

    /// Put back the session `id`, open before the kernel restarted, with
    /// the same id. Later sessions get higher ids.
    pub fn adopt(&mut self, id: u64, new: NewProc) {
        self.next = self.next.max(id);
        self.open.insert(
            id,
            Open {
                key: new.key,
                kind: new.kind,
                caps: new.caps,
                started: new.started,
                last_input_ms: new.now_ms,
                killed_by: None,
            },
        );
    }

    /// The session `id` ended.
    pub fn remove(&mut self, id: u64) {
        self.open.remove(&id);
    }

    /// The session `id` had input at `now_ms`, for its idle time.
    pub fn touch(&mut self, id: u64, now_ms: u64) {
        if let Some(open) = self.open.get_mut(&id) {
            open.last_input_ms = now_ms;
        }
    }

    /// The session that killed `id`, if one did.
    pub fn killed_by(&self, id: u64) -> Option<u64> {
        self.open.get(&id).and_then(|o| o.killed_by)
    }

    /// The capabilities of `id`: none if it is not open.
    pub fn caps(&self, id: u64) -> Caps {
        self.open.get(&id).map_or(Caps::NONE, |o| o.caps)
    }

    /// The open sessions, as `ps` lists them, at `now_ms`.
    pub fn list(&self, now_ms: u64) -> Vec<Proc> {
        self.open
            .iter()
            .map(|(&id, open)| Proc {
                id,
                kind: open.kind,
                started: open.started,
                idle_ms: now_ms.saturating_sub(open.last_input_ms),
            })
            .collect()
    }

    /// `by` ends the session `id`: it is marked, and the caller hangs up
    /// its terminal. `false` if there is no such session.
    pub fn kill(&mut self, id: u64, by: u64) -> bool {
        match self.open.get_mut(&id) {
            Some(open) => {
                open.killed_by = Some(by);
                true
            }
            None => false,
        }
    }

    /// The process with this id, if it is open: its key, kind and start.
    pub fn get(&self, id: u64) -> Option<(&str, Client, Time)> {
        self.open
            .get(&id)
            .map(|o| (o.key.as_str(), o.kind, o.started))
    }
}
