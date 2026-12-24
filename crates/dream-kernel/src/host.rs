//! The host calls: the small, versioned interface through which the kernel
//! reaches the supervisor, version [`VERSION`] (decision 0011 point 7). The
//! kernel does no I/O itself. The supervisor lends it:
//!
//! - storage: the [`Store`] of the computer (decision 0005), and the
//!   [`Probe`] at each durability boundary of a transition;
//! - the [`Clock`];
//! - terminal I/O: each session's terminal ([`Terminals`]);
//! - the app engine, for each update (see [`crate::abi::Host::Engine`]).
//!
//! The store speaks Dream's own operations, not a generic key-value API:
//!
//! - [`Store::accept`] appends an accepted input to the ordered journal,
//!   durably, before it runs (decision 0001, PRD §5 step 1).
//! - [`Store::commit`] commits one transition atomically: one commit record
//!   for each line, the files the lines changed, the session's history and
//!   folder, and the last login (PRD §5 step 5).
//! - [`Store::begin`] and [`Store::changed_since`] are the F2-04
//!   concurrency check: a waiting line commits only if no commit after the
//!   one it ran at changed a path it used. The check reads the journal
//!   inside the writer's transaction, so nothing can commit in between.
//! - [`Store::history`] gives the shared history of all sessions, and
//!   [`Store::prune`] drops what the retention policy no longer keeps
//!   ([`Retention`], decision 0001 point 4, PRD D-05).
//!
//! The rules (paths, limits, what counts as a conflict) are the kernel's
//! ([`crate::fs`]): the store keeps what it is given.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::abi::{FsKind, Login, Size, Time};
use crate::version::Version;

/// The version of the host calls that this kernel defines.
#[cfg(not(feature = "fixture-host-calls"))]
pub const VERSION: Version = Version::new(1, 0);
/// The host calls of the test fixture `fixture-host-calls`: a major that
/// no supervisor serves.
#[cfg(feature = "fixture-host-calls")]
pub const VERSION: Version = Version::new(2, 0);

/// Why a supervisor that implements host calls `supplied` cannot serve a
/// kernel that needs `need`; `None` if it can: the same major, and at
/// least the minor that the kernel needs (decision 0011).
pub fn refusal(need: Version, supplied: Version) -> Option<String> {
    if supplied.major == need.major && need.minor <= supplied.minor {
        return None;
    }
    Some(format!(
        "this kernel needs host calls {need}, the supervisor serves {supplied}"
    ))
}

/// One stored entry of Dream's filesystem: a row of the flat file table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The absolute path, like `/home/notes.txt` (`/` for the root).
    pub path: String,
    pub kind: FsKind,
    /// A file's text. Empty for a folder.
    pub text: String,
    pub modified: Time,
}

/// A path that a commit changed, for the concurrency check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub path: String,
    /// Only the entry's `modified` time changed, not what it is or holds.
    pub shallow: bool,
}

/// One change to the file table, in a transition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileChange {
    /// Remove the entry at this path and every entry below it.
    Remove(String),
    /// Add the entry, or replace the one at its path (not those below it).
    Put(Entry),
    /// Only the `modified` time of the entry at `path` changed.
    Touch { path: String, modified: Time },
}

/// One committed line: its place in the one global commit order, and the
/// paths it changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub seq: u64,
    pub changed: Vec<Changed>,
}

/// The saved state of a session after a transition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionWrite {
    pub key: String,
    pub cwd: String,
    /// The lines the session ran, oldest first, to append to the shared
    /// history.
    pub lines: Vec<String>,
}

/// One transition, committed as one unit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    /// The accepted input this transition completes.
    pub input: Option<u64>,
    pub at: Option<Time>,
    /// The lines that committed, in order. Their `seq`s follow the last
    /// committed one with no gap.
    pub commits: Vec<Commit>,
    /// The changes to the file table, applied in order.
    pub files: Vec<FileChange>,
    pub session: Option<SessionWrite>,
    pub login: Option<Login>,
    /// It may reach the disk with the next commit that is not lazy: a
    /// line of a paste with more lines after it. The paste's last line
    /// commits before the supervisor sends any output of the paste.
    #[serde(default)]
    pub lazy: bool,
}

impl Transition {
    /// Does it change nothing at all?
    pub fn is_empty(&self) -> bool {
        self.input.is_none()
            && self.commits.is_empty()
            && self.files.is_empty()
            && self.session.is_none()
            && self.login.is_none()
    }
}

/// An input to append to the journal before it runs.
#[derive(Clone, Copy, Debug)]
pub struct Accepted<'a> {
    /// The session key, or `None` for the boot.
    pub session: Option<&'a str>,
    /// `boot`, `move-apps` (the boot moves the old host folder of apps),
    /// `start`, `keys`, `timer` or `rpc`.
    pub kind: &'a str,
    pub data: &'a str,
    pub at: Time,
}

/// The committed computer, as a restart finds it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    /// Every entry of the filesystem, in no set order.
    pub entries: Vec<Entry>,
    /// The last commit in the one global order (0 for a new computer).
    pub seq: u64,
    pub last_login: Option<Login>,
}

/// A saved session: what a reconnecting tab gets back (with the shared
/// history, from [`Store::history`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSession {
    pub cwd: String,
}

/// What the store keeps of its past (a retention policy, PRD D-05). The
/// current state (the files, the last login) is always kept whole, and so
/// is every input the journal marked `interrupted` (a crash reference).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    /// The newest commit records (and the paths they changed) to keep.
    pub commits: u64,
    /// The newest completed inputs to keep. An input that a kept commit
    /// points to is kept too.
    pub inputs: u64,
    /// The newest lines of the shared history to keep, and their most
    /// bytes of text.
    pub lines: usize,
    pub line_bytes: usize,
    /// The saved sessions to keep, the last used first.
    pub sessions: usize,
}

/// The paths the commits after some `seq` changed, oldest first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Recent {
    pub changed: Vec<Changed>,
    /// There were more than the asked-for most: treat it as a change of
    /// every path.
    pub more: bool,
}

/// A storage failure. The message says what failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreError(pub String);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Storage host calls: the persistence of one computer. One process
/// writes it (the supervisor, which holds the computer's lock), one
/// transition at a time.
pub trait Store: Send {
    /// Load the committed computer, and mark the inputs that a dead
    /// process left unfinished as `interrupted` (restart recovery).
    fn load(&mut self) -> Result<Saved, StoreError>;
    /// The saved session with this key, if there is one.
    fn session(&mut self, key: &str) -> Result<Option<SavedSession>, StoreError>;
    /// The shared history of all sessions, oldest first: the newest
    /// `max_lines` lines that fit in `max_bytes`.
    fn history(&mut self, max_lines: usize, max_bytes: usize) -> Result<Vec<String>, StoreError>;
    /// Drop what `keep` does not keep, as one transaction, outside any
    /// other. The current state never changes.
    fn prune(&mut self, keep: &Retention) -> Result<(), StoreError>;
    /// A prune after a transition failed: the transition is saved, and
    /// only old records stay longer. The supervisor tells its operator.
    fn prune_failed(&mut self, error: &StoreError);
    /// Append an accepted input to the journal, durably, before it runs.
    /// Gives its id: its place in the order of inputs.
    fn accept(&mut self, input: &Accepted<'_>) -> Result<u64, StoreError>;
    /// Start the writer's transaction, if it has not started. Nothing else
    /// can commit until [`Store::commit`] or [`Store::rollback`].
    fn begin(&mut self) -> Result<(), StoreError>;
    /// Inside the transaction: the paths that the commits after `seq`
    /// changed, at most `max` of them.
    fn changed_since(&mut self, seq: u64, max: usize) -> Result<Recent, StoreError>;
    /// Commit the transition as one unit, durably, and end the
    /// transaction. On an error nothing of it is kept.
    fn commit(&mut self, transition: &Transition) -> Result<(), StoreError>;
    /// End the transaction and keep nothing of it.
    fn rollback(&mut self);
}

/// The clock host calls.
pub trait Clock: Send + Sync {
    /// The wall clock, with the local offset from UTC.
    fn now(&self) -> Time;
    /// Milliseconds since some fixed moment, on a monotonic clock.
    fn monotonic_ms(&self) -> u64;
}

/// The terminal host calls: each session's terminal, by its process id.
pub trait Terminals: Send + Sync {
    /// The size of the session's terminal now.
    fn size(&self, session: u64) -> Size;
    /// Another process ended the session (`kill`): wake its terminal, so
    /// the supervisor closes it.
    fn hang_up(&self, session: u64);
}

/// A place in a transition that the kernel reports to the supervisor's
/// storage side, in order. A debug supervisor may stop the process at one
/// (fault injection, to test that no boundary loses a transition).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary<'a> {
    /// The input is in the journal, and has not run. `data` is its journal
    /// data; `waiting` is true for the commit of a waiting line, whose
    /// `data` is then the keys of that line.
    Accepted { data: &'a str, waiting: bool },
    /// A line is about to write a file, before the filesystem changes.
    Write,
    /// Inside a change of the filesystem: the tree changed, and the change
    /// is not logged for its undo yet.
    Change,
    /// The transition ran in memory, and its store commit has not begun.
    BeforeCommit,
    /// The transition committed, and its output has not been sent.
    AfterCommit,
    /// The update ended.
    End,
}

/// The probe that the kernel calls at each [`Boundary`].
pub type Probe = fn(Boundary<'_>);

/// A probe that does nothing.
pub fn no_probe(_: Boundary<'_>) {}

/// The host calls that the supervisor gives the kernel at boot, and the
/// version of them it implements.
pub struct HostCalls {
    pub version: Version,
    pub store: Box<dyn Store>,
    pub clock: std::sync::Arc<dyn Clock>,
    pub terminals: std::sync::Arc<dyn Terminals>,
    pub probe: Probe,
}
