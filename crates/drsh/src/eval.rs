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
//! - [`crate::parser::MAX_DEPTH`] levels of nesting in the parser. The
//!   evaluator recurses only along the syntax tree, so it is bounded too.
//! - [`MAX_STEPS`] steps of work per line. Each expression, each row of
//!   `where` and `each`, and each part of a value that is copied (a list
//!   item, a record field, 16 bytes of a string) is one step.
//! - [`MAX_VALUE_DEPTH`] levels of nesting in a value that a line gives or
//!   that `let` keeps.

use std::collections::BTreeMap;

use crate::lexer::{self, Member};
use crate::parser::{self, Block, Call, Element, Expr, Line, Op, Pipeline};
use crate::value::Value;

/// The longest line, in bytes.
pub const MAX_INPUT: usize = 64 * 1024;
/// The work one line may do.
pub const MAX_STEPS: u64 = 1_000_000;
/// The deepest value a line may give, or `let` may keep.
pub const MAX_VALUE_DEPTH: usize = 128;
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

/// Run one line. `Err` is a one-line message for `Error:`.
pub fn run(line: &str, vars: &Vars) -> Result<Success, String> {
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
    let kept = bind.as_ref().map_or(&value, |(_, v)| v);
    if kept.deeper_than(MAX_VALUE_DEPTH) {
        return Err(format!(
            "the value is nested too deep (the limit is {MAX_VALUE_DEPTH} levels)"
        ));
    }
    Ok(Success {
        output: terminal_text(&value.render()),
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
        self.steps = self.steps.saturating_add(steps);
        if self.steps > MAX_STEPS {
            return Err(format!(
                "the line does too much work (the limit is {MAX_STEPS} steps)"
            ));
        }
        Ok(())
    }

    /// Charge for a copy of `value`: one step per part, and one per 16 bytes
    /// of text. The walk uses a stack, not recursion, and stops as soon as
    /// the budget runs out.
    fn charge_copy(&mut self, value: &Value) -> Result<(), String> {
        let mut stack = vec![value];
        while let Some(v) = stack.pop() {
            match v {
                Value::String(s) => self.charge(1 + s.len() as u64 / 16)?,
                Value::List(items) => {
                    self.charge(1)?;
                    stack.extend(items);
                }
                Value::Record(fields) => {
                    self.charge(1)?;
                    stack.extend(fields.iter().map(|(_, v)| v));
                }
                Value::Table { columns, rows } => {
                    self.charge(1 + columns.len() as u64)?;
                    stack.extend(rows.iter().flatten());
                }
                _ => self.charge(1)?,
            }
        }
        Ok(())
    }

    fn pipeline(&mut self, pipeline: &Pipeline, input: Value) -> Result<Value, String> {
        let mut value = input;
        for element in &pipeline.0 {
            self.charge(1)?;
            value = match element {
                Element::Expr(expr) => self.expr(expr)?,
                Element::Call(call) => self.call(call, value)?,
            };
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
        let texts: Vec<String> = values.iter().map(Value::render).collect();
        Ok(Value::String(texts.join(" ")))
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
    fn rows(cmd: &str, input: Value) -> Result<Vec<Value>, String> {
        let kind = input.type_name();
        input
            .into_rows()
            .ok_or_else(|| format!("`{cmd}` needs a list or a table as its input, not {kind}"))
    }

    /// `where <condition>`: the rows for which the condition is true. The row
    /// is also `$it`.
    fn filter(&mut self, cond: &Expr, input: Value) -> Result<Value, String> {
        let mut kept = Vec::new();
        for row in Self::rows("where", input)? {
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
        for row in Self::rows("each", input)? {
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
        let value = follow(value, path)?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    fn column(&mut self, path: &[Member]) -> Result<Value, String> {
        let row = self
            .rows
            .last()
            .and_then(|&at| self.scope.get(at))
            .map(|(_, row)| row)
            .ok_or("a bare word is a column only in the condition of `where`")?;
        let value = follow(row, path)?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    fn sub(&mut self, pipeline: &Pipeline, path: &[Member]) -> Result<Value, String> {
        let value = self.pipeline(pipeline, Value::Nothing)?;
        if path.is_empty() {
            return Ok(value);
        }
        let value = follow(&value, path)?;
        self.charge_copy(&value)?;
        Ok(value)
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

/// Follow a column path: `.name` reads a field (or a column of a table or a
/// list of records), and `.0` reads a row or an item. A loop, not recursion.
fn follow(value: &Value, path: &[Member]) -> Result<Value, String> {
    let mut owned: Option<Value> = None;
    for member in path {
        let current = owned.as_ref().unwrap_or(value);
        owned = Some(step(current, member)?);
    }
    Ok(owned.unwrap_or_else(|| value.clone()))
}

fn step(value: &Value, member: &Member) -> Result<Value, String> {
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
            .map(|(_, v)| v.clone())
            .ok_or_else(|| no_column(name)),
        (Value::List(items), Member::Index(i)) => items
            .get(*i)
            .cloned()
            .ok_or_else(|| out_of_range(*i, items.len())),
        (Value::Table { columns, rows }, Member::Index(i)) => rows
            .get(*i)
            .map(|row| Value::Record(columns.iter().cloned().zip(row.iter().cloned()).collect()))
            .ok_or_else(|| out_of_range(*i, rows.len())),
        (Value::Table { columns, rows }, Member::Name(name)) => {
            let at = columns
                .iter()
                .position(|c| c == name)
                .ok_or_else(|| no_column(name))?;
            Ok(Value::list(
                rows.iter().map(|row| row[at].clone()).collect(),
            ))
        }
        (Value::List(items), Member::Name(name)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(step(item, member).map_err(|_| no_column(name))?);
            }
            Ok(Value::list(out))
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
            let same = match (as_f64(left), as_f64(right)) {
                (Some(a), Some(b)) => a == b,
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
                (Int(a), Int(b)) => {
                    if a % b == 0 {
                        a.checked_div(*b).map(Int).ok_or_else(overflow)
                    } else {
                        Ok(Float(*a as f64 / *b as f64))
                    }
                }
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
