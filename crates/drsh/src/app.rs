//! Apps: TypeScript commands that a pipeline calls like a builtin
//! (`ls | where size > 1kb | wordcount`). See "Apps" in `docs/repo/drsh.md`.
//!
//! drsh does no host I/O, and it runs no JS itself. The host gives it an
//! app's source ([`crate::Host::app_source`]) and the [`Engine`] that runs
//! it ([`crate::Host::app_engine`]). The native engine is QuickJS, in the
//! `drsh-quickjs` crate; drsh only knows this trait, so drsh still builds
//! for `wasm32`.
//!
//! One call of an app:
//!
//! 1. The engine loads `main.ts` in a fresh sandbox ([`Engine::load`]) and
//!    reads its definition: name, description and params.
//! 2. drsh binds the call's arguments and flags to the params, checks the
//!    size of the input, and charges the copies as the line's work.
//! 3. The engine runs `run(args, input)` in another fresh sandbox
//!    ([`Loaded::call`]), with copies of the args and the input, and gives
//!    back a copy of its value.
//!
//! Each sandbox has a time limit, a memory limit and the recorded clock
//! ([`Env`]). The load and the call of one app call share [`CALL_TIME`],
//! and all the app calls of one line share [`LINE_TIME`]: drsh measures
//! each sandbox with the host's monotonic clock ([`crate::Host::monotonic_ms`]),
//! which a change of the wall clock does not move, and gives the next one
//! what is left.

use std::fmt::Write as _;
use std::time::Duration;

use crate::Time;
use crate::builtins;
use crate::error::{Error, Span, name};
use crate::eval::{Eval, shown};
use crate::parser::AppArg;
use crate::value::Value;

/// The most time one call may run: its load and its run together.
pub const CALL_TIME: Duration = Duration::from_secs(2);
/// The most time all the app calls of one line may run together.
pub const LINE_TIME: Duration = Duration::from_secs(10);
/// The most memory one sandbox may allocate: 64 MiB.
pub const MEMORY: usize = 64 * 1024 * 1024;
/// The largest input (the args and the pipeline input together) of one
/// call, in bytes of their JSON form (see `value.rs`): 4 MiB.
pub const MAX_INPUT: usize = 4 * 1024 * 1024;
/// The largest `main.ts`, in bytes: 64 KiB. The TypeScript compiler
/// recurses once for each level of nesting, so this also bounds how deep
/// an app's source can nest, inside the stack of the engine's thread.
pub const MAX_SOURCE: usize = 64 * 1024;

/// An app's `main.ts`, as the host read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSource {
    /// The app's name: its folder's name.
    pub name: String,
    /// Where `main.ts` is, as errors, `which` and `help` show it.
    pub path: String,
    /// The TypeScript text.
    pub text: String,
}

/// The limits of one sandbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most time the sandbox may run, from its start.
    pub time: Duration,
    /// The most memory it may allocate, in bytes.
    pub memory: usize,
}

/// What one sandbox runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Env {
    /// The recorded clock: `Date` and `Date.now()` give this moment.
    pub now: Time,
    /// The seed of `Math.random`.
    pub seed: u64,
    pub limits: Limits,
}

/// The type a param takes, from `params: { top: { type: "int" } }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamType {
    Any,
    String,
    Int,
    Float,
    Number,
    Bool,
    Filesize,
    Duration,
    Datetime,
    List,
    Record,
    Table,
}

impl ParamType {
    pub(crate) const ALL: [ParamType; 12] = [
        ParamType::Any,
        ParamType::String,
        ParamType::Int,
        ParamType::Float,
        ParamType::Number,
        ParamType::Bool,
        ParamType::Filesize,
        ParamType::Duration,
        ParamType::Datetime,
        ParamType::List,
        ParamType::Record,
        ParamType::Table,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ParamType::Any => "any",
            ParamType::String => "string",
            ParamType::Int => "int",
            ParamType::Float => "float",
            ParamType::Number => "number",
            ParamType::Bool => "bool",
            ParamType::Filesize => "filesize",
            ParamType::Duration => "duration",
            ParamType::Datetime => "datetime",
            ParamType::List => "list",
            ParamType::Record => "record",
            ParamType::Table => "table",
        }
    }

    /// The type with this [`ParamType::name`].
    pub fn from_name(name: &str) -> Option<ParamType> {
        ParamType::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The names, for an error: `any`, `string`, ….
    pub fn names() -> String {
        ParamType::ALL
            .iter()
            .map(|t| format!("`{}`", t.name()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// `value` as this type, or `None` if it is not one. An int is a
    /// float where a float is wanted, as in Nushell.
    fn accept(self, value: Value) -> Option<Value> {
        match (self, value) {
            (ParamType::Any, v) => Some(v),
            (ParamType::Float, Value::Int(n)) => Some(Value::Float(crate::value::widen(n))),
            (ParamType::Number, v @ (Value::Int(_) | Value::Float(_))) => Some(v),
            (ParamType::List, v @ (Value::List(_) | Value::Table { .. })) => Some(v),
            (t, v) if t.name() == v.type_name() => Some(v),
            _ => None,
        }
    }
}

/// One param of an app.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub kind: ParamType,
    /// The value when the call does not give it. A param with no default
    /// must be given, except a bool, which is `false`.
    pub default: Option<Value>,
    pub description: String,
}

/// An app's definition, from `command({ name, description, params, run })`.
#[derive(Clone, Debug, PartialEq)]
pub struct AppInfo {
    pub name: String,
    pub description: String,
    /// In the order the app lists them.
    pub params: Vec<Param>,
}

/// A place in `main.ts`: 1-based line and column (in characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub line: usize,
    pub column: usize,
}

/// Why an app did not give a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    /// `main.ts` is not valid TypeScript, or uses what an app may not
    /// (`import`).
    Syntax { message: String, at: Option<Place> },
    /// `main.ts` does not define one command as `export default command({
    /// … })`, or its definition is wrong.
    Definition { message: String, at: Option<Place> },
    /// The app threw. `message` is like `TypeError: x is not a function`.
    Thrown { message: String, at: Option<Place> },
    /// It ran past [`Limits::time`].
    TimeLimit,
    /// Ctrl-C stopped it.
    Interrupted,
    /// It did not start: `stuck` earlier calls, stopped at their time
    /// limit or with Ctrl-C, still run inside a long built-in function, and
    /// that is the most the engine allows.
    Busy { stuck: usize },
    /// It needed more than [`Limits::memory`].
    MemoryLimit,
    /// It returned a value that drsh has no form for: `what` says which,
    /// like `a function`.
    BadValue(String),
    /// Its value is past [`MAX_INPUT`] bytes of JSON.
    TooBig,
    /// The engine itself failed (a bug): the call was stopped.
    Crashed(String),
}

/// A JS engine that runs apps. Each call to [`Engine::load`] and to
/// [`Loaded::call`] runs in a fresh sandbox: no host functions, no
/// modules, no I/O, and nothing kept from one sandbox to the next.
pub trait Engine: Send + Sync {
    /// Compile `main.ts` (types stripped), run it in a sandbox, and read
    /// its definition.
    fn load(&self, app: &AppSource, env: Env) -> Result<Box<dyn Loaded>, AppError>;
}

/// An app that [`Engine::load`] compiled.
pub trait Loaded {
    fn info(&self) -> &AppInfo;
    /// Run `run(args, input)` in a fresh sandbox, with copies of `args` (a
    /// record, one field per param) and `input`, and give a copy of its
    /// value.
    fn call(&self, args: &Value, input: &Value, env: Env) -> Result<Value, AppError>;
}

/// The error names of apps.
mod names {
    pub const FAILED: &str = "drsh::app::failed";
    pub const SYNTAX: &str = "drsh::app::syntax";
    pub const DEFINITION: &str = "drsh::app::bad_definition";
    pub const TIME_LIMIT: &str = "drsh::app::time_limit";
    pub const INTERRUPTED: &str = "drsh::app::interrupted";
    pub const BUSY: &str = "drsh::app::busy";
    pub const MEMORY_LIMIT: &str = "drsh::app::memory_limit";
    pub const INPUT_TOO_BIG: &str = "drsh::app::input_too_big";
    pub const BAD_VALUE: &str = "drsh::app::bad_value";
    pub const NO_ENGINE: &str = "drsh::app::no_engine";
}

pub(crate) fn is_fault_of_app(error: &Error, by_line: bool) -> bool {
    match error.name() {
        names::SYNTAX
        | names::DEFINITION
        | names::FAILED
        | names::MEMORY_LIMIT
        | names::BAD_VALUE => true,
        names::TIME_LIMIT => !by_line,
        _ => false,
    }
}

/// The name of the error of an app call that Ctrl-C stopped.
pub const INTERRUPTED_NAME: &str = names::INTERRUPTED;

/// Can `name` be an app's name? A letter, then letters, digits, `-` and
/// `_`, as a builtin's name is.
pub fn is_app_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.len() <= 64
}

/// The words that the parser reads itself where a command could start, and
/// that are app names: `let`, the literals `true`, `false` and `null`, and
/// the word operators `not`, `and` and `or`. A call can never reach an app
/// with such a name.
pub const KEYWORDS: [&str; 7] = ["let", "not", "and", "or", "true", "false", "null"];

/// Is `name` taken by a builtin (`ls`, or the `str` of `str upcase`)?
pub fn is_builtin_name(name: &str) -> bool {
    builtins::is_first_word(name)
}

/// Is `name` one of the shell's [`KEYWORDS`]?
pub fn is_keyword(name: &str) -> bool {
    KEYWORDS.contains(&name)
}

/// Is `name` a word operator, `and`, `or` or `not`?
pub fn is_operator(name: &str) -> bool {
    matches!(name, "and" | "or" | "not")
}

/// The topics of `help` that are not commands: `help paths`, `help agents`.
pub const TOPICS: [&str; 2] = ["paths", "agents"];

/// Is `name` one of the [`TOPICS`] of `help`?
pub fn is_topic(name: &str) -> bool {
    TOPICS.contains(&name)
}

/// Is `name` taken, by a builtin, a keyword or a help topic? An app folder
/// with such a name does not load.
///
/// An ASCII-case variant (`Ls`, `LS`) is taken too: on the case-insensitive
/// filesystems of macOS and Windows it is the same folder name, and it
/// reads as the builtin.
pub fn is_taken_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    is_builtin_name(&lower) || is_keyword(&lower) || is_topic(&lower)
}

/// The name to suggest for an app that took a taken name: `my-ls`.
pub fn suggest(name: &str) -> String {
    format!("my-{}", name.to_ascii_lowercase())
}

/// The message for an app folder with a taken name ([`is_taken_name`]).
pub fn taken_name_message(name: &str, path: &str) -> String {
    format!(
        "the app `{name}` in {path} does not load: {}",
        taken_name_reason(name)
    )
}

/// Why an app folder with a taken name ([`is_taken_name`]) does not load,
/// and the new name to give it.
pub fn taken_name_reason(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let what = if lower != name {
        format!(
            "`{lower}` in other letter case, and no app may take a builtin's, a keyword's or a topic's name in any case"
        )
    } else if is_keyword(name) {
        "a keyword of the shell, and no app may take a keyword's name".to_owned()
    } else if is_topic(name) {
        "a topic of `help`, and no app may take a topic's name".to_owned()
    } else {
        "a builtin, and no app may take a builtin's name".to_owned()
    };
    format!(
        "`{name}` is {what}. Rename its folder, such as `{}`",
        suggest(name)
    )
}

/// The help text of a keyword: `let: a keyword of the shell, not a command`.
pub fn keyword_help(name: &str) -> String {
    let example = match name {
        "let" => "let x = 1",
        "not" => "not $x",
        "and" | "or" => "$a and $b",
        _ => "[true false null]",
    };
    format!("{name}: a keyword of the shell, not a command\n\nExample:\n  {example}\n")
}

/// The size of `value` in its JSON form, in bytes.
fn json_len(value: &Value) -> usize {
    value.to_json().to_string().len()
}

/// `1.5 MB`
fn bytes_text(bytes: usize) -> String {
    crate::value::filesize_display(i64::try_from(bytes).unwrap_or(i64::MAX))
}

impl Eval<'_> {
    /// Run the app `app` (its name at `at`) with `args` and the pipeline
    /// `input`.
    pub(crate) fn app(
        &mut self,
        app: &str,
        args: &[AppArg],
        at: Span,
        input: Value,
    ) -> Result<Value, Error> {
        let source = self.load_source(app, at)?;
        if self.interrupted {
            return Err(app_error(AppError::Interrupted, &source, at, false));
        }
        let started = self.host.monotonic_ms();
        let loaded = self.load_app(&source, at)?;
        let loaded_ms = self.host.monotonic_ms().saturating_sub(started);
        let info = loaded.info();
        let args = self.bind(app, info, args, at)?;
        let size = json_len(&args).saturating_add(json_len(&input));
        if size > MAX_INPUT {
            return Err(Error::new(
                names::INPUT_TOO_BIG,
                format!(
                    "the input of `{app}` is too big: it is {} as JSON, and an app call may get at most {}",
                    bytes_text(size),
                    bytes_text(MAX_INPUT)
                ),
            )
            .label("too big an input")
            .help("filter the input first, with `where`, `select` or `first`")
            .at(at));
        }
        // The app gets copies.
        self.charge_copy(&args)?;
        self.charge_copy(&input)?;
        // The load and the call share the call's time.
        let left = CALL_TIME.saturating_sub(Duration::from_millis(loaded_ms));
        let (env, by_line) = self.env(app, left, at)?;
        let started = self.host.monotonic_ms();
        let result = loaded.call(&args, &input, env);
        self.spend(started);
        result.map_err(|e| app_error(e, &source, at, by_line))
    }

    /// The time the next sandbox of `app` may run: at most `call` (what is
    /// left of its call's time), and at most what is left of the line's
    /// [`LINE_TIME`]. `true` if the line's time is the tighter one. An
    /// error if the line has no time left.
    fn app_time(&mut self, app: &str, call: Duration, at: Span) -> Result<(Duration, bool), Error> {
        let line = LINE_TIME.saturating_sub(self.app_time);
        if line.is_zero() {
            return Err(time_limit(app, true, at));
        }
        if call.is_zero() {
            return Err(time_limit(app, false, at));
        }
        Ok(if line < call {
            (line, true)
        } else {
            (call, false)
        })
    }

    pub(crate) fn line_time_is_tighter(&self) -> bool {
        LINE_TIME.saturating_sub(self.app_time) < CALL_TIME
    }

    /// Add the time since `started` ([`crate::Host::monotonic_ms`]) to the line's
    /// app time.
    fn spend(&mut self, started: u64) {
        let ms = self.host.monotonic_ms().saturating_sub(started);
        self.app_time = self.app_time.saturating_add(Duration::from_millis(ms));
    }

    /// The source of `app`.
    pub(crate) fn load_source(&mut self, app: &str, at: Span) -> Result<AppSource, Error> {
        match self.host.app_source(app) {
            Ok(Some(source)) => Ok(source),
            Ok(None) => Err(Error::new(
                name::UNKNOWN_COMMAND,
                format!("unknown command `{}`", shown(app)),
            )
            .label("unknown command")
            .help("run `help` to see the commands")
            .at(at)),
            Err(e) => Err(
                Error::new(names::FAILED, format!("cannot read the app `{app}`: {e}"))
                    .label("cannot read")
                    .at(at),
            ),
        }
    }

    /// Load `source` in a sandbox and check its definition.
    pub(crate) fn load_app(
        &mut self,
        source: &AppSource,
        at: Span,
    ) -> Result<Box<dyn Loaded>, Error> {
        if source.text.len() > MAX_SOURCE {
            return Err(Error::new(
                names::SYNTAX,
                format!(
                    "{} is too big: it has {}, and an app's main.ts may have at most {} bytes",
                    source.path,
                    bytes_text(source.text.len()),
                    MAX_SOURCE
                ),
            )
            .label("too big a main.ts")
            .at(at));
        }
        let (env, by_line) = self.env(&source.name, CALL_TIME, at)?;
        let started = self.host.monotonic_ms();
        let Some(engine) = self.host.app_engine() else {
            return Err(Error::new(
                names::NO_ENGINE,
                "apps cannot run here: this Dream has no app engine",
            )
            .label("cannot run")
            .at(at));
        };
        let loaded = engine.load(source, env);
        self.spend(started);
        let loaded = loaded.map_err(|e| app_error(e, source, at, by_line))?;
        let declared = &loaded.info().name;
        if *declared != source.name {
            return Err(Error::new(
                names::DEFINITION,
                format!(
                    "the app in {} calls itself `{}`, but its folder is `{}`; the two names must be the same",
                    source.path,
                    shown(declared),
                    source.name
                ),
            )
            .label("names differ")
            .help(format!(
                "set `name: \"{}\"` in its `command({{ … }})`",
                source.name
            ))
            .at(at));
        }
        Ok(loaded)
    }

    /// The sandbox's recorded clock (now), its seed and its limits, with
    /// at most `call` of time (see [`Eval::app_time`]), and whether the
    /// line's time is the tighter limit.
    fn env(&mut self, app: &str, call: Duration, at: Span) -> Result<(Env, bool), Error> {
        let (time, by_line) = self.app_time(app, call, at)?;
        let now = self.host.now();
        let env = Env {
            now,
            seed: now.unix_ms.unsigned_abs(),
            limits: Limits {
                time,
                memory: MEMORY,
            },
        };
        Ok((env, by_line))
    }

    /// The args record of a call: one field per param, in the app's order.
    /// A param is given by position, or as a flag (`--top 5`, `--top=5`).
    /// A bool param is a switch: `--verbose` alone is true, and
    /// `--verbose=false` sets it.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn bind(
        &mut self,
        app: &str,
        info: &AppInfo,
        args: &[AppArg],
        at: Span,
    ) -> Result<Value, Error> {
        let usage = usage(info);
        let mut given: Vec<Option<(Value, Span)>> = vec![None; info.params.len()];
        // The params that take a position: all but the bools.
        let positional: Vec<usize> = (0..info.params.len())
            .filter(|&i| info.params[i].kind != ParamType::Bool)
            .collect();
        let mut next = 0;
        let mut i = 0;
        while i < args.len() {
            match &args[i] {
                AppArg::Flag {
                    name: flag,
                    span,
                    attached,
                } => {
                    let Some(index) = info.params.iter().position(|p| p.name == *flag) else {
                        return Err(Error::new(
                            name::BAD_FLAG,
                            format!("`{app}` has no flag `--{}`", shown(flag)),
                        )
                        .label("unknown flag")
                        .help(usage)
                        .at(*span));
                    };
                    // A switch alone is true; `--verbose=false` gives its
                    // value, as in Nushell (checked to be a bool below).
                    if info.params[index].kind == ParamType::Bool && !attached {
                        given[index] = Some((Value::Bool(true), *span));
                        i += 1;
                        continue;
                    }
                    let Some(AppArg::Value(expr)) = args.get(i + 1) else {
                        return Err(Error::new(
                            name::BAD_ARGUMENT,
                            format!("the flag `--{flag}` of `{app}` needs a value"),
                        )
                        .label("no value")
                        .help(usage)
                        .at(*span));
                    };
                    let value = self.expr(expr)?;
                    given[index] = Some((value, expr.span));
                    i += 2;
                }
                AppArg::Value(expr) => {
                    // A param given as a flag takes no position.
                    while positional.get(next).is_some_and(|&p| given[p].is_some()) {
                        next += 1;
                    }
                    let Some(&index) = positional.get(next) else {
                        return Err(Error::new(
                            name::BAD_ARGUMENT,
                            format!("`{app}` takes no more arguments"),
                        )
                        .label("unexpected argument")
                        .help(usage)
                        .at(expr.span));
                    };
                    let value = self.expr(expr)?;
                    given[index] = Some((value, expr.span));
                    next += 1;
                    i += 1;
                }
            }
        }
        let mut fields = Vec::with_capacity(info.params.len());
        for (param, given) in info.params.iter().zip(given) {
            let value = match given {
                Some((value, span)) => {
                    let kind = value.type_name();
                    param.kind.accept(value).ok_or_else(|| {
                        Error::new(
                            name::TYPE_MISMATCH,
                            format!(
                                "`{}` of `{app}` needs {}, not {kind}",
                                param.name,
                                a(param.kind)
                            ),
                        )
                        .label(format!("this is {kind}"))
                        .help(usage.clone())
                        .at(span)
                    })?
                }
                None => match &param.default {
                    Some(value) => value.clone(),
                    None if param.kind == ParamType::Bool => Value::Bool(false),
                    None => {
                        return Err(Error::new(
                            name::BAD_ARGUMENT,
                            format!("`{app}` needs `{}`", param.name),
                        )
                        .label(format!("missing `{}`", param.name))
                        .help(usage)
                        .at(at));
                    }
                },
            };
            fields.push((param.name.clone(), value));
        }
        Ok(Value::Record(fields))
    }
}

/// `an int`, `a string`.
fn a(kind: ParamType) -> String {
    let name = kind.name();
    let article = if matches!(name.as_bytes().first(), Some(b'a' | b'i')) {
        "an"
    } else {
        "a"
    };
    format!("{article} {name}")
}

/// `usage: wordcount [--top <int>] [--verbose]`
fn usage(info: &AppInfo) -> String {
    let mut out = format!("usage: {}", info.name);
    for param in &info.params {
        let _ = match (param.kind, &param.default) {
            (ParamType::Bool, _) => write!(out, " [--{}]", param.name),
            (kind, Some(_)) => write!(out, " [--{} <{}>]", param.name, kind.name()),
            (kind, None) => write!(out, " <{}: {}>", param.name, kind.name()),
        };
    }
    out
}

/// The help text of an app, like a builtin's (`builtins::help`).
pub fn help(info: &AppInfo, path: &str) -> String {
    let mut out = format!(
        "{}: {}\n\n{}\n",
        info.name,
        info.description,
        usage(info).replacen("usage: ", "Usage:\n  ", 1)
    );
    if !info.params.is_empty() {
        out.push_str("\nParams:\n");
        let rows: Vec<(String, String)> = info
            .params
            .iter()
            .map(|p| {
                let mut what = format!("({})", p.kind.name());
                if !p.description.is_empty() {
                    what = format!("{} {what}", p.description);
                }
                if let Some(default) = &p.default {
                    let shown = default.render(80).unwrap_or_else(|| "…".to_owned());
                    let _ = write!(what, ", default {shown}");
                }
                (format!("--{}", p.name), what)
            })
            .collect();
        let wide = rows.iter().map(|(f, _)| f.len()).max().unwrap_or(0);
        for (flag, what) in rows {
            let _ = writeln!(out, "  {flag:<wide$}  {what}");
        }
    }
    let _ = write!(out, "\nSource:\n  {path}\n");
    out
}

/// The time limit error of `app`: its call's limit, or (`by_line`) the
/// line's.
fn time_limit(app: &str, by_line: bool, at: Span) -> Error {
    let message = if by_line {
        format!(
            "the app `{app}` was stopped: the apps of this line ran past their time limit of {} s together",
            LINE_TIME.as_secs()
        )
    } else {
        format!(
            "the app `{app}` was stopped: it ran past its time limit of {} s",
            CALL_TIME.as_secs()
        )
    };
    let error = Error::new(names::TIME_LIMIT, message).label("stopped");
    if by_line {
        error.help("split the work over more lines, or give the app less input")
    } else {
        error
    }
    .at(at)
}

/// An [`AppError`] as a drsh error. An error at a place in `main.ts`
/// shows that line. `by_line`: the line's time limit was the tighter one.
fn app_error(error: AppError, source: &AppSource, at: Span, by_line: bool) -> Error {
    let app = &source.name;
    // At its place in main.ts with the full message as the label, or at
    // the command's name with a short label.
    let in_file = |error: Error, place: Option<Place>, label: &str| match place {
        Some(place) => error.in_file(&source.path, &source.text, place.line, place.column, label),
        None => error.label("failed").at(at),
    };
    match error {
        AppError::Syntax { message, at: place } => in_file(
            Error::new(
                names::SYNTAX,
                format!("the app `{app}` does not compile: {message}"),
            ),
            place,
            &message,
        ),
        AppError::Definition { message, at: place } => in_file(
            Error::new(
                names::DEFINITION,
                format!("the app `{app}` is not defined right: {message}"),
            )
            .help("an app's main.ts ends with `export default command({ name, description, params, run(args, input) { … } })`"),
            place,
            &message,
        ),
        AppError::Thrown { message, at: place } => in_file(
            Error::new(names::FAILED, format!("the app `{app}` failed: {message}")),
            place,
            &message,
        ),
        AppError::TimeLimit => time_limit(app, by_line, at),
        AppError::Interrupted => Error::new(
            names::INTERRUPTED,
            format!("the app `{app}` was stopped with Ctrl-C"),
        )
        .label("stopped")
        .at(at),
        AppError::Busy { stuck } => Error::new(
            names::BUSY,
            format!(
                "the app `{app}` did not start: {stuck} app calls that were stopped (at their time limit or with Ctrl-C) are still stuck in a long built-in function, and no more may run until one ends"
            ),
        )
        .label("not started")
        .help("try again in a while")
        .at(at),
        AppError::MemoryLimit => Error::new(
            names::MEMORY_LIMIT,
            format!(
                "the app `{app}` was stopped: it needed more than {} MiB, its memory limit",
                MEMORY >> 20
            ),
        )
        .label("stopped")
        .at(at),
        AppError::BadValue(what) => Error::new(
            names::BAD_VALUE,
            format!("the app `{app}` returned {what}, which has no drsh value"),
        )
        .label("bad value")
        .help("return nothing, a bool, a number, a string, a Filesize, a Duration, a Date, an array or a plain object")
        .at(at),
        AppError::TooBig => Error::new(
            names::BAD_VALUE,
            format!(
                "the app `{app}` returned too big a value: an app may return at most {} as JSON",
                bytes_text(MAX_INPUT)
            ),
        )
        .label("too big a value")
        .at(at),
        AppError::Crashed(e) => Error::new(
            names::FAILED,
            format!("the app `{app}` was stopped: the app engine failed ({e})"),
        )
        .label("stopped")
        .at(at),
    }
}

/// Check a param's default against its type (the engine reads it).
pub fn check_default(param: &Param) -> Result<(), String> {
    match &param.default {
        Some(value) if param.kind.accept(value.clone()).is_none() => Err(format!(
            "the default of the param `{}` is {}, not {}",
            param.name,
            value.type_name(),
            a(param.kind)
        )),
        _ => Ok(()),
    }
}
