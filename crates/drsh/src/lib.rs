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
//! The `dream` crate feeds it [`Input`]s (session start, keystrokes, timers)
//! and carries out the [`Effect`]s (terminal output, timers).

mod clock;
mod config;
mod editor;
mod eval;
mod keys;
mod lexer;
mod parser;
mod prompt;
mod render;
pub mod theme;
mod value;

use std::fmt::Write as _;

use config::ShellConfig;
use editor::{Editor, History};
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
}

/// What the shell asks the host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Write this text (with ANSI escapes) to the terminal.
    Output(String),
    /// Send [`Input::Timer`] with `id` after `after_ms` milliseconds. A newer
    /// timer replaces an older one.
    Timer { id: u64, after_ms: u64 },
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
    /// The session variables, from `let`.
    vars: eval::Vars,
}

#[derive(Clone, Copy, Debug, Default)]
struct Outcome {
    failed: bool,
    took_ms: Option<u64>,
}

#[derive(Clone, Debug)]
struct Running {
    timer: u64,
    started: Time,
    /// Rows from the cursor up to the row of the submitted line's `❯`.
    up: usize,
    /// The line's output and its `let` binding, kept until the wait ends.
    done: eval::Success,
}

/// The shell.
pub struct Drsh;

impl Drsh {
    /// A session before it starts.
    pub fn init() -> State {
        State {
            cwd: "/home".to_owned(),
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
        }
        (state, out.into_effects())
    }
}

/// Collects effects during one update.
#[derive(Default)]
struct Out {
    text: String,
    timer: Option<(u64, u64)>,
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
        effects
    }
}

impl State {
    fn start(
        &mut self,
        client: Client,
        version: &str,
        stamp: Option<&str>,
        host: &mut dyn Host,
        out: &mut Out,
    ) {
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
        for key in keys::parse(text) {
            if self.running.is_some() {
                // A running line takes only Ctrl-C. Other keys are dropped.
                if key == Key::CtrlC {
                    self.interrupt(host, out);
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
                out.text.push_str("\x1b[H\x1b[2J\x1b[3J");
                self.editor.forget_position();
                self.info_line(host, out);
                out.text
                    .push_str(&self.editor.flush_full(self.symbol(), cols));
            }
            Key::Enter => self.enter(host, out),
        }
    }

    /// Run the submitted line.
    ///
    /// The submitted line's `❯` is never left in the accent color. A line that
    /// finishes at once is drawn in its status color (green or red) and no
    /// accent shows. A line that waits is drawn in the accent color while it
    /// runs. When it ends, `restore_symbol` repaints that one cell in the
    /// status color. This works because a waiting line writes no output, so
    /// its prompt row is still a fixed number of rows above the cursor.
    fn enter(&mut self, host: &mut dyn Host, out: &mut Out) {
        let cols = host.term_size().cols;
        let line = self.editor.text();
        self.editor.end();
        let started = host.now();
        let outcome = eval::run(&line, &self.vars, cols);
        let role = match &outcome {
            Ok(done) if done.wait_ms > 0 => Role::PromptRunning,
            Ok(_) => Role::PromptOk,
            Err(_) => Role::PromptError,
        };
        out.text.push_str(&self.editor.flush_full(role, cols));
        // The cursor is on the last row of the line; the break goes one lower.
        let up = self.editor.row() + 1;
        out.text.push_str("\r\n");
        self.editor = Editor::default();
        self.history.push(&line);
        match outcome {
            Ok(done) if done.wait_ms > 0 => {
                self.next_timer += 1;
                out.timer = Some((self.next_timer, done.wait_ms));
                self.running = Some(Running {
                    timer: self.next_timer,
                    started,
                    up,
                    done,
                });
            }
            Ok(done) => {
                self.complete(done, out);
                self.finish(false, started, host, out);
            }
            Err(message) => {
                let _ = write!(
                    out.text,
                    "{} {}\r\n",
                    Role::ErrorTitle.paint("Error:"),
                    Role::ErrorMessage.paint(&message)
                );
                self.finish(true, started, host, out);
            }
        }
    }

    /// A line ran to its end: print its output and keep its binding.
    fn complete(&mut self, done: eval::Success, out: &mut Out) {
        out.text.push_str(&done.output);
        if let Some((name, value)) = done.bind {
            self.vars.insert(name, value);
        }
    }

    /// Repaint the `❯` of a line that was running, now that it has ended.
    /// Call it before anything else is written, while the cursor is still
    /// `running.up` rows below the `❯`. It saves and restores the cursor.
    fn restore_symbol(running: &Running, failed: bool, out: &mut Out) {
        let role = if failed {
            Role::PromptError
        } else {
            Role::PromptOk
        };
        let _ = write!(
            out.text,
            "\x1b7\x1b[{}A\r{}\x1b8",
            running.up,
            role.paint(editor::SYMBOL)
        );
    }

    fn timer(&mut self, id: u64, host: &mut dyn Host, out: &mut Out) {
        // A timer for a line that Ctrl-C already ended does nothing.
        if let Some(running) = self.running.take_if(|r| r.timer == id) {
            Self::restore_symbol(&running, false, out);
            self.complete(running.done, out);
            self.finish(false, running.started, host, out);
        }
    }

    fn interrupt(&mut self, host: &mut dyn Host, out: &mut Out) {
        // The line's output and binding are dropped: it changes nothing.
        if let Some(running) = self.running.take() {
            Self::restore_symbol(&running, true, out);
            let _ = write!(out.text, "{}\r\n", Role::Muted.paint("^C"));
            self.finish(true, running.started, host, out);
        }
    }

    /// A line ended: record how, and show the next prompt.
    fn finish(&mut self, failed: bool, started: Time, host: &mut dyn Host, out: &mut Out) {
        let took = host.now().unix_ms.saturating_sub(started.unix_ms);
        self.last = Outcome {
            failed,
            took_ms: Some(u64::try_from(took).unwrap_or(0)),
        };
        self.prompt(host, out, true);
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
        self.set_title(out);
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
    fn set_title(&mut self, out: &mut Out) {
        let title = format!("dream — {}", prompt::short_folder(&self.cwd));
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
