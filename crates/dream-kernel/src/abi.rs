//! The syscall ABI: the one way the shell, its builtins and (later) apps
//! reach the system. The [`Host`] trait is its calls, [`VERSION`] its
//! version, and [`schemas`] the schema of each call in each version that
//! the kernel serves ([`SUPPORTED`]). The kernel implements it (see
//! [`crate::session`]); decision 0011 sets the rules
//! (`docs/decisions/0011-versioned-syscall-abi.md`).
//!
//! Every call goes through the kernel's dispatch, which checks the
//! calling process's capability for it ([`Schema::cap`]) first.

use serde::{Deserialize, Serialize};

use crate::sys::{self, Record, Spawn, SysError};
use crate::version::{Supported, Version};

/// The version of the syscall ABI that this kernel defines.
pub const VERSION: Version = Version::new(1, 2);

/// The first version of the syscall ABI with the stateful apps' calls
/// (`app({ init, update, view })`, F6-01): `app.state`, `app.save` and
/// `app.running`.
pub const PROCESS_SINCE: Version = Version::new(1, 2);

/// The versions of the syscall ABI that this kernel serves.
#[cfg(not(feature = "fixture-old-abi"))]
pub const SUPPORTED: Supported = Supported(&[VERSION]);
/// The versions of the syscall ABI that the test fixture `fixture-old-abi`
/// serves: only 1.0, older than the shell needs.
#[cfg(feature = "fixture-old-abi")]
pub const SUPPORTED: Supported = Supported(&[Version::new(1, 0)]);

/// The terminal size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Default for Size {
    fn default() -> Self {
        Size { cols: 80, rows: 24 }
    }
}

/// A moment, as the host clock records it: Unix time in milliseconds, and
/// the local offset from UTC in minutes at that moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Time {
    pub unix_ms: i64,
    pub offset_min: i32,
}

/// The kind of client a session runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Client {
    /// The web terminal (`/ws/terminal`).
    Browser,
    /// A command line client.
    Cli,
    /// An AI agent (MCP).
    Agent,
}

impl Client {
    const ALL: [Client; 3] = [Client::Browser, Client::Cli, Client::Agent];

    /// The name the greeting shows: `browser`, `cli` or `agent`.
    pub fn name(self) -> &'static str {
        match self {
            Client::Browser => "browser",
            Client::Cli => "cli",
            Client::Agent => "agent",
        }
    }

    /// The client with this [`Client::name`].
    pub fn from_name(name: &str) -> Option<Client> {
        Client::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// One session start: when, and from which client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    pub at: Time,
    pub client: Client,
}

/// What a filesystem entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsKind {
    File,
    Dir,
}

/// One entry of Dream's filesystem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsEntry {
    /// The last part of the path (`/` for the root).
    pub name: String,
    pub kind: FsKind,
    /// The bytes of a file's text. A folder is 0.
    pub size: u64,
    pub modified: Time,
}

/// Why a filesystem call failed. The shell turns it into a message that
/// names the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FsError {
    /// The path, or its folder, does not exist.
    NotFound,
    /// A part of the path is a file, not a folder.
    NotADir,
    /// The path is a folder, and the call needs a file.
    IsADir,
    /// The target already exists.
    Exists,
    /// A file would pass the size limit for one file, in bytes.
    FileTooBig(u64),
    /// The filesystem would pass its total size limit, in bytes.
    Full(u64),
    /// The filesystem would pass its limit on entries.
    TooManyEntries(usize),
    /// A path would nest deeper than this many folders.
    TooDeep(usize),
    /// A name would be longer than this many bytes.
    NameTooLong(usize),
    /// A path would be longer than this many bytes.
    PathTooLong(usize),
    /// Another session changed a path that a waiting line used, before the
    /// line could commit.
    Changed,
    /// The root and the top folders of the layout (`/home`, `/apps`,
    /// `/config`, `/tmp`) cannot be removed or moved.
    Protected,
    /// `/sys` and all below it are live views: nothing there can change.
    ReadOnly,
    /// A folder cannot move into itself.
    IntoItself,
    /// The calling process does not hold the capability for the call.
    Denied(Cap),
}

/// How a line that may have changed the filesystem ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnd {
    /// It ran: keep its changes.
    Commit,
    /// It failed: undo its changes, so it changes nothing.
    Rollback,
    /// It waits (`sleep`): undo its changes now, and keep them aside until
    /// [`Host::fs_resume`] says whether the line ended or was stopped. It
    /// commits when it ends, if nothing it used changed meanwhile.
    Park,
}

/// One Dream process.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub id: u64,
    /// The kind of process. A session is its client: `browser`.
    pub kind: Client,
    pub started: Time,
    /// Time since its last input, in milliseconds.
    pub idle_ms: u64,
}

/// An app's `main.ts`, as the kernel read it from `/apps`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSource {
    /// The app's name: its folder's name.
    pub name: String,
    /// Where `main.ts` is, as errors, `which` and `help` show it.
    pub path: String,
    /// The TypeScript text.
    pub text: String,
}

/// Can `name` be an app's name? A letter, then letters, digits, `-` and
/// `_`, as a builtin's name is, at most 64 bytes.
pub fn is_app_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.len() <= 64
}

/// The record of a stateful app (`app({ init, update, view })`, PRD §5):
/// whether it runs, and its state. The kernel keeps it in Dream's
/// filesystem, at `/apps/<name>/state.json`, so it commits with the line
/// that changed it, through the journal, and a restart, a kernel swap and
/// a supervisor upgrade find it as it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    /// `run <app>` starts it; `kill <app>` stops it, and its state stays.
    pub running: bool,
    /// When it last started.
    pub started: Time,
    /// When its state last changed, for its idle time.
    pub updated: Time,
    /// The state: a drsh value, in its tagged JSON form.
    pub state: serde_json::Value,
}

/// A stateful app that runs, as `ps` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningApp {
    /// Its process id in this run of the kernel.
    pub id: u64,
    pub name: String,
    pub started: Time,
    /// Time since its state last changed, in milliseconds.
    pub idle_ms: u64,
}

/// What a process reacts to: the messages the kernel delivers to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    /// A new session: print the greeting and the first prompt. `version` is
    /// the version, like `0.1.0`. `stamp` is the dev build's commit date and
    /// short hash, like `2026-12-04 a1b2c3d`, and `None` for a release build.
    Start {
        client: Client,
        version: String,
        stamp: Option<String>,
    },
    /// Keystrokes from the terminal, as the terminal sends them.
    Keys(String),
    /// The timer with this id, from [`Effect::Timer`], has fired.
    Timer(u64),
    /// A call from an agent (RPC). It runs like a line, with no echo and no
    /// prompt, and ends with one [`Effect::Reply`].
    Request(Request),
    /// A UI event on a running app's surface in the page (F6-02): it
    /// becomes a typed message to the app's `update`, with no echo and no
    /// prompt.
    Event(UiEvent),
}

/// What happened on a surface node (`surface/1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiEventKind {
    /// A `button` was pressed.
    Click,
    /// An `input`'s value was changed.
    Change,
    /// Enter was pressed in an `input`.
    Submit,
}

impl UiEventKind {
    /// The `type` of the message `update` gets: `click`, `change` or
    /// `submit`.
    pub fn name(self) -> &'static str {
        match self {
            UiEventKind::Click => "click",
            UiEventKind::Change => "change",
            UiEventKind::Submit => "submit",
        }
    }
}

/// A UI event from the page: the running app whose surface it came from,
/// the id of the node, what happened, and an input's value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiEvent {
    pub app: String,
    pub id: String,
    pub kind: UiEventKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// A surface to show in the pane beside the terminal (F6-02).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Surface {
    /// The running app it is the view of, shown in every page; `None` for
    /// a surface that a line gave, shown in its own session's page only.
    pub app: Option<String>,
    /// The tab's label.
    pub title: String,
    pub view: SurfaceView,
}

/// What a [`Surface`] shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceView {
    /// A `surface/1` tree that drsh validated, as JSON.
    Tree(serde_json::Value),
    /// The view, or the UI event, failed with this error.
    Failed { name: String, message: String },
    /// The app stopped: its tab closes.
    Closed,
}

/// A call from an agent over Dream's port. Each one runs as a line of the
/// session, through the same builtins and rules as a typed line: `shell.run`
/// is the line itself, and the others are `cat`, `save --force`, `ls`,
/// `rm` and `sys` on the path they name. A relative path starts at the
/// session's folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// `shell.run`: a line, as if typed and entered. It goes in the history.
    Run(String),
    /// `fs.read`: the text of a file.
    Read(String),
    /// `fs.write`: write the text to a file, and replace it if it exists.
    Write { path: String, text: String },
    /// `fs.list`: the entries of a folder, or of the session's folder.
    List(Option<String>),
    /// `fs.remove`: remove a file, or a folder and all in it if `recursive`.
    Remove { path: String, recursive: bool },
    /// `sys.info`: facts about the computer, as `sys` gives them.
    Info,
    /// `app.send`: send a message (plain JSON) to a running app's
    /// `update`, as `app send` does.
    AppSend { app: String, msg: serde_json::Value },
    /// `app.state`: the state of an app, as `app state` gives it.
    AppState(String),
}

/// The answer to a [`Request`].
pub type Reply = Result<Answer, Failure>;

/// What a request gave.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// The value as plain JSON (as `to json` writes it): `null` for
    /// nothing, and for a value that JSON has no form for (a float that is
    /// not finite).
    pub value: serde_json::Value,
    /// The output as the terminal shows it, without colors, with `\n`
    /// line breaks.
    pub text: String,
}

/// Why a request failed: a shell error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The error's name, like `drsh::fs::not_found`.
    pub name: String,
    /// The error's message, in one line.
    pub message: String,
    /// The error as the terminal shows it, without colors.
    pub text: String,
}

/// What a process asks the supervisor to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    /// Write this text (with ANSI escapes) to the terminal.
    Output(String),
    /// Send [`Input::Timer`] with `id` after `after_ms` milliseconds. A newer
    /// timer replaces an older one.
    Timer { id: u64, after_ms: u64 },
    /// The answer to the [`Input::Request`] that ran.
    Reply(Reply),
    /// Show, change or close a surface beside the terminal.
    Surface(Surface),
}

/// The syscalls, version [`VERSION`]. Every call is synchronous. A call
/// that the calling process holds no capability for fails with
/// [`FsError::Denied`], or an error that says so; a call that cannot fail
/// gives its empty value instead ([`Schema::denied`]).
///
/// `Engine` is the app engine that the supervisor lends the kernel (a host
/// call): the shell names the type it runs apps with.
pub trait Host {
    /// The app engine.
    type Engine: ?Sized;

    /// The current time (`clock.now`).
    fn now(&mut self) -> Time;
    /// The terminal size (`term.size`).
    fn term_size(&mut self) -> Size;
    /// The text of the shell config, `/config/shell.toml`, or `None` if there
    /// is no such file.
    fn shell_config(&mut self) -> Result<Option<String>, String>;
    /// The previous session start, or `None` on a fresh computer.
    fn last_login(&mut self) -> Result<Option<Login>, String>;
    /// Record this session start, for the next greeting.
    fn record_login(&mut self, login: &Login) -> Result<(), String>;
    /// How many apps are running.
    fn running_apps(&mut self) -> usize;

    /// The entry at `path` (`fs.stat`). Every path of a filesystem call is
    /// absolute and normal (`/home/notes`): the shell resolves `.`, `..`,
    /// `~` and relative paths first ([`crate::path::resolve`]).
    fn fs_stat(&mut self, path: &str) -> Result<FsEntry, FsError>;
    /// The entries of the folder at `path`, by name (`fs.list`).
    fn fs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError>;
    /// The text of the file at `path` (`fs.read`).
    fn fs_read(&mut self, path: &str) -> Result<String, FsError>;
    /// Make or replace the file at `path` (`fs.write`). Its folder must
    /// exist.
    fn fs_write(&mut self, path: &str, text: String) -> Result<(), FsError>;
    /// Make an empty file at `path`, or mark the entry there as changed now.
    fn fs_touch(&mut self, path: &str) -> Result<(), FsError>;
    /// Make one folder at `path` (`fs.mkdir`). Its parent must exist.
    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError>;
    /// Remove the file or the folder (and all in it) at `path`
    /// (`fs.remove`).
    fn fs_remove(&mut self, path: &str) -> Result<(), FsError>;
    /// Move the entry at `from` to `to`, which must not exist
    /// (`fs.move`).
    fn fs_move(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    /// Copy the entry at `from` (a folder with all in it) to `to`, which must
    /// not exist (`fs.copy`).
    fn fs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    /// The line that made the filesystem changes since the last call ended.
    /// See [`LineEnd`].
    fn fs_end(&mut self, end: LineEnd);
    /// A parked line ([`LineEnd::Park`]) ended: `keep` commits its changes,
    /// else they are dropped. The commit is all or nothing: it fails, and
    /// changes nothing, if another session changed a path the line used
    /// while it waited ([`FsError::Changed`]), or if a limit fails now.
    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError>;

    /// The Dream processes (`proc.list`): the open sessions.
    fn procs(&mut self) -> Vec<Proc>;
    /// The process id of this session.
    fn session_id(&mut self) -> u64;
    /// End the process `id` (`proc.kill`). `false` if there is none.
    fn kill(&mut self, id: u64) -> bool;
    /// How long this computer has run, in milliseconds.
    fn uptime_ms(&mut self) -> u64;
    /// Milliseconds since some fixed moment, on a monotonic clock: it never
    /// goes back, and a change of the wall clock (NTP, a time zone, the
    /// user) does not move it. The shell measures app time with it.
    fn monotonic_ms(&mut self) -> u64;

    /// The names of the installed apps, sorted: each folder of `/apps` that
    /// holds a `main.ts` and whose name is an app name. The shell leaves out
    /// a name that a builtin or a keyword has.
    fn app_names(&mut self) -> Vec<String>;
    /// The `main.ts` of the app `name`, or `None` if there is no such app.
    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String>;
    /// The engine that runs apps, if the supervisor lent one.
    fn app_engine(&self) -> Option<&Self::Engine>;

    /// The versions of the syscall ABI that the kernel serves: for each
    /// major, the newest minor (`abi.versions`, since 1.1).
    fn abi_versions(&mut self) -> Vec<Version>;
    /// Start an app process for a call of the app `spawn.name` in this
    /// session's update (`app.spawn`, since 1.1). It holds the
    /// capabilities the app declares, and its syscalls go through the
    /// kernel ([`crate::sys`]) until [`Host::app_exit`] ends it.
    fn app_spawn(&mut self, spawn: &Spawn) -> Result<u64, SysError>;
    /// End the app process `pid` of this session, and the apps it runs
    /// (`app.exit`, since 1.1).
    fn app_exit(&mut self, pid: u64);
    /// The audit log of the apps' syscalls, oldest first (`audit.list`,
    /// since 1.1).
    fn audit_list(&mut self) -> Vec<Record>;

    /// The record of the stateful app `name` (`app.state`, since 1.2), or
    /// `None` if it never ran; an error if its record is not one.
    fn app_state(&mut self, name: &str) -> Result<Option<AppState>, String>;
    /// Save the record of the stateful app `name` (`app.save`, since
    /// 1.2): it commits with the line. Its folder must exist.
    fn app_save(&mut self, name: &str, state: &AppState) -> Result<(), FsError>;
    /// The stateful apps that run, by id (`app.running`, since 1.2).
    fn app_running(&mut self) -> Vec<RunningApp>;
}

/// A capability: the right to make one group of syscalls. The kernel
/// checks the calling process's capabilities on every call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Cap {
    /// Read the clocks.
    Clock,
    /// Read the terminal.
    Terminal,
    /// Read and record session starts.
    Login,
    /// Read Dream's filesystem.
    FsRead,
    /// Change Dream's filesystem.
    FsWrite,
    /// See and end processes.
    Procs,
    /// Find, read and run apps.
    Apps,
    /// Read the audit log of the apps' syscalls.
    Audit,
}

impl Cap {
    /// Every capability.
    pub const ALL: [Cap; 8] = [
        Cap::Clock,
        Cap::Terminal,
        Cap::Login,
        Cap::FsRead,
        Cap::FsWrite,
        Cap::Procs,
        Cap::Apps,
        Cap::Audit,
    ];

    /// The capability's name, like `fs.write`.
    pub fn name(self) -> &'static str {
        match self {
            Cap::Clock => "clock",
            Cap::Terminal => "term",
            Cap::Login => "login",
            Cap::FsRead => "fs.read",
            Cap::FsWrite => "fs.write",
            Cap::Procs => "proc",
            Cap::Apps => "app",
            Cap::Audit => "audit",
        }
    }

    /// The capability with this [`Cap::name`].
    pub fn from_name(name: &str) -> Option<Cap> {
        Cap::ALL.into_iter().find(|c| c.name() == name)
    }

    const fn bit(self) -> u8 {
        match self {
            Cap::Clock => 1,
            Cap::Terminal => 1 << 1,
            Cap::Login => 1 << 2,
            Cap::FsRead => 1 << 3,
            Cap::FsWrite => 1 << 4,
            Cap::Procs => 1 << 5,
            Cap::Apps => 1 << 6,
            Cap::Audit => 1 << 7,
        }
    }
}

/// A set of capabilities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps(u8);

impl Caps {
    /// No capability.
    pub const NONE: Caps = Caps(0);

    /// A session's capabilities: all of them. A person, or the agent that
    /// acts for them, holds the whole computer (decision 0010).
    pub const SESSION: Caps = Caps::of(&Cap::ALL);

    /// The set of `caps`.
    pub const fn of(caps: &[Cap]) -> Caps {
        let mut bits = 0;
        let mut rest = caps;
        while let [cap, tail @ ..] = rest {
            bits |= cap.bit();
            rest = tail;
        }
        Caps(bits)
    }

    /// Does the set hold `cap`?
    pub fn has(self, cap: Cap) -> bool {
        self.0 & cap.bit() != 0
    }

    /// The capabilities in both sets.
    pub fn and(self, other: Caps) -> Caps {
        Caps(self.0 & other.0)
    }

    /// The capabilities in the set, in the order of [`Cap::ALL`].
    pub fn list(self) -> Vec<Cap> {
        Cap::ALL.into_iter().filter(|c| self.has(*c)).collect()
    }
}

/// One syscall: the identity the kernel's dispatch and the schemas use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Syscall {
    Now,
    TermSize,
    ShellConfig,
    LastLogin,
    RecordLogin,
    RunningApps,
    FsStat,
    FsList,
    FsRead,
    FsWrite,
    FsTouch,
    FsMkdir,
    FsRemove,
    FsMove,
    FsCopy,
    FsEnd,
    FsResume,
    Procs,
    SessionId,
    Kill,
    UptimeMs,
    MonotonicMs,
    AppNames,
    AppSource,
    AppEngine,
    AbiVersions,
    AppSpawn,
    AppExit,
    AuditList,
    AppState,
    AppSave,
    AppRunning,
}

impl Syscall {
    /// Every syscall, in the order of [`Host`].
    pub const ALL: [Syscall; 32] = [
        Syscall::Now,
        Syscall::TermSize,
        Syscall::ShellConfig,
        Syscall::LastLogin,
        Syscall::RecordLogin,
        Syscall::RunningApps,
        Syscall::FsStat,
        Syscall::FsList,
        Syscall::FsRead,
        Syscall::FsWrite,
        Syscall::FsTouch,
        Syscall::FsMkdir,
        Syscall::FsRemove,
        Syscall::FsMove,
        Syscall::FsCopy,
        Syscall::FsEnd,
        Syscall::FsResume,
        Syscall::Procs,
        Syscall::SessionId,
        Syscall::Kill,
        Syscall::UptimeMs,
        Syscall::MonotonicMs,
        Syscall::AppNames,
        Syscall::AppSource,
        Syscall::AppEngine,
        Syscall::AbiVersions,
        Syscall::AppSpawn,
        Syscall::AppExit,
        Syscall::AuditList,
        Syscall::AppState,
        Syscall::AppSave,
        Syscall::AppRunning,
    ];

    /// Its schema in `version`, if that version has it.
    pub fn schema(self, version: Version) -> Option<&'static Schema> {
        schemas(version)?
            .iter()
            .find(|s| s.call == self && s.since.major == version.major && s.since <= version)
    }
}

/// One argument or field of a schema: its name and its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub ty: &'static str,
}

/// The schema of one syscall in one ABI version (decision 0011): what it
/// takes and gives, the capability it needs, and what it gives a process
/// without that capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schema {
    pub call: Syscall,
    /// Its name, like `fs.read`.
    pub name: &'static str,
    /// The first version that has it.
    pub since: Version,
    /// The capability it needs; `None` if every process may make it.
    pub cap: Option<Cap>,
    pub params: &'static [Field],
    pub returns: &'static str,
    /// What a process without [`Schema::cap`] gets.
    pub denied: &'static str,
}

/// The schemas of the major of `version`, one per syscall in the order of
/// [`Syscall::ALL`], each with the version that added it
/// ([`Schema::since`]); `None` for a version this kernel does not serve.
pub fn schemas(version: Version) -> Option<&'static [Schema]> {
    SUPPORTED.serves(version).then_some(V1.as_slice())
}

const fn field(name: &'static str, ty: &'static str) -> Field {
    Field { name, ty }
}

const PATH: Field = field("path", "string: an absolute, normal path");
const FS_DENIED: &str = "Err(FsError::Denied)";
const V1_0: Version = Version::new(1, 0);

const fn schema(
    call: Syscall,
    name: &'static str,
    cap: Option<Cap>,
    params: &'static [Field],
    returns: &'static str,
    denied: &'static str,
) -> Schema {
    Schema {
        call,
        name,
        since: V1_0,
        cap,
        params,
        returns,
        denied,
    }
}

const fn since(mut schema: Schema, version: Version) -> Schema {
    schema.since = version;
    schema
}

const V1: [Schema; 32] = [
    schema(
        Syscall::Now,
        "clock.now",
        Some(Cap::Clock),
        &[],
        "Time {unix_ms: i64, offset_min: i32}",
        "Time {unix_ms: 0, offset_min: 0}",
    ),
    schema(
        Syscall::TermSize,
        "term.size",
        Some(Cap::Terminal),
        &[],
        "Size {cols: u16, rows: u16}",
        "Size {cols: 80, rows: 24}",
    ),
    schema(
        Syscall::ShellConfig,
        "shell.config",
        Some(Cap::FsRead),
        &[],
        "Result<Option<string>, string>",
        "Err(string)",
    ),
    schema(
        Syscall::LastLogin,
        "login.last",
        Some(Cap::Login),
        &[],
        "Result<Option<Login {at: Time, client: Client}>, string>",
        "Err(string)",
    ),
    schema(
        Syscall::RecordLogin,
        "login.record",
        Some(Cap::Login),
        &[field("login", "Login {at: Time, client: Client}")],
        "Result<(), string>",
        "Err(string)",
    ),
    schema(
        Syscall::RunningApps,
        "proc.running_apps",
        Some(Cap::Procs),
        &[],
        "usize",
        "0",
    ),
    schema(
        Syscall::FsStat,
        "fs.stat",
        Some(Cap::FsRead),
        &[PATH],
        "Result<FsEntry {name, kind, size, modified}, FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsList,
        "fs.list",
        Some(Cap::FsRead),
        &[PATH],
        "Result<list<FsEntry>, FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsRead,
        "fs.read",
        Some(Cap::FsRead),
        &[PATH],
        "Result<string, FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsWrite,
        "fs.write",
        Some(Cap::FsWrite),
        &[PATH, field("text", "string")],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsTouch,
        "fs.touch",
        Some(Cap::FsWrite),
        &[PATH],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsMkdir,
        "fs.mkdir",
        Some(Cap::FsWrite),
        &[PATH],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsRemove,
        "fs.remove",
        Some(Cap::FsWrite),
        &[PATH],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsMove,
        "fs.move",
        Some(Cap::FsWrite),
        &[field("from", PATH.ty), field("to", PATH.ty)],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsCopy,
        "fs.copy",
        Some(Cap::FsWrite),
        &[field("from", PATH.ty), field("to", PATH.ty)],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::FsEnd,
        "fs.end",
        None,
        &[field("end", "LineEnd: commit | rollback | park")],
        "()",
        "()",
    ),
    schema(
        Syscall::FsResume,
        "fs.resume",
        Some(Cap::FsWrite),
        &[field("keep", "bool")],
        "Result<(), FsError>",
        FS_DENIED,
    ),
    schema(
        Syscall::Procs,
        "proc.list",
        Some(Cap::Procs),
        &[],
        "list<Proc {id: u64, kind: Client, started: Time, idle_ms: u64}>",
        "[]",
    ),
    schema(
        Syscall::SessionId,
        "proc.self",
        None,
        &[],
        "u64",
        "the caller's id",
    ),
    schema(
        Syscall::Kill,
        "proc.kill",
        Some(Cap::Procs),
        &[field("id", "u64")],
        "bool",
        "false",
    ),
    schema(
        Syscall::UptimeMs,
        "clock.uptime",
        Some(Cap::Clock),
        &[],
        "u64: milliseconds",
        "0",
    ),
    schema(
        Syscall::MonotonicMs,
        "clock.monotonic",
        Some(Cap::Clock),
        &[],
        "u64: milliseconds",
        "0",
    ),
    schema(
        Syscall::AppNames,
        "app.names",
        Some(Cap::Apps),
        &[],
        "list<string>, sorted",
        "[]",
    ),
    schema(
        Syscall::AppSource,
        "app.source",
        Some(Cap::Apps),
        &[field("name", "string")],
        "Result<Option<AppSource {name, path, text}>, string>",
        "Err(string)",
    ),
    schema(
        Syscall::AppEngine,
        "app.engine",
        Some(Cap::Apps),
        &[],
        "Option<Engine>",
        "None",
    ),
    since(
        schema(
            Syscall::AbiVersions,
            "abi.versions",
            None,
            &[],
            "list<Version {major, minor}>",
            "the versions",
        ),
        sys::SINCE,
    ),
    since(
        schema(
            Syscall::AppSpawn,
            "app.spawn",
            Some(Cap::Apps),
            &[field("spawn", "Spawn {name, caps, abi, cwd}")],
            "Result<u64, SysError>",
            "Err(SysError {code: denied})",
        ),
        sys::SINCE,
    ),
    since(
        schema(
            Syscall::AppExit,
            "app.exit",
            None,
            &[field("pid", "u64")],
            "()",
            "()",
        ),
        sys::SINCE,
    ),
    since(
        schema(
            Syscall::AuditList,
            "audit.list",
            Some(Cap::Audit),
            &[],
            "list<Record {at, session, pid, app, call, subject, result}>",
            "[]",
        ),
        sys::SINCE,
    ),
    since(
        schema(
            Syscall::AppState,
            "app.state",
            Some(Cap::Apps),
            &[field("name", "string")],
            "Result<Option<AppState {running, started, updated, state}>, string>",
            "Err(string)",
        ),
        PROCESS_SINCE,
    ),
    since(
        schema(
            Syscall::AppSave,
            "app.save",
            Some(Cap::Apps),
            &[
                field("name", "string"),
                field("state", "AppState {running, started, updated, state}"),
            ],
            "Result<(), FsError>",
            FS_DENIED,
        ),
        PROCESS_SINCE,
    ),
    since(
        schema(
            Syscall::AppRunning,
            "app.running",
            Some(Cap::Apps),
            &[],
            "list<RunningApp {id, name, started, idle_ms}>, by id",
            "[]",
        ),
        PROCESS_SINCE,
    ),
];

const fn same(a: Syscall, b: Syscall) -> bool {
    a as u8 == b as u8
}

const fn complete(table: &[Schema]) -> bool {
    let (mut schemas, mut calls) = (table, Syscall::ALL.as_slice());
    loop {
        match (schemas, calls) {
            ([], []) => return true,
            ([schema, more_schemas @ ..], [call, more_calls @ ..]) if same(schema.call, *call) => {
                schemas = more_schemas;
                calls = more_calls;
            }
            _ => return false,
        }
    }
}

const _: () = assert!(
    complete(&V1),
    "ABI 1 needs one schema per syscall, in the order of Syscall::ALL"
);
