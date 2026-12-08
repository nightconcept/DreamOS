//! drsh, the Dream shell.
//!
//! This crate is pure: it has no host I/O. The `dream` crate owns the
//! network, the disk, SQLite and the clock, and lends them to the shell
//! through the [`Host`] trait (the `sys` primitives).
//!
//! The shell is one state machine:
//!
//! ```text
//! Drsh::init() -> State
//! Drsh::update(state, Input, &mut dyn Host) -> (State, Vec<Effect>)
//! ```
//!
//! The `dream` crate feeds it [`Input`]s (session start, keystrokes, timers,
//! agents' requests) and carries out the [`Effect`]s (terminal output,
//! timers, replies).

mod app;
mod builtins;
mod clock;
mod commands;
mod config;
mod convert;
mod editor;
mod error;
mod eval;
mod filters;
mod keys;
mod lexer;
mod parser;
mod path;
mod prompt;
mod render;
mod sysfs;
mod text;
pub mod theme;
mod tool;
mod value;

use std::collections::BTreeMap;
use std::fmt::Write as _;

pub use app::{
    AppError, AppInfo, AppSource, Engine, Env, Limits, Loaded, MAX_INPUT, MAX_SOURCE, Param,
    ParamType, Place, check_default, is_app_name,
};
use config::ShellConfig;
use editor::{Editor, History};
pub use editor::{MAX_HISTORY, MAX_HISTORY_BYTES};
use keys::Key;
use theme::Role;
pub use value::Value;

/// The terminal size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub unix_ms: i64,
    pub offset_min: i32,
}

/// The kind of client a session runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Login {
    pub at: Time,
    pub client: Client,
}

/// The `sys` primitives that the `dream` crate gives the shell. Every call is
/// synchronous.
pub trait Host {
    /// The current time (`sys.clock.now()`).
    fn now(&mut self) -> Time;
    /// The terminal size (`sys.term.size()`).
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

    // `sys.fs`: Dream's own filesystem, never the host's. Every path is
    // absolute and normal (`/home/notes`): drsh resolves `.`, `..`, `~` and
    // relative paths first (see `path.rs`).

    /// The entry at `path` (`sys.fs.stat`).
    fn fs_stat(&mut self, path: &str) -> Result<FsEntry, FsError>;
    /// The entries of the folder at `path`, by name (`sys.fs.list`).
    fn fs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError>;
    /// The text of the file at `path` (`sys.fs.read`).
    fn fs_read(&mut self, path: &str) -> Result<String, FsError>;
    /// Make or replace the file at `path` (`sys.fs.write`). Its folder must
    /// exist.
    fn fs_write(&mut self, path: &str, text: String) -> Result<(), FsError>;
    /// Make an empty file at `path`, or mark the entry there as changed now.
    fn fs_touch(&mut self, path: &str) -> Result<(), FsError>;
    /// Make one folder at `path` (`sys.fs.mkdir`). Its parent must exist.
    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError>;
    /// Remove the file or the folder (and all in it) at `path`
    /// (`sys.fs.remove`).
    fn fs_remove(&mut self, path: &str) -> Result<(), FsError>;
    /// Move the entry at `from` to `to`, which must not exist
    /// (`sys.fs.move`).
    fn fs_move(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    /// Copy the entry at `from` (a folder with all in it) to `to`, which must
    /// not exist (`sys.fs.copy`).
    fn fs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    /// The line that made the filesystem changes since the last call ended.
    /// See [`LineEnd`].
    fn fs_end(&mut self, end: LineEnd);
    /// A parked line ([`LineEnd::Park`]) ended: `keep` commits its changes,
    /// else they are dropped. The commit is all or nothing: it fails, and
    /// changes nothing, if another session changed a path the line used
    /// while it waited ([`FsError::Changed`]), or if a limit fails now.
    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError>;

    /// The Dream processes (`sys.proc.list`). For now these are the open
    /// sessions.
    fn procs(&mut self) -> Vec<Proc>;
    /// The process id of this session.
    fn session_id(&mut self) -> u64;
    /// End the process `id` (`sys.proc.kill`). `false` if there is none.
    fn kill(&mut self, id: u64) -> bool;
    /// How long this computer has run, in milliseconds.
    fn uptime_ms(&mut self) -> u64;
    /// Milliseconds since some fixed moment, on a monotonic clock: it never
    /// goes back, and a change of the wall clock (NTP, a time zone, the
    /// user) does not move it. drsh measures app time with it.
    fn monotonic_ms(&mut self) -> u64;

    // Apps (see `app.rs`).

    /// The names of the installed apps, sorted: each folder of the apps
    /// folder that holds a `main.ts` and whose name is an app name
    /// ([`is_app_name`]). drsh leaves out a name that a builtin or a
    /// keyword has.
    fn app_names(&mut self) -> Vec<String>;
    /// The `main.ts` of the app `name`, or `None` if there is no such app.
    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String>;
    /// The engine that runs apps, if this host has one.
    fn app_engine(&self) -> Option<&dyn Engine>;
}

/// What a filesystem entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsKind {
    File,
    Dir,
}

/// One entry of Dream's filesystem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsEntry {
    /// The last part of the path (`/` for the root).
    pub name: String,
    pub kind: FsKind,
    /// The bytes of a file's text. A folder is 0.
    pub size: u64,
    pub modified: Time,
}

/// Why a filesystem primitive failed. drsh turns it into a message that
/// names the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    /// The path, or its folder, does not exist.
    NotFound,
    /// A part of the path is a file, not a folder.
    NotADir,
    /// The path is a folder, and the primitive needs a file.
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
}

/// How a line that may have changed the filesystem ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub id: u64,
    /// The kind of process. A session is its client: `browser`.
    pub kind: Client,
    pub started: Time,
    /// Time since its last input, in milliseconds.
    pub idle_ms: u64,
}

/// What the shell reacts to.
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

/// A call from an agent over Dream's port. Each one runs as a line of the
/// session, through the same builtins and rules as a typed line: `shell.run`
/// is the line itself, and the others are `cat`, `save --force`, `ls`,
/// `rm` and `sys` on the path they name. A relative path starts at the
/// session's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

impl Request {
    /// Why the shell refuses this call before it runs: a `shell.run` line
    /// that typed keys could not make. Such a line is longer than the line
    /// limit, or holds a control character (typed keys never put one in a
    /// line: an escape sequence is a key, and other control characters are
    /// dropped). A refused call changes nothing: the host does not journal
    /// it, and its line does not enter the history.
    pub fn refusal(&self) -> Option<Failure> {
        let Request::Run(line) = self else {
            return None;
        };
        let error = untypable(line)?;
        Some(Failure {
            name: error.name().to_owned(),
            message: error.message().to_owned(),
            text: render::plain(&error.render("", Size::default().cols)),
        })
    }
}

fn untypable(line: &str) -> Option<error::Error> {
    if line.len() > eval::MAX_INPUT {
        return Some(eval::line_too_long());
    }
    let (at, c) = line.char_indices().find(|(_, c)| c.is_control())?;
    Some(error::Error::whole(
        error::name::CONTROL_CHARACTER,
        format!(
            "the line has a control character (U+{:04X}) at byte {at}; a typed line cannot hold one",
            u32::from(c)
        ),
    ))
}

/// The answer to a [`Request`].
pub type Reply = Result<Answer, Failure>;

/// What a request gave.
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The error's name, like `drsh::fs::not_found`.
    pub name: String,
    /// The error's message, in one line.
    pub message: String,
    /// The error as the terminal shows it, without colors.
    pub text: String,
}

/// What the shell asks the host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Write this text (with ANSI escapes) to the terminal.
    Output(String),
    /// Send [`Input::Timer`] with `id` after `after_ms` milliseconds. A newer
    /// timer replaces an older one.
    Timer { id: u64, after_ms: u64 },
    /// The answer to the [`Input::Request`] that ran.
    Reply(Reply),
}

/// The state of one shell session.
#[derive(Clone, Debug, Default)]
pub struct State {
    config: ShellConfig,
    editor: Editor,
    history: History,
    /// How the last line ended.
    last: Outcome,
    /// The line that runs now, if any.
    running: Option<Running>,
    next_timer: u64,
    /// The current folder in Dream's filesystem.
    cwd: String,
    /// The terminal title last set.
    title: String,
    /// The session variables, from `let`, and the steps each one takes.
    vars: eval::Vars,
    var_steps: BTreeMap<String, u64>,
    /// The version, like `0.1.0`, and the dev build's stamp, from the start.
    version: String,
    stamp: Option<String>,
    /// Keys typed while a line waits (`sleep`): they run when it ends, as
    /// keys typed during an app call do. A Ctrl-C that stops the line drops
    /// them, as a terminal drops its type-ahead on Ctrl-C.
    typed: Vec<Key>,
}

/// The most keys kept while a line waits ([`State::typed`]): as many as
/// the longest line has bytes. Keys past it are dropped.
const MAX_TYPED: usize = eval::MAX_INPUT;

#[derive(Clone, Copy, Debug, Default)]
struct Outcome {
    failed: bool,
    took_ms: Option<u64>,
}

#[derive(Clone, Debug)]
struct Running {
    timer: u64,
    started: Time,
    /// Cells the submitted line takes, from its `❯` to its last character. The
    /// rows up to the `❯` come from this and the width at the repaint, so a
    /// resize while the line waits does not move the repaint.
    cells: usize,
    /// The line ended exactly in the last column, so the editor moved to the
    /// start of a new row before the break. That row is not part of the
    /// wrapped line, so it stays one row at any width.
    exact_fit: bool,
    /// The line's output and its `let` binding, kept until the wait ends.
    done: eval::Success,
    request: bool,
}

const BUSY: &str = "the session is still running a line; send the request when it ends";

fn answer(done: &eval::Success) -> Answer {
    let value = convert::to_json(&done.value, false, commands::TEXT_CAP)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    Answer {
        value,
        text: render::plain(&done.output),
    }
}

const READ_LINE: &str = "let file = cat $path";

fn file_answer(done: eval::Success) -> Result<Answer, error::Error> {
    let file = done
        .bind
        .into_iter()
        .find_map(|(_, value, _)| match value {
            Value::String(text) => Some(text),
            _ => None,
        })
        .unwrap_or_default();
    if file.len() > eval::MAX_OUTPUT {
        return Err(eval::output_too_big());
    }
    let mut text = render::plain(&render::terminal_safe(&file));
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(Answer {
        value: serde_json::Value::String(file),
        text,
    })
}

fn failure(error: &error::Error, line: &str, host: &mut dyn Host) -> Failure {
    let cols = host.term_size().cols;
    Failure {
        name: error.name().to_owned(),
        message: error.message().to_owned(),
        text: render::plain(&error.render(line, cols)),
    }
}

/// Clear the screen and the scrollback, and put the cursor at the top.
const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

/// The shell.
pub struct Drsh;

impl Drsh {
    /// A session before it starts.
    pub fn init() -> State {
        State {
            cwd: path::HOME.to_owned(),
            ..State::default()
        }
    }

    /// A new session, at home, with the shared history of all sessions
    /// (oldest first), as a new Nushell starts with its history file.
    pub fn with_history(history: Vec<String>) -> State {
        State {
            history: History::from_lines(history),
            ..Drsh::init()
        }
    }

    /// A session that goes on from a saved one: the shared history (oldest
    /// first) and its current folder. Session variables are not saved, as
    /// in Nushell, so it starts with none.
    pub fn resume(history: Vec<String>, cwd: String) -> State {
        State {
            history: History::from_lines(history),
            cwd,
            ..State::default()
        }
    }

    /// Apply one input, and return the next state and the effects.
    pub fn update(mut state: State, input: Input, host: &mut dyn Host) -> (State, Vec<Effect>) {
        let mut out = Out::default();
        match input {
            Input::Start {
                client,
                version,
                stamp,
            } => state.start(client, &version, stamp.as_deref(), host, &mut out),
            Input::Keys(text) => state.keys(&text, host, &mut out),
            Input::Timer(id) => state.timer(id, host, &mut out),
            Input::Request(request) => state.request(request, host, &mut out),
        }
        (state, out.into_effects())
    }
}

/// Collects effects during one update.
#[derive(Default)]
struct Out {
    text: String,
    timer: Option<(u64, u64)>,
    reply: Option<Reply>,
}

impl Out {
    fn into_effects(self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if !self.text.is_empty() {
            effects.push(Effect::Output(self.text));
        }
        if let Some((id, after_ms)) = self.timer {
            effects.push(Effect::Timer { id, after_ms });
        }
        if let Some(reply) = self.reply {
            effects.push(Effect::Reply(reply));
        }
        effects
    }
}

impl State {
    /// The session's history, oldest first: the shared history it started
    /// with, then its own lines (see [`State::history_count`]).
    pub fn history(&self) -> &[String] {
        self.history.lines()
    }

    /// How many lines the history ever had, dropped ones too. The host
    /// saves the newest `history_count() - n` lines after it saved at `n`.
    pub fn history_count(&self) -> u64 {
        self.history.count()
    }

    /// The current folder in Dream's filesystem: what the host saves.
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    fn start(
        &mut self,
        client: Client,
        version: &str,
        stamp: Option<&str>,
        host: &mut dyn Host,
        out: &mut Out,
    ) {
        self.version = version.to_owned();
        self.stamp = stamp.map(str::to_owned);
        let now = host.now();
        let mut warnings = Vec::new();
        match host.shell_config() {
            Ok(Some(text)) => match ShellConfig::parse(&text) {
                Ok(config) => self.config = config,
                Err(e) => warnings.push(format!("/config/shell.toml: {e}")),
            },
            Ok(None) => {}
            Err(e) => warnings.push(format!("cannot read /config/shell.toml: {e}")),
        }
        let last = host.last_login().unwrap_or_else(|e| {
            warnings.push(format!("cannot read the last login: {e}"));
            None
        });
        if let Err(e) = host.record_login(&Login { at: now, client }) {
            warnings.push(format!("cannot record this login: {e}"));
        }
        // An app may not take a builtin's name or a keyword: such an app
        // does not load.
        for name in host.app_names() {
            if app::is_taken_name(&name)
                && let Ok(Some(source)) = host.app_source(&name)
            {
                warnings.push(app::taken_name_message(&name, &source.path));
            }
        }
        for warning in &warnings {
            let _ = write!(
                out.text,
                "{} {warning}\r\n",
                Role::WarningTitle.paint("warning:")
            );
        }
        let greeted = self.config.greeting;
        if greeted {
            out.text.push_str(&prompt::greeting(version, stamp, last));
        }
        self.prompt(host, out, greeted);
    }

    fn keys(&mut self, text: &str, host: &mut dyn Host, out: &mut Out) {
        self.feed(keys::parse(text), host, out);
    }

    /// Edit with `keys`, in order. While a line waits, Ctrl-C stops it and
    /// drops the keys typed before it; other keys wait in
    /// [`State::typed`].
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn feed(&mut self, keys: Vec<Key>, host: &mut dyn Host, out: &mut Out) {
        let mut i = 0;
        while i < keys.len() {
            let key = keys[i];
            i += 1;
            if self.running.is_some() {
                if key == Key::CtrlC {
                    self.typed.clear();
                    self.interrupt(host, out);
                } else if self.typed.len() < MAX_TYPED {
                    self.typed.push(key);
                }
                continue;
            }
            if key == Key::Enter {
                // A Ctrl-C after this Enter in the same message (a paste)
                // came while the line ran: it stops the line's app calls.
                // When it did, it is used up, with the keys before it, as
                // when the user presses Ctrl-C during an app call.
                let ctrl_c = keys[i..].iter().position(|k| *k == Key::CtrlC);
                if self.enter(host, out, ctrl_c.is_some())
                    && let Some(at) = ctrl_c
                {
                    i += at + 1;
                }
                continue;
            }
            self.edit(key, host, out);
        }
        if self.running.is_none() {
            let cols = host.term_size().cols;
            out.text.push_str(&self.editor.flush(self.symbol(), cols));
        }
    }

    fn edit(&mut self, key: Key, host: &mut dyn Host, out: &mut Out) {
        let cols = host.term_size().cols;
        match key {
            Key::Char(c) => self.editor.insert(c),
            Key::Backspace => self.editor.backspace(),
            Key::Delete => self.editor.delete(),
            Key::Left => self.editor.left(),
            Key::Right => self.editor.right(),
            Key::Home => self.editor.home(),
            Key::End => self.editor.end(),
            Key::Up => {
                if let Some(line) = self.history.up(&self.editor.text()) {
                    self.editor.set(&line);
                }
            }
            Key::Down => {
                if let Some(line) = self.history.down() {
                    self.editor.set(&line);
                }
            }
            Key::CtrlC => {
                self.editor.end();
                out.text
                    .push_str(&self.editor.flush_full(self.symbol(), cols));
                let _ = write!(out.text, "{}\r\n", Role::Muted.paint("^C"));
                self.editor = Editor::default();
                self.history.reset();
                self.prompt(host, out, true);
            }
            Key::CtrlL => {
                out.text.push_str(CLEAR);
                self.editor.forget_position();
                self.info_line(host, out);
                out.text
                    .push_str(&self.editor.flush_full(self.symbol(), cols));
            }
            Key::Enter => {
                self.enter(host, out, false);
            }
        }
    }

    /// Run the submitted line.
    ///
    /// The submitted line's `❯` is never left in the accent color. A line that
    /// finishes at once is drawn in its status color (green or red) and no
    /// accent shows. A line that waits is drawn in the accent color while it
    /// runs. When it ends, `restore_symbol` repaints that one cell in the
    /// status color. A waiting line writes no output, so its prompt row is
    /// the rows of its text above the cursor, counted at the width then.
    ///
    /// `interrupted`: Ctrl-C came while it ran (see [`eval::Ctx`]). `true`
    /// if that stopped one of its app calls.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn enter(&mut self, host: &mut dyn Host, out: &mut Out, interrupted: bool) -> bool {
        let cols = host.term_size().cols;
        let line = self.editor.text();
        self.editor.end();
        let started = host.now();
        self.history.push(&line);
        let outcome = eval::run(
            &line,
            eval::Ctx {
                vars: &self.vars,
                var_steps: &self.var_steps,
                cols,
                cwd: &self.cwd,
                history: self.history.lines(),
                version: &self.version,
                stamp: self.stamp.as_deref(),
                host,
                interrupted,
            },
        );
        let stopped =
            interrupted && matches!(&outcome, Err(e) if e.name() == app::INTERRUPTED_NAME);
        // The line's filesystem changes: kept, undone, or (while the line
        // waits) set aside until it ends.
        host.fs_end(match &outcome {
            Ok(done) if done.wait_ms > 0 => LineEnd::Park,
            Ok(_) => LineEnd::Commit,
            Err(_) => LineEnd::Rollback,
        });
        let role = match &outcome {
            Ok(done) if done.wait_ms > 0 => Role::PromptRunning,
            Ok(_) => Role::PromptOk,
            Err(_) => Role::PromptError,
        };
        // A line that moved to another folder sets the title first (it
        // moves no cursor), so the line's output and its gap stay together.
        if let Ok(done) = &outcome
            && done.wait_ms == 0
            && let Some(cwd) = &done.cwd
        {
            self.set_title(cwd, out);
        }
        out.text.push_str(&self.editor.flush_full(role, cols));
        // The cursor is on the last row of the line; the break goes one lower.
        let cells = self.editor.cells();
        let exact_fit = cells.is_multiple_of(usize::from(cols.max(1)));
        out.text.push_str("\r\n");
        self.editor = Editor::default();
        match outcome {
            Ok(done) if done.wait_ms > 0 => {
                self.next_timer += 1;
                out.timer = Some((self.next_timer, done.wait_ms));
                self.running = Some(Running {
                    timer: self.next_timer,
                    started,
                    cells,
                    exact_fit,
                    done,
                    request: false,
                });
            }
            Ok(done) => {
                let cleared = self.complete(done, out);
                self.finish(false, started, host, out, !cleared);
            }
            Err(error) => {
                out.text.push_str(&error.render(&line, cols));
                self.finish(true, started, host, out, true);
            }
        }
        stopped
    }

    /// A line ran to its end: print its output, and keep its binding and
    /// its folder. `true` if it cleared the screen.
    fn complete(&mut self, done: eval::Success, out: &mut Out) -> bool {
        if done.clear {
            out.text.push_str(CLEAR);
            self.editor.forget_position();
        }
        out.text.push_str(&done.output);
        for (name, value, steps) in done.bind {
            self.vars.insert(name.clone(), value);
            self.var_steps.insert(name, steps);
        }
        if let Some(cwd) = done.cwd {
            self.cwd = cwd;
        }
        done.clear
    }

    fn request(&mut self, request: Request, host: &mut dyn Host, out: &mut Out) {
        if self.running.is_some() {
            let busy = error::Error::whole(error::name::BUSY, BUSY);
            out.reply = Some(Err(failure(&busy, "", host)));
            return;
        }
        let (line, vars) = match request {
            Request::Run(line) => return self.run_request(line, host, out),
            Request::Read(path) => (READ_LINE, vec![("path", path)]),
            Request::Write { path, text } => (
                "$text | save --force $path",
                vec![("path", path), ("text", text)],
            ),
            Request::List(None) => ("ls", Vec::new()),
            Request::List(Some(path)) => ("ls $path", vec![("path", path)]),
            Request::Remove {
                path,
                recursive: false,
            } => ("rm $path", vec![("path", path)]),
            Request::Remove {
                path,
                recursive: true,
            } => ("rm --recursive $path", vec![("path", path)]),
            Request::Info => ("sys", Vec::new()),
        };
        let vars: eval::Vars = vars
            .into_iter()
            .map(|(name, text)| (name.to_owned(), Value::String(text)))
            .collect();
        let cols = host.term_size().cols;
        let outcome = eval::run(
            line,
            eval::Ctx {
                vars: &vars,
                var_steps: &BTreeMap::new(),
                cols,
                cwd: &self.cwd,
                history: self.history.lines(),
                version: &self.version,
                stamp: self.stamp.as_deref(),
                host,
                interrupted: false,
            },
        );
        host.fs_end(match &outcome {
            Ok(_) => LineEnd::Commit,
            Err(_) => LineEnd::Rollback,
        });
        out.reply = Some(match outcome {
            Ok(done) if line == READ_LINE => file_answer(done).map_err(|e| failure(&e, line, host)),
            Ok(done) => Ok(answer(&done)),
            Err(e) => Err(failure(&e, line, host)),
        });
    }

    fn run_request(&mut self, line: String, host: &mut dyn Host, out: &mut Out) {
        if let Some(error) = untypable(&line) {
            out.reply = Some(Err(failure(&error, "", host)));
            return;
        }
        let cols = host.term_size().cols;
        let started = host.now();
        self.history.push(&line);
        let outcome = eval::run(
            &line,
            eval::Ctx {
                vars: &self.vars,
                var_steps: &self.var_steps,
                cols,
                cwd: &self.cwd,
                history: self.history.lines(),
                version: &self.version,
                stamp: self.stamp.as_deref(),
                host,
                interrupted: false,
            },
        );
        host.fs_end(match &outcome {
            Ok(done) if done.wait_ms > 0 => LineEnd::Park,
            Ok(_) => LineEnd::Commit,
            Err(_) => LineEnd::Rollback,
        });
        match outcome {
            Ok(done) if done.wait_ms > 0 => {
                self.next_timer = self.next_timer.saturating_add(1);
                out.timer = Some((self.next_timer, done.wait_ms));
                self.running = Some(Running {
                    timer: self.next_timer,
                    started,
                    cells: 0,
                    exact_fit: false,
                    done,
                    request: true,
                });
            }
            Ok(done) => out.reply = Some(Ok(self.settle(done))),
            Err(e) => out.reply = Some(Err(failure(&e, &line, host))),
        }
    }

    fn settle(&mut self, done: eval::Success) -> Answer {
        let answer = answer(&done);
        for (name, value, steps) in done.bind {
            self.vars.insert(name.clone(), value);
            self.var_steps.insert(name, steps);
        }
        if let Some(cwd) = done.cwd {
            self.cwd = cwd;
        }
        answer
    }

    /// Repaint the `❯` of a line that was running, now that it has ended.
    /// Call it before anything else is written, while the cursor is still
    /// one row below the line's last row. It saves and restores the cursor.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn restore_symbol(running: &Running, failed: bool, host: &mut dyn Host, out: &mut Out) {
        // The cursor is one row below the line's last row. A resize while the
        // line waited reflowed the wrapped line, so count its rows at the
        // width now: `ceil(cells / cols)`. A line that ended exactly in the
        // last column when it was entered has one more row, an empty one
        // that does not reflow. If the `❯` row has scrolled off the screen,
        // there is nothing to repaint.
        let size = host.term_size();
        let up = running.cells.div_ceil(usize::from(size.cols.max(1))).max(1)
            + usize::from(running.exact_fit);
        if up >= usize::from(size.rows.max(1)) {
            return;
        }
        let role = if failed {
            Role::PromptError
        } else {
            Role::PromptOk
        };
        let _ = write!(
            out.text,
            "\x1b7\x1b[{}A\r{}\x1b8",
            up,
            role.paint(editor::SYMBOL)
        );
    }

    fn timer(&mut self, id: u64, host: &mut dyn Host, out: &mut Out) {
        // A timer for a line that Ctrl-C already ended does nothing.
        if let Some(running) = self.running.take_if(|r| r.timer == id) {
            if running.request {
                out.reply = Some(match host.fs_resume(true) {
                    Ok(()) => Ok(self.settle(running.done)),
                    Err(e) => Err(failure(&commands::resume_error(e), "", host)),
                });
                return;
            }
            // The line commits now. If it cannot, it fails: its output and
            // binding are dropped, and it changes nothing.
            if let Err(e) = host.fs_resume(true) {
                Self::restore_symbol(&running, true, host, out);
                let cols = host.term_size().cols;
                out.text
                    .push_str(&commands::resume_error(e).render("", cols));
                self.finish(true, running.started, host, out, true);
                self.replay_typed(host, out);
                return;
            }
            Self::restore_symbol(&running, false, host, out);
            let cleared = self.complete(running.done, out);
            self.finish(false, running.started, host, out, !cleared);
            self.replay_typed(host, out);
        }
    }

    /// Run the keys typed while the line waited, now that it has ended.
    fn replay_typed(&mut self, host: &mut dyn Host, out: &mut Out) {
        let typed = std::mem::take(&mut self.typed);
        if !typed.is_empty() {
            self.feed(typed, host, out);
        }
    }

    fn interrupt(&mut self, host: &mut dyn Host, out: &mut Out) {
        // The line's output and binding are dropped: it changes nothing.
        if let Some(running) = self.running.take() {
            // Dropping changes cannot fail.
            let _ = host.fs_resume(false);
            Self::restore_symbol(&running, true, host, out);
            let _ = write!(out.text, "{}\r\n", Role::Muted.paint("^C"));
            self.finish(true, running.started, host, out, true);
        }
    }

    /// A line ended: record how, and show the next prompt, after a blank
    /// line if `blank`.
    fn finish(
        &mut self,
        failed: bool,
        started: Time,
        host: &mut dyn Host,
        out: &mut Out,
        blank: bool,
    ) {
        let took = host.now().unix_ms.saturating_sub(started.unix_ms);
        self.last = Outcome {
            failed,
            took_ms: Some(u64::try_from(took).unwrap_or(0)),
        };
        self.prompt(host, out, blank);
    }

    /// The color of `❯`.
    fn symbol(&self) -> Role {
        if self.running.is_some() {
            Role::PromptRunning
        } else if self.last.failed {
            Role::PromptError
        } else {
            Role::PromptOk
        }
    }

    /// Print the two-line prompt on a new line. `blank` puts an empty line
    /// before it, to set it apart from the output above.
    fn prompt(&mut self, host: &mut dyn Host, out: &mut Out, blank: bool) {
        let cwd = self.cwd.clone();
        self.set_title(&cwd, out);
        if blank {
            out.text.push_str("\r\n");
        }
        self.info_line(host, out);
        self.editor.forget_position();
        let cols = host.term_size().cols;
        out.text
            .push_str(&self.editor.flush_full(self.symbol(), cols));
    }

    /// Set the terminal title (OSC 2) to `dream — <folder>` when it changes.
    fn set_title(&mut self, cwd: &str, out: &mut Out) {
        let title = format!("dream — {}", prompt::short_folder(cwd));
        if title != self.title {
            let _ = write!(out.text, "\x1b]2;{title}\x07");
            self.title = title;
        }
    }

    fn info_line(&mut self, host: &mut dyn Host, out: &mut Out) {
        let info = prompt::Info {
            cwd: &self.cwd,
            apps: host.running_apps(),
            took_ms: self.last.took_ms,
            now: host.now(),
            cols: host.term_size().cols,
        };
        if let Some(line) = prompt::info_line(&info, &self.config.prompt) {
            out.text.push_str(&line);
            out.text.push_str("\r\n");
        }
    }
}
