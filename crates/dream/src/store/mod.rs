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

/// The supervisor's own reads and writes of a computer's journal, on a
/// connection of its own, outside the kernel's transitions: what a kernel
/// swap checks and audits (F9-04).
pub trait Journal: Send {
    /// The committed computer, as a restart would load it, with no change
    /// to the journal.
    fn snapshot(&mut self) -> Result<Saved, StoreError>;
    /// The newest `max` lines of the shared history, oldest first, each
    /// with the key of the session that ran it.
    fn recent_lines(&mut self, max: usize) -> Result<Vec<(String, String)>, StoreError>;
    /// Append one audit record of a kernel or shell swap (kind `kernel`).
    fn audit(&mut self, data: &str, at_ms: i64) -> Result<(), StoreError>;
    /// The newest `max` audit records of swaps, oldest first.
    fn audits(&mut self, max: usize) -> Result<Vec<String>, StoreError>;
}

/// Open the journal of the computer in `dir` for the supervisor, on the
/// backend [`open`] picks.
pub fn journal(dir: &Path) -> Result<Box<dyn Journal>, String> {
    let path = dir.join("dream.db");
    sqlite::Sqlite::open(&path)
        .map(|s| Box::new(s) as Box<dyn Journal>)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))
}
