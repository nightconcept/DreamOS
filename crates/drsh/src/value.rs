//! `Value`: the data that drsh commands pass along a pipeline, and that
//! session variables hold.
//!
//! A list of records that share their columns, in the same order, is a
//! table: that is the canonical form, and [`Value::list`] builds it. A table
//! has at least one row (an empty list is a list).
//!
//! # The JSON form
//!
//! [`Value::to_json`] and [`Value::from_json`] give each value one stable,
//! tagged JSON form, for the app boundary (F2-06). JSON numbers are never
//! used, so no int or float loses precision:
//!
//! | Value | JSON |
//! |---|---|
//! | `Nothing` | `null` |
//! | `Bool` | `true`, `false` |
//! | `Int` | `{"int": "42"}` |
//! | `Float` | `{"float": "1.5"}` (also `"NaN"`, `"Infinity"`, `"-Infinity"`) |
//! | `String` | `"text"` |
//! | `Filesize` | `{"filesize": "1000"}` (bytes) |
//! | `Duration` | `{"duration": "5000000000"}` (nanoseconds) |
//! | `Datetime` | `{"datetime": {"ms": "1764879240000", "offset": -480}}` |
//! | `List` | `[…]` |
//! | `Record` | `{"record": [["name", …], …]}` (keys in order) |
//! | `Table` | `{"table": {"columns": ["name"], "rows": [[…], …]}}` |

use std::fmt::Write as _;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value as Json, json};

use crate::{Time, clock};

/// The deepest JSON that [`Value::from_json`] reads.
const JSON_DEPTH: usize = 128;

/// A drsh value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nothing,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    /// A size in bytes.
    Filesize(i64),
    /// A length of time in nanoseconds.
    Duration(i64),
    /// A moment, with the UTC offset it was taken in.
    Datetime(Time),
    List(Vec<Value>),
    /// Keys and values, in order. Keys are unique.
    Record(Vec<(String, Value)>),
    /// Rows that share the columns. Each row has one value per column.
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
    },
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
        let json = Json::deserialize(deserializer)?;
        Value::from_json(&json).map_err(serde::de::Error::custom)
    }
}

impl Value {
    /// A list in canonical form: a table if every item is a record with the
    /// same columns in the same order, else a list.
    pub fn list(items: Vec<Value>) -> Value {
        let columns = match items.first() {
            Some(Value::Record(fields)) => {
                fields.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()
            }
            _ => return Value::List(items),
        };
        let same = |v: &Value| match v {
            Value::Record(fields) => {
                fields.len() == columns.len()
                    && fields.iter().zip(&columns).all(|((k, _), c)| k == c)
            }
            _ => false,
        };
        if !items.iter().all(same) {
            return Value::List(items);
        }
        let rows = items
            .into_iter()
            .map(|item| match item {
                Value::Record(fields) => fields.into_iter().map(|(_, v)| v).collect(),
                // `same` checked that every item is a record.
                _ => Vec::new(),
            })
            .collect();
        Value::Table { columns, rows }
    }

    /// The rows of a list or a table, each row of a table as a record.
    /// `None` for any other value.
    pub fn into_rows(self) -> Option<Vec<Value>> {
        match self {
            Value::List(items) => Some(items),
            Value::Table { columns, rows } => Some(
                rows.into_iter()
                    .map(|row| Value::Record(columns.iter().cloned().zip(row).collect()))
                    .collect(),
            ),
            _ => None,
        }
    }

    /// The type name, as errors (and later `describe`) show it.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nothing => "nothing",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::String(_) => "string",
            Value::Filesize(_) => "filesize",
            Value::Duration(_) => "duration",
            Value::Datetime(_) => "datetime",
            Value::List(_) => "list",
            Value::Record(_) => "record",
            Value::Table { .. } => "table",
        }
    }

    /// The JSON form (see the module docs).
    pub fn to_json(&self) -> Json {
        match self {
            Value::Nothing => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(n) => json!({ "int": n.to_string() }),
            Value::Float(f) => json!({ "float": float_text(*f) }),
            Value::String(s) => Json::String(s.clone()),
            Value::Filesize(n) => json!({ "filesize": n.to_string() }),
            Value::Duration(n) => json!({ "duration": n.to_string() }),
            Value::Datetime(t) => {
                json!({ "datetime": { "ms": t.unix_ms.to_string(), "offset": t.offset_min } })
            }
            Value::List(items) => Json::Array(items.iter().map(Value::to_json).collect()),
            Value::Record(fields) => json!({
                "record": fields.iter().map(|(k, v)| json!([k, v.to_json()])).collect::<Vec<_>>()
            }),
            Value::Table { columns, rows } => json!({
                "table": {
                    "columns": columns,
                    "rows": rows
                        .iter()
                        .map(|row| row.iter().map(Value::to_json).collect::<Vec<_>>())
                        .collect::<Vec<_>>(),
                }
            }),
        }
    }

    /// Read the JSON form. A list comes back in canonical form. `Err` says
    /// what is wrong, in one line.
    pub fn from_json(json: &Json) -> Result<Value, String> {
        Self::from_json_at(json, JSON_DEPTH)
    }

    /// [`Value::from_json`] with `left` levels of nesting still allowed, so
    /// the recursion is bounded for any input.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn from_json_at(json: &Json, left: usize) -> Result<Value, String> {
        let bad = |what: &str| format!("not a drsh value: {what}");
        if left == 0 {
            return Err(bad("it nests too deep"));
        }
        let left = left - 1;
        Ok(match json {
            Json::Null => Value::Nothing,
            Json::Bool(b) => Value::Bool(*b),
            Json::String(s) => Value::String(s.clone()),
            Json::Number(_) => return Err(bad("a bare JSON number")),
            Json::Array(items) => Value::list(
                items
                    .iter()
                    .map(|j| Value::from_json_at(j, left))
                    .collect::<Result<_, _>>()?,
            ),
            Json::Object(map) => {
                let (tag, body) = map
                    .iter()
                    .next()
                    .filter(|_| map.len() == 1)
                    .ok_or_else(|| bad("an object needs exactly one tag"))?;
                let int = |j: &Json| {
                    j.as_str()
                        .and_then(|s| s.parse::<i64>().ok())
                        .ok_or_else(|| bad(&format!("`{tag}` needs an integer string")))
                };
                match tag.as_str() {
                    "int" => Value::Int(int(body)?),
                    "float" => Value::Float(
                        body.as_str()
                            .and_then(parse_float)
                            .ok_or_else(|| bad("`float` needs a number string"))?,
                    ),
                    "filesize" => Value::Filesize(int(body)?),
                    "duration" => Value::Duration(int(body)?),
                    "datetime" => Value::Datetime(Time {
                        unix_ms: int(&body["ms"])?,
                        offset_min: body["offset"]
                            .as_i64()
                            .and_then(|n| i32::try_from(n).ok())
                            .ok_or_else(|| bad("`datetime` needs an `offset` in minutes"))?,
                    }),
                    "record" => {
                        let mut fields: Vec<(String, Value)> = Vec::new();
                        for pair in body.as_array().ok_or_else(|| bad("`record` needs pairs"))? {
                            let key = pair[0]
                                .as_str()
                                .ok_or_else(|| bad("a record key is a string"))?;
                            if fields.iter().any(|(k, _)| k == key) {
                                return Err(bad("a record has a key twice"));
                            }
                            fields.push((key.to_owned(), Value::from_json_at(&pair[1], left)?));
                        }
                        Value::Record(fields)
                    }
                    "table" => {
                        let columns = body["columns"]
                            .as_array()
                            .and_then(|cs| {
                                cs.iter()
                                    .map(|c| c.as_str().map(str::to_owned))
                                    .collect::<Option<Vec<_>>>()
                            })
                            .ok_or_else(|| bad("`table` needs `columns` as strings"))?;
                        let mut rows = Vec::new();
                        for row in body["rows"]
                            .as_array()
                            .ok_or_else(|| bad("`table` needs `rows`"))?
                        {
                            let row = row.as_array().filter(|r| r.len() == columns.len());
                            let row =
                                row.ok_or_else(|| bad("a table row needs one value per column"))?;
                            rows.push(
                                row.iter()
                                    .map(|j| Value::from_json_at(j, left))
                                    .collect::<Result<_, _>>()?,
                            );
                        }
                        Value::Table { columns, rows }
                    }
                    other => return Err(bad(&format!("unknown tag `{other}`"))),
                }
            }
        })
    }

    /// Compact plain text, with no colors: a string as it is, nothing as no
    /// text, and anything else like `[{name: "ada", age: 36}]`. `echo`
    /// joins it, and a plain value at the end of a line prints it (tables,
    /// records and lists are drawn by `render.rs`). `None` if the text would
    /// be longer than `cap` bytes: the render stops there, so its memory is
    /// bounded.
    pub fn render(&self, cap: usize) -> Option<String> {
        match self {
            Value::Nothing => Some(String::new()),
            Value::String(s) => (s.len() <= cap).then(|| s.clone()),
            other => {
                let mut out = String::new();
                other.write_inline(&mut out, cap).then_some(out)
            }
        }
    }

    /// Compact, JSON-like text: strings are quoted. `false` once `out` would
    /// pass `cap` bytes.
    fn write_inline(&self, out: &mut String, cap: usize) -> bool {
        if out.len() > cap {
            return false;
        }
        match self {
            Value::Nothing => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Value::Float(f) => out.push_str(&float_display(*f)),
            Value::String(s) => {
                if s.len() > cap {
                    return false;
                }
                out.push_str(&Json::String(s.clone()).to_string());
            }
            Value::Filesize(n) => out.push_str(&filesize_display(*n)),
            Value::Duration(n) => out.push_str(&duration_display(*n)),
            Value::Datetime(t) => out.push_str(&clock::rfc3339(*t)),
            Value::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if !item.write_inline(out, cap) {
                        return false;
                    }
                }
                out.push(']');
            }
            Value::Record(fields) => {
                return write_record(out, cap, fields.iter().map(|(k, v)| (k, v)));
            }
            Value::Table { columns, rows } => {
                out.push('[');
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if !write_record(out, cap, columns.iter().zip(row)) {
                        return false;
                    }
                }
                out.push(']');
            }
        }
        out.len() <= cap
    }
}

fn write_record<'v>(
    out: &mut String,
    cap: usize,
    fields: impl Iterator<Item = (&'v String, &'v Value)>,
) -> bool {
    out.push('{');
    for (i, (key, value)) in fields.enumerate() {
        if key.len() > cap || out.len() > cap {
            return false;
        }
        if i > 0 {
            out.push_str(", ");
        }
        let plain = key
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_alphanumeric() || c == '_');
        if plain {
            out.push_str(key);
        } else {
            out.push_str(&Json::String(key.clone()).to_string());
        }
        out.push_str(": ");
        if !value.write_inline(out, cap) {
            return false;
        }
    }
    out.push('}');
    out.len() <= cap
}

/// The exact text of a float for the JSON form.
fn float_text(f: f64) -> String {
    if f.is_nan() {
        "NaN".to_owned()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else {
        // Rust prints the shortest text that reads back to the same double.
        format!("{f}")
    }
}

fn parse_float(text: &str) -> Option<f64> {
    match text {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        _ => text.parse().ok(),
    }
}

/// `1.5`, `2.0`, `NaN`
pub(crate) fn float_display(f: f64) -> String {
    if f.is_finite() {
        format!("{f:?}")
    } else {
        float_text(f)
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "the one int-to-float conversion; its rounding is drsh's number semantics"
)]
pub(crate) fn widen(n: i64) -> f64 {
    n as f64
}

/// `512 B`, `1.5 kB`, `3.0 MB`: decimal units, one decimal place.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub(crate) fn filesize_display(bytes: i64) -> String {
    const UNITS: [&str; 6] = ["kB", "MB", "GB", "TB", "PB", "EB"];
    if bytes.unsigned_abs() < 1000 {
        return format!("{bytes} B");
    }
    let mut size = widen(bytes) / 1000.0;
    let mut unit = 0;
    while size.abs() >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// `2sec 500ms`, `1day 3hr`, `0sec`: the non-zero parts, largest first.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub(crate) fn duration_display(ns: i64) -> String {
    const PARTS: [(u64, &str); 7] = [
        (86_400_000_000_000, "day"),
        (3_600_000_000_000, "hr"),
        (60_000_000_000, "min"),
        (1_000_000_000, "sec"),
        (1_000_000, "ms"),
        (1_000, "µs"),
        (1, "ns"),
    ];
    if ns == 0 {
        return "0sec".to_owned();
    }
    let sign = if ns < 0 { "-" } else { "" };
    let mut rest = ns.unsigned_abs();
    let mut parts = Vec::new();
    for (size, unit) in PARTS {
        if rest >= size {
            parts.push(format!("{sign}{}{unit}", rest / size));
            rest %= size;
        }
    }
    parts.join(" ")
}
