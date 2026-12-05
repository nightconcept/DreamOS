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
//! No integer operation can panic: each one is checked. A panic that gets
//! through anyway (a bug) is caught in [`run`]: the line fails with one line
//! of error, and the session state is not touched.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::lexer::{self, Member};
use crate::parser::{self, Block, Call, Element, Expr, Line, Op, Pipeline};
use crate::render;
use crate::value::Value;

/// The longest line, in bytes.
pub const MAX_INPUT: usize = 64 * 1024;
/// The work one line may do.
pub const MAX_STEPS: u64 = 1_000_000;
/// The deepest value a line may give, or `let` may keep.
pub const MAX_VALUE_DEPTH: usize = 128;
/// The longest output of one line, in bytes.
pub const MAX_OUTPUT: usize = 1024 * 1024;
/// The longest total wait of one line: a day.
const MAX_WAIT_MS: u64 = 86_400_000;

/// The session variables.
pub type Vars = BTreeMap<String, Value>;

/// A line that ran.
#[derive(Clone, Debug)]
pub struct Success {
    /// The text to print, empty or ending with a line break.
    pub output: String,
    /// How long to wait before the output is printed and the line ends.
    pub wait_ms: u64,
    /// The variable that `let` binds when the line ends.
    pub bind: Option<(String, Value)>,
}

/// Run one line. `Err` is a one-line message for `Error:`. The session
/// variables are only read: a line that fails, or panics, changes nothing.
pub fn run(line: &str, vars: &Vars, cols: u16) -> Result<Success, String> {
    catch_unwind(AssertUnwindSafe(|| run_line(line, vars, cols))).unwrap_or_else(|_| {
        Err("something went wrong inside the shell; the line was stopped".to_owned())
    })
}

fn run_line(line: &str, vars: &Vars, cols: u16) -> Result<Success, String> {
    if line.len() > MAX_INPUT {
        return Err(format!(
            "the line is too long (the limit is {MAX_INPUT} bytes)"
        ));
    }
    let parsed = parser::parse(lexer::lex(line)?)?;
    let mut eval = Eval {
        vars,
        scope: Vec::new(),
        rows: Vec::new(),
        steps: 0,
        wait_ms: 0,
    };
    let (value, bind) = match parsed {
        Line::Empty => (Value::Nothing, None),
        Line::Let { name, pipeline } => {
            let value = eval.pipeline(&pipeline, Value::Nothing)?;
            (Value::Nothing, Some((name, value)))
        }
        Line::Run(pipeline) => (eval.pipeline(&pipeline, Value::Nothing)?, None),
    };
    // Every step of the pipeline was checked, so `value` and `bind` are too.
    Ok(Success {
        output: terminal_text(&render::display(&value, cols, &mut eval.steps)?),
        wait_ms: eval.wait_ms,
        bind,
    })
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
pub fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(40)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(40).is_some() {
        out.push('…');
    }
    out
}

struct Eval<'v> {
    vars: &'v Vars,
    /// Block parameters, innermost last.
    scope: Vec<(String, Value)>,
    /// For each `where` that runs, the place of its row in `scope`.
    rows: Vec<usize>,
    steps: u64,
    wait_ms: u64,
}

impl Eval<'_> {
    fn charge(&mut self, steps: u64) -> Result<(), String> {
        charge(&mut self.steps, steps)
    }

    /// Charge for a copy of `value` (see [`charge_copy`]).
    fn charge_copy(&mut self, value: &Value) -> Result<(), String> {
        charge_copy(&mut self.steps, value)
    }

    /// Charge for walking `value`, and fail if it nests too deep. Run after
    /// each step of a pipeline.
    fn check(&mut self, value: &Value) -> Result<(), String> {
        charge_copy(&mut self.steps, value)
    }

    /// The text of a value, at most [`MAX_OUTPUT`] bytes, charged by length.
    fn render(&mut self, value: &Value) -> Result<String, String> {
        let text = value
            .render(MAX_OUTPUT)
            .ok_or_else(|| format!("the output is too big (the limit is {MAX_OUTPUT} bytes)"))?;
        self.charge(1 + text.len() as u64 / 16)?;
        Ok(text)
    }

    fn pipeline(&mut self, pipeline: &Pipeline, input: Value) -> Result<Value, String> {
        let mut value = input;
        for element in &pipeline.0 {
            self.charge(1)?;
            value = match element {
                Element::Expr(expr) => self.expr(expr)?,
                Element::Call(call) => self.call(call, value)?,
            };
            self.check(&value)?;
        }
        Ok(value)
    }

    fn call(&mut self, call: &Call, input: Value) -> Result<Value, String> {
        match call {
            Call::Echo(args) => self.echo(args),
            Call::Sleep(args) => self.sleep(args),
            Call::Where(cond) => self.filter(cond, input),
            Call::Each { block, keep_empty } => self.each(block, *keep_empty, input),
        }
    }

    /// `echo`: no argument gives nothing, one gives its value, and more give
    /// their texts joined by spaces.
    fn echo(&mut self, args: &[Expr]) -> Result<Value, String> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.expr(arg)?);
        }
        if values.len() < 2 {
            return Ok(values.pop().unwrap_or(Value::Nothing));
        }
        let mut text = String::new();
        for (i, value) in values.iter().enumerate() {
            if i > 0 {
                text.push(' ');
            }
            text.push_str(&self.render(value)?);
            if text.len() > MAX_OUTPUT {
                return Err(format!(
                    "the output is too big (the limit is {MAX_OUTPUT} bytes)"
                ));
            }
        }
        Ok(Value::String(text))
    }

    /// `sleep <duration>`: add to the line's wait.
    fn sleep(&mut self, args: &[Expr]) -> Result<Value, String> {
        let usage = || "sleep needs one duration, like `sleep 2sec`".to_owned();
        let [arg] = args else {
            return Err(usage());
        };
        let Value::Duration(ns) = self.expr(arg)? else {
            return Err(usage());
        };
        if ns < 0 {
            return Err("sleep needs a duration that is not negative".to_owned());
        }
        let ms = u64::try_from(ns).unwrap_or(u64::MAX).div_ceil(1_000_000);
        self.wait_ms = self.wait_ms.saturating_add(ms);
        if self.wait_ms > MAX_WAIT_MS {
            return Err("sleep can wait at most 1day in one line".to_owned());
        }
        Ok(Value::Nothing)
    }

    /// The rows of a list or table input, for `cmd`.
    fn rows(&mut self, cmd: &str, input: Value) -> Result<Vec<Value>, String> {
        let kind = input.type_name();
        if let Value::Table { columns, rows } = &input {
            // Each row becomes a record with its own copy of the column names.
            let names: u64 = columns.iter().map(|c| 1 + c.len() as u64 / 16).sum();
            self.charge(names.saturating_mul(rows.len() as u64))?;
        }
        input
            .into_rows()
            .ok_or_else(|| format!("`{cmd}` needs a list or a table as its input, not {kind}"))
    }

    /// `where <condition>`: the rows for which the condition is true. The row
    /// is also `$it`.
    fn filter(&mut self, cond: &Expr, input: Value) -> Result<Value, String> {
        let mut kept = Vec::new();
        for row in self.rows("where", input)? {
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
                    return Err(format!(
                        "the condition of `where` must be true or false, not {}",
                        other.type_name()
                    ));
                }
            }
        }
        Ok(Value::list(kept))
    }

    /// `each { |x| … }`: the block's value for each row. A block that gives
    /// nothing adds nothing, unless `--keep-empty` is set.
    fn each(&mut self, block: &Block, keep_empty: bool, input: Value) -> Result<Value, String> {
        let mut out = Vec::new();
        for row in self.rows("each", input)? {
            self.charge(1)?;
            self.charge_copy(&row)?;
            self.scope.push((block.param.clone(), row.clone()));
            let result = self.pipeline(&block.body, row);
            self.scope.pop();
            let value = result?;
            if keep_empty || value != Value::Nothing {
                out.push(value);
            }
        }
        Ok(Value::list(out))
    }

    /// Evaluate an expression. A bare column name reads the row of the
    /// innermost `where`. Each kind has its own function, so the frame that
    /// recurses stays small.
    fn expr(&mut self, expr: &Expr) -> Result<Value, String> {
        self.charge(1)?;
        match expr {
            Expr::Lit(value) => {
                self.charge_copy(value)?;
                Ok(value.clone())
            }
            Expr::Var { name, path } => self.var(name, path),
            Expr::Column(path) => self.column(path),
            Expr::Sub { pipeline, path } => self.sub(pipeline, path),
            Expr::List(items) => self.list(items),
            Expr::Record(fields) => self.record(fields),
            Expr::Not(inner) => self.not(inner),
            Expr::Binary(op @ (Op::And | Op::Or), left, right) => self.logic(*op, left, right),
            Expr::Binary(op, left, right) => self.binary(*op, left, right),
        }
    }

    fn var(&mut self, name: &str, path: &[Member]) -> Result<Value, String> {
        let value = self
            .scope
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
            .or_else(|| self.vars.get(name))
            .ok_or_else(|| format!("the variable `${}` is not defined", shown(name)))?;
        follow(&mut self.steps, value, path)
    }

    fn column(&mut self, path: &[Member]) -> Result<Value, String> {
        let row = self
            .rows
            .last()
            .and_then(|&at| self.scope.get(at))
            .map(|(_, row)| row)
            .ok_or("a bare word is a column only in the condition of `where`")?;
        follow(&mut self.steps, row, path)
    }

    fn sub(&mut self, pipeline: &Pipeline, path: &[Member]) -> Result<Value, String> {
        let value = self.pipeline(pipeline, Value::Nothing)?;
        if path.is_empty() {
            return Ok(value);
        }
        follow(&mut self.steps, &value, path)
    }

    fn list(&mut self, items: &[Expr]) -> Result<Value, String> {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            values.push(self.expr(item)?);
        }
        Ok(Value::list(values))
    }

    fn record(&mut self, fields: &[(String, Expr)]) -> Result<Value, String> {
        let mut values = Vec::with_capacity(fields.len());
        for (key, value) in fields {
            self.charge(key.len() as u64 / 16)?;
            values.push((key.clone(), self.expr(value)?));
        }
        Ok(Value::Record(values))
    }

    fn not(&mut self, inner: &Expr) -> Result<Value, String> {
        match self.expr(inner)? {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(format!("`not` needs a bool, not {}", other.type_name())),
        }
    }

    /// `and` and `or`. They skip the right side when the left decides.
    fn logic(&mut self, op: Op, left: &Expr, right: &Expr) -> Result<Value, String> {
        let left = self.bool_operand(op, left)?;
        if left == (op == Op::Or) {
            return Ok(Value::Bool(left));
        }
        Ok(Value::Bool(self.bool_operand(op, right)?))
    }

    fn binary(&mut self, op: Op, left: &Expr, right: &Expr) -> Result<Value, String> {
        let left = self.expr(left)?;
        let right = self.expr(right)?;
        let value = binary(op, &left, &right)?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    fn bool_operand(&mut self, op: Op, expr: &Expr) -> Result<bool, String> {
        match self.expr(expr)? {
            Value::Bool(b) => Ok(b),
            other => Err(format!(
                "`{}` needs bools, not {}",
                if op == Op::And { "and" } else { "or" },
                other.type_name()
            )),
        }
    }
}

/// Charge for `steps` of work.
pub(crate) fn charge(total: &mut u64, steps: u64) -> Result<(), String> {
    *total = total.saturating_add(steps);
    if *total > MAX_STEPS {
        return Err(format!(
            "the line does too much work (the limit is {MAX_STEPS} steps)"
        ));
    }
    Ok(())
}

/// Charge for a copy (or the creation) of `value`: one step per part (a
/// list item, a record field, a table cell), and one per 16 bytes of text,
/// keys and column names included. It also fails when the value nests deeper
/// than [`MAX_VALUE_DEPTH`]. The walk uses a stack, not recursion, and stops
/// as soon as the budget runs out. Call it before the copy is made.
fn charge_copy(total: &mut u64, value: &Value) -> Result<(), String> {
    let text = |s: &str| 1 + s.len() as u64 / 16;
    let too_deep =
        || format!("the value is nested too deep (the limit is {MAX_VALUE_DEPTH} levels)");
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

/// Follow a column path: `.name` reads a field (or a column of a table or a
/// list of records), and `.0` reads a row or an item. A loop, not recursion.
/// What it copies is charged before it is copied.
fn follow(total: &mut u64, value: &Value, path: &[Member]) -> Result<Value, String> {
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
fn step<'a>(total: &mut u64, value: &'a Value, member: &Member) -> Result<Cow<'a, Value>, String> {
    let no_column = |name: &str| format!("there is no column `{}`", shown(name));
    let out_of_range = |i: usize, len: usize| {
        format!(
            "there is no row {i}: the {} has {len} rows",
            value.type_name()
        )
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
        (other, member) => Err(format!(
            "cannot read `.{}` of {}",
            match member {
                Member::Name(name) => shown(name),
                Member::Index(i) => i.to_string(),
            },
            other.type_name()
        )),
    }
}

/// A number as an f64, for mixed int and float arithmetic.
fn as_f64(value: &Value) -> Option<f64> {
    match value {
        // Mixed arithmetic is float arithmetic, as in Nushell.
        Value::Int(n) => Some(*n as f64),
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

/// Apply a comparison or arithmetic operator.
fn binary(op: Op, left: &Value, right: &Value) -> Result<Value, String> {
    use Value::{Duration, Filesize, Float, Int};
    let overflow = || "the result is too big".to_owned();
    let mismatch = || {
        let verb = match op {
            Op::Add => "add",
            Op::Sub => "subtract",
            Op::Mul => "multiply",
            Op::Div => "divide",
            _ => "compare",
        };
        format!(
            "cannot {verb} {} and {}",
            left.type_name(),
            right.type_name()
        )
    };
    match op {
        Op::Eq | Op::Ne => {
            let same = match (left, right) {
                (Int(a), Int(b)) => a == b,
                (Int(n), Float(f)) | (Float(f), Int(n)) => {
                    compare_int_float(*n, *f) == Some(Ordering::Equal)
                }
                _ => left == right,
            };
            Ok(Value::Bool(same == (op == Op::Eq)))
        }
        Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let order = match (left, right) {
                (Filesize(a), Filesize(b)) | (Duration(a), Duration(b)) => a.partial_cmp(b),
                (Value::String(a), Value::String(b)) => a.partial_cmp(b),
                (Value::Datetime(a), Value::Datetime(b)) => a.unix_ms.partial_cmp(&b.unix_ms),
                (Int(a), Int(b)) => a.partial_cmp(b),
                (Int(n), Float(f)) => compare_int_float(*n, *f),
                (Float(f), Int(n)) => compare_int_float(*n, *f).map(Ordering::reverse),
                _ => match (as_f64(left), as_f64(right)) {
                    (Some(a), Some(b)) => a.partial_cmp(&b),
                    _ => return Err(mismatch()),
                },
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
                return Err("division by zero".to_owned());
            }
            match (left, right) {
                (Int(a), Int(b)) => match a.checked_rem(*b) {
                    Some(0) => a.checked_div(*b).map(Int).ok_or_else(overflow),
                    Some(_) => Ok(Float(*a as f64 / *b as f64)),
                    // `i64::MIN / -1`
                    None => Err(overflow()),
                },
                (Filesize(a), Filesize(b)) | (Duration(a), Duration(b)) => {
                    Ok(Float(*a as f64 / *b as f64))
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
        amount as f64 / by
    } else {
        amount as f64 * by
    }
    .round();
    // Checked against the i64 range, so the cast is exact.
    (x.is_finite() && x.abs() < 9.0e18).then_some(x as i64)
}
