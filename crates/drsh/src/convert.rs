//! Plain JSON and TOML text to and from `Value`s, for `open`, `save`, and
//! `to`/`from` json and toml.
//!
//! This is the everyday form of the data (`{"name": "ada", "age": 36}`), not
//! the tagged JSON form of `value.rs`, which is for the app boundary.
//!
//! - JSON: `null` is nothing, a whole number that fits an i64 is an int,
//!   other numbers are floats, an object is a record and an array a list.
//! - TOML: a table is a record, an array a list, and a date or time its
//!   text.
//! - Saved: a filesize is its bytes, a duration its nanoseconds, and a
//!   datetime its RFC 3339 text. A float that is not finite, and nothing in
//!   TOML, cannot be saved.
//!
//! Every walk is bounded: JSON is read with serde_json's nesting limit
//! (128), TOML text is checked for nesting before it is parsed, and values
//! never nest deeper than the line's value depth limit (128).

use std::fmt::Write as _;

use serde_json::Value as Json;

use crate::clock;
use crate::eval::MAX_VALUE_DEPTH;
use crate::value::Value;

/// Read JSON text. `Err` is the parser's message.
pub fn from_json(text: &str) -> Result<Value, String> {
    let json: Json = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok(json_value(&json))
}

/// serde_json stops at 128 levels, so this recursion is bounded.
fn json_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Nothing,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::list(items.iter().map(json_value).collect()),
        Json::Object(map) => Value::Record(
            map.iter()
                .map(|(k, v)| (k.clone(), json_value(v)))
                .collect(),
        ),
    }
}

/// Why a value could not be written as text.
#[derive(Debug)]
pub enum Fail {
    /// The format has no form for a part of the value. The text says why.
    No(String),
    /// The text would be longer than the cap.
    TooBig,
}

/// JSON text, with record keys in their order: pretty (two spaces to a
/// level, as Nushell's `to json`) or compact (`--raw`, one line with no
/// spaces). No line break at the end. The caller has checked the value's
/// depth. It stops with [`Fail::TooBig`] once the text passes `cap` bytes,
/// so the memory it uses is bounded.
pub fn to_json(value: &Value, pretty: bool, cap: usize) -> Result<String, Fail> {
    let mut out = JsonWriter {
        out: String::new(),
        pretty,
        cap,
    };
    out.value(value, 0)?;
    Ok(out.out)
}

fn quote(text: &str) -> String {
    Json::String(text.to_owned()).to_string()
}

/// The JSON writer's state.
struct JsonWriter {
    out: String,
    pretty: bool,
    cap: usize,
}

impl JsonWriter {
    fn check(&self) -> Result<(), Fail> {
        if self.out.len() > self.cap {
            return Err(Fail::TooBig);
        }
        Ok(())
    }

    /// A line break and the padding of `level`, when pretty.
    fn newline(&mut self, level: usize) -> Result<(), Fail> {
        if self.pretty {
            self.out.push('\n');
            for _ in 0..level {
                self.out.push_str("  ");
            }
        }
        self.check()
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn value(&mut self, value: &Value, level: usize) -> Result<(), Fail> {
        self.check()?;
        match value {
            Value::Nothing => self.out.push_str("null"),
            Value::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) | Value::Filesize(n) | Value::Duration(n) => {
                let _ = write!(self.out, "{n}");
            }
            Value::Float(f) if f.is_finite() => {
                let _ = write!(self.out, "{f:?}");
            }
            Value::Float(f) => return Err(Fail::No(format!("JSON has no form for the float {f}"))),
            Value::String(s) => {
                if s.len() > self.cap {
                    return Err(Fail::TooBig);
                }
                self.out.push_str(&quote(s));
            }
            Value::Datetime(t) => self.out.push_str(&quote(&clock::rfc3339(*t))),
            Value::List(items) => {
                if items.is_empty() {
                    self.out.push_str("[]");
                    return Ok(());
                }
                self.out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.newline(level + 1)?;
                    self.value(item, level + 1)?;
                }
                self.newline(level)?;
                self.out.push(']');
            }
            Value::Record(fields) => self.object(fields.iter().map(|(k, v)| (k, v)), level)?,
            Value::Table { columns, rows } => {
                self.out.push('[');
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.newline(level + 1)?;
                    self.object(columns.iter().zip(row), level + 1)?;
                }
                self.newline(level)?;
                self.out.push(']');
            }
        }
        self.check()
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn object<'v>(
        &mut self,
        fields: impl ExactSizeIterator<Item = (&'v String, &'v Value)>,
        level: usize,
    ) -> Result<(), Fail> {
        if fields.len() == 0 {
            self.out.push_str("{}");
            return Ok(());
        }
        self.out.push('{');
        for (i, (key, value)) in fields.enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.newline(level + 1)?;
            if key.len() > self.cap {
                return Err(Fail::TooBig);
            }
            self.out.push_str(&quote(key));
            self.out.push_str(if self.pretty { ": " } else { ":" });
            self.value(value, level + 1)?;
        }
        self.newline(level)?;
        self.out.push('}');
        Ok(())
    }
}

/// Read TOML text. `Err` is the parser's message.
pub fn from_toml(text: &str) -> Result<Value, String> {
    if toml_depth(text) > MAX_VALUE_DEPTH {
        return Err(format!(
            "it nests too deep (the limit is {MAX_VALUE_DEPTH} levels)"
        ));
    }
    let table: toml::Table = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    Ok(toml_table(&table))
}

/// The deepest nesting of `[` and `{` in TOML text, outside strings and
/// comments. A table header like `[a.b]` counts as one level, which is
/// fine for a bound.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn toml_depth(text: &str) -> usize {
    let mut depth: usize = 0;
    let mut most = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '[' | '{' => {
                depth += 1;
                most = most.max(depth);
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            '#' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '"' | '\'' => {
                let quote = c;
                while let Some(c) = chars.next() {
                    if c == '\\' && quote == '"' {
                        chars.next();
                    } else if c == quote || c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    most
}

/// Bounded by [`toml_depth`], checked before the parse.
fn toml_value(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(n) => Value::Int(*n),
        toml::Value::Float(f) => Value::Float(*f),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => Value::list(items.iter().map(toml_value).collect()),
        toml::Value::Table(table) => toml_table(table),
    }
}

fn toml_table(table: &toml::Table) -> Value {
    Value::Record(
        table
            .iter()
            .map(|(k, v)| (k.clone(), toml_value(v)))
            .collect(),
    )
}

/// TOML text. The value must be a record, as TOML's top level is a table.
/// Each nested table gets a header with its whole path, so the text can be
/// far longer than the value: its size is bounded before it is made, and
/// [`Fail::TooBig`] if it could pass `cap` bytes.
pub fn to_toml(value: &Value, cap: usize) -> Result<String, Fail> {
    let Value::Record(_) = value else {
        return Err(Fail::No(format!(
            "TOML needs a record at the top, not {}",
            value.type_name()
        )));
    };
    if toml_bound(value) > cap {
        return Err(Fail::TooBig);
    }
    let toml::Value::Table(table) = value_toml(value).map_err(Fail::No)? else {
        return Err(Fail::No("TOML needs a record at the top".to_owned()));
    };
    let text = toml::to_string(&table).map_err(|e| Fail::No(e.to_string()))?;
    if text.len() > cap {
        return Err(Fail::TooBig);
    }
    Ok(text)
}

/// A bound on the length of the TOML text of `value`: every part written
/// with room for quotes and escapes, and for each record or row, the whole
/// path above it again (its header). A walk with a stack.
fn toml_bound(value: &Value) -> usize {
    let text = |s: &str| s.len().saturating_mul(6).saturating_add(8);
    let mut total: usize = 0;
    // A value, and the length of the path of keys above it.
    let mut stack = vec![(value, 0usize)];
    while let Some((v, path)) = stack.pop() {
        total = total.saturating_add(match v {
            Value::String(s) => path.saturating_add(text(s)),
            Value::Record(fields) => {
                for (k, v) in fields {
                    stack.push((v, path.saturating_add(text(k))));
                }
                path.saturating_add(8)
            }
            Value::List(items) => {
                for v in items {
                    stack.push((v, path));
                }
                8
            }
            Value::Table { columns, rows } => {
                for row in rows {
                    for (c, v) in columns.iter().zip(row) {
                        stack.push((v, path.saturating_add(text(c))));
                    }
                }
                path.saturating_add(8).saturating_mul(rows.len().max(1))
            }
            _ => path.saturating_add(48),
        });
    }
    total
}

fn value_toml(value: &Value) -> Result<toml::Value, String> {
    Ok(match value {
        Value::Nothing => return Err("TOML has no form for nothing (null)".to_owned()),
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Int(n) | Value::Filesize(n) | Value::Duration(n) => toml::Value::Integer(*n),
        Value::Float(f) if f.is_finite() => toml::Value::Float(*f),
        Value::Float(f) => return Err(format!("this TOML has no form for the float {f}")),
        Value::String(s) => toml::Value::String(s.clone()),
        Value::Datetime(t) => toml::Value::String(clock::rfc3339(*t)),
        Value::List(items) => {
            toml::Value::Array(items.iter().map(value_toml).collect::<Result<_, _>>()?)
        }
        Value::Record(fields) => {
            let mut table = toml::Table::new();
            for (k, v) in fields {
                table.insert(k.clone(), value_toml(v)?);
            }
            toml::Value::Table(table)
        }
        Value::Table { columns, rows } => {
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let mut table = toml::Table::new();
                for (k, v) in columns.iter().zip(row) {
                    table.insert(k.clone(), value_toml(v)?);
                }
                out.push(toml::Value::Table(table));
            }
            toml::Value::Array(out)
        }
    })
}
