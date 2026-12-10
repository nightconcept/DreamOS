//! The evaluator: it runs one parsed line against the session variables.
//!
//! Evaluation is pure and synchronous. `sleep` does not block: it adds to the
//! line's wait, and the shell waits through a host timer after the line has
//! run. The line's output and its `let` binding wait with it, so a line that
//! is stopped with Ctrl-C changes nothing.
//!
//! Limits keep any line cheap (`docs/repo/drsh.md`, "Limits"):
//!
//! - [`MAX_INPUT`] bytes per line, checked before the lexer runs.
//! - [`crate::parser::MAX_DEPTH`] levels in the syntax tree (its height, not
//!   only its brackets). The evaluator recurses only along the tree, so it is
//!   bounded too.
//! - [`MAX_STEPS`] steps of work per line. Each expression, each row of
//!   `where` and `each`, and each part of a value that is copied or created
//!   (a list item, a record field, a table cell, and 16 bytes of any text,
//!   including keys and column names) is one step. So the steps bound the
//!   memory of a line as well as its time.
//! - [`MAX_VALUE_DEPTH`] levels of nesting in any value, checked after every
//!   step of a pipeline, so no walk over a value is deeper than that.
//! - [`MAX_OUTPUT`] bytes of output per line.
//!
//! And one limit for the session: [`MAX_VARS`] steps for all its
//! variables together, measured as a copy of them would be charged. A `let`
//! past it fails, so a session cannot grow line by line without bound.
//!
//! No integer operation can panic: each one is checked. A panic that gets
//! through anyway (a bug) is caught in [`run`]: the line fails with a short
//! error, and the session state is not touched.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use dream_kernel::budget;

use crate::Host;
use crate::error::{Error, Span, name};
use crate::lexer::{self, Member};
use crate::parser::{self, Block, Body, Call, Element, Expr, Kind, Op, Pipeline, Stmt};
use crate::render;
use crate::value::{Value, widen};

/// The longest line, in bytes.
pub const MAX_INPUT: usize = 64 * 1024;
/// The deepest value a line may give, or `let` may keep.
pub const MAX_VALUE_DEPTH: usize = 128;
/// The longest output of one line, in bytes.
pub const MAX_OUTPUT: usize = 1024 * 1024;
pub use dream_kernel::budget::MAX_STEPS;
/// The longest total wait of one line: a day.
const MAX_WAIT_MS: u64 = 86_400_000;

/// The session variables.
pub type Vars = BTreeMap<String, Value>;

/// A line that ran.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Success {
    /// The text to print, empty or ending with a line break.
    pub output: String,
    /// How long to wait before the output is printed and the line ends.
    pub wait_ms: u64,
    /// The variables that `let` binds when the line ends, and their steps
    /// (see [`MAX_VARS`]).
    pub bind: Vec<(String, Value, u64)>,
    /// The current folder that `cd` sets when the line ends.
    pub cwd: Option<String>,
    /// `clear` ran: clear the screen before the output.
    pub clear: bool,
    /// The value of the line's last statement (nothing for a `let`).
    pub value: Value,
    /// The surfaces the line opened, changed or closed, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<dream_kernel::abi::Surface>,
}

/// What a line runs with: the session's state, read only, and the host.
pub struct Ctx<'a> {
    pub vars: &'a Vars,
    /// The steps each variable takes (see [`MAX_VARS`]).
    pub var_steps: &'a BTreeMap<String, u64>,
    /// The terminal width.
    pub cols: u16,
    /// The current folder.
    pub cwd: &'a str,
    /// The session's lines, this one last.
    pub history: &'a [String],
    /// The version, like `0.1.0`, and the dev build's stamp.
    pub version: &'a str,
    pub stamp: Option<&'a str>,
    pub host: &'a mut dyn Host,
    /// Ctrl-C came while the line ran (in the same message as its Enter,
    /// as from a paste): its app calls stop as if Ctrl-C was pressed.
    pub interrupted: bool,
    /// The line runs again after a fault stopped it: it fails at once.
    pub fault: Option<crate::Fault>,
}

/// Run one line. The session state is only read: a line that fails, or
/// panics, changes nothing. (Its filesystem changes are undone by the
/// caller, through [`Host::fs_end`].)
pub fn run(line: &str, ctx: Ctx<'_>) -> Result<Success, Error> {
    if let Some(fault) = ctx.fault {
        return Err(fault.error());
    }
    catch_unwind(AssertUnwindSafe(|| run_line(line, ctx))).unwrap_or_else(|_| {
        Err(Error::whole(
            name::INTERNAL,
            "something went wrong inside the shell; the line was stopped",
        ))
    })
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn run_line(line: &str, ctx: Ctx<'_>) -> Result<Success, Error> {
    if line.len() > MAX_INPUT {
        return Err(line_too_long());
    }
    let toks = lexer::lex(line)?;
    let mut apps = ctx.host.app_names();
    // A builtin or a keyword wins over an app of the same name.
    apps.retain(|a| !crate::app::is_taken_name(a));
    let parsed = parser::parse(toks, line.len(), &apps)?;
    let cols = ctx.cols;
    let mut eval = Eval::new(ctx);
    let mut output = String::new();
    let mut binds: Vec<(String, Value, u64)> = Vec::new();
    let mut cleared = false;
    let mut last = Value::Nothing;
    for statement in &parsed {
        eval.clear = false;
        let (value, bind) = match statement {
            Stmt::Let { name, pipeline } => {
                let value = eval.pipeline(pipeline, Value::Nothing)?;
                let steps = cost(&value)?;
                let others: u64 = eval
                    .var_steps
                    .iter()
                    .filter(|(n, _)| *n != name)
                    .map(|(_, s)| *s)
                    .sum();
                if !budget::vars_fit(others, steps) {
                    return Err(Error::whole(
                        crate::error::name::VARIABLES_FULL,
                        "the session variables would take more than 16 MiB together (the limit); \
                         give one you no longer need a small value, like `let big = null`",
                    ));
                }
                // The later statements of the line read it at once.
                eval.local.insert(name.clone(), value.clone());
                eval.var_steps.insert(name.clone(), steps);
                (Value::Nothing, Some((name.clone(), value, steps)))
            }
            Stmt::Run(pipeline) => (eval.pipeline(pipeline, Value::Nothing)?, None),
        };
        // Every step of the pipeline was checked, so `value` and `bind` are too.
        let text = if crate::surface::claims(&value) {
            terminal_text(&eval.open_surface(&value)?)
        } else {
            terminal_text(&render::display(&value, cols, &mut eval.steps)?)
        };
        // `clear` empties the screen, and what came before it with it: each
        // `clear` of the line, not only the first.
        if eval.clear {
            output.clear();
            cleared = true;
        }
        // The limit is on the whole line, not on each pipeline.
        if output.len() + text.len() > MAX_OUTPUT {
            return Err(output_too_big());
        }
        output.push_str(&text);
        if let Some(bind) = bind {
            binds.retain(|(n, ..)| *n != bind.0);
            binds.push(bind);
        }
        last = value;
    }
    Ok(Success {
        output,
        wait_ms: eval.wait_ms,
        bind: binds,
        cwd: eval.cd,
        clear: cleared,
        value: last,
        surfaces: eval.surfaces,
    })
}

impl<'v> Eval<'v> {
    fn new(ctx: Ctx<'v>) -> Eval<'v> {
        Eval {
            vars: ctx.vars,
            local: Vars::new(),
            var_steps: ctx.var_steps.clone(),
            scope: Vec::new(),
            rows: Vec::new(),
            steps: 0,
            wait_ms: 0,
            cols: ctx.cols,
            cwd: ctx.cwd.to_owned(),
            cd: None,
            clear: false,
            history: ctx.history,
            version: ctx.version,
            stamp: ctx.stamp,
            host: ctx.host,
            app_time: std::time::Duration::ZERO,
            interrupted: ctx.interrupted,
            surfaces: Vec::new(),
            data_surface: None,
        }
    }
}

/// The surfaces of the running apps, as a page that opens shows them: the
/// view of each, or the error its view failed with.
pub fn running_views(ctx: Ctx<'_>) -> Vec<dream_kernel::abi::Surface> {
    if ctx.fault.is_some() {
        return Vec::new();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let mut eval = Eval::new(ctx);
        eval.show_running(Span::new(0, 0));
        eval.surfaces
    }))
    .unwrap_or_default()
}

/// Text for the terminal: each line break is `\r\n`, and a non-empty text
/// ends with one.
fn terminal_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = text.replace("\r\n", "\n").replace('\n', "\r\n");
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out
}

/// User text inside an error message: at most 40 characters, with control
/// characters shown as `?`, so the error stays one short line.
pub use dream_kernel::path::shown;

pub(crate) struct Eval<'v> {
    vars: &'v Vars,
    /// Variables that `let` bound earlier in this line (they win over `vars`).
    local: Vars,
    /// The steps each variable takes, with this line's `let`s.
    var_steps: BTreeMap<String, u64>,
    /// Block parameters, innermost last.
    pub(crate) scope: Vec<(String, Value)>,
    /// For each `where` that runs, the place of its row in `scope`.
    rows: Vec<usize>,
    steps: u64,
    wait_ms: u64,
    /// The terminal width, for `table`.
    pub(crate) cols: u16,
    /// The current folder, as `cd` leaves it during the line.
    pub(crate) cwd: String,
    /// The folder `cd` went to, if it ran.
    pub(crate) cd: Option<String>,
    pub(crate) clear: bool,
    pub(crate) history: &'v [String],
    pub(crate) version: &'v str,
    pub(crate) stamp: Option<&'v str>,
    pub(crate) host: &'v mut dyn Host,
    /// The time the line's app calls ran, as the host clock measured it
    /// (see `app.rs`).
    pub(crate) app_time: std::time::Duration,
    /// Ctrl-C came while the line ran (see [`Ctx::interrupted`]).
    pub(crate) interrupted: bool,
    pub(crate) surfaces: Vec<dream_kernel::abi::Surface>,
    /// The tree `table --interactive` last built from data; only a value
    /// equal to it skips the markup checks.
    pub(crate) data_surface: Option<Value>,
}

impl Eval<'_> {
    pub(crate) fn charge(&mut self, steps: u64) -> Result<(), Error> {
        charge(&mut self.steps, steps)
    }

    /// Charge for `bytes` of text that is copied or made: one step per 16.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn charge_bytes(&mut self, bytes: u64) -> Result<(), Error> {
        self.charge(1 + bytes / 16)
    }

    /// Charge for a copy of `value` (see [`charge_copy`]).
    pub(crate) fn charge_copy(&mut self, value: &Value) -> Result<(), Error> {
        charge_copy(&mut self.steps, value)
    }

    /// The value at a column path in `value`, charged as it is copied.
    pub(crate) fn follow_path(&mut self, value: &Value, path: &[Member]) -> Result<Value, Error> {
        follow(&mut self.steps, value, path)
    }

    /// `value` drawn as at the end of a line, for `table`.
    pub(crate) fn draw(&mut self, value: &Value) -> Result<String, Error> {
        render::display(value, self.cols, &mut self.steps)
    }

    /// Charge for walking `value`, and fail if it nests too deep. Run after
    /// each step of a pipeline.
    fn check(&mut self, value: &Value) -> Result<(), Error> {
        charge_copy(&mut self.steps, value)
    }

    /// The text of a value, at most [`MAX_OUTPUT`] bytes, charged by length.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn render(&mut self, value: &Value) -> Result<String, Error> {
        let text = value.render(MAX_OUTPUT).ok_or_else(output_too_big)?;
        self.charge(1 + text.len() as u64 / 16)?;
        Ok(text)
    }

    pub(crate) fn pipeline(&mut self, pipeline: &Pipeline, input: Value) -> Result<Value, Error> {
        let mut value = input;
        for (i, element) in pipeline.0.iter().enumerate() {
            self.charge(1)?;
            value = match element {
                // A value after `|` reads its input as `$in`: `1 | $in + 1`.
                // The first one keeps the `$in` around it (a block's input).
                Element::Expr(expr) if i > 0 => {
                    self.scope.push(("in".to_owned(), value));
                    let result = self.expr(expr);
                    self.scope.pop();
                    result?
                }
                Element::Expr(expr) => self.expr(expr)?,
                // A call after `|` whose arguments use `$in` reads its input
                // there too: `1 | echo $in`.
                Element::Call(call, at, true) if i > 0 => {
                    let mark = self.scope.len();
                    self.charge_copy(&value)?;
                    self.scope.push(("in".to_owned(), value.clone()));
                    let result = self.call(call, *at, value);
                    self.scope.truncate(mark);
                    result?
                }
                Element::Call(call, at, _) => self.call(call, *at, value)?,
            };
            self.check(&value)?;
        }
        Ok(value)
    }

    /// Run a call, whose command name is at `at`.
    fn call(&mut self, call: &Call, at: Span, input: Value) -> Result<Value, Error> {
        match call {
            Call::Echo(args) => self.echo(args),
            Call::Sleep(args) => self.sleep(args, at),
            Call::Where(cond) => self.filter(cond, at, input),
            Call::Each { block, keep_empty } => self.each(block, *keep_empty, at, input),
            Call::Builtin {
                name,
                args,
                flags,
                block,
            } => {
                let call = crate::commands::Args {
                    name,
                    at,
                    args,
                    flags,
                    block: block.as_ref(),
                };
                self.builtin(&call, input)
            }
            Call::App { name, args } => self.app(name, args, at, input),
        }
    }

    /// `echo`: no argument gives nothing, one gives its value, and more give
    /// the list of their values, as in Nushell.
    fn echo(&mut self, args: &[Expr]) -> Result<Value, Error> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.expr(arg)?);
        }
        if values.len() < 2 {
            return Ok(values.pop().unwrap_or(Value::Nothing));
        }
        Ok(Value::list(values))
    }

    /// `sleep <duration>`, whose name is at `at`: add to the line's wait.
    fn sleep(&mut self, args: &[Expr], at: Span) -> Result<Value, Error> {
        let usage = || {
            Error::new(
                name::BAD_ARGUMENT,
                "sleep needs one duration, like `sleep 2sec`",
            )
        };
        let [arg] = args else {
            return Err(usage().label("expected one duration").at(at));
        };
        let value = self.expr(arg)?;
        let Value::Duration(ns) = value else {
            return Err(usage()
                .label(format!("{}, not a duration", value.type_name()))
                .at(arg.span));
        };
        if ns < 0 {
            return Err(Error::new(
                name::BAD_ARGUMENT,
                "sleep needs a duration that is not negative",
            )
            .label("negative")
            .at(arg.span));
        }
        let ms = u64::try_from(ns).unwrap_or(u64::MAX).div_ceil(1_000_000);
        self.wait_ms = self.wait_ms.saturating_add(ms);
        if self.wait_ms > MAX_WAIT_MS {
            return Err(Error::new(
                name::BAD_ARGUMENT,
                "sleep can wait at most 1day in one line",
            )
            .label("too long a wait")
            .at(arg.span));
        }
        Ok(Value::Nothing)
    }

    /// The rows of a list or table input, for `cmd` (its name at `at`).
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn rows(&mut self, cmd: &str, at: Span, input: Value) -> Result<Vec<Value>, Error> {
        let kind = input.type_name();
        if let Value::Table { columns, rows } = &input {
            // Each row becomes a record with its own copy of the column names.
            let names: u64 = columns.iter().map(|c| 1 + c.len() as u64 / 16).sum();
            self.charge(names.saturating_mul(rows.len() as u64))?;
        }
        input.into_rows().ok_or_else(|| {
            Error::new(
                name::TYPE_MISMATCH,
                format!("`{cmd}` needs a list or a table as its input, not {kind}"),
            )
            .label(format!("the input is {kind}"))
            .at(at)
        })
    }

    /// `where <condition>`: the rows for which the condition is true. The row
    /// is also `$it`.
    fn filter(&mut self, cond: &Expr, at: Span, input: Value) -> Result<Value, Error> {
        let mut kept = Vec::new();
        for row in self.rows("where", at, input)? {
            self.charge(1)?;
            self.rows.push(self.scope.len());
            self.scope.push(("it".to_owned(), row));
            let result = self.expr(cond);
            self.rows.pop();
            // The push above makes the scope non-empty.
            let row = self.scope.pop().map_or(Value::Nothing, |(_, row)| row);
            match result? {
                Value::Bool(true) => kept.push(row),
                Value::Bool(false) => {}
                other => {
                    return Err(Error::new(
                        name::TYPE_MISMATCH,
                        format!(
                            "the condition of `where` must be true or false, not {}",
                            other.type_name()
                        ),
                    )
                    .label(format!("this is {}", other.type_name()))
                    .at(cond.span));
                }
            }
        }
        Ok(Value::list(kept))
    }

    /// `each { |x| … }`: the block's value for each row. A block that gives
    /// nothing adds nothing, unless `--keep-empty` is set. Any other input
    /// (a record, a string) runs the block once and gives its value, as in
    /// Nushell; nothing gives nothing.
    fn each(
        &mut self,
        block: &Block,
        keep_empty: bool,
        at: Span,
        input: Value,
    ) -> Result<Value, Error> {
        match input {
            Value::List(_) | Value::Table { .. } => {}
            Value::Nothing => return Ok(Value::Nothing),
            single => {
                self.charge(1)?;
                self.charge_copy(&single)?;
                return self.run_block(block, single.clone(), single);
            }
        }
        let mut out = Vec::new();
        for row in self.rows("each", at, input)? {
            self.charge(1)?;
            self.charge_copy(&row)?;
            let value = self.run_block(block, row.clone(), row)?;
            if keep_empty || value != Value::Nothing {
                out.push(value);
            }
        }
        Ok(Value::list(out))
    }

    /// Run `block` with `param` bound to its parameter, if it has one, and
    /// `input` as its pipeline input and its `$in`.
    pub(crate) fn run_block(
        &mut self,
        block: &Block,
        param: Value,
        input: Value,
    ) -> Result<Value, Error> {
        let mark = self.scope.len();
        if let Some(name) = &block.param {
            self.scope.push((name.clone(), param));
        }
        let first = match block.body.first() {
            Some(Stmt::Let { pipeline, .. } | Stmt::Run(pipeline)) => pipeline.0.first(),
            None => None,
        };
        let result = if !block.uses_in {
            self.body(&block.body, input)
        } else if matches!(first, Some(Element::Expr(_))) {
            // A value first ignores its input: `$in` can keep it.
            self.scope.push(("in".to_owned(), input));
            self.body(&block.body, Value::Nothing)
        } else {
            // A call first takes the input, and `$in` needs it too.
            self.charge_copy(&input).and_then(|()| {
                self.scope.push(("in".to_owned(), input.clone()));
                self.body(&block.body, input)
            })
        };
        self.scope.truncate(mark);
        result
    }

    /// Run the statements of a block or of `( )`, as in Nushell: the first
    /// one takes `input`, the others start with nothing, and the value is
    /// the last one's (nothing after a `let`). The values before it are
    /// dropped. A `let` binds for the rest of the body only.
    fn body(&mut self, body: &Body, input: Value) -> Result<Value, Error> {
        let mark = self.scope.len();
        let mut input = Some(input);
        let mut result = Ok(Value::Nothing);
        for stmt in body {
            let input = input.take().unwrap_or(Value::Nothing);
            result = match stmt {
                Stmt::Run(pipeline) => self.pipeline(pipeline, input),
                Stmt::Let { name, pipeline } => self.pipeline(pipeline, input).map(|value| {
                    self.scope.push((name.clone(), value));
                    Value::Nothing
                }),
            };
            if result.is_err() {
                break;
            }
        }
        self.scope.truncate(mark);
        result
    }

    /// Evaluate an expression. A bare column name reads the row of the
    /// innermost `where`. Each kind has its own function, so the frame that
    /// recurses stays small. An error points at this expression, unless an
    /// inner one already points at its own place.
    pub(crate) fn expr(&mut self, expr: &Expr) -> Result<Value, Error> {
        self.charge(1)?;
        match &expr.kind {
            Kind::Lit(value) => {
                self.charge_copy(value)?;
                Ok(value.clone())
            }
            Kind::Quoted(text) => {
                self.charge_bytes(text.len() as u64)?;
                Ok(Value::String(text.clone()))
            }
            Kind::Var { name, path } => self.var(name, path),
            Kind::Column(path) => self.column(path),
            Kind::Sub { body, path } => self.sub(body, path),
            Kind::List(items) => self.list(items),
            Kind::Record(fields) => self.record(fields),
            Kind::Not(inner) => self.not(inner),
            Kind::Binary(op @ (Op::And | Op::Or), left, right) => self.logic(*op, left, right),
            Kind::Binary(op, left, right) => self.binary(*op, left, right),
        }
        .map_err(|e| e.at(expr.span))
    }

    fn var(&mut self, var: &str, path: &[Member]) -> Result<Value, Error> {
        if var == "in" {
            // The innermost input: a block's, a pipeline step's, or the row
            // of a `where`. Outside all of them, nothing, as in Nushell.
            let named = self.scope.iter().rposition(|(n, _)| n == "in");
            let row = self.rows.last().copied();
            let input = match named.max(row).and_then(|at| self.scope.get(at)) {
                Some((_, value)) => value,
                None => &Value::Nothing,
            };
            return follow(&mut self.steps, input, path);
        }
        let value = self
            .scope
            .iter()
            .rev()
            .find(|(n, _)| n == var)
            .map(|(_, v)| v)
            .or_else(|| self.local.get(var))
            .or_else(|| self.vars.get(var))
            .ok_or_else(|| {
                Error::new(
                    name::VARIABLE_NOT_FOUND,
                    format!("the variable `${}` is not defined", shown(var)),
                )
                .label("not defined")
                .help("`let` defines a variable, like `let x = 1`")
            })?;
        follow(&mut self.steps, value, path)
    }

    fn column(&mut self, path: &[Member]) -> Result<Value, Error> {
        let row = self
            .rows
            .last()
            .and_then(|&at| self.scope.get(at))
            .map(|(_, row)| row)
            .ok_or_else(|| {
                Error::new(
                    name::SYNTAX,
                    "a bare word is a column only in the condition of `where`",
                )
            })?;
        follow(&mut self.steps, row, path)
    }

    fn sub(&mut self, body: &Body, path: &[Member]) -> Result<Value, Error> {
        let value = self.body(body, Value::Nothing)?;
        if path.is_empty() {
            return Ok(value);
        }
        follow(&mut self.steps, &value, path)
    }

    fn list(&mut self, items: &[Expr]) -> Result<Value, Error> {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            values.push(self.expr(item)?);
        }
        Ok(Value::list(values))
    }

    fn record(&mut self, fields: &[(String, Expr)]) -> Result<Value, Error> {
        let mut values = Vec::with_capacity(fields.len());
        for (key, value) in fields {
            self.charge(key.len() as u64 / 16)?;
            values.push((key.clone(), self.expr(value)?));
        }
        Ok(Value::Record(values))
    }

    fn not(&mut self, inner: &Expr) -> Result<Value, Error> {
        match self.expr(inner)? {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(Error::new(
                name::TYPE_MISMATCH,
                format!("`not` needs a bool, not {}", other.type_name()),
            )
            .label(format!("this is {}", other.type_name()))
            .at(inner.span)),
        }
    }

    /// `and` and `or`. They skip the right side when the left decides.
    fn logic(&mut self, op: Op, left: &Expr, right: &Expr) -> Result<Value, Error> {
        let left = self.bool_operand(op, left)?;
        if left == (op == Op::Or) {
            return Ok(Value::Bool(left));
        }
        Ok(Value::Bool(self.bool_operand(op, right)?))
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr) -> Result<Value, Error> {
        let left = self.expr(left)?;
        let right = self.expr(right)?;
        let value = binary(op, &left, &right)?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    fn bool_operand(&mut self, op: Op, expr: &Expr) -> Result<bool, Error> {
        match self.expr(expr)? {
            Value::Bool(b) => Ok(b),
            other => Err(Error::new(
                name::TYPE_MISMATCH,
                format!(
                    "`{}` needs bools, not {}",
                    if op == Op::And { "and" } else { "or" },
                    other.type_name()
                ),
            )
            .label(format!("this is {}", other.type_name()))
            .at(expr.span)),
        }
    }
}

/// Charge for `steps` of work.
pub(crate) fn charge(total: &mut u64, steps: u64) -> Result<(), Error> {
    budget::charge(total, steps).map_err(|budget::TooMuchWork| {
        Error::whole(
            name::TOO_MUCH_WORK,
            format!("the line does too much work (the limit is {MAX_STEPS} steps)"),
        )
    })
}

pub(crate) fn line_too_long() -> Error {
    Error::whole(
        name::TOO_LONG,
        format!("the line is too long (the limit is {MAX_INPUT} bytes)"),
    )
}

/// The error for output past [`MAX_OUTPUT`].
pub(crate) fn output_too_big() -> Error {
    Error::whole(
        name::OUTPUT_TOO_BIG,
        format!("the output is too big (the limit is {MAX_OUTPUT} bytes)"),
    )
}

/// Charge for a copy (or the creation) of `value`: one step per part (a
/// list item, a record field, a table cell), and one per 16 bytes of text,
/// keys and column names included. It also fails when the value nests deeper
/// than [`MAX_VALUE_DEPTH`]. The walk uses a stack, not recursion, and stops
/// as soon as the budget runs out. Call it before the copy is made.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub(crate) fn charge_copy(total: &mut u64, value: &Value) -> Result<(), Error> {
    let text = |s: &str| 1 + s.len() as u64 / 16;
    let too_deep = || {
        Error::whole(
            name::VALUE_TOO_DEEP,
            format!("the value is nested too deep (the limit is {MAX_VALUE_DEPTH} levels)"),
        )
    };
    let mut stack = vec![(value, 1usize)];
    while let Some((v, level)) = stack.pop() {
        if level > MAX_VALUE_DEPTH {
            return Err(too_deep());
        }
        match v {
            Value::String(s) => charge(total, text(s))?,
            Value::List(items) => {
                charge(total, 1)?;
                stack.extend(items.iter().map(|v| (v, level + 1)));
            }
            Value::Record(fields) => {
                charge(total, 1)?;
                for (k, v) in fields {
                    charge(total, text(k))?;
                    stack.push((v, level + 1));
                }
            }
            Value::Table { columns, rows } => {
                charge(total, 1)?;
                for c in columns {
                    charge(total, text(c))?;
                }
                // A table is a list (one level) of records (one more).
                stack.extend(rows.iter().flatten().map(|v| (v, level + 2)));
            }
            _ => charge(total, 1)?,
        }
    }
    Ok(())
}

/// The steps a copy of `value` costs (see [`charge_copy`]). `Err` if it
/// alone is past the work limit, or nests too deep.
pub(crate) fn cost(value: &Value) -> Result<u64, Error> {
    let mut steps = 0;
    charge_copy(&mut steps, value)?;
    Ok(steps)
}

/// Follow a column path: `.name` reads a field (or a column of a table or a
/// list of records), and `.0` reads a row or an item. A loop, not recursion.
/// What it copies is charged before it is copied.
fn follow(total: &mut u64, value: &Value, path: &[Member]) -> Result<Value, Error> {
    let mut current: Cow<Value> = Cow::Borrowed(value);
    for member in path {
        let next = match &current {
            Cow::Borrowed(v) => step(total, v, member)?,
            Cow::Owned(v) => match step(total, v, member)? {
                Cow::Borrowed(inner) => {
                    charge_copy(total, inner)?;
                    Cow::Owned(inner.clone())
                }
                Cow::Owned(made) => Cow::Owned(made),
            },
        };
        current = next;
    }
    match current {
        Cow::Borrowed(v) => {
            charge_copy(total, v)?;
            Ok(v.clone())
        }
        Cow::Owned(v) => Ok(v),
    }
}

/// One member of a column path. A value that already exists is borrowed.
/// A value that is made (a table row, a column) is charged as it is made.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn step<'a>(total: &mut u64, value: &'a Value, member: &Member) -> Result<Cow<'a, Value>, Error> {
    let no_column = |column: &str| {
        Error::new(
            name::COLUMN_NOT_FOUND,
            format!("there is no column `{}`", shown(column)),
        )
        .label(format!("no column `{}`", shown(column)))
    };
    let out_of_range = |i: usize, len: usize| {
        Error::new(
            name::ROW_NOT_FOUND,
            format!(
                "there is no row {i}: the {} has {len} rows",
                value.type_name()
            ),
        )
        .label(format!("no row {i}"))
    };
    match (value, member) {
        (Value::Record(fields), Member::Name(name)) => fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| Cow::Borrowed(v))
            .ok_or_else(|| no_column(name)),
        (Value::List(items), Member::Index(i)) => items
            .get(*i)
            .map(Cow::Borrowed)
            .ok_or_else(|| out_of_range(*i, items.len())),
        (Value::Table { columns, rows }, Member::Index(i)) => {
            let row = rows.get(*i).ok_or_else(|| out_of_range(*i, rows.len()))?;
            for c in columns {
                charge(total, 1 + c.len() as u64 / 16)?;
            }
            for cell in row {
                charge_copy(total, cell)?;
            }
            Ok(Cow::Owned(Value::Record(
                columns.iter().cloned().zip(row.iter().cloned()).collect(),
            )))
        }
        (Value::Table { columns, rows }, Member::Name(name)) => {
            let at = columns
                .iter()
                .position(|c| c == name)
                .ok_or_else(|| no_column(name))?;
            for row in rows {
                charge_copy(total, &row[at])?;
            }
            Ok(Cow::Owned(Value::list(
                rows.iter().map(|row| row[at].clone()).collect(),
            )))
        }
        (Value::List(items), Member::Name(name)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let found = step(total, item, member).map_err(|_| no_column(name))?;
                charge_copy(total, &found)?;
                out.push(found.into_owned());
            }
            Ok(Cow::Owned(Value::list(out)))
        }
        (other, member) => Err(Error::new(
            name::ROW_NOT_FOUND,
            format!(
                "cannot read `.{}` of {}",
                match member {
                    Member::Name(name) => shown(name),
                    Member::Index(i) => i.to_string(),
                },
                other.type_name()
            ),
        )
        .label(format!("this is {}", other.type_name()))),
    }
}

/// A number as an f64, for mixed int and float arithmetic.
fn as_f64(value: &Value) -> Option<f64> {
    match value {
        // Mixed arithmetic is float arithmetic, as in Nushell.
        Value::Int(n) => Some(widen(*n)),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// Compare an int with a float exactly, with no rounding of the int. `None`
/// if the float is NaN. A float outside the i64 range is past every int.
fn compare_int_float(n: i64, f: f64) -> Option<Ordering> {
    // 2^63 is exact as an f64.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    if f.is_nan() {
        return None;
    }
    if f >= LIMIT {
        return Some(Ordering::Less);
    }
    if f < -LIMIT {
        return Some(Ordering::Greater);
    }
    // In range, so the cast is exact for the whole part.
    let whole = f.trunc();
    match n.cmp(&(whole as i64)) {
        Ordering::Equal => {
            // Same whole part: the fraction decides.
            let fraction = f - whole;
            Some(if fraction > 0.0 {
                Ordering::Less
            } else if fraction < 0.0 {
                Ordering::Greater
            } else {
                Ordering::Equal
            })
        }
        other => Some(other),
    }
}

/// How `<` orders two values: numbers, strings, filesizes, durations or
/// datetimes of one kind. `None` if they are of kinds that do not compare;
/// `Some(None)` if they do but are unordered (a NaN).
pub(crate) fn order(left: &Value, right: &Value) -> Option<Option<Ordering>> {
    use Value::{Duration, Filesize, Float, Int};
    Some(match (left, right) {
        (Filesize(a), Filesize(b)) | (Duration(a), Duration(b)) => a.partial_cmp(b),
        (Value::String(a), Value::String(b)) => a.partial_cmp(b),
        (Value::Datetime(a), Value::Datetime(b)) => a.unix_ms.partial_cmp(&b.unix_ms),
        (Int(a), Int(b)) => a.partial_cmp(b),
        (Int(n), Float(f)) => compare_int_float(*n, *f),
        (Float(f), Int(n)) => compare_int_float(*n, *f).map(Ordering::reverse),
        (Float(a), Float(b)) => a.partial_cmp(b),
        _ => return None,
    })
}

/// `==`: the same value. An int and a float are equal if they are the same
/// number, at any depth (`[1] == [1.0]`, as `1 == 1.0`). A walk with a
/// stack, not recursion.
fn equal(left: &Value, right: &Value) -> bool {
    use Value::{Float, Int, List, Record, Table};
    let mut stack = vec![(left, right)];
    while let Some(pair) = stack.pop() {
        match pair {
            (Int(a), Int(b)) if a != b => return false,
            (Int(n), Float(f)) | (Float(f), Int(n))
                if compare_int_float(*n, *f) != Some(Ordering::Equal) =>
            {
                return false;
            }
            (Int(_), Int(_) | Float(_)) | (Float(_), Int(_)) => {}
            (List(a), List(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                stack.extend(a.iter().zip(b));
            }
            (Record(a), Record(b)) => {
                if a.len() != b.len() || a.iter().zip(b).any(|((x, _), (y, _))| x != y) {
                    return false;
                }
                stack.extend(a.iter().zip(b).map(|((_, x), (_, y))| (x, y)));
            }
            (
                Table {
                    columns: ca,
                    rows: ra,
                },
                Table {
                    columns: cb,
                    rows: rb,
                },
            ) => {
                if ca != cb || ra.len() != rb.len() {
                    return false;
                }
                stack.extend(ra.iter().flatten().zip(rb.iter().flatten()));
            }
            (a, b) if a != b => return false,
            _ => {}
        }
    }
    true
}

/// Apply a comparison or arithmetic operator.
pub(crate) fn binary(op: Op, left: &Value, right: &Value) -> Result<Value, Error> {
    use Value::{Duration, Filesize, Float, Int};
    let overflow = || Error::new(name::OVERFLOW, "the result is too big").label("too big");
    let mismatch = || {
        let verb = match op {
            Op::Add => "add",
            Op::Sub => "subtract",
            Op::Mul => "multiply",
            Op::Div => "divide",
            _ => "compare",
        };
        Error::new(
            name::TYPE_MISMATCH,
            format!(
                "cannot {verb} {} and {}",
                left.type_name(),
                right.type_name()
            ),
        )
        .label(format!("{} and {}", left.type_name(), right.type_name()))
    };
    match op {
        Op::Eq | Op::Ne => Ok(Value::Bool(equal(left, right) == (op == Op::Eq))),
        Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let order = match order(left, right) {
                Some(order) => order,
                None => return Err(mismatch()),
            };
            // NaN compares false with everything.
            Ok(Value::Bool(order.is_some_and(|o| match op {
                Op::Lt => o.is_lt(),
                Op::Le => o.is_le(),
                Op::Gt => o.is_gt(),
                _ => o.is_ge(),
            })))
        }
        Op::Add | Op::Sub => {
            let int = |a: i64, b: i64| {
                if op == Op::Add {
                    a.checked_add(b)
                } else {
                    a.checked_sub(b)
                }
            };
            match (left, right) {
                (Int(a), Int(b)) => int(*a, *b).map(Int).ok_or_else(overflow),
                (Filesize(a), Filesize(b)) => int(*a, *b).map(Filesize).ok_or_else(overflow),
                (Duration(a), Duration(b)) => int(*a, *b).map(Duration).ok_or_else(overflow),
                (Value::String(a), Value::String(b)) if op == Op::Add => {
                    Ok(Value::String(format!("{a}{b}")))
                }
                _ => match (as_f64(left), as_f64(right)) {
                    (Some(a), Some(b)) => Ok(Float(if op == Op::Add { a + b } else { a - b })),
                    _ => Err(mismatch()),
                },
            }
        }
        Op::Mul => match (left, right) {
            (Int(a), Int(b)) => a.checked_mul(*b).map(Int).ok_or_else(overflow),
            (Filesize(a), n) | (n, Filesize(a)) if as_f64(n).is_some() => {
                scale(*a, n, false).map(Filesize).ok_or_else(overflow)
            }
            (Duration(a), n) | (n, Duration(a)) if as_f64(n).is_some() => {
                scale(*a, n, false).map(Duration).ok_or_else(overflow)
            }
            _ => match (as_f64(left), as_f64(right)) {
                (Some(a), Some(b)) => Ok(Float(a * b)),
                _ => Err(mismatch()),
            },
        },
        Op::Div => {
            if matches!(right, Int(0))
                || matches!(right, Float(f) if *f == 0.0)
                || matches!(right, Filesize(0) | Duration(0))
            {
                return Err(Error::new(name::DIVISION_BY_ZERO, "division by zero"));
            }
            match (left, right) {
                (Int(a), Int(b)) => match a.checked_rem(*b) {
                    Some(0) => a.checked_div(*b).map(Int).ok_or_else(overflow),
                    Some(_) => Ok(Float(widen(*a) / widen(*b))),
                    // `i64::MIN / -1`
                    None => Err(overflow()),
                },
                (Filesize(a), Filesize(b)) | (Duration(a), Duration(b)) => {
                    Ok(Float(widen(*a) / widen(*b)))
                }
                (Filesize(a), n) if as_f64(n).is_some() => {
                    scale(*a, n, true).map(Filesize).ok_or_else(overflow)
                }
                (Duration(a), n) if as_f64(n).is_some() => {
                    scale(*a, n, true).map(Duration).ok_or_else(overflow)
                }
                _ => match (as_f64(left), as_f64(right)) {
                    (Some(a), Some(b)) => Ok(Float(a / b)),
                    _ => Err(mismatch()),
                },
            }
        }
        Op::And | Op::Or => Err(mismatch()),
    }
}

/// `amount` times (or divided by) a number, rounded. `None` if it does not
/// fit an i64.
fn scale(amount: i64, by: &Value, divide: bool) -> Option<i64> {
    if let (Value::Int(n), false) = (by, divide) {
        return amount.checked_mul(*n);
    }
    let by = as_f64(by)?;
    let x = if divide {
        widen(amount) / by
    } else {
        widen(amount) * by
    }
    .round();
    // Checked against the i64 range, so the cast is exact.
    (x.is_finite() && x.abs() < 9.0e18).then_some(x as i64)
}
