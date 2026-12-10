//! The builtins of the Text, Formats and Math families (`docs/repo/drsh.md`,
//! "Builtins for the MVP"), except `echo`, which the evaluator runs. Their
//! names and help text are in `builtins.rs`.
//!
//! They follow Nushell (decision 0006); `grep` follows POSIX `grep -F`.
//! Each one charges the work of the text or the values it makes before it
//! makes them. Math checks every integer operation, and fails cleanly when
//! a float would be Infinity or NaN.

use crate::commands::{Args, TEXT_CAP, too_much_text};
use crate::convert::{self, Fail};
use crate::error::{Error, name};
use crate::eval::{Eval, binary, order};
use crate::filters::wrong_input;
use crate::parser::Op;
use crate::value::Value;

/// A string, or each string of a list, for the `str` and `split`
/// commands.
const STRINGS: &str = "a string, or a list of strings";

/// The words of `text`: the runs of letters, digits and `'`.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
}

fn table_cell(value: Value) -> Value {
    let text = |value: &Value| {
        Value::String(
            value
                .render(crate::surface::MAX_TEXT)
                .unwrap_or_else(|| "…".to_owned()),
        )
    };
    let sorted = |value: &Value, sort: i64| {
        Value::Record(vec![
            ("text".to_owned(), text(value)),
            ("sort".to_owned(), Value::Int(sort)),
        ])
    };
    match value {
        Value::Nothing | Value::Bool(_) | Value::Int(_) | Value::String(_) => value,
        Value::Float(f) if f.is_finite() => value,
        Value::Filesize(bytes) => sorted(&value, bytes),
        Value::Duration(ns) => sorted(&value, ns),
        Value::Datetime(at) => sorted(&value, at.unix_ms),
        other => Value::Record(vec![("text".to_owned(), text(&other))]),
    }
}

impl Eval<'_> {
    /// Apply `op` to a string input, or to each string of a list.
    fn strings<F>(&mut self, c: &Args<'_>, input: Value, mut op: F) -> Result<Value, Error>
    where
        F: FnMut(&mut Self, String) -> Result<Value, Error>,
    {
        match input {
            Value::String(s) => op(self, s),
            Value::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(s) => out.push(op(self, s)?),
                        other => return Err(wrong_input(c, STRINGS, &other)),
                    }
                }
                Ok(Value::list(out))
            }
            other => Err(wrong_input(c, STRINGS, &other)),
        }
    }

    /// Split a string input, or each string of a list, into one list.
    fn split_into<F>(&mut self, c: &Args<'_>, input: Value, mut split: F) -> Result<Value, Error>
    where
        F: FnMut(&str) -> Vec<&str>,
    {
        let texts = match input {
            Value::String(s) => vec![s],
            Value::List(items) => {
                let mut texts = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(s) => texts.push(s),
                        other => return Err(wrong_input(c, STRINGS, &other)),
                    }
                }
                texts
            }
            other => return Err(wrong_input(c, STRINGS, &other)),
        };
        let mut out = Vec::new();
        for text in &texts {
            for part in split(text) {
                // Each part is charged before it is copied.
                self.charge_bytes(part.len() as u64)?;
                out.push(Value::String(part.to_owned()));
            }
        }
        Ok(Value::List(out))
    }

    /// `lines`: a list of the lines of the text. A last line break ends the
    /// last line; it does not start an empty one.
    pub(crate) fn lines(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        self.split_into(c, input, |s| s.lines().collect())
    }

    /// `split row <separator>`, `split chars` and `split words`.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn split(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        match c.name {
            "split row" => {
                c.arity(1, Some(1))?;
                let sep = self.text_arg(&c.args[0], "a separator")?;
                if sep.is_empty() {
                    return Err(Error::new(name::BAD_ARGUMENT, "the separator is empty")
                        .label("empty")
                        .help("use `split chars` to split text into its characters")
                        .at(c.args[0].span));
                }
                self.split_into(c, input, |s| {
                    if s.len() < sep.len() {
                        vec![s]
                    } else {
                        s.split(sep.as_str()).collect()
                    }
                })
            }
            "split chars" => {
                c.arity(0, Some(0))?;
                self.split_into(c, input, |s| {
                    s.char_indices()
                        .map(|(i, ch)| &s[i..i + ch.len_utf8()])
                        .collect()
                })
            }
            _ => {
                c.arity(0, Some(0))?;
                self.split_into(c, input, |s| words(s).collect())
            }
        }
    }

    /// The `str` subcommands.
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn str(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        match c.name {
            "str upcase" | "str downcase" => {
                c.arity(0, Some(0))?;
                let up = c.name == "str upcase";
                self.strings(c, input, |e, s| {
                    // A character's case can take up to three times its bytes.
                    e.charge_bytes((s.len() as u64).saturating_mul(3))?;
                    Ok(Value::String(if up {
                        s.to_uppercase()
                    } else {
                        s.to_lowercase()
                    }))
                })
            }
            "str trim" => {
                c.arity(0, Some(0))?;
                self.strings(c, input, |e, s| {
                    e.charge_bytes(s.len() as u64)?;
                    Ok(Value::String(s.trim().to_owned()))
                })
            }
            "str length" => {
                c.arity(0, Some(0))?;
                self.strings(c, input, |_, s| {
                    Ok(Value::Int(i64::try_from(s.len()).unwrap_or(i64::MAX)))
                })
            }
            "str contains" | "str starts-with" | "str ends-with" => {
                c.arity(1, Some(1))?;
                let what = match c.name {
                    "str contains" => "a substring",
                    "str starts-with" => "a prefix",
                    _ => "a suffix",
                };
                let needle = self.text_arg(&c.args[0], what)?;
                let fold = c.has("ignore-case");
                let needle = if fold { needle.to_lowercase() } else { needle };
                self.strings(c, input, |e, s| {
                    e.charge_bytes(s.len() as u64)?;
                    let s = if fold { s.to_lowercase() } else { s };
                    Ok(Value::Bool(match c.name {
                        "str contains" => s.contains(&needle),
                        "str starts-with" => s.starts_with(&needle),
                        _ => s.ends_with(&needle),
                    }))
                })
            }
            _ => {
                c.arity(2, Some(2))?;
                let find = self.text_arg(&c.args[0], "the text to find")?;
                let with = self.text_arg(&c.args[1], "the text to put in")?;
                let all = c.has("all");
                self.strings(c, input, |e, s| {
                    // Charge for the new text before it is made.
                    let found = s
                        .matches(find.as_str())
                        .take(if all { usize::MAX } else { 1 });
                    let count = found.count() as u64;
                    let size =
                        (s.len() as u64).saturating_add(count.saturating_mul(with.len() as u64));
                    e.charge_bytes(size)?;
                    Ok(Value::String(if all {
                        s.replace(find.as_str(), &with)
                    } else {
                        s.replacen(find.as_str(), &with, 1)
                    }))
                })
            }
        }
    }

    /// `grep [--ignore-case] <text>`: the lines of a string, or the rows of
    /// a list or a table, that contain the text. A row of a table matches if
    /// any of its cells does. The text is plain, not a pattern (`grep -F`).
    #[allow(
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn grep(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let needle = self.text_arg(&c.args[0], "the text to find")?;
        let fold = c.has("ignore-case");
        let needle = if fold { needle.to_lowercase() } else { needle };
        let rows = match input {
            Value::String(s) => {
                self.charge_bytes(s.len() as u64)?;
                s.lines().map(|l| Value::String(l.to_owned())).collect()
            }
            other @ (Value::List(_) | Value::Table { .. }) => self.rows(c.name, c.at, other)?,
            other => return Err(wrong_input(c, "a string, a list or a table", &other)),
        };
        let mut kept = Vec::new();
        for row in rows {
            self.charge(1)?;
            let found = match &row {
                Value::Record(fields) => {
                    let mut found = false;
                    for (_, v) in fields {
                        if self.has_text(v, &needle, fold)? {
                            found = true;
                            break;
                        }
                    }
                    found
                }
                other => self.has_text(other, &needle, fold)?,
            };
            if found {
                kept.push(row);
            }
        }
        Ok(Value::list(kept))
    }

    /// Whether the text of `value` contains `needle`.
    fn has_text(&mut self, value: &Value, needle: &str, fold: bool) -> Result<bool, Error> {
        let text = match value {
            Value::String(s) => {
                self.charge_bytes(s.len() as u64)?;
                if !fold {
                    return Ok(s.contains(needle));
                }
                s.to_lowercase()
            }
            other => {
                let text = self.render(other)?;
                if fold { text.to_lowercase() } else { text }
            }
        };
        Ok(text.contains(needle))
    }

    /// `wrap <column>`: a record with one field, or for a list, a table
    /// with one column.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub(crate) fn wrap(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(1, Some(1))?;
        let column = self.text_arg(&c.args[0], "a column name")?;
        match input {
            rows @ (Value::List(_) | Value::Table { .. }) => {
                let rows = self.rows(c.name, c.at, rows)?;
                self.charge((rows.len() as u64).saturating_mul(1 + column.len() as u64 / 16))?;
                Ok(Value::list(
                    rows.into_iter()
                        .map(|row| Value::Record(vec![(column.clone(), row)]))
                        .collect(),
                ))
            }
            value => Ok(Value::Record(vec![(column, value)])),
        }
    }

    /// `to json`, `to toml`, `to text` and `table`.
    pub(crate) fn to(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        if c.name == "table" && c.has("interactive") {
            return self.table_surface(c, input);
        }
        let made = match c.name {
            "to json" => convert::to_json(&input, !c.has("raw"), TEXT_CAP),
            "to toml" => convert::to_toml(&input, TEXT_CAP),
            "to text" => return self.text_of(c, input).map(Value::String),
            _ => return self.draw(&input).map(Value::String),
        };
        let text = made.map_err(|e| match e {
            Fail::TooBig => too_much_text(),
            Fail::No(why) => Error::new(
                name::CANNOT_SAVE,
                format!(
                    "cannot give {} as {}: {why}",
                    input.type_name(),
                    c.name[3..].to_uppercase()
                ),
            )
            .label(format!("the input is {}", input.type_name()))
            .at(c.at),
        })?;
        self.charge_bytes(text.len() as u64)?;
        Ok(Value::String(text))
    }

    fn table_surface(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        let (columns, rows) = match input {
            Value::Table { columns, rows } => (columns, rows),
            Value::List(items) => (
                vec!["value".to_owned()],
                items.into_iter().map(|item| vec![item]).collect(),
            ),
            Value::Record(fields) => (
                vec!["key".to_owned(), "value".to_owned()],
                fields
                    .into_iter()
                    .map(|(key, value)| vec![Value::String(key), value])
                    .collect(),
            ),
            other => return Err(wrong_input(c, "a list, a table or a record", &other)),
        };
        let mut cells = Vec::with_capacity(rows.len());
        for row in rows {
            let mut out = Vec::with_capacity(row.len());
            for value in row {
                self.charge(1)?;
                out.push(table_cell(value));
            }
            cells.push(Value::List(out));
        }
        let table = Value::Record(vec![
            ("type".to_owned(), Value::String("table".to_owned())),
            ("id".to_owned(), Value::String("table".to_owned())),
            (
                "columns".to_owned(),
                Value::List(columns.into_iter().map(Value::String).collect()),
            ),
            ("rows".to_owned(), Value::List(cells)),
            ("sortable".to_owned(), Value::Bool(true)),
        ]);
        let surface = Value::Record(vec![
            (
                "surface".to_owned(),
                Value::String(crate::surface::VERSION.to_owned()),
            ),
            ("title".to_owned(), Value::String("table".to_owned())),
            ("root".to_owned(), table),
        ]);
        self.charge_copy(&surface)?;
        self.data_surface = Some(surface.clone());
        Ok(surface)
    }

    /// `to text`: a string as it is; a list or a table, one line for each
    /// item; a record, a `key: value` line for each field; other values as
    /// their compact text.
    fn text_of(&mut self, c: &Args<'_>, input: Value) -> Result<String, Error> {
        let mut out = String::new();
        let add = |e: &mut Self, out: &mut String, text: &str| {
            e.charge_bytes(text.len() as u64)?;
            if out.len().saturating_add(text.len()) > TEXT_CAP {
                return Err(too_much_text());
            }
            out.push_str(text);
            Ok(())
        };
        // A value's text, bounded by what is left of the text cap (not the
        // output cap: the text may be piped on and never printed). `add`
        // charges for it.
        let text = |e: &mut Self, out: &String, v: &Value| {
            e.charge(1)?;
            v.render(TEXT_CAP.saturating_sub(out.len()))
                .ok_or_else(too_much_text)
        };
        match input {
            Value::String(s) => return Ok(s),
            Value::Record(fields) => {
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        add(self, &mut out, "\n")?;
                    }
                    add(self, &mut out, k)?;
                    add(self, &mut out, ": ")?;
                    let text = text(self, &out, v)?;
                    add(self, &mut out, &text)?;
                }
            }
            rows @ (Value::List(_) | Value::Table { .. }) => {
                for (i, row) in self.rows(c.name, c.at, rows)?.iter().enumerate() {
                    if i > 0 {
                        add(self, &mut out, "\n")?;
                    }
                    let text = text(self, &out, row)?;
                    add(self, &mut out, &text)?;
                }
            }
            other => return self.render(&other),
        }
        Ok(out)
    }

    /// `from json` and `from toml`.
    pub(crate) fn from(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let Value::String(text) = input else {
            return Err(wrong_input(c, "a string", &input));
        };
        self.charge_bytes(text.len() as u64)?;
        let (parsed, format) = if c.name == "from json" {
            (convert::from_json(&text), "JSON")
        } else {
            (convert::from_toml(&text), "TOML")
        };
        let value = parsed.map_err(|e| {
            Error::new(
                name::CANNOT_PARSE,
                format!("the text is not valid {format}: {e}"),
            )
            .label(format!("not valid {format}"))
            .at(c.at)
        })?;
        self.charge_copy(&value)?;
        Ok(value)
    }

    /// `math sum`, `math avg`, `math min` and `math max`.
    pub(crate) fn math(&mut self, c: &Args<'_>, input: Value) -> Result<Value, Error> {
        c.arity(0, Some(0))?;
        let items = match input {
            Value::List(items) => items,
            table @ Value::Table { .. } => {
                return Err(wrong_input(c, "a list", &table)
                    .help("use `get <column>` to take one column of the table"));
            }
            other => return Err(wrong_input(c, "a list", &other)),
        };
        let ordered = matches!(c.name, "math min" | "math max");
        for item in &items {
            self.charge(1)?;
            let fits = match item {
                Value::Int(_) | Value::Filesize(_) | Value::Duration(_) => true,
                Value::Float(f) if f.is_finite() => true,
                Value::Float(_) => {
                    return Err(Error::new(
                        name::BAD_ARGUMENT,
                        format!(
                            "`{}` got a float that is not a number (NaN or Infinity)",
                            c.name
                        ),
                    )
                    .label("not a number")
                    .at(c.at));
                }
                Value::String(_) | Value::Datetime(_) => ordered,
                _ => false,
            };
            if !fits {
                let kind = item.type_name();
                let want = if ordered {
                    "numbers, filesizes, durations, strings or datetimes"
                } else {
                    "numbers, filesizes or durations"
                };
                return Err(Error::new(
                    name::TYPE_MISMATCH,
                    format!("`{}` needs a list of {want}, not of {kind}", c.name),
                )
                .label(format!("an item is {kind}"))
                .at(c.at));
            }
        }
        let n = items.len();
        let mut items = items.into_iter();
        let Some(first) = items.next() else {
            if c.name == "math sum" {
                return Ok(Value::Int(0));
            }
            return Err(Error::new(
                name::BAD_ARGUMENT,
                format!("`{}` got an empty list", c.name),
            )
            .label("the input is empty")
            .at(c.at));
        };
        let finite = |v: Value| match v {
            Value::Float(f) if !f.is_finite() => {
                Err(Error::new(name::OVERFLOW, "the result is too big")
                    .label("too big")
                    .at(c.at))
            }
            v => Ok(v),
        };
        let mut acc = first;
        for item in items {
            acc = if ordered {
                let o = order(&acc, &item).ok_or_else(|| {
                    Error::new(
                        name::TYPE_MISMATCH,
                        format!(
                            "cannot compare {} and {}",
                            acc.type_name(),
                            item.type_name()
                        ),
                    )
                    .label(format!("{} and {}", acc.type_name(), item.type_name()))
                    .at(c.at)
                })?;
                let take = match o {
                    Some(o) if c.name == "math min" => o.is_gt(),
                    Some(o) => o.is_lt(),
                    None => false,
                };
                if take { item } else { acc }
            } else {
                finite(binary(Op::Add, &acc, &item).map_err(|e| e.at(c.at))?)?
            };
        }
        if c.name == "math avg" {
            let count = Value::Int(i64::try_from(n).unwrap_or(i64::MAX));
            acc = finite(binary(Op::Div, &acc, &count).map_err(|e| e.at(c.at))?)?;
        }
        self.charge_copy(&acc)?;
        Ok(acc)
    }
}
