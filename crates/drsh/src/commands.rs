//! The builtins of the Files and System families (`docs/repo/drsh.md`,
//! "Builtins for the MVP"), and the dispatch to every builtin: the Filters
//! family is in `filters.rs`, and Text, Formats and Math in `text.rs`. Their
//! names and help text are in `builtins.rs`.
//!
//! Every builtin returns a `Value`. All I/O goes through the [`Host`]
//! primitives: the files are Dream's own filesystem, never the host's.
//! What a builtin reads or copies is charged as work, by its size, before
//! the copy is made where the size is known, so a line stays inside its
//! limits.

use crate::builtins;
use crate::convert::{self, Fail};
use crate::error::{Error, Span, name};
use crate::eval::{Eval, shown};
use crate::parser::{Block, Expr, closest};
use crate::path::{self, HOME};
use crate::value::Value;
use crate::{AppSource, FsEntry, FsError, FsKind};
use dream_kernel::swap::{Part, Supervise, Supervised};

/// A call to a builtin, as the evaluator gives it.
pub struct Args<'c> {
    /// The full name: `ls`, `date now`.
    pub name: &'static str,
    /// Where the command's name is.
    pub at: Span,
    pub args: &'c [Expr],
    pub flags: &'c [String],
    pub block: Option<&'c Block>,
}

impl Args<'_> {
    pub(crate) fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|f| f == flag)
    }

    pub(crate) fn usage(&self) -> String {
        builtins::get(self.name).map_or_else(String::new, |b| format!("usage: {}", b.usage))
    }

    /// Check the number of positional arguments.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn arity(&self, min: usize, max: Option<usize>) -> Result<(), Error> {
        let n = self.args.len();
        let plural = |k: usize| if k == 1 { "argument" } else { "arguments" };
        if let Some(max) = max
            && n > max
        {
            let message = match max {
                0 => format!("`{}` takes no arguments", self.name),
                _ => format!("`{}` takes at most {max} {}", self.name, plural(max)),
            };
            return Err(Error::new(name::BAD_ARGUMENT, message)
                .label("unexpected argument")
                .help(self.usage())
                .at(self.args[max].span));
        }
        if n < min {
            let message = if max == Some(min) {
                format!("`{}` needs {min} {}", self.name, plural(min))
            } else {
                format!("`{}` needs at least {min} {}", self.name, plural(min))
            };
            return Err(Error::new(name::BAD_ARGUMENT, message)
                .label("missing argument")
                .help(self.usage())
                .at(self.at));
        }
        Ok(())
    }
}

/// A path argument: the text as typed, the absolute path, and its place.
struct PathArg {
    text: String,
    path: String,
    span: Span,
}

/// The error for a failed filesystem primitive on the path `text`.
pub(crate) fn fs_error(error: FsError, text: &str) -> Error {
    let p = shown(text);
    let (kind, message, help) = match error {
        FsError::NotFound => (name::NOT_FOUND, format!("`{p}` does not exist"), None),
        FsError::NotADir => (
            name::NOT_A_FOLDER,
            format!("`{p}` is not a folder, or a part of it is a file"),
            None,
        ),
        FsError::IsADir => (name::IS_A_FOLDER, format!("`{p}` is a folder"), None),
        FsError::Exists => (name::ALREADY_EXISTS, format!("`{p}` already exists"), None),
        FsError::FileTooBig(limit) => (
            name::FS_LIMIT,
            format!(
                "the file is too big (the limit is {} for one file)",
                size_text(limit)
            ),
            None,
        ),
        FsError::Full(limit) => (
            name::FS_LIMIT,
            format!(
                "Dream's filesystem is full (the limit is {})",
                size_text(limit)
            ),
            Some("remove files you do not need, with `rm`"),
        ),
        FsError::TooManyEntries(limit) => (
            name::FS_LIMIT,
            format!("Dream's filesystem is full (the limit is {limit} files and folders)"),
            Some("remove files you do not need, with `rm`"),
        ),
        FsError::TooDeep(limit) => (
            name::FS_LIMIT,
            format!("the path would nest too deep (the limit is {limit} folders)"),
            None,
        ),
        FsError::NameTooLong(limit) => (
            name::FS_LIMIT,
            format!("a name would be too long (the limit is {limit} bytes)"),
            None,
        ),
        FsError::PathTooLong(limit) => (
            name::FS_LIMIT,
            format!("a path would be too long (the limit is {limit} bytes)"),
            None,
        ),
        FsError::Changed => (name::FILES_CHANGED, CHANGED.to_owned(), None),
        FsError::Protected => (
            name::PROTECTED,
            format!("`{p}` is a system folder: it cannot be removed or moved"),
            None,
        ),
        FsError::IntoItself => (
            name::BAD_ARGUMENT,
            format!("cannot put `{p}` into itself"),
            None,
        ),
        FsError::ReadOnly => (
            name::READ_ONLY,
            format!("`{p}` is in /sys, which is read-only: its files are live views of the system"),
            Some("to keep a copy, save it elsewhere, like `cp /sys/info ~/info.json`"),
        ),
        FsError::Denied(cap) => (
            name::DENIED,
            format!(
                "cannot reach `{p}`: this process does not hold the `{}` capability",
                cap.name()
            ),
            None,
        ),
    };
    let error = Error::new(kind, message).label(match error {
        FsError::NotFound => "not found",
        FsError::NotADir => "not a folder",
        FsError::IsADir => "a folder",
        FsError::Exists => "already exists",
        FsError::ReadOnly => "read-only",
        FsError::Denied(_) => "denied",
        _ => "here",
    });
    match help {
        Some(help) => error.help(help),
        None => error,
    }
}

/// The longest text a builtin makes from a value: as much as the work
/// limit allows (one step per 16 bytes).
pub(crate) const TEXT_CAP: usize = 16 * 1024 * 1024;

/// The error for text past [`TEXT_CAP`].
pub(crate) fn too_much_text() -> Error {
    Error::whole(
        name::TOO_MUCH_WORK,
        format!(
            "the line does too much work (the limit is {} steps)",
            crate::eval::MAX_STEPS
        ),
    )
}

/// Why a waiting line could not commit.
const CHANGED: &str =
    "files changed by another session while this line waited; nothing was saved — run it again";

/// The error for a waiting line that could not commit when its wait
/// ended: another session changed a path it used, or a limit fails now.
pub(crate) fn resume_error(error: FsError) -> Error {
    match error {
        FsError::FileTooBig(_)
        | FsError::Full(_)
        | FsError::TooManyEntries(_)
        | FsError::TooDeep(_)
        | FsError::NameTooLong(_)
        | FsError::PathTooLong(_) => {
            let limit = fs_error(error, "");
            Error::whole(
                name::FS_LIMIT,
                format!("{}; nothing was saved", limit.message()),
            )
            .help("another session added files while this line waited")
        }
        // A commit after the line ran changed what it found.
        _ => Error::whole(name::FILES_CHANGED, CHANGED),
    }
}

/// `1 MiB`, `16 MiB`, or bytes.
fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 20 && bytes.is_multiple_of(1 << 20) {
        format!("{} MiB", bytes >> 20)
    } else {
        format!("{bytes} bytes")
    }
}

/// The lowercase extension of the last part of `path`, like `json`.
fn extension(path: &str) -> Option<String> {
    let name = path::name(path);
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// `name` shown below the typed folder `dir`: `notes/a.txt`.
fn below(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn kind_name(kind: FsKind) -> &'static str {
    match kind {
        FsKind::File => "file",
        FsKind::Dir => "dir",
    }
}

/// The size of a file or a byte count, as a filesize value.
fn filesize(bytes: u64) -> Value {
    Value::Filesize(i64::try_from(bytes).unwrap_or(i64::MAX))
}

impl Eval<'_> {
    /// Run the builtin `call` with the pipeline `input`.
    pub(crate) fn builtin(&mut self, call: &Args<'_>, input: Value) -> Result<Value, Error> {
        match call.name {
            "ls" => self.ls(call),
            "cd" => self.cd(call),
            "pwd" => {
                call.arity(0, Some(0))?;
                Ok(Value::String(self.cwd.clone()))
            }
            "mkdir" => self.mkdir(call),
            "touch" => self.touch(call),
            "cp" => self.copy_or_move(call, true),
            "mv" => self.copy_or_move(call, false),
            "rm" => self.rm(call),
            "open" => self.open(call),
            "save" => self.save(call, input),
            "cat" => self.cat(call),
            "find" => self.find(call),
            "du" => self.du(call),
            "select" => self.select(call, input, true),
            "reject" => self.select(call, input, false),
            "get" => self.get(call, &input),
            "sort-by" => self.sort_by(call, input),
            "first" => self.first_or_last(call, input, true),
            "last" => self.first_or_last(call, input, false),
            "skip" => self.skip(call, input),
            "length" => self.length(call, &input),
            "reverse" => self.reverse(call, input),
            "uniq" => self.uniq(call, input),
            "group-by" => self.group_by(call, input),
            "flatten" => self.flatten(call, input),
            "columns" => self.columns(call, input),
            "insert" => self.insert_or_update(call, input, true),
            "update" => self.insert_or_update(call, input, false),
            "lines" => self.lines(call, input),
            "split row" | "split chars" | "split words" => self.split(call, input),
            "str upcase" | "str downcase" | "str contains" | "str trim" | "str replace"
            | "str length" | "str starts-with" | "str ends-with" => self.str(call, input),
            "grep" => self.grep(call, input),
            "wrap" => self.wrap(call, input),
            "to json" | "to toml" | "to text" | "table" => self.to(call, input),
            "from json" | "from toml" => self.from(call, input),
            "math sum" | "math avg" | "math min" | "math max" => self.math(call, input),
            "help" => self.help(call),
            "history" => self.history(call),
            "clear" => {
                call.arity(0, Some(0))?;
                self.clear = true;
                Ok(Value::Nothing)
            }
            "ps" => self.ps(call),
            "kill" => self.kill(call),
            "kernel status" | "kernel rollback" => self.kernel(call),
            "which" => self.which(call),
            "apps" => self.apps(call),
            "new tool" => self.new_tool(call),
            "run" => self.run_process(call),
            "app send" => self.send(call),
            "app state" => self.state(call),
            "date now" => {
                call.arity(0, Some(0))?;
                Ok(Value::Datetime(self.host.now()))
            }
            "sys" => self.sys(call),
            "version" => {
                call.arity(0, Some(0))?;
                if cfg!(feature = "fixture-marked") {
                    return Ok(Value::String(format!("{} (fixture-marked)", self.build())));
                }
                Ok(Value::String(self.build()))
            }
            "describe" => {
                call.arity(0, Some(0))?;
                Ok(Value::String(input.type_name().to_owned()))
            }
            // The parser makes calls only for names in `builtins::ALL`, and
            // `echo`, `sleep`, `where` and `each` have their own calls.
            other => Err(
                Error::new(name::INTERNAL, format!("the builtin `{other}` has no code"))
                    .at(call.at),
            ),
        }
    }

    /// `0.1.0 (2026-12-04 a1b2c3d)`, or `0.1.0` for a release.
    fn build(&self) -> String {
        match self.stamp {
            Some(stamp) => format!("{} ({stamp})", self.version),
            None => self.version.to_owned(),
        }
    }

    /// The text of an argument: a string, or a number as it is written.
    pub(crate) fn text_arg(&mut self, expr: &Expr, what: &str) -> Result<String, Error> {
        match self.expr(expr)? {
            Value::String(s) => Ok(s),
            Value::Int(n) => Ok(n.to_string()),
            other => Err(Error::new(
                name::TYPE_MISMATCH,
                format!("{what} must be a string, not {}", other.type_name()),
            )
            .label(format!("this is {}", other.type_name()))
            .at(expr.span)),
        }
    }

    fn path_arg(&mut self, expr: &Expr) -> Result<PathArg, Error> {
        let text = self.text_arg(expr, "a path")?;
        let path = path::resolve(&self.cwd, &text).map_err(|message| {
            Error::new(name::BAD_PATH, message)
                .label("not a Dream path")
                .at(expr.span)
        })?;
        Ok(PathArg {
            text,
            path,
            span: expr.span,
        })
    }

    fn stat(&mut self, p: &PathArg) -> Result<FsEntry, Error> {
        self.charge(1)?;
        self.vfs_stat(&p.path)
            .map_err(|e| fs_error(e, &p.text).at(p.span))
    }

    /// The entries of the folder `path` (an error names `p`), charged by
    /// their number. The host bounds a folder by its entry limit.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn fs_list(&mut self, path: &str, p: &PathArg) -> Result<Vec<FsEntry>, Error> {
        let entries = self
            .vfs_list(path)
            .map_err(|e| fs_error(e, &p.text).at(p.span))?;
        let mut steps = 1u64;
        for e in &entries {
            steps = steps.saturating_add(1 + e.name.len() as u64 / 16);
        }
        self.charge(steps)?;
        Ok(entries)
    }

    /// A row of `ls` and `find`.
    fn entry_row(&mut self, name: String, e: &FsEntry) -> Result<Value, Error> {
        let row = Value::Record(vec![
            ("name".to_owned(), Value::String(name)),
            (
                "type".to_owned(),
                Value::String(kind_name(e.kind).to_owned()),
            ),
            ("size".to_owned(), filesize(e.size)),
            ("modified".to_owned(), Value::Datetime(e.modified)),
        ]);
        self.charge_copy(&row)?;
        Ok(row)
    }

    /// The entries of the folder `p`.
    fn list_at(&mut self, p: &PathArg) -> Result<Vec<FsEntry>, Error> {
        self.fs_list(&p.path, p)
    }

    /// The path of the current folder, as an argument.
    fn here(&self, at: Span) -> PathArg {
        PathArg {
            text: self.cwd.clone(),
            path: self.cwd.clone(),
            span: at,
        }
    }

    /// `ls [path]`
    fn ls(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(1))?;
        let (target, typed) = match c.args.first() {
            Some(arg) => (self.path_arg(arg)?, true),
            None => (self.here(c.at), false),
        };
        let entry = self.stat(&target)?;
        let mut rows = Vec::new();
        match entry.kind {
            FsKind::Dir => {
                for e in self.list_at(&target)? {
                    let name = if typed {
                        below(&target.text, &e.name)
                    } else {
                        e.name.clone()
                    };
                    rows.push(self.entry_row(name, &e)?);
                }
            }
            FsKind::File => rows.push(self.entry_row(target.text.clone(), &entry)?),
        }
        Ok(Value::list(rows))
    }

    /// `cd [path]`: the new folder takes effect for the rest of the line,
    /// and for the session when the line ends.
    fn cd(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(1))?;
        let target = match c.args.first() {
            Some(arg) => self.path_arg(arg)?,
            None => PathArg {
                text: "~".to_owned(),
                path: HOME.to_owned(),
                span: c.at,
            },
        };
        let entry = self.stat(&target)?;
        if entry.kind != FsKind::Dir {
            return Err(fs_error(FsError::NotADir, &target.text).at(target.span));
        }
        self.cwd = target.path.clone();
        self.cd = Some(target.path);
        Ok(Value::Nothing)
    }

    /// `mkdir <path>...`: each folder, and the folders above it.
    fn mkdir(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        for arg in c.args {
            let target = self.path_arg(arg)?;
            let mut at = String::new();
            for part in target.path.split('/').filter(|p| !p.is_empty()) {
                at.push('/');
                at.push_str(part);
                self.charge(1)?;
                let error = |e| fs_error(e, &target.text).at(target.span);
                match self.vfs_stat(&at) {
                    Ok(e) if e.kind == FsKind::Dir => {}
                    Ok(_) if at == target.path => return Err(error(FsError::Exists)),
                    Ok(_) => return Err(error(FsError::NotADir)),
                    Err(FsError::NotFound) => self.vfs_mkdir(&at).map_err(error)?,
                    Err(e) => return Err(error(e)),
                }
            }
        }
        Ok(Value::Nothing)
    }

    /// `touch <path>...`
    fn touch(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        for arg in c.args {
            let target = self.path_arg(arg)?;
            self.charge(1)?;
            self.vfs_touch(&target.path)
                .map_err(|e| fs_error(e, &target.text).at(target.span))?;
        }
        Ok(Value::Nothing)
    }

    /// `cp [--recursive] <from> <to>` and `mv <from> <to>`. If `<to>` is a
    /// folder, the entry goes into it. A file replaces a file.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn copy_or_move(&mut self, c: &Args<'_>, copy: bool) -> Result<Value, Error> {
        c.arity(2, Some(2))?;
        let from = self.path_arg(&c.args[0])?;
        let mut to = self.path_arg(&c.args[1])?;
        let source = self.stat(&from)?;
        if copy && source.kind == FsKind::Dir && !c.has("recursive") {
            return Err(fs_error(FsError::IsADir, &from.text)
                .help("use `cp --recursive` to copy a folder and everything in it")
                .at(from.span));
        }
        let verb = if copy { "copy" } else { "move" };
        let same = |from: &PathArg, to: &PathArg| {
            Error::new(
                name::BAD_ARGUMENT,
                format!(
                    "`{}` and `{}` are the same path",
                    shown(&from.text),
                    shown(&to.text)
                ),
            )
            .label("the same path")
            .help(format!("name another path to {verb} it to"))
            .at(to.span)
        };
        if from.path == to.path {
            return Err(same(&from, &to));
        }
        // Into a folder, under the same name.
        if matches!(self.vfs_stat(&to.path), Ok(e) if e.kind == FsKind::Dir) {
            let name = path::name(&from.path).to_owned();
            to.path = path::join(&to.path, &name);
            to.text = below(&to.text, &name);
            if from.path == to.path {
                return Err(same(&from, &to));
            }
        }
        let into_itself = || {
            Error::new(
                name::BAD_ARGUMENT,
                format!("cannot {verb} `{}` into itself", shown(&from.text)),
            )
            .label("here")
            .at(from.span)
        };
        if from.path == "/" || to.path.starts_with(&format!("{}/", from.path)) {
            return Err(into_itself());
        }
        // A file replaces a file, as in other shells. Nothing else is
        // replaced.
        match self.vfs_stat(&to.path) {
            Ok(e) if e.kind == FsKind::Dir || source.kind == FsKind::Dir => {
                return Err(fs_error(FsError::Exists, &to.text).at(to.span));
            }
            Ok(_) => self
                .vfs_remove(&to.path)
                .map_err(|e| fs_error(e, &to.text).at(to.span))?,
            Err(_) => {}
        }
        let result = if copy {
            // The copy is made of every byte below `from`: charge them first.
            self.tree_size(&from, true)?;
            self.vfs_copy(&from.path, &to.path)
        } else {
            self.charge(1)?;
            self.vfs_move(&from.path, &to.path)
        };
        result.map_err(|e| match e {
            FsError::IntoItself => into_itself(),
            FsError::Protected => fs_error(e, &from.text).at(from.span),
            FsError::ReadOnly if crate::sysfs::in_sys(&from.path) && !copy => {
                fs_error(e, &from.text).at(from.span)
            }
            e => fs_error(e, &to.text).at(to.span),
        })?;
        Ok(Value::Nothing)
    }

    /// `rm [--recursive] <path>...`
    fn rm(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        for arg in c.args {
            let target = self.path_arg(arg)?;
            let entry = self.stat(&target)?;
            if entry.kind == FsKind::Dir && !c.has("recursive") {
                return Err(fs_error(FsError::IsADir, &target.text)
                    .help("use `rm --recursive` to remove a folder and everything in it")
                    .at(target.span));
            }
            self.vfs_remove(&target.path)
                .map_err(|e| fs_error(e, &target.text).at(target.span))?;
        }
        Ok(Value::Nothing)
    }

    /// The text of the file `p`, charged by its size before it is read.
    fn read(&mut self, p: &PathArg) -> Result<String, Error> {
        let entry = self.stat(p)?;
        if entry.kind == FsKind::Dir {
            return Err(fs_error(FsError::IsADir, &p.text)
                .help("use `ls` to list a folder")
                .at(p.span));
        }
        self.charge_bytes(entry.size)?;
        self.vfs_read(&p.path)
            .map_err(|e| fs_error(e, &p.text).at(p.span))
    }

    /// `open <path>`: `.json` and `.toml` as values, other files as text.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn open(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let target = self.path_arg(&c.args[0])?;
        // A view in /sys opens as its value.
        if let Some(value) = self.view(&target.path) {
            self.charge_copy(&value)?;
            return Ok(value);
        }
        let text = self.read(&target)?;
        let (parsed, format) = match extension(&target.path).as_deref() {
            Some("json") => (convert::from_json(&text), "JSON"),
            Some("toml") => (convert::from_toml(&text), "TOML"),
            _ => return Ok(Value::String(text)),
        };
        let value = parsed.map_err(|e| {
            Error::new(
                name::CANNOT_PARSE,
                format!("`{}` is not valid {format}: {e}", shown(&target.text)),
            )
            .label(format!("not valid {format}"))
            .help("use `cat` to read it as text")
            .at(target.span)
        })?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    /// `<value> | save [--force] <path>`
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn save(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let target = self.path_arg(&c.args[0])?;
        if input == Value::Nothing {
            return Err(Error::new(
                name::BAD_ARGUMENT,
                "`save` needs a value as its input, like `\"hi\" | save note.txt`",
            )
            .label("no input")
            .at(c.at));
        }
        let ext = extension(&target.path);
        let text = match input {
            Value::String(s) => s,
            other => {
                self.charge_copy(&other)?;
                let made = match ext.as_deref() {
                    Some("json") => convert::to_json(&other, true, TEXT_CAP).map(|mut t| {
                        t.push('\n');
                        t
                    }),
                    Some("toml") => convert::to_toml(&other, TEXT_CAP),
                    _ => Err(Fail::No(format!(
                        "only text can be saved to `{}`; name the file .json or .toml to save {}",
                        shown(&target.text),
                        other.type_name()
                    ))),
                };
                made.map_err(|e| {
                    let e = match e {
                        Fail::No(e) => e,
                        Fail::TooBig => return too_much_text(),
                    };
                    Error::new(
                        name::CANNOT_SAVE,
                        format!("cannot save {}: {e}", other.type_name()),
                    )
                    .label(format!("cannot save {} here", other.type_name()))
                    .at(target.span)
                })?
            }
        };
        self.charge_bytes(text.len() as u64)?;
        if crate::sysfs::in_sys(&target.path) {
            return Err(fs_error(FsError::ReadOnly, &target.text).at(target.span));
        }
        match self.vfs_stat(&target.path) {
            Ok(e) if e.kind == FsKind::Dir => {
                return Err(fs_error(FsError::IsADir, &target.text).at(target.span));
            }
            Ok(_) if !c.has("force") => {
                return Err(fs_error(FsError::Exists, &target.text)
                    .help("use `save --force` to replace it")
                    .at(target.span));
            }
            _ => {}
        }
        self.vfs_write(&target.path, text)
            .map_err(|e| fs_error(e, &target.text).at(target.span))?;
        Ok(Value::Nothing)
    }

    /// `cat <path>...`: the raw text, joined.
    fn cat(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        let mut out = String::new();
        for arg in c.args {
            let target = self.path_arg(arg)?;
            out.push_str(&self.read(&target)?);
        }
        Ok(Value::String(out))
    }

    /// Every entry below the folder `root`, each with its path relative to
    /// `root`, in tree order (a folder, then what is in it). A loop with a
    /// stack, not recursion.
    fn walk(&mut self, root: &PathArg) -> Result<Vec<(String, FsEntry)>, Error> {
        let mut out = Vec::new();
        let mut stack = vec![(root.path.clone(), String::new())];
        while let Some((dir, rel_dir)) = stack.pop() {
            for e in self.fs_list(&dir, root)? {
                let rel = if rel_dir.is_empty() {
                    e.name.clone()
                } else {
                    below(&rel_dir, &e.name)
                };
                if e.kind == FsKind::Dir {
                    stack.push((path::join(&dir, &e.name), rel.clone()));
                }
                out.push((rel, e));
            }
        }
        // Compare part by part, so `a/b` comes right after `a`.
        out.sort_by(|(a, _), (b, _)| a.split('/').cmp(b.split('/')));
        Ok(out)
    }

    /// The bytes of a file, or of all files below a folder. Each entry is
    /// charged as it walks, and with `bytes`, each byte too (for a copy).
    fn tree_size(&mut self, p: &PathArg, bytes: bool) -> Result<u64, Error> {
        let entry = self.stat(p)?;
        let files = if entry.kind == FsKind::File {
            vec![entry]
        } else {
            self.walk(p)?.into_iter().map(|(_, e)| e).collect()
        };
        let mut total = 0u64;
        for e in files {
            if bytes {
                self.charge_bytes(e.size)?;
            }
            total = total.saturating_add(e.size);
        }
        Ok(total)
    }

    /// `find [pattern | { |it| condition }]`: the entries below the current
    /// folder whose name matches the pattern, or for which the block is
    /// true.
    fn find(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(1))?;
        if let (Some(arg), Some(_)) = (c.args.first(), c.block) {
            return Err(Error::new(
                name::BAD_ARGUMENT,
                "`find` takes a pattern or a block, not both",
            )
            .label("a second condition")
            .help(c.usage())
            .at(arg.span));
        }
        let pattern = match c.args.first() {
            Some(arg) => Some(self.text_arg(arg, "a pattern")?),
            None => None,
        };
        let root = self.here(c.at);
        let mut rows = Vec::new();
        for (rel, e) in self.walk(&root)? {
            if let Some(pattern) = &pattern
                && !path::glob(pattern, &e.name)
            {
                continue;
            }
            let row = self.entry_row(rel, &e)?;
            if let Some(block) = c.block {
                self.charge_copy(&row)?;
                match self.run_block(block, row.clone(), row.clone())? {
                    Value::Bool(true) => {}
                    Value::Bool(false) => continue,
                    other => {
                        return Err(Error::new(
                            name::TYPE_MISMATCH,
                            format!(
                                "the block of `find` must give true or false, not {}",
                                other.type_name()
                            ),
                        )
                        .label(format!("the block gave {}", other.type_name()))
                        .at(c.at));
                    }
                }
            }
            rows.push(row);
        }
        Ok(Value::list(rows))
    }

    /// `du [path]...`: the size of each path with all in it. With no path,
    /// each entry of the current folder.
    fn du(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        let mut targets = Vec::new();
        if c.args.is_empty() {
            let here = self.here(c.at);
            for e in self.list_at(&here)? {
                targets.push(PathArg {
                    path: path::join(&self.cwd, &e.name),
                    text: e.name,
                    span: c.at,
                });
            }
        } else {
            for arg in c.args {
                targets.push(self.path_arg(arg)?);
            }
        }
        let mut rows = Vec::new();
        for target in targets {
            let size = self.tree_size(&target, false)?;
            let row = Value::Record(vec![
                ("path".to_owned(), Value::String(target.text)),
                ("size".to_owned(), filesize(size)),
            ]);
            self.charge_copy(&row)?;
            rows.push(row);
        }
        Ok(Value::list(rows))
    }

    /// `help`: the commands by family. `help <cmd>`: its help text.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn help(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        if c.has("source") {
            return self.help_source(c);
        }
        if c.args.is_empty() {
            let mut all: Vec<&builtins::Builtin> = builtins::ALL.iter().collect();
            all.sort_by_key(|b| b.family);
            let rows = all
                .into_iter()
                .map(|b| {
                    Value::Record(vec![
                        ("name".to_owned(), Value::String(b.name.to_owned())),
                        (
                            "family".to_owned(),
                            Value::String(b.family.name().to_owned()),
                        ),
                        (
                            "description".to_owned(),
                            Value::String(b.description.to_owned()),
                        ),
                    ])
                })
                .chain(crate::app::TOPICS.iter().map(|topic| {
                    Value::Record(vec![
                        ("name".to_owned(), Value::String((*topic).to_owned())),
                        ("family".to_owned(), Value::String("topic".to_owned())),
                        (
                            "description".to_owned(),
                            Value::String(builtins::topic_description(topic).to_owned()),
                        ),
                    ])
                }))
                .collect();
            let table = Value::list(rows);
            self.charge_copy(&table)?;
            return Ok(table);
        }
        let mut words = Vec::new();
        for arg in c.args {
            words.push(self.text_arg(arg, "a command name")?);
        }
        let wanted = words.join(" ");
        let text = match builtins::get(&wanted) {
            Some(b) => Some(builtins::help(b)),
            None if crate::app::is_keyword(&wanted) => Some(crate::app::keyword_help(&wanted)),
            // A topic, not a command.
            None if wanted == "paths" => Some(builtins::PATHS.to_owned()),
            None if wanted == "agents" => Some(builtins::AGENTS.to_owned()),
            None => None,
        };
        if let Some(mut text) = text {
            // An app folder with this name does not load: say why.
            if self.host.app_names().contains(&wanted)
                && let Ok(Some(source)) = self.host.app_source(&wanted)
            {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&format!(
                    "\nNote:\n  {}\n",
                    crate::app::taken_name_message(&wanted, &source.path)
                ));
            }
            return Ok(Value::String(text));
        }
        if !crate::app::is_taken_name(&wanted) && self.host.app_names().contains(&wanted) {
            let at = c.args[0].span.to(c.args[c.args.len() - 1].span);
            let source = self.load_source(&wanted, at)?;
            let loaded = self.load_app(&source, at)?;
            let text = crate::app::help(loaded.info(), &source.path);
            self.charge_bytes(text.len() as u64)?;
            return Ok(Value::String(text));
        }
        let subs = builtins::subcommands(&wanted);
        if !subs.is_empty() {
            let text: Vec<String> = subs.into_iter().map(builtins::help).collect();
            return Ok(Value::String(text.join("\n")));
        }
        let span = c.args[0].span.to(c.args[c.args.len() - 1].span);
        Err(not_a_command(&wanted).at(span))
    }

    fn help_source(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        let mut words = Vec::new();
        for arg in c.args {
            words.push(self.text_arg(arg, "a command name")?);
        }
        let wanted = words.join(" ");
        let span = match (c.args.first(), c.args.last()) {
            (Some(first), Some(last)) => first.span.to(last.span),
            _ => c.at,
        };
        let text = if builtins::get(&wanted).is_some() {
            let found = crate::source::of_builtin(&wanted).ok_or_else(|| {
                Error::new(
                    name::INTERNAL,
                    format!("the source of the builtin `{wanted}` is not in /sys/src"),
                )
                .at(span)
            })?;
            format!("{}:{}\n\n{}", found.path, found.line, found.text)
        } else if !crate::app::is_taken_name(&wanted) && self.host.app_names().contains(&wanted) {
            let source = self.load_source(&wanted, span)?;
            format!("{}:1\n\n{}", source.path, source.text)
        } else {
            return Err(not_a_command(&wanted).at(span));
        };
        self.charge_bytes(text.len() as u64)?;
        Ok(Value::String(text))
    }

    /// `history`: this session's lines, this one last.
    fn history(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        for line in self.history {
            self.charge_bytes(line.len() as u64)?;
        }
        Ok(self.history_value())
    }

    /// The table of `history` and `/sys/history`.
    pub(crate) fn history_value(&self) -> Value {
        let rows = self
            .history
            .iter()
            .map(|line| Value::Record(vec![("command".to_owned(), Value::String(line.clone()))]))
            .collect();
        Value::list(rows)
    }

    fn ps(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let table = self.procs_value();
        self.charge_copy(&table)?;
        Ok(table)
    }

    pub(crate) fn procs_value(&mut self) -> Value {
        let id = |id: u64| Value::Int(i64::try_from(id).unwrap_or(i64::MAX));
        let idle = |ms: u64| {
            Value::Duration(
                i64::try_from(ms.saturating_sub(ms % 1000))
                    .unwrap_or(i64::MAX / 1_000_000)
                    .saturating_mul(1_000_000),
            )
        };
        let apps = self.host.app_running();
        let named = !apps.is_empty();
        let row = |id: Value, kind: &str, name: &str, started, idle: Value| {
            let mut fields = vec![
                ("id".to_owned(), id),
                ("kind".to_owned(), Value::String(kind.to_owned())),
            ];
            if named {
                fields.push(("name".to_owned(), Value::String(name.to_owned())));
            }
            fields.push(("started".to_owned(), Value::Datetime(started)));
            fields.push(("idle".to_owned(), idle));
            Value::Record(fields)
        };
        let mut rows = Vec::new();
        for p in self.host.procs() {
            rows.push(row(id(p.id), p.kind.name(), "", p.started, idle(p.idle_ms)));
        }
        for app in apps {
            rows.push(row(
                id(app.id),
                "app",
                &app.name,
                app.started,
                idle(app.idle_ms),
            ));
        }
        Value::list(rows)
    }

    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn kill(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let arg = &c.args[0];
        let id = match self.expr(arg)? {
            Value::Int(n) if n >= 0 => n.unsigned_abs(),
            Value::Int(n) => {
                return Err(Error::new(
                    name::BAD_ARGUMENT,
                    format!("`{n}` is not a process id: a process id is a positive int"),
                )
                .label("not a process id")
                .help("run `ps` to see the processes")
                .at(arg.span));
            }
            Value::String(app) if self.names_app(&app) => {
                return self.stop_process(&app, arg.span);
            }
            other => {
                return Err(Error::new(
                    name::TYPE_MISMATCH,
                    format!(
                        "`kill` needs a process id, like `kill 2`, not {}",
                        other.type_name()
                    ),
                )
                .label("not a process id")
                .help("give a process id from `ps`, or the name of a running app")
                .at(arg.span));
            }
        };
        if id == self.host.session_id() {
            return Err(Error::new(
                name::BAD_ARGUMENT,
                format!("session {id} is your own session; you cannot kill it"),
            )
            .label("your own session")
            .help("close the tab to end this session")
            .at(arg.span));
        }
        if let Some(app) = self.host.app_running().into_iter().find(|a| a.id == id) {
            return self.stop_process(&app.name, arg.span);
        }
        if !self.host.kill(id) {
            return Err(
                Error::new(name::NO_SUCH_PROCESS, format!("there is no process {id}"))
                    .label("no such process")
                    .help("run `ps` to see the processes")
                    .at(arg.span),
            );
        }
        Ok(Value::Nothing)
    }

    fn kernel(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let call = if c.name == "kernel status" {
            Supervise::Status
        } else {
            Supervise::Rollback {
                part: if c.has("shell") {
                    Part::Shell
                } else {
                    Part::Kernel
                },
            }
        };
        let answer = match self.host.app_engine() {
            Some(engine) => engine.supervise(&call),
            None => Err("this session has no supervisor to ask".to_owned()),
        };
        let value = match answer {
            Ok(Supervised::Status(status)) => status_value(*status),
            Ok(Supervised::Done(text)) => Value::String(text),
            Err(why) => {
                return Err(Error::new(name::KERNEL_SWAP, why)
                    .label("refused")
                    .help("`kernel status` shows the kernel, the shell and their known good builds")
                    .at(c.at));
            }
        };
        self.charge_copy(&value)?;
        Ok(value)
    }

    /// `which <command>...`: where each command comes from.
    fn which(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(1, None)?;
        // Each command, and the path of an app's main.ts.
        let mut found = Vec::new();
        let mut words = Vec::with_capacity(c.args.len());
        for arg in c.args {
            words.push((self.text_arg(arg, "a command name")?, arg));
        }
        let mut words = words.into_iter().peekable();
        while let Some((mut word, arg)) = words.next() {
            // A subcommand's two words: `which ls date now`.
            if let Some((next, _)) = words.peek()
                && builtins::get(&word).is_none()
                && builtins::get(&format!("{word} {next}")).is_some()
            {
                word = format!("{word} {next}");
                words.next();
            }
            if builtins::get(&word).is_some() || !builtins::subcommands(&word).is_empty() {
                found.push((word, None, "builtin"));
                continue;
            }
            // The word operators `and`, `or` and `not` are no commands: as
            // in Nushell, `which` does not find them.
            if crate::app::is_keyword(&word) && !crate::app::is_operator(&word) {
                found.push((word, None, "keyword"));
                continue;
            }
            if crate::app::is_taken_name(&word) || !self.host.app_names().contains(&word) {
                return Err(not_a_command(&word).at(arg.span));
            }
            let source = self.load_source(&word, arg.span)?;
            found.push((word, Some(source.path), "app"));
        }
        // As in Nushell, a `path` column, empty for a builtin or a keyword.
        let rows = found
            .into_iter()
            .map(|(word, path, kind)| {
                Value::Record(vec![
                    ("command".to_owned(), Value::String(word)),
                    ("path".to_owned(), Value::String(path.unwrap_or_default())),
                    ("type".to_owned(), Value::String(kind.to_owned())),
                ])
            })
            .collect();
        let table = Value::list(rows);
        self.charge_copy(&table)?;
        Ok(table)
    }

    fn apps(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let mut rows = Vec::new();
        for name in self.host.app_names() {
            let Ok(Some(source)) = self.host.app_source(&name) else {
                continue;
            };
            let Ok(entry) = self.host.fs_stat(&source.path) else {
                continue;
            };
            let description = self.app_description(&source, c.at)?;
            rows.push(Value::Record(vec![
                ("name".to_owned(), Value::String(name)),
                ("description".to_owned(), Value::String(description)),
                ("modified".to_owned(), Value::Datetime(entry.modified)),
            ]));
        }
        let table = Value::list(rows);
        self.charge_copy(&table)?;
        Ok(table)
    }

    fn app_description(&mut self, source: &AppSource, at: Span) -> Result<String, Error> {
        if crate::app::is_taken_name(&source.name) {
            return Ok(format!(
                "does not load: {}",
                crate::app::taken_name_reason(&source.name)
            ));
        }
        let by_line = self.line_time_is_tighter();
        match self.load_app(source, at) {
            Ok(loaded) => Ok(loaded.info().description.clone()),
            Err(e) if crate::app::is_fault_of_app(&e, by_line) => {
                Ok(format!("does not load: {}", e.message()))
            }
            Err(e) => Err(e),
        }
    }

    /// `sys`: facts about this computer and session.
    fn sys(&mut self, c: &Args<'_>) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let record = self.info_value();
        self.charge_copy(&record)?;
        Ok(record)
    }

    /// The record of `sys` and `/sys/info`.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn info_value(&mut self) -> Value {
        let uptime = self.host.uptime_ms() / 1000 * 1000;
        let sessions = self.host.procs().len();
        let size = self.host.term_size();
        Value::Record(vec![
            ("version".to_owned(), Value::String(self.version.to_owned())),
            (
                "build".to_owned(),
                Value::String(self.stamp.unwrap_or("release").to_owned()),
            ),
            (
                "uptime".to_owned(),
                Value::Duration(
                    i64::try_from(uptime)
                        .unwrap_or(i64::MAX / 1_000_000)
                        .saturating_mul(1_000_000),
                ),
            ),
            (
                "sessions".to_owned(),
                Value::Int(i64::try_from(sessions).unwrap_or(i64::MAX)),
            ),
            ("cols".to_owned(), Value::Int(i64::from(size.cols))),
            ("rows".to_owned(), Value::Int(i64::from(size.rows))),
        ])
    }
}

fn versions_value(versions: &[dream_kernel::Version]) -> Value {
    Value::list(
        versions
            .iter()
            .map(|v| Value::String(v.to_string()))
            .collect(),
    )
}

fn module_value(m: dream_kernel::swap::Module) -> Value {
    let text = |t: Option<String>| t.map_or(Value::Nothing, Value::String);
    Value::Record(vec![
        ("sha256".to_owned(), Value::String(m.sha256)),
        ("source".to_owned(), Value::String(m.source)),
        ("abi".to_owned(), versions_value(&m.abi)),
        (
            "host_calls".to_owned(),
            text(m.host_calls.map(|v| v.to_string())),
        ),
        (
            "activated".to_owned(),
            m.activated.map_or(Value::Nothing, Value::Datetime),
        ),
        (
            "watched_until".to_owned(),
            m.watched_until.map_or(Value::Nothing, Value::Datetime),
        ),
        ("known_good".to_owned(), text(m.known_good)),
    ])
}

fn status_value(status: dream_kernel::swap::Status) -> Value {
    let log = status
        .log
        .into_iter()
        .map(|e| {
            Value::Record(vec![
                ("at".to_owned(), Value::Datetime(e.at)),
                ("by".to_owned(), Value::String(e.by)),
                ("op".to_owned(), Value::String(e.op)),
                ("part".to_owned(), Value::String(e.part.name().to_owned())),
                ("sha256".to_owned(), Value::String(e.sha256)),
                ("outcome".to_owned(), Value::String(e.outcome)),
                (
                    "times".to_owned(),
                    Value::Int(i64::try_from(e.times).unwrap_or(i64::MAX)),
                ),
            ])
        })
        .collect();
    Value::Record(vec![
        ("kernel".to_owned(), module_value(status.kernel)),
        ("shell".to_owned(), module_value(status.shell)),
        ("log".to_owned(), Value::list(log)),
    ])
}

fn not_a_command(word: &str) -> Error {
    let error = Error::new(
        name::UNKNOWN_COMMAND,
        format!("`{}` is not a command", shown(word)),
    )
    .help("run `help` to see the commands");
    match closest(word) {
        Some(near) => error.label(format!("did you mean `{near}`?")),
        None => error.label("not a command"),
    }
}
