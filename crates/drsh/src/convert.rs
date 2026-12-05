//! Plain JSON and TOML text to and from `Value`s, for `open` and `save`.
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

/// Pretty JSON text, two spaces to a level, with record keys in their
/// order. The caller has checked the value's depth.
pub fn to_json(value: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_json(&mut out, value, 0)?;
    out.push('\n');
    Ok(out)
}

fn quote(text: &str) -> String {
    Json::String(text.to_owned()).to_string()
}

fn write_json(out: &mut String, value: &Value, level: usize) -> Result<(), String> {
    let pad = |n: usize| "  ".repeat(n);
    match value {
        Value::Nothing => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) | Value::Filesize(n) | Value::Duration(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Float(f) if f.is_finite() => {
            let _ = write!(out, "{f:?}");
        }
        Value::Float(f) => return Err(format!("JSON has no form for the float {f}")),
        Value::String(s) => out.push_str(&quote(s)),
        Value::Datetime(t) => out.push_str(&quote(&clock::rfc3339(*t))),
        Value::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&pad(level + 1));
                write_json(out, item, level + 1)?;
            }
            let _ = write!(out, "\n{}]", pad(level));
        }
        Value::Record(fields) => write_object(out, fields.iter().map(|(k, v)| (k, v)), level)?,
        Value::Table { columns, rows } => {
            out.push_str("[\n");
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&pad(level + 1));
                write_object(out, columns.iter().zip(row), level + 1)?;
            }
            let _ = write!(out, "\n{}]", pad(level));
        }
    }
    Ok(())
}

fn write_object<'v>(
    out: &mut String,
    fields: impl ExactSizeIterator<Item = (&'v String, &'v Value)>,
    level: usize,
) -> Result<(), String> {
    if fields.len() == 0 {
        out.push_str("{}");
        return Ok(());
    }
    out.push_str("{\n");
    for (i, (key, value)) in fields.enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        let _ = write!(out, "{}{}: ", "  ".repeat(level + 1), quote(key));
        write_json(out, value, level + 1)?;
    }
    let _ = write!(out, "\n{}}}", "  ".repeat(level));
    Ok(())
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
pub fn to_toml(value: &Value) -> Result<String, String> {
    let Value::Record(_) = value else {
        return Err(format!(
            "TOML needs a record at the top, not {}",
            value.type_name()
        ));
    };
    let toml::Value::Table(table) = value_toml(value)? else {
        return Err("TOML needs a record at the top".to_owned());
    };
    toml::to_string(&table).map_err(|e| e.to_string())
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
