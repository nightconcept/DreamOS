//! All persistence of a computer goes through the [`Store`] trait (decision
//! 0005). SQLite ([`sqlite::Sqlite`]) is the only backend. The e2e
//! conformance suite (`tests/e2e/tests/store.rs`) runs against every
//! backend that [`open`] knows.

#[allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the SQLite store: the one module that opens SQLite"
)]
pub mod sqlite;

use std::path::Path;

pub use dream_kernel::host::{
    Accepted, Changed, FileChange, Recent, Retention, Saved, SavedSession, Store, StoreError,
    Transition,
};

/// The backends [`open`] knows, by the name `DREAM_STORE` takes.
pub const BACKENDS: [&str; 1] = ["sqlite"];

/// Open the store of the computer in `dir`: the backend `DREAM_STORE`
/// names (`sqlite` if it is unset), at `dir/dream.db` for SQLite.
pub fn open(dir: &Path) -> Result<Box<dyn Store>, String> {
    let name = std::env::var("DREAM_STORE").unwrap_or_default();
    match name.as_str() {
        "" | "sqlite" => {
            let path = dir.join("dream.db");
            sqlite::Sqlite::open(&path)
                .map(|s| Box::new(s) as Box<dyn Store>)
                .map_err(|e| format!("cannot open {}: {e}", path.display()))
        }
        other => Err(format!(
            "DREAM_STORE must be one of {}, not {other:?}",
            BACKENDS.join(", ")
        )),
    }
}

/// The most recent lines a shadow replay runs (F9-04): the store keeps
/// what their file changes replaced, so that a replay starts from the
/// files as they were before them.
pub const REPLAY_LINES: usize = 64;

/// The lines a shadow replay runs, and the computer as it was before the
/// first of them ran.
pub struct Window {
    pub before: Saved,
    /// Each line with the key of the session that ran it, oldest first.
    pub lines: Vec<(String, String)>,
}

/// The supervisor's own reads and writes of a computer's journal, on a
/// connection of its own, outside the kernel's transitions: what a kernel
/// swap checks and audits (F9-04).
pub trait Journal: Send {
    /// The committed computer, as a restart would load it, with no change
    /// to the journal.
    fn snapshot(&mut self) -> Result<Saved, StoreError>;
    /// The newest lines of the shared history, at most `max`, that a
    /// shadow replay can start at, and the computer before them.
    fn replay_window(&mut self, max: usize) -> Result<Window, StoreError>;
    /// Append one audit record of a kernel or shell swap. A record with a
    /// `merge` key replaces the one with the same key, and counts it: it
    /// is the newest, and its count is one more.
    fn audit(&mut self, data: &str, at_ms: i64, merge: Option<&str>) -> Result<(), StoreError>;
    /// The newest `max` audit records of swaps, oldest first, each with
    /// its count.
    fn audits(&mut self, max: usize) -> Result<Vec<(String, u64)>, StoreError>;
    /// Keep `data`, the sessions and kernel state a supervisor upgrade
    /// parks (F9-06), with the newest input of the journal, in one
    /// commit.
    fn park(&mut self, data: &str) -> Result<(), StoreError>;
    /// The parked state, if there is one and no input came after it.
    fn parked(&mut self) -> Result<Option<String>, StoreError>;
    /// Drop the parked state: the new supervisor took it over.
    fn unpark(&mut self) -> Result<(), StoreError>;
}

/// Open the journal of the computer in `dir` for the supervisor, on the
/// backend [`open`] picks.
pub fn journal(dir: &Path) -> Result<Box<dyn Journal>, String> {
    let path = dir.join("dream.db");
    sqlite::Sqlite::open(&path)
        .map(|s| Box::new(s) as Box<dyn Journal>)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))
}
