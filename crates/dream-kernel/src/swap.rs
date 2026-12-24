//! Kernel and shell swaps (F9-04, PRD §10, decision 0011): what a kernel
//! tells the supervisor about itself before it may be activated
//! ([`Info`]), the state one kernel hands the next at an event boundary
//! ([`Handover`]), and the supervisor's report on the modules it runs
//! ([`Status`]), which `kernel status` shows.
//!
//! The supervisor stages, checks, activates and rolls back a module. The
//! kernel never mediates its own replacement: `kernel status` and `kernel
//! rollback` are calls to the supervisor ([`Supervise`]), not syscalls.

use serde::{Deserialize, Serialize};

use crate::abi::Time;
use crate::session::Adopted;
use crate::sys;
use crate::version::Version;

/// The version of the kernel state that [`Handover`] carries. A kernel
/// whose state schema changes raises it, and its `migrate` reads the older
/// ones (decision 0011 point 8).
pub const STATE: u32 = 1;

/// What a kernel module says about itself, before it boots: the syscall
/// ABI versions it serves (for each major, the newest minor), the host
/// calls it needs, and the version of its state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    pub abi: Vec<Version>,
    pub host_calls: Version,
    pub state: u32,
}

/// This kernel's [`Info`].
pub fn info() -> Info {
    Info {
        abi: crate::abi::SUPPORTED.0.to_vec(),
        host_calls: crate::host::VERSION,
        state: STATE,
    }
}

/// Every version a list of served versions covers: for each major, each
/// minor from 0 to the newest served.
pub fn covered(served: &[Version]) -> Vec<Version> {
    let mut all: Vec<Version> = served
        .iter()
        .flat_map(|v| (0..=v.minor).map(move |minor| Version::new(v.major, minor)))
        .collect();
    all.sort();
    all.dedup();
    all
}

/// The kernel state that lives only in a running kernel's memory, handed
/// from the old kernel to the new one at an event boundary: when it
/// booted, its open sessions (with the changes of their waiting lines),
/// and the audit log of the apps' syscalls. Everything else is in the
/// store, which the new kernel loads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    pub state: u32,
    pub booted_ms: u64,
    pub sessions: Vec<Adopted>,
    pub audit: Vec<sys::Record>,
    pub audited: u64,
}

/// A module the supervisor runs: `kernel` or `shell`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Kernel,
    Shell,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Part::Kernel => "kernel",
            Part::Shell => "shell",
        }
    }
}

/// One module as `kernel status` shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Module {
    /// The SHA-256 of its `.wasm` bytes, in hex.
    pub sha256: String,
    /// `built-in`, `stored` (it was active at boot) or `staged` (activated
    /// through the port since the boot).
    pub source: String,
    /// The ABI versions it serves (the kernel) or needs (the shell).
    pub abi: Vec<Version>,
    /// The host calls it needs (the kernel only).
    pub host_calls: Option<Version>,
    /// When it was activated, if it was staged.
    pub activated: Option<Time>,
    /// The end of its watch window, while it is watched: a trap or a
    /// failed health check before then rolls it back.
    pub watched_until: Option<Time>,
    /// The SHA-256 of the last known good module, which a rollback runs.
    pub known_good: Option<String>,
}

/// One audited attempt to change the modules: who, what, and how it
/// ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: Time,
    /// `admin`, `agent` (the agent token without the administrator
    /// capability), `session <id>`, or `supervisor` (an automatic
    /// rollback).
    pub by: String,
    /// `stage` or `rollback`.
    pub op: String,
    pub part: Part,
    pub sha256: String,
    /// `activated`, `rolled back`, or `refused: <why>`.
    pub outcome: String,
    /// How many attempts it stands for: the refused attempts of anyone
    /// but the administrator and the supervisor that are alike (who, what
    /// and why) are one record, with the time of the newest.
    #[serde(default = "one")]
    pub times: u64,
}

fn one() -> u64 {
    1
}

/// What `kernel status` gives: the kernel and the shell that run, and the
/// newest audited attempts to change them, oldest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub kernel: Module,
    pub shell: Module,
    pub log: Vec<Event>,
}

/// A call from the shell to the supervisor about the modules it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Supervise {
    /// `kernel status`; answers `Result<Status, String>`.
    Status,
    /// `kernel rollback [--shell]`: go back to the last known good module
    /// of `part`; answers `Result<String, String>`, what happens.
    Rollback { part: Part },
}

/// The supervisor's answer to a [`Supervise`] call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Supervised {
    Status(Box<Status>),
    /// What the call did, in one line.
    Done(String),
}
