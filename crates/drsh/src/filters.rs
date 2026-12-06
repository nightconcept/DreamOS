//! The builtins of the Filters family (`docs/repo/drsh.md`, "Builtins for
//! the MVP"), except `where` and `each`, which the evaluator runs. Their
//! names and help text are in `builtins.rs`.
//!
//! They follow Nushell (decision 0006). Each one charges the work of what
//! it copies or makes before it makes it, so a line stays inside its limits
//! however big its input is. None of them recurses into a value: `flatten`
//! lifts one level only.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::commands::Args;
use crate::error::{Error, Span, name};
use crate::eval::{Eval, cost, order, shown};
use crate::lexer::Member;
use crate::parser::Kind;
use crate::value::Value;

/// A column name argument and its place.
type Column = (String, Span);

/// The error for an input of the wrong type.
pub(crate) fn wrong_input(c: &Args<'_>, want: &str, got: &Value) -> Error {
    let kind = got.type_name();
    Error::new(
        name::TYPE_MISMATCH,
        format!("`{}` needs {want} as its input, not {kind}", c.name),
    )
    .label(format!("the input is {kind}"))
    .at(c.at)
}

fn no_column(column: &str) -> Error {
    Error::new(
        name::COLUMN_NOT_FOUND,
        format!("there is no column `{}`", shown(column)),
    )
    .label(format!("no column `{}`", shown(column)))
}

/// The error for a row that is not a record, for a command that reads
/// columns.
fn not_a_record(c: &Args<'_>, row: &Value) -> Error {
    let kind = row.type_name();
    Error::new(
        name::TYPE_MISMATCH,
        format!("`{}` needs rows that are records, not {kind}", c.name),
    )
    .label(format!("a row is {kind}"))
    .at(c.at)
}

/// The order of kinds when `sort-by` meets values of different kinds.
fn rank(value: &Value) -> u8 {
    match value {
        Value::Bool(_) => 0,
        Value::Int(_) | Value::Float(_) => 1,
        Value::Filesize(_) => 2,
        Value::Duration(_) => 3,
        Value::Datetime(_) => 4,
        Value::String(_) => 5,
        Value::List(_) => 6,
        Value::Record(_) => 7,
        Value::Table { .. } => 8,
        Value::Nothing => 9,
    }
}

/// A total order of values, for sorting: by kind, then by value. A NaN
/// comes after every other number. Lists, records and tables of one kind
/// are equal, so they keep their order.
pub(crate) fn sort_order(a: &Value, b: &Value) -> Ordering {
    let by_kind = rank(a).cmp(&rank(b));
    if by_kind != Ordering::Equal {
        return by_kind;
    }
    let nan = |v: &Value| matches!(v, Value::Float(f) if f.is_nan());
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::List(_) | Value::Record(_) | Value::Table { .. } | Value::Nothing, _) => {
            Ordering::Equal
        }
        _ => match order(a, b) {
            Some(Some(o)) => o,
            _ => nan(a).cmp(&nan(b)),
        },
    }
}

/// Steps to sort `n` items: about `n log n` comparisons.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn sort_steps(n: usize) -> u64 {
    let n = n as u64;
    n.saturating_mul(u64::from(u64::BITS - n.leading_zeros()) + 1)
}

/// A cell path written as text: `items.0.name`.
fn cell_path(text: &str) -> Option<Vec<Member>> {
    text.split('.')
        .map(|part| match part.parse::<usize>() {
            _ if part.is_empty() => None,
            Ok(i) if part.bytes().all(|b| b.is_ascii_digit()) => Some(Member::Index(i)),
            _ => Some(Member::Name(part.to_owned())),
        })
        .collect()
}

/// Lift the fields of each record field of `fields` up one level. A lifted
/// name that is already taken gets the outer name in front: `a_b`.
fn lift(fields: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let mut taken: HashSet<String> = fields
        .iter()
        .filter(|(_, v)| !matches!(v, Value::Record(_)))
        .map(|(k, _)| k.clone())
        .collect();
    let mut out: Vec<(String, Value)> = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        match value {
            Value::Record(inner) => {
                for (k, v) in inner {
                    let mut name = if taken.contains(&k) {
                        format!("{key}_{k}")
                    } else {
                        k
                    };
                    while taken.contains(&name) {
                        name.push('_');
                    }
                    taken.insert(name.clone());
                    out.push((name, v));
                }
            }
            value => out.push((key, value)),
        }
    }
    out
}

impl Eval<'_> {
    /// The column name arguments.
    fn column_args(&mut self, c: &Args<'_>) -> Result<Vec<Column>, Error> {
        let mut columns: Vec<Column> = Vec::with_capacity(c.args.len());
        for arg in c.args {
            let column = self.text_arg(arg, "a column name")?;
            if !columns.iter().any(|(n, _)| *n == column) {
                columns.push((column, arg.span));
            }
        }
        Ok(columns)
    }

    /// The rows of a list or a table input, each one a record.
    fn records(&mut self, c: &Args<'_>, input: Value) -> Result<Vec<Vec<(String, Value)>>, Error> {
        let rows = self.rows(c.name, c.at, input)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            match row {
                Value::Record(fields) => out.push(fields),
                other => return Err(not_a_record(c, &other)),
            }
        }
        Ok(out)
    }

    /// `select <column>...` and `reject <column>...`. A column that no row
    /// has is an error. With `select`, a row that lacks a column that other
    /// rows have gets nothing in it, as in Nushell.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn select(
        &mut self,
        c: &Args<'_>,
        input: Value,
        keep: bool,
    ) -> Result<Value, Error> {
        c.arity(1, None)?;
        let columns = self.column_args(c)?;
        let single = matches!(input, Value::Record(_));
        let rows = match input {
            Value::Record(fields) => vec![fields],
            Value::List(_) | Value::Table { .. } => self.records(c, input)?,
            other => return Err(wrong_input(c, "a record or a table", &other)),
        };
        let width = rows.first().map_or(0, Vec::len);
        self.charge((rows.len() as u64).saturating_mul((columns.len() + width) as u64))?;
        for (column, span) in &columns {
            if !rows.is_empty() && !rows.iter().any(|f| f.iter().any(|(k, _)| k == column)) {
                return Err(no_column(column).at(*span));
            }
        }
        let mut out = Vec::with_capacity(rows.len());
        for mut fields in rows {
            let fields = if keep {
                columns
                    .iter()
                    .map(|(column, _)| {
                        let value = fields
                            .iter_mut()
                            .find(|(k, _)| k == column)
                            .map_or(Value::Nothing, |(_, v)| {
                                std::mem::replace(v, Value::Nothing)
                            });
                        (column.clone(), value)
                    })
                    .collect()
            } else {
                fields.retain(|(k, _)| !columns.iter().any(|(c, _)| c == k));
                fields
            };
            out.push(Value::Record(fields));
        }
        if single {
            return Ok(out.pop().unwrap_or(Value::Nothing));
        }
        Ok(Value::list(out))
    }

    /// `get <path>`: the value at a cell path, like `items.0.name`.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn get(&mut self, c: &Args<'_>, input: &Value) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let arg = &c.args[0];
        let path = match self.expr(arg)? {
            // A quoted name is one name, dots and all, as in Nushell.
            Value::String(s) if matches!(arg.kind, Kind::Quoted(_)) => Some(vec![Member::Name(s)]),
            Value::Int(n) => match usize::try_from(n) {
                Ok(i) => Some(vec![Member::Index(i)]),
                Err(_) => None,
            },
            Value::String(s) => cell_path(&s),
            other => {
                return Err(Error::new(
                    name::TYPE_MISMATCH,
                    format!(
                        "`get` needs a cell path, like `items.0`, not {}",
                        other.type_name()
                    ),
                )
                .label(format!("this is {}", other.type_name()))
                .at(arg.span));
            }
        };
        let path = path.ok_or_else(|| {
            Error::new(
                name::BAD_ARGUMENT,
                "a cell path is names and row numbers joined by dots, like `items.0.name`",
            )
            .label("not a cell path")
            .at(arg.span)
        })?;
        self.follow_path(input, &path).map_err(|e| e.at(arg.span))
    }

    /// `sort-by [--reverse] [column]...`. With no column, the rows are
    /// sorted by their values. The sort is stable.
    pub(crate) fn sort_by(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        let columns = self.column_args(c)?;
        let rows = self.rows(c.name, c.at, input)?;
        let mut keyed = Vec::with_capacity(rows.len());
        for row in rows {
            let mut key = Vec::with_capacity(columns.len());
            for (column, span) in &columns {
                let Value::Record(fields) = &row else {
                    return Err(not_a_record(c, &row));
                };
                let value = fields
                    .iter()
                    .find(|(k, _)| k == column)
                    .map(|(_, v)| v)
                    .ok_or_else(|| no_column(column).at(*span))?;
                self.charge_copy(value)?;
                key.push(value.clone());
            }
            keyed.push((key, row));
        }
        let per = columns.len().max(1) as u64;
        self.charge(sort_steps(keyed.len()).saturating_mul(per))?;
        let reverse = c.has("reverse");
        keyed.sort_by(|(ka, a), (kb, b)| {
            let o = if columns.is_empty() {
                sort_order(a, b)
            } else {
                ka.iter()
                    .zip(kb)
                    .map(|(x, y)| sort_order(x, y))
                    .find(|o| *o != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            };
            if reverse { o.reverse() } else { o }
        });
        Ok(Value::list(keyed.into_iter().map(|(_, row)| row).collect()))
    }

    /// The count argument of `first`, `last` and `skip`, if given.
    fn count_arg(&mut self, c: &Args<'_>) -> Result<Option<usize>, Error> {
        c.arity(0, Some(1))?;
        let Some(arg) = c.args.first() else {
            return Ok(None);
        };
        match self.expr(arg)? {
            Value::Int(n) => usize::try_from(n).map(Some).map_err(|_| {
                Error::new(
                    name::BAD_ARGUMENT,
                    format!("`{}` needs a count that is not negative", c.name),
                )
                .label("negative")
                .at(arg.span)
            }),
            other => Err(Error::new(
                name::TYPE_MISMATCH,
                format!(
                    "`{}` needs a count, an int, not {}",
                    c.name,
                    other.type_name()
                ),
            )
            .label(format!("this is {}", other.type_name()))
            .at(arg.span)),
        }
    }

    /// `first [n]` and `last [n]`: with no count, the row itself; with a
    /// count, a list of at most that many rows.
    pub(crate) fn first_or_last(
        &mut self,
        c: &Args<'_>,
        input: Value,
        first: bool,
    ) -> Result<Value, Error> {
        let count = self.count_arg(c)?;
        let mut rows = self.rows(c.name, c.at, input)?;
        match count {
            None => {
                let row = if first {
                    rows.into_iter().next()
                } else {
                    rows.pop()
                };
                row.ok_or_else(|| {
                    Error::new(
                        name::ROW_NOT_FOUND,
                        format!("`{}` got an empty list", c.name),
                    )
                    .label("the input is empty")
                    .at(c.at)
                })
            }
            Some(n) if first => {
                rows.truncate(n);
                Ok(Value::list(rows))
            }
            Some(n) => {
                let from = rows.len().saturating_sub(n);
                Ok(Value::list(rows.split_off(from)))
            }
        }
    }

    /// `skip [n]`: the rows after the first `n` (1 with no count).
    pub(crate) fn skip(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        let n = self.count_arg(c)?.unwrap_or(1);
        let rows = self.rows(c.name, c.at, input)?;
        Ok(Value::list(rows.into_iter().skip(n).collect()))
    }

    /// `length`: the number of rows. Nothing has none.
    pub(crate) fn length(&mut self, c: &Args<'_>, input: &Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let n = match input {
            Value::List(items) => items.len(),
            Value::Table { rows, .. } => rows.len(),
            Value::Nothing => 0,
            other => {
                let mut e = wrong_input(c, "a list or a table", other);
                if matches!(other, Value::String(_)) {
                    e = e.help("use `str length` for the length of text");
                }
                return Err(e);
            }
        };
        Ok(Value::Int(i64::try_from(n).unwrap_or(i64::MAX)))
    }

    /// `reverse`
    pub(crate) fn reverse(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        match input {
            Value::Table { columns, mut rows } => {
                rows.reverse();
                Ok(Value::Table { columns, rows })
            }
            Value::List(mut items) => {
                items.reverse();
                Ok(Value::List(items))
            }
            other => Err(wrong_input(c, "a list or a table", &other)),
        }
    }

    /// `uniq`: each row once, in the order it first comes.
    pub(crate) fn uniq(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let rows = self.rows(c.name, c.at, input)?;
        let mut seen = HashSet::with_capacity(rows.len());
        let mut out = Vec::new();
        for row in rows {
            // The key is the row's tagged JSON text: about its size again.
            self.charge_copy(&row)?;
            if seen.insert(row.to_json().to_string()) {
                out.push(row);
            }
        }
        Ok(Value::list(out))
    }

    /// `group-by [column]`: a record with one table (or list) for each
    /// value of the column, by its text, in the order the values first come.
    /// With no column, the rows are grouped by their own values.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn group_by(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(1))?;
        let column = self.column_args(c)?.pop();
        let rows = self.rows(c.name, c.at, input)?;
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
        for row in rows {
            let key = match &column {
                Some((column, span)) => {
                    let Value::Record(fields) = &row else {
                        return Err(not_a_record(c, &row));
                    };
                    fields
                        .iter()
                        .find(|(k, _)| k == column)
                        .map(|(_, v)| v)
                        .ok_or_else(|| no_column(column).at(*span))?
                }
                None => &row,
            };
            if matches!(key, Value::List(_) | Value::Record(_) | Value::Table { .. }) {
                return Err(Error::new(
                    name::TYPE_MISMATCH,
                    format!("`group-by` cannot group by a {}", key.type_name()),
                )
                .label(format!("a value is a {}", key.type_name()))
                .at(c.at));
            }
            let key = self.render(key)?;
            self.charge(1)?;
            match index.get(&key) {
                Some(&at) => groups[at].1.push(row),
                None => {
                    self.charge_bytes(key.len() as u64)?;
                    index.insert(key.clone(), groups.len());
                    groups.push((key, vec![row]));
                }
            }
        }
        Ok(Value::Record(
            groups
                .into_iter()
                .map(|(k, rows)| (k, Value::list(rows)))
                .collect(),
        ))
    }

    /// `flatten`: one level. Items that are lists or tables are spliced
    /// into the list. In a record or a row, the fields of a record field
    /// are lifted (`a_b` if the name is taken), and a list field gives one
    /// row for each of its items (a table field, one for each of its rows,
    /// with their fields lifted).
    pub(crate) fn flatten(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let (items, single) = match input {
            Value::Record(fields) => (vec![Value::Record(fields)], true),
            Value::List(_) | Value::Table { .. } => (self.rows(c.name, c.at, input)?, false),
            other => return Err(wrong_input(c, "a list, a table or a record", &other)),
        };
        let mut out = Vec::new();
        let mut expanded = false;
        for item in items {
            self.charge(1)?;
            match item {
                Value::List(inner) => out.extend(inner),
                inner @ Value::Table { .. } => {
                    out.extend(self.rows(c.name, c.at, inner)?);
                }
                Value::Record(fields) => {
                    let rows = self.expand(fields)?;
                    expanded |= rows.len() != 1;
                    out.extend(rows);
                }
                other => out.push(other),
            }
        }
        if single && !expanded {
            return Ok(out.pop().unwrap_or(Value::Nothing));
        }
        Ok(Value::list(out))
    }

    /// The rows that one record flattens to (see [`Eval::flatten`]).
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn expand(&mut self, fields: Vec<(String, Value)>) -> Result<Vec<Value>, Error> {
        // For each field, the values it takes: one, or one per item.
        let mut choices: Vec<(String, Vec<Value>)> = Vec::with_capacity(fields.len());
        let mut count: u64 = 1;
        for (key, value) in fields {
            let values = match value {
                Value::List(items) if items.is_empty() => vec![Value::Nothing],
                Value::List(items) => items,
                table @ Value::Table { .. } => table.into_rows().unwrap_or_default(),
                value => vec![value],
            };
            count = count.saturating_mul(values.len() as u64);
            choices.push((key, values));
        }
        // Every row is a copy: charge for all of them before they are made,
        // each field at the cost of its biggest value.
        let mut width: u64 = 1;
        for (_, values) in &choices {
            let mut most = 0;
            for v in values {
                most = most.max(cost(v)?);
            }
            width = width.saturating_add(1 + most);
        }
        self.charge(count.saturating_mul(width))?;
        let mut rows: Vec<Vec<(String, Value)>> = vec![Vec::new()];
        for (key, values) in choices {
            if values.len() == 1 {
                let value = values.into_iter().next().unwrap_or(Value::Nothing);
                for row in &mut rows {
                    row.push((key.clone(), value.clone()));
                }
                continue;
            }
            let mut next = Vec::with_capacity(rows.len().saturating_mul(values.len()));
            for row in rows {
                for value in &values {
                    let mut row = row.clone();
                    row.push((key.clone(), value.clone()));
                    next.push(row);
                }
            }
            rows = next;
        }
        Ok(rows
            .into_iter()
            .map(|row| Value::Record(lift(row)))
            .collect())
    }

    /// `columns`: the column names of a record or a table. For a list of
    /// records, every name any of them has, in the order they first come.
    pub(crate) fn columns(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let names: Vec<String> = match input {
            Value::Record(fields) => fields.into_iter().map(|(k, _)| k).collect(),
            Value::Table { columns, .. } => columns,
            Value::List(items) => {
                let mut names: Vec<String> = Vec::new();
                let mut seen = HashSet::new();
                for item in &items {
                    let Value::Record(fields) = item else {
                        return Err(not_a_record(c, item));
                    };
                    self.charge(fields.len() as u64)?;
                    for (k, _) in fields {
                        if seen.insert(k.as_str()) {
                            names.push(k.clone());
                        }
                    }
                }
                names
            }
            other => return Err(wrong_input(c, "a record or a table", &other)),
        };
        for n in &names {
            self.charge_bytes(n.len() as u64)?;
        }
        Ok(Value::List(names.into_iter().map(Value::String).collect()))
    }

    /// `insert <column> <value | block>` and `update <column> <value |
    /// block>`. The block runs for each row with the row as its parameter.
    /// Its input is the row for `insert`, and the column's value for
    /// `update` (Nushell's `$in`).
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn insert_or_update(
        &mut self,
        c: &Args<'_>,
        input: Value,
        insert: bool,
    ) -> Result<Value, Error> {
        if c.block.is_some() {
            c.arity(1, Some(1))?;
        } else {
            c.arity(2, Some(2))?;
        }
        let column = self.text_arg(&c.args[0], "a column name")?;
        let span = c.args[0].span;
        let fixed = match c.args.get(1) {
            Some(arg) => Some(self.expr(arg)?),
            None => None,
        };
        let single = matches!(input, Value::Record(_));
        let rows = match input {
            Value::Record(fields) => vec![fields],
            Value::List(_) | Value::Table { .. } => self.records(c, input)?,
            other => return Err(wrong_input(c, "a record or a table", &other)),
        };
        let mut out = Vec::with_capacity(rows.len());
        for mut fields in rows {
            self.charge(1 + fields.len() as u64)?;
            let at = fields.iter().position(|(k, _)| *k == column);
            match (at, insert) {
                (Some(_), true) => {
                    return Err(Error::new(
                        name::ALREADY_EXISTS,
                        format!("the column `{}` already exists", shown(&column)),
                    )
                    .label("already exists")
                    .help("use `update` to change it")
                    .at(span));
                }
                (None, false) => {
                    return Err(no_column(&column).help("use `insert` to add it").at(span));
                }
                _ => {}
            }
            let value = match (&fixed, c.block) {
                (Some(value), _) => {
                    self.charge_copy(value)?;
                    value.clone()
                }
                (None, Some(block)) => {
                    // The row and the block's input are copies: charge
                    // for them before they are made.
                    for (k, v) in &fields {
                        self.charge_bytes(k.len() as u64)?;
                        self.charge_copy(v)?;
                    }
                    let row = Value::Record(fields.clone());
                    let input = match at {
                        Some(at) => {
                            self.charge_copy(&fields[at].1)?;
                            fields[at].1.clone()
                        }
                        None => {
                            self.charge_copy(&row)?;
                            row.clone()
                        }
                    };
                    self.run_block(block, row, input)?
                }
                // `arity` checked that there is a value or a block.
                (None, None) => Value::Nothing,
            };
            match at {
                Some(at) => fields[at].1 = value,
                None => {
                    self.charge_bytes(column.len() as u64)?;
                    fields.push((column.clone(), value));
                }
            }
            out.push(Value::Record(fields));
        }
        if single {
            return Ok(out.pop().unwrap_or(Value::Nothing));
        }
        Ok(Value::list(out))
    }
}
