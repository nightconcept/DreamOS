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
pub mod config;
mod convert;
mod editor;
mod error;
mod eval;
mod fault;
mod filters;
mod keys;
mod lexer;
mod parser;
mod path;
mod process;
mod prompt;
mod render;
mod source;
pub mod surface;
mod sysfs;
mod text;
pub mod theme;
mod tool;
mod value;
pub mod vm;
#[cfg(all(target_arch = "wasm32", feature = "module"))]
mod wasm;

use std::collections::BTreeMap;
use std::fmt::Write as _;

pub use app::{
    AppError, AppInfo, AppKind, Engine, Env, Handler, Limits, Loaded, MAX_INPUT, MAX_SOURCE,
    NO_ABI, Param, ParamType, Place, Ran, app_error_text, audit_value, bind_record, check_default,
    input_too_big, is_app_name, is_taken_name, reply_value,
};
pub use config::ShellConfig;
pub use dream_kernel::abi::{
    Answer, AppSource, Client, Effect, Failure, FsEntry, FsError, FsKind, Input, LineEnd, Login,
    Proc, Reply, Request, Size, Surface, SurfaceView, Time, UiEvent, UiEventKind,
};
pub use dream_kernel::budget::{MAX_HISTORY, MAX_HISTORY_BYTES};
pub use dream_kernel::{abi::Cap, sys, version::Version};
use editor::{Editor, History};
pub use fault::Fault;
use keys::Key;
use theme::Role;
pub use value::Value;

/// The syscall ABI as the shell calls it: the kernel's [`dream_kernel::Host`],
/// with the app engine that runs drsh's apps.
pub trait Host: dream_kernel::Host<Engine = dyn Engine> {}

impl<T: dream_kernel::Host<Engine = dyn Engine> + ?Sized> Host for T {}

/// Why the shell refuses `request` before it runs: a `shell.run` line
/// that typed keys could not make. Such a line is longer than the line
/// limit, or holds a control character (typed keys never put one in a
/// line: an escape sequence is a key, and other control characters are
/// dropped). A refused call changes nothing: the kernel does not journal
/// it, and its line does not enter the history.
pub fn refusal(request: &Request) -> Option<Failure> {
    let Request::Run(line) = request else {
        return None;
    };
    let error = untypable(line)?;
    Some(Failure {
        name: error.name().to_owned(),
        message: error.message().to_owned(),
        text: render::plain(&error.render("", Size::default().cols)),
    })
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

/// A session's state, as one build of the shell hands it to another at a
/// shell swap (F9-04): its history, folder, variables and the line being
/// typed. Only between lines: a line that runs or waits is not handed
/// over.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Handover {
    pub history: Vec<String>,
    pub count: u64,
    pub cwd: String,
    pub title: String,
    pub vars: Vec<(String, Value)>,
    pub var_steps: Vec<(String, u64)>,
    pub line: String,
    pub cursor: usize,
    pub failed: bool,
    pub took_ms: Option<u64>,
    pub version: String,
    pub stamp: Option<String>,
    pub config: ShellConfig,
    /// The line that waits (`sleep`) and the keys typed meanwhile, when
    /// the state is parked for a supervisor upgrade ([`State::park`]);
    /// never at a shell swap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Box<Waiting>>,
}

/// A line that waits, parked with its session for a supervisor upgrade
/// (F9-06): what it printed and binds when its wait ends, and the keys
/// typed while it waits.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Waiting {
    running: Running,
    typed: Vec<Key>,
}

impl Waiting {
    /// The timer the line waits for: the supervisor sets it again.
    pub fn timer(&self) -> u64 {
        self.running.timer
    }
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
    keys_of_the_next_lines: Vec<Key>,
    fault: Option<Fault>,
}

/// The most keys kept while a line waits ([`State::typed`]): as many as
/// the longest line has bytes. Keys past it are dropped.
const MAX_TYPED: usize = eval::MAX_INPUT;

#[derive(Clone, Copy, Debug, Default)]
struct Outcome {
    failed: bool,
    took_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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

const EVENT_BUSY: &str = "the terminal is running a line, so the app did not get this event; try again when the line ends";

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

/// The syscall ABI version the shell was built against.
pub const ABI: dream_kernel::Version = dream_kernel::Version::new(1, 2);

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

    /// Go on from the state that another build of the shell handed over
    /// at a shell swap ([`State::handover`]).
    pub fn adopt(handover: Handover) -> State {
        let (running, typed) = handover.waiting.map_or((None, Vec::new()), |w| {
            let w = *w;
            (Some(w.running), w.typed)
        });
        let next_timer = running.as_ref().map_or(0, |r| r.timer);
        State {
            running,
            typed,
            next_timer,
            config: handover.config,
            editor: Editor::resumed(&handover.line, handover.cursor),
            history: History::resumed(handover.history, handover.count),
            last: Outcome {
                failed: handover.failed,
                took_ms: handover.took_ms,
            },
            cwd: handover.cwd,
            title: handover.title,
            vars: handover.vars.into_iter().collect(),
            var_steps: handover.var_steps.into_iter().collect(),
            version: handover.version,
            stamp: handover.stamp,
            ..State::default()
        }
    }

    /// A session's first state: the shared history (oldest first), in the
    /// saved folder `cwd`, or at home if there is none.
    pub fn first(history: Vec<String>, cwd: Option<String>) -> State {
        match cwd {
            Some(cwd) => Drsh::resume(history, cwd),
            None => Drsh::with_history(history),
        }
    }

    /// Apply `input` again after `fault` stopped its update: `state` is the
    /// state before that update, and each line of the input fails with the
    /// fault's error.
    pub fn update_failed(
        mut state: State,
        input: Input,
        host: &mut dyn Host,
        fault: Fault,
    ) -> (State, Vec<Effect>) {
        state.fault = Some(fault);
        let (mut state, effects) = Drsh::update(state, input, host);
        state.fault = None;
        (state, effects)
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
            Input::Event(event) => state.event(event, host, &mut out),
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
    surfaces: Vec<Surface>,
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
        effects.extend(self.surfaces.into_iter().map(Effect::Surface));
        effects
    }
}

impl State {
    /// The state to hand another build of the shell at a shell swap;
    /// `None` while a line runs or waits, or keys wait to run.
    pub fn handover(&self) -> Option<Handover> {
        if self.running.is_some() || !self.typed.is_empty() {
            return None;
        }
        self.park()
    }

    /// The state to park for a supervisor upgrade (F9-06): as
    /// [`State::handover`], with the line that waits, if one does, and
    /// the keys typed meanwhile. `None` while keys of a paste wait to run.
    pub fn park(&self) -> Option<Handover> {
        if !self.keys_of_the_next_lines.is_empty() || self.fault.is_some() {
            return None;
        }
        Some(Handover {
            history: self.history.lines().to_vec(),
            count: self.history.count(),
            cwd: self.cwd.clone(),
            title: self.title.clone(),
            vars: self
                .vars
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            var_steps: self
                .var_steps
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            line: self.editor.text(),
            cursor: self.editor.cursor(),
            failed: self.last.failed,
            took_ms: self.last.took_ms,
            version: self.version.clone(),
            stamp: self.stamp.clone(),
            config: self.config,
            waiting: self.running.clone().map(|running| {
                Box::new(Waiting {
                    running,
                    typed: self.typed.clone(),
                })
            }),
        })
    }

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

    /// What the kernel commits after an update: the lines added to the
    /// history since it had `since` lines, its count, and the folder.
    pub fn left(&self, since: u64) -> dream_kernel::Left {
        let lines = self.history();
        let new = usize::try_from(self.history_count().saturating_sub(since))
            .unwrap_or(usize::MAX)
            .min(lines.len());
        dream_kernel::Left {
            lines: lines
                .get(lines.len().saturating_sub(new)..)
                .unwrap_or_default()
                .to_vec(),
            count: self.history_count(),
            cwd: self.cwd.clone(),
            more: !self.keys_of_the_next_lines.is_empty(),
        }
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
        if client == Client::Browser {
            self.show_running(host, out);
        }
        self.prompt(host, out, greeted);
    }

    fn show_running(&mut self, host: &mut dyn Host, out: &mut Out) {
        if host.running_apps() == 0 {
            return;
        }
        let cols = host.term_size().cols;
        let shown = eval::running_views(eval::Ctx {
            vars: &self.vars,
            var_steps: &self.var_steps,
            cols,
            cwd: &self.cwd,
            history: self.history.lines(),
            version: &self.version,
            stamp: self.stamp.as_deref(),
            host,
            interrupted: false,
            fault: self.fault,
        });
        out.surfaces.extend(shown);
    }

    fn event(&mut self, event: UiEvent, host: &mut dyn Host, out: &mut Out) {
        let failed = |name: &str, message: &str| Surface {
            app: Some(event.app.clone()),
            title: event.app.clone(),
            view: SurfaceView::Failed {
                name: name.to_owned(),
                message: message.to_owned(),
            },
        };
        if self.running.is_some() {
            out.surfaces.push(failed(error::name::BUSY, EVENT_BUSY));
            return;
        }
        let mut msg = vec![
            (
                "type".to_owned(),
                Value::String(event.kind.name().to_owned()),
            ),
            ("id".to_owned(), Value::String(event.id.clone())),
        ];
        if let Some(value) = &event.value {
            msg.push(("value".to_owned(), Value::String(value.clone())));
        }
        let mut vars: eval::Vars = BTreeMap::new();
        vars.insert("app".to_owned(), Value::String(event.app.clone()));
        vars.insert("msg".to_owned(), Value::Record(msg));
        let cols = host.term_size().cols;
        let outcome = eval::run(
            "app send $app $msg",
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
                fault: self.fault,
            },
        );
        host.fs_end(match &outcome {
            Ok(_) => LineEnd::Commit,
            Err(_) => LineEnd::Rollback,
        });
        match outcome {
            Ok(done) => out.surfaces.extend(done.surfaces),
            Err(e) if e.name() == "drsh::app::not_running" => {}
            Err(e) => out.surfaces.push(failed(e.name(), e.message())),
        }
    }

    fn keys(&mut self, text: &str, host: &mut dyn Host, out: &mut Out) {
        let mut keys = std::mem::take(&mut self.keys_of_the_next_lines);
        keys.extend(keys::parse(text));
        self.feed(keys, host, out);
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
                let rest = keys.get(i..).unwrap_or_default();
                if self.running.is_none() && rest.contains(&Key::Enter) {
                    self.keys_of_the_next_lines = rest.to_vec();
                    return;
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
                let cols = host.term_size().cols;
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
                let cols = host.term_size().cols;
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
                fault: self.fault,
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
        out.surfaces.extend(done.surfaces);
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
            Request::AppState(app) => ("app state $app", vec![("app", app)]),
            Request::AppSend { app, msg } => {
                let msg = match convert::from_json(&msg.to_string()) {
                    Ok(msg) => msg,
                    Err(why) => {
                        let bad = error::Error::whole(
                            error::name::BAD_ARGUMENT,
                            format!("the message is not a drsh value: {why}"),
                        );
                        out.reply = Some(Err(failure(&bad, "", host)));
                        return;
                    }
                };
                let mut vars: eval::Vars = BTreeMap::new();
                vars.insert("app".to_owned(), Value::String(app));
                vars.insert("msg".to_owned(), msg);
                return self.request_line("app send $app $msg", &vars, host, out);
            }
        };
        let vars: eval::Vars = vars
            .into_iter()
            .map(|(name, text)| (name.to_owned(), Value::String(text)))
            .collect();
        self.request_line(line, &vars, host, out);
    }

    fn request_line(
        &mut self,
        line: &'static str,
        vars: &eval::Vars,
        host: &mut dyn Host,
        out: &mut Out,
    ) {
        let cols = host.term_size().cols;
        let outcome = eval::run(
            line,
            eval::Ctx {
                vars,
                var_steps: &BTreeMap::new(),
                cols,
                cwd: &self.cwd,
                history: self.history.lines(),
                version: &self.version,
                stamp: self.stamp.as_deref(),
                host,
                interrupted: false,
                fault: self.fault,
            },
        );
        host.fs_end(match &outcome {
            Ok(_) => LineEnd::Commit,
            Err(_) => LineEnd::Rollback,
        });
        out.reply = Some(match outcome {
            Ok(done) if line == READ_LINE => file_answer(done).map_err(|e| failure(&e, line, host)),
            Ok(done) => {
                out.surfaces.extend(done.surfaces.iter().cloned());
                Ok(answer(&done))
            }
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
                fault: self.fault,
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
            Ok(done) => out.reply = Some(Ok(self.settle(done, out))),
            Err(e) => out.reply = Some(Err(failure(&e, &line, host))),
        }
    }

    fn settle(&mut self, done: eval::Success, out: &mut Out) -> Answer {
        let answer = answer(&done);
        out.surfaces.extend(done.surfaces);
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
            let resumed = match self.fault {
                Some(fault) => {
                    let _ = host.fs_resume(false);
                    Err(fault.error())
                }
                None => host.fs_resume(true).map_err(commands::resume_error),
            };
            if running.request {
                out.reply = Some(match resumed {
                    Ok(()) => Ok(self.settle(running.done, out)),
                    Err(e) => Err(failure(&e, "", host)),
                });
                return;
            }
            // The line commits now. If it cannot, it fails: its output and
            // binding are dropped, and it changes nothing.
            if let Err(e) = resumed {
                Self::restore_symbol(&running, true, host, out);
                let cols = host.term_size().cols;
                out.text.push_str(&e.render("", cols));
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
