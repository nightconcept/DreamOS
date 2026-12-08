//! The syscalls of apps: what a TypeScript app's `sys` API calls
//! (`docs/repo/syscalls.md`). They arrive in the syscall ABI 1.1
//! ([`SINCE`]).
//!
//! An app call runs as an app process of its session (`app.spawn`, by the
//! shell, or by another app through `app.run`). The process holds the
//! capabilities its app declares in `command({ caps })`, and no more than
//! the process that started it. Every call is checked against them by the
//! kernel, counted against the limits of its app call, with the apps it
//! runs ([`MAX_CALLS`], [`MAX_OUTPUT`], [`MAX_DEPTH`]), and kept in the
//! audit log ([`Record`], the newest [`MAX_AUDIT`], at most
//! [`MAX_AUDIT_PER_CALL`] of each kind per app call). A call of a process
//! that has ended fails with [`Code::Ended`].
//!
//! The kernel serves the filesystem, the processes, the clock and the audit
//! log itself. For the terminal (`term.write`, `term.read`) and for running
//! another app (`app.run`) it checks, counts and audits the call, also in a
//! session with no terminal, and the supervisor carries it out
//! ([`Reply::Granted`], [`Reply::Source`]).

use serde::{Deserialize, Serialize};

use crate::abi::{AppSource, Cap, Field, FsEntry, FsError, Size, Time};
use crate::fs::describe;
use crate::path::shown;
use crate::version::Version;

/// The first version of the syscall ABI with the apps' syscalls.
pub const SINCE: Version = Version::new(1, 1);
/// The most syscalls one app process may make.
pub const MAX_CALLS: u32 = 1_000;
/// The most bytes one app process may write to the terminal.
pub const MAX_OUTPUT: usize = 1024 * 1024;
/// The most bytes one `term.read` gives.
pub const MAX_READ: usize = 64 * 1024;
/// How deep apps may run apps: a call from the shell is at depth 1.
pub const MAX_DEPTH: usize = 8;
/// The audit log keeps the newest this many records.
pub const MAX_AUDIT: usize = 1000;
/// The most records one app call (with the apps it runs) adds to the audit
/// log one by one for the calls that succeeded, and as many for those that
/// failed. Its later calls are counted in one `more` record, so an app call
/// cannot push its own records out of the log.
pub const MAX_AUDIT_PER_CALL: usize = 200;

const _: () = assert!(2 * MAX_AUDIT_PER_CALL < MAX_AUDIT);

/// One syscall of an app, with its arguments. A path is absolute or
/// relative to the session's folder when the app was called, as in the
/// shell (`~` is `/home`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call")]
pub enum Call {
    #[serde(rename = "fs.stat")]
    FsStat { path: String },
    #[serde(rename = "fs.list")]
    FsList { path: String },
    #[serde(rename = "fs.read")]
    FsRead { path: String },
    #[serde(rename = "fs.write")]
    FsWrite { path: String, text: String },
    #[serde(rename = "fs.mkdir")]
    FsMkdir { path: String },
    #[serde(rename = "fs.remove")]
    FsRemove { path: String },
    #[serde(rename = "fs.move")]
    FsMove { from: String, to: String },
    #[serde(rename = "fs.copy")]
    FsCopy { from: String, to: String },
    #[serde(rename = "proc.self")]
    ProcSelf,
    #[serde(rename = "proc.list")]
    ProcList,
    #[serde(rename = "proc.kill")]
    ProcKill { id: u64 },
    #[serde(rename = "term.size")]
    TermSize,
    #[serde(rename = "term.write")]
    TermWrite { text: String },
    #[serde(rename = "term.read")]
    TermRead,
    #[serde(rename = "app.list")]
    AppList,
    #[serde(rename = "app.run")]
    AppRun { name: String },
    #[serde(rename = "app.spawn")]
    AppSpawn {
        name: String,
        caps: Vec<Cap>,
        abi: Version,
    },
    #[serde(rename = "app.exit")]
    AppExit { pid: u64 },
    #[serde(rename = "clock.now")]
    ClockNow,
    #[serde(rename = "clock.monotonic")]
    ClockMonotonic,
    #[serde(rename = "audit.list")]
    AuditList,
}

impl Call {
    /// Its name, like `fs.read`.
    pub fn name(&self) -> &'static str {
        match self {
            Call::FsStat { .. } => "fs.stat",
            Call::FsList { .. } => "fs.list",
            Call::FsRead { .. } => "fs.read",
            Call::FsWrite { .. } => "fs.write",
            Call::FsMkdir { .. } => "fs.mkdir",
            Call::FsRemove { .. } => "fs.remove",
            Call::FsMove { .. } => "fs.move",
            Call::FsCopy { .. } => "fs.copy",
            Call::ProcSelf => "proc.self",
            Call::ProcList => "proc.list",
            Call::ProcKill { .. } => "proc.kill",
            Call::TermSize => "term.size",
            Call::TermWrite { .. } => "term.write",
            Call::TermRead => "term.read",
            Call::AppList => "app.list",
            Call::AppRun { .. } => "app.run",
            Call::AppSpawn { .. } => "app.spawn",
            Call::AppExit { .. } => "app.exit",
            Call::ClockNow => "clock.now",
            Call::ClockMonotonic => "clock.monotonic",
            Call::AuditList => "audit.list",
        }
    }

    /// Its schema.
    pub fn schema(&self) -> &'static Schema {
        let name = self.name();
        SCHEMAS
            .iter()
            .find(|s| s.name == name)
            .expect("the const check below keeps one schema for each call's name")
    }

    /// What the audit log shows of its arguments: a path, a name or an id.
    /// A path is the absolute path the kernel uses, from the process's
    /// folder `cwd` (or, with none, when it needs no folder), shortened
    /// from the left; one that does not resolve is shown as typed.
    pub fn subject(&self, cwd: Option<&str>) -> String {
        let at = |path: &str| audited_path(cwd, path);
        match self {
            Call::FsStat { path }
            | Call::FsList { path }
            | Call::FsRead { path }
            | Call::FsMkdir { path }
            | Call::FsRemove { path } => at(path),
            Call::FsWrite { path, text } => format!("{} ({} bytes)", at(path), text.len()),
            Call::FsMove { from, to } | Call::FsCopy { from, to } => {
                format!("{} -> {}", at(from), at(to))
            }
            Call::TermWrite { text } => format!("{} bytes", text.len()),
            Call::AppRun { name } | Call::AppSpawn { name, .. } => shown(name),
            Call::ProcKill { id } => id.to_string(),
            Call::AppExit { pid } => pid.to_string(),
            Call::ProcSelf
            | Call::ProcList
            | Call::TermSize
            | Call::TermRead
            | Call::AppList
            | Call::ClockNow
            | Call::ClockMonotonic
            | Call::AuditList => String::new(),
        }
    }
}

const MOST_CHARS_OF_AN_AUDITED_PATH: usize = 120;

fn audited_path(cwd: Option<&str>, text: &str) -> String {
    let base = match cwd {
        Some(cwd) => Some(cwd),
        None if text.starts_with('/') || text.starts_with('~') => Some("/"),
        None => None,
    };
    let Some(path) = base.and_then(|base| crate::path::resolve(base, text).ok()) else {
        return shown(text);
    };
    let count = path.chars().count();
    if count <= MOST_CHARS_OF_AN_AUDITED_PATH {
        return path;
    }
    let tail: String = path
        .chars()
        .skip(count.saturating_sub(MOST_CHARS_OF_AN_AUDITED_PATH.saturating_sub(1)))
        .collect();
    format!("…{tail}")
}

/// The answer to a [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Entry(FsEntry),
    Entries(Vec<FsEntry>),
    Text(String),
    Done,
    Me(Me),
    Procs(Vec<ProcRow>),
    Killed(bool),
    Size(Size),
    /// The kernel checked the call: the supervisor carries it out.
    Granted,
    Names(Vec<String>),
    /// The app that `app.run` names, for the supervisor to run.
    Source(AppSource),
    /// The id of the app process that `app.spawn` started.
    Spawned(u64),
    Time(Time),
    Ms(u64),
    Audit(Vec<Record>),
}

/// What a syscall gives: its reply, or why it failed.
pub type Answer = Result<Reply, SysError>;

/// The calling app process (`proc.self`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub pid: u64,
    /// The session the app runs in.
    pub session: u64,
    pub app: String,
    /// The capabilities it holds.
    pub caps: Vec<Cap>,
    /// The syscall ABI it declares.
    pub abi: Version,
}

/// One process, as `proc.list` gives it: a session, or an app process.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcRow {
    pub id: u64,
    /// `browser`, `cli` or `agent` for a session; `app` for an app.
    pub kind: String,
    /// The app's name; empty for a session.
    pub app: String,
    /// The session it runs in (a session's own id).
    pub session: u64,
    pub started: Time,
}

/// One audited syscall.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub at: Time,
    pub session: u64,
    pub pid: u64,
    pub app: String,
    /// The call's name, like `fs.write`.
    pub call: String,
    /// Its path, name or id ([`Call::subject`]).
    pub subject: String,
    /// `ok`, or the error's code ([`Code::name`]).
    pub result: String,
}

/// Why a syscall failed: a code, and a message in one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SysError {
    pub code: Code,
    pub message: String,
}

impl SysError {
    pub fn new(code: Code, message: impl Into<String>) -> SysError {
        SysError {
            code,
            message: message.into(),
        }
    }

    /// A filesystem error at `path`.
    pub fn fs(error: FsError, path: &str) -> SysError {
        let code = match error {
            FsError::NotFound => Code::NotFound,
            FsError::NotADir => Code::NotADir,
            FsError::IsADir => Code::IsADir,
            FsError::Exists => Code::Exists,
            FsError::FileTooBig(_) => Code::TooBig,
            FsError::Full(_) | FsError::TooManyEntries(_) => Code::Full,
            FsError::TooDeep(_) => Code::TooDeep,
            FsError::NameTooLong(_) | FsError::PathTooLong(_) => Code::TooLong,
            FsError::Changed => Code::Changed,
            FsError::Protected => Code::Protected,
            FsError::ReadOnly => Code::ReadOnly,
            FsError::IntoItself => Code::IntoItself,
            FsError::Denied(_) => Code::Denied,
        };
        SysError::new(code, format!("`{}`: {}", shown(path), describe(&error)))
    }
}

/// The error codes of the apps' syscalls. Their names are snake case, as
/// `SysError.code` gives them in JS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// The app does not declare the capability the call needs.
    Denied,
    /// The call is newer than the syscall ABI the app declares, or the
    /// app needs an ABI the kernel does not serve.
    Abi,
    NotFound,
    NotADir,
    IsADir,
    Exists,
    /// A file would pass the size limit for one file.
    TooBig,
    /// The filesystem would pass its total size or its number of entries.
    Full,
    TooDeep,
    /// A path or a name is too long.
    TooLong,
    /// Another session changed a path the line used.
    Changed,
    /// A top folder of the layout cannot be removed or moved.
    Protected,
    /// `/sys` is read-only.
    ReadOnly,
    IntoItself,
    /// The path is not a Dream path.
    BadPath,
    /// An argument has the wrong type or form.
    BadArgument,
    /// The process passed one of its limits.
    Limit,
    /// The app's call has ended: its process is gone.
    Ended,
    /// The session has no terminal (an agent's session).
    NoTerminal,
    /// The line cannot let go of the filesystem now, so the app cannot
    /// wait for keys.
    Busy,
    /// Ctrl-C stopped the call.
    Interrupted,
    /// No such app, or it cannot run.
    NotAnApp,
    /// The app that `app.run` ran failed.
    AppFailed,
}

impl Code {
    /// Its name, like `not_found`.
    pub fn name(self) -> &'static str {
        match self {
            Code::Denied => "denied",
            Code::Abi => "abi",
            Code::NotFound => "not_found",
            Code::NotADir => "not_a_dir",
            Code::IsADir => "is_a_dir",
            Code::Exists => "exists",
            Code::TooBig => "too_big",
            Code::Full => "full",
            Code::TooDeep => "too_deep",
            Code::TooLong => "too_long",
            Code::Changed => "changed",
            Code::Protected => "protected",
            Code::ReadOnly => "read_only",
            Code::IntoItself => "into_itself",
            Code::BadPath => "bad_path",
            Code::BadArgument => "bad_argument",
            Code::Limit => "limit",
            Code::Ended => "ended",
            Code::NoTerminal => "no_terminal",
            Code::Busy => "busy",
            Code::Interrupted => "interrupted",
            Code::NotAnApp => "not_an_app",
            Code::AppFailed => "app_failed",
        }
    }
}

/// The schema of one of the apps' syscalls (decision 0011): its name, the
/// version that added it, the capability it needs, what it takes and what
/// it gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schema {
    pub name: &'static str,
    pub since: Version,
    pub cap: Option<Cap>,
    pub params: &'static [Field],
    pub returns: &'static str,
    /// Only the supervisor makes it, for `app.run`: `sys` has no method
    /// for it.
    pub internal: bool,
}

const fn field(name: &'static str, ty: &'static str) -> Field {
    Field { name, ty }
}

const PATH: Field = field("path", "string: a Dream path");

const fn call(
    name: &'static str,
    cap: Option<Cap>,
    params: &'static [Field],
    returns: &'static str,
) -> Schema {
    Schema {
        name,
        since: SINCE,
        cap,
        params,
        returns,
        internal: false,
    }
}

const fn internal(mut schema: Schema) -> Schema {
    schema.internal = true;
    schema
}

/// The apps' syscalls, by name.
pub const SCHEMAS: [Schema; 21] = [
    call(
        "fs.stat",
        Some(Cap::FsRead),
        &[PATH],
        "Entry {name, type, size, modified}",
    ),
    call(
        "fs.list",
        Some(Cap::FsRead),
        &[PATH],
        "list<Entry>, by name",
    ),
    call("fs.read", Some(Cap::FsRead), &[PATH], "string"),
    call(
        "fs.write",
        Some(Cap::FsWrite),
        &[PATH, field("text", "string")],
        "null",
    ),
    call("fs.mkdir", Some(Cap::FsWrite), &[PATH], "null"),
    call("fs.remove", Some(Cap::FsWrite), &[PATH], "null"),
    call(
        "fs.move",
        Some(Cap::FsWrite),
        &[field("from", PATH.ty), field("to", PATH.ty)],
        "null",
    ),
    call(
        "fs.copy",
        Some(Cap::FsWrite),
        &[field("from", PATH.ty), field("to", PATH.ty)],
        "null",
    ),
    call("proc.self", None, &[], "{pid, session, app, caps, abi}"),
    call(
        "proc.list",
        Some(Cap::Procs),
        &[],
        "list<{id, kind, app, session, started}>",
    ),
    call(
        "proc.kill",
        Some(Cap::Procs),
        &[field("id", "int: a session's id")],
        "bool",
    ),
    call("term.size", Some(Cap::Terminal), &[], "{cols, rows}"),
    call(
        "term.write",
        Some(Cap::Terminal),
        &[field("text", "string")],
        "null",
    ),
    call(
        "term.read",
        Some(Cap::Terminal),
        &[],
        "string: the next keys typed",
    ),
    call("app.list", Some(Cap::Apps), &[], "list<string>, sorted"),
    call(
        "app.run",
        Some(Cap::Apps),
        &[
            field("name", "string"),
            field("args", "record: by param name"),
            field("input", "any value"),
        ],
        "the app's value",
    ),
    internal(call(
        "app.spawn",
        Some(Cap::Apps),
        &[
            field("name", "string"),
            field("caps", "list<Cap>"),
            field("abi", "Version"),
        ],
        "int: the new process's id",
    )),
    internal(call("app.exit", None, &[field("pid", "int")], "null")),
    call("clock.now", Some(Cap::Clock), &[], "Datetime"),
    call(
        "clock.monotonic",
        Some(Cap::Clock),
        &[],
        "int: milliseconds",
    ),
    call(
        "audit.list",
        Some(Cap::Audit),
        &[],
        "list<{at, session, pid, app, call, subject, result}>",
    ),
];

/// The capabilities an app may declare: every one but `login`, which only
/// a session's shell uses.
pub const APP_CAPS: [Cap; 7] = [
    Cap::FsRead,
    Cap::FsWrite,
    Cap::Procs,
    Cap::Terminal,
    Cap::Apps,
    Cap::Clock,
    Cap::Audit,
];

const fn same(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a, b) {
            ([], []) => return true,
            ([x, rest_a @ ..], [y, rest_b @ ..]) if *x == *y => {
                a = rest_a;
                b = rest_b;
            }
            _ => return false,
        }
    }
}

const fn has(name: &str) -> bool {
    let mut rest = SCHEMAS.as_slice();
    while let [schema, tail @ ..] = rest {
        if same(schema.name, name) {
            return true;
        }
        rest = tail;
    }
    false
}

const _: () = assert!(
    has("fs.stat")
        && has("fs.list")
        && has("fs.read")
        && has("fs.write")
        && has("fs.mkdir")
        && has("fs.remove")
        && has("fs.move")
        && has("fs.copy")
        && has("proc.self")
        && has("proc.list")
        && has("proc.kill")
        && has("term.size")
        && has("term.write")
        && has("term.read")
        && has("app.list")
        && has("app.run")
        && has("app.spawn")
        && has("app.exit")
        && has("clock.now")
        && has("clock.monotonic")
        && has("audit.list"),
    "each call of sys::Call needs a schema in SCHEMAS"
);

/// An app process to start (`app.spawn`): the app's name, the
/// capabilities and the syscall ABI it declares, and the folder its
/// relative paths start at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spawn {
    pub name: String,
    pub caps: Vec<Cap>,
    pub abi: Version,
    pub cwd: String,
}
