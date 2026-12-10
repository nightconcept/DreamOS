//! `surface/1`: the declarative UI tree that an app's `view(state)` gives,
//! and that a line may give (`ls | table --interactive`). drsh checks every
//! tree here before it leaves the shell: only the eight primitives, only
//! their props, each of the right type, a unique stable id on each node,
//! no raw HTML and no script URL in any text, and the size limits. What
//! passes is plain JSON in one normal form, which the page draws with DOM
//! text nodes only. The schema is in `docs/repo/surfaces.md`.

use std::collections::BTreeSet;

use serde_json::{Map, Value as Json, json};

use crate::eval::shown;
use crate::value::Value;

/// The version of the schema, the `surface` field of a tree.
pub const VERSION: &str = "surface/1";

/// The most nodes in one tree.
pub const MAX_NODES: usize = 1000;
/// The deepest nesting of nodes; the root is at depth 1.
pub const MAX_DEPTH: usize = 32;
/// The longest text of one prop or cell, in bytes.
pub const MAX_TEXT: usize = 4096;
/// The most text of a whole tree, in bytes.
pub const MAX_TREE_TEXT: usize = 1 << 20;
/// The most cells of all tables in a tree.
pub const MAX_CELLS: usize = 20_000;
/// The most columns of a table.
pub const MAX_COLUMNS: usize = 64;
/// The longest id, and the longest title.
pub const MAX_ID: usize = 64;

pub mod name {
    pub const NOT_A_SURFACE: &str = "drsh::surface::not_a_surface";
    pub const VERSION: &str = "drsh::surface::version";
    pub const UNKNOWN_NODE: &str = "drsh::surface::unknown_node";
    pub const BAD_PROP: &str = "drsh::surface::bad_prop";
    pub const HTML: &str = "drsh::surface::html";
    pub const TOO_BIG: &str = "drsh::surface::too_big";
}

/// The eight primitives of `surface/1`.
pub const NODES: [&str; 8] = [
    "text", "button", "input", "list", "table", "row", "column", "panel",
];

/// The tones of a `text`.
pub const TONES: [&str; 7] = [
    "body", "strong", "muted", "success", "warning", "error", "info",
];

/// Why a tree was refused: the error's name and message.
#[derive(Debug)]
pub struct Refused {
    pub name: &'static str,
    pub message: String,
}

fn refused(name: &'static str, message: String) -> Refused {
    Refused { name, message }
}

/// A tree that passed: its title, if it set one, and its normal JSON.
#[derive(Debug)]
pub struct Checked {
    pub title: Option<String>,
    pub tree: Json,
}

/// Whether `value` claims to be a surface: a record with a `surface` field.
pub fn claims(value: &Value) -> bool {
    match value {
        Value::Record(fields) => fields.iter().any(|(k, _)| k == "surface"),
        _ => false,
    }
}

/// The view of a string: one `text` node, `view`.
pub fn text_view(text: &str) -> Result<Checked, Refused> {
    let mut checker = Checker::default();
    let text = checker.text(text, "the view")?;
    checker.ids.insert("view".to_owned());
    Ok(Checked {
        title: None,
        tree: json!({ "type": "text", "id": "view", "text": text }),
    })
}

/// Check the surface `value`: `{ surface: "surface/1", title?, root }`.
pub fn check(value: &Value) -> Result<Checked, Refused> {
    check_as(value, false)
}

/// Check a surface built by `table --interactive` from command data. The
/// markup and script-URL checks are skipped for its cells and column names;
/// every other check still applies. The page only sets text on these nodes.
pub fn check_data(value: &Value) -> Result<Checked, Refused> {
    check_as(value, true)
}

fn check_as(value: &Value, data: bool) -> Result<Checked, Refused> {
    let Value::Record(fields) = value else {
        return Err(refused(
            name::NOT_A_SURFACE,
            format!(
                "a surface is a record {{ surface: \"{VERSION}\", root: <node> }}, not {}",
                value.type_name()
            ),
        ));
    };
    let mut version = None;
    let mut title = None;
    let mut root = None;
    for (key, value) in fields {
        match key.as_str() {
            "surface" => version = Some(value),
            "title" => title = Some(value),
            "root" => root = Some(value),
            other => {
                return Err(refused(
                    name::BAD_PROP,
                    format!(
                        "the surface has the field `{}`; a surface has only `surface`, `title` and `root`",
                        shown(other)
                    ),
                ));
            }
        }
    }
    match version {
        Some(Value::String(v)) if v == VERSION => {}
        Some(Value::String(v)) => {
            return Err(refused(
                name::VERSION,
                format!(
                    "the surface is `{}`, and this shell draws only `{VERSION}`",
                    shown(v)
                ),
            ));
        }
        _ => {
            return Err(refused(
                name::VERSION,
                format!("the field `surface` must be the string \"{VERSION}\""),
            ));
        }
    }
    let mut checker = Checker {
        data,
        ..Checker::default()
    };
    let title = match title {
        None | Some(Value::Nothing) => None,
        Some(Value::String(t)) => {
            if t.is_empty() || t.chars().count() > MAX_ID {
                return Err(refused(
                    name::BAD_PROP,
                    format!("the surface's `title` must have 1 to {MAX_ID} characters"),
                ));
            }
            Some(checker.text(t, "the surface's `title`")?)
        }
        Some(other) => {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "the surface's `title` must be a string, not {}",
                    other.type_name()
                ),
            ));
        }
    };
    let Some(root) = root else {
        return Err(refused(
            name::NOT_A_SURFACE,
            "the surface has no `root` node".to_owned(),
        ));
    };
    let tree = checker.node(root, "root", 1)?;
    Ok(Checked { title, tree })
}

#[derive(Default)]
struct Checker {
    data: bool,
    nodes: usize,
    text: usize,
    cells: usize,
    ids: BTreeSet<String>,
}

fn items(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::List(items) => Some(items.clone()),
        Value::Table { columns, rows } => Some(
            rows.iter()
                .map(|row| {
                    Value::Record(columns.iter().cloned().zip(row.iter().cloned()).collect())
                })
                .collect(),
        ),
        _ => None,
    }
}

fn markup_at(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<'
            && chars
                .peek()
                .is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?'))
        {
            return true;
        }
    }
    false
}

fn script_url(text: &str) -> bool {
    let squeezed: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .flat_map(char::to_lowercase)
        .collect();
    ["javascript:", "vbscript:", "data:text/html"]
        .iter()
        .any(|scheme| squeezed.contains(scheme))
}

impl Checker {
    fn text(&mut self, text: &str, what: &str) -> Result<String, Refused> {
        if text.len() > MAX_TEXT {
            return Err(refused(
                name::TOO_BIG,
                format!(
                    "{what} has {} bytes of text, and a surface text may have at most {MAX_TEXT}",
                    text.len()
                ),
            ));
        }
        self.text = self.text.saturating_add(text.len());
        if self.text > MAX_TREE_TEXT {
            return Err(refused(
                name::TOO_BIG,
                format!("the surface has more than {MAX_TREE_TEXT} bytes of text"),
            ));
        }
        if !self.data && markup_at(text) {
            return Err(refused(
                name::HTML,
                format!(
                    "{what} holds raw HTML (`{}`); a surface draws text only, never markup",
                    shown(text)
                ),
            ));
        }
        if !self.data && script_url(text) {
            return Err(refused(
                name::HTML,
                format!(
                    "{what} holds a script URL (`{}`); a surface never runs script",
                    shown(text)
                ),
            ));
        }
        if let Some(c) = text
            .chars()
            .find(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "{what} has the control character U+{:04X}; a surface text may have only line breaks and tabs",
                    u32::from(c)
                ),
            ));
        }
        Ok(text.to_owned())
    }

    fn id(&mut self, value: Option<&Value>, at: &str) -> Result<String, Refused> {
        let Some(Value::String(id)) = value else {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "the node at {at} has no `id`: each node needs a string id, unique in its tree"
                ),
            ));
        };
        let good = !id.is_empty()
            && id.len() <= MAX_ID
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
        if !good {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "the node at {at} has the id `{}`; an id has 1 to {MAX_ID} of the characters A-Z, a-z, 0-9, `-`, `_`, `.` and `:`",
                    shown(id)
                ),
            ));
        }
        if !self.ids.insert(id.clone()) {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "the node at {at} has the id `{id}`, which another node of the tree has; ids are unique"
                ),
            ));
        }
        Ok(id.clone())
    }

    fn node(&mut self, value: &Value, at: &str, depth: usize) -> Result<Json, Refused> {
        if depth > MAX_DEPTH {
            return Err(refused(
                name::TOO_BIG,
                format!(
                    "the node at {at} is nested {depth} deep, and a surface may nest at most {MAX_DEPTH}"
                ),
            ));
        }
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > MAX_NODES {
            return Err(refused(
                name::TOO_BIG,
                format!("the surface has more than {MAX_NODES} nodes"),
            ));
        }
        let Value::Record(fields) = value else {
            return Err(refused(
                name::UNKNOWN_NODE,
                format!(
                    "the node at {at} is {}; a node is a record {{ type, id, … }}",
                    value.type_name()
                ),
            ));
        };
        let kind = match fields.iter().find(|(k, _)| k == "type") {
            Some((_, Value::String(kind))) if NODES.contains(&kind.as_str()) => kind.clone(),
            Some((_, Value::String(kind))) => {
                return Err(refused(
                    name::UNKNOWN_NODE,
                    format!(
                        "the node at {at} has the type `{}`; surface/1 has only {}",
                        shown(kind),
                        NODES.join(", ")
                    ),
                ));
            }
            _ => {
                return Err(refused(
                    name::UNKNOWN_NODE,
                    format!("the node at {at} has no string `type`"),
                ));
            }
        };
        let id = self.id(fields.iter().find(|(k, _)| k == "id").map(|(_, v)| v), at)?;
        let mut node = Map::new();
        node.insert("type".to_owned(), Json::String(kind.clone()));
        node.insert("id".to_owned(), Json::String(id));
        let props = props_of(&kind);
        for (key, value) in fields {
            if key == "type" || key == "id" {
                continue;
            }
            let Some(prop) = props.iter().find(|p| p.name == key) else {
                let known: Vec<&str> = props.iter().map(|p| p.name).collect();
                return Err(refused(
                    name::BAD_PROP,
                    format!(
                        "the {kind} at {at} has the prop `{}`; a {kind} has only {}",
                        shown(key),
                        if known.is_empty() {
                            "`type` and `id`".to_owned()
                        } else {
                            format!("`type`, `id`, `{}`", known.join("`, `"))
                        }
                    ),
                ));
            };
            if matches!(value, Value::Nothing) {
                continue;
            }
            let what = format!("the `{key}` of the {kind} at {at}");
            let json = match prop.kind {
                Prop::Text => match value {
                    Value::String(text) => Json::String(self.text(text, &what)?),
                    other => return Err(wrong_type(&what, "a string", other)),
                },
                Prop::Bool => match value {
                    Value::Bool(b) => Json::Bool(*b),
                    other => return Err(wrong_type(&what, "a bool", other)),
                },
                Prop::Tone => match value {
                    Value::String(tone) if TONES.contains(&tone.as_str()) => {
                        Json::String(tone.clone())
                    }
                    _ => {
                        return Err(refused(
                            name::BAD_PROP,
                            format!("{what} must be one of {}", TONES.join(", ")),
                        ));
                    }
                },
                Prop::Children => self.children(value, at, depth, &what)?,
                Prop::Columns => self.columns(value, &what)?,
                Prop::Rows => self.rows(value, &what)?,
            };
            node.insert(key.clone(), json);
        }
        for prop in props.iter().filter(|p| p.required) {
            if !node.contains_key(prop.name) {
                return Err(refused(
                    name::BAD_PROP,
                    format!(
                        "the {kind} at {at} has no `{}`; a {kind} needs one",
                        prop.name
                    ),
                ));
            }
        }
        if kind == "table" {
            check_table_width(&node, at)?;
        }
        Ok(Json::Object(node))
    }

    fn children(
        &mut self,
        value: &Value,
        at: &str,
        depth: usize,
        what: &str,
    ) -> Result<Json, Refused> {
        let Some(items) = items(value) else {
            return Err(wrong_type(what, "a list of nodes", value));
        };
        let mut children = Vec::with_capacity(items.len().min(MAX_NODES));
        for (i, item) in items.iter().enumerate() {
            let place = format!("{at}.children[{i}]");
            children.push(self.node(item, &place, depth.saturating_add(1))?);
        }
        Ok(Json::Array(children))
    }

    fn columns(&mut self, value: &Value, what: &str) -> Result<Json, Refused> {
        let Some(items) = items(value) else {
            return Err(wrong_type(what, "a list of strings", value));
        };
        if items.len() > MAX_COLUMNS {
            return Err(refused(
                name::TOO_BIG,
                format!(
                    "{what} has {} columns, and a table may have at most {MAX_COLUMNS}",
                    items.len()
                ),
            ));
        }
        let mut columns = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            let column_what = format!("column {i} of {what}");
            match item {
                Value::String(text) => columns.push(Json::String(self.text(text, &column_what)?)),
                other => return Err(wrong_type(&column_what, "a string", other)),
            }
        }
        Ok(Json::Array(columns))
    }

    fn rows(&mut self, value: &Value, what: &str) -> Result<Json, Refused> {
        let Some(rows) = items(value) else {
            return Err(wrong_type(what, "a list of rows", value));
        };
        let mut out = Vec::with_capacity(rows.len().min(MAX_CELLS));
        for (r, row) in rows.iter().enumerate() {
            let row_what = format!("row {r} of {what}");
            let Some(cells) = items(row) else {
                return Err(wrong_type(&row_what, "a list of cells", row));
            };
            self.cells = self.cells.saturating_add(cells.len());
            if self.cells > MAX_CELLS {
                return Err(refused(
                    name::TOO_BIG,
                    format!("the surface has more than {MAX_CELLS} table cells"),
                ));
            }
            let mut json_cells = Vec::with_capacity(cells.len());
            for (c, cell) in cells.iter().enumerate() {
                let cell_what = format!("cell {c} of {row_what}");
                json_cells.push(self.cell(cell, &cell_what)?);
            }
            out.push(Json::Array(json_cells));
        }
        Ok(Json::Array(out))
    }

    fn cell(&mut self, value: &Value, what: &str) -> Result<Json, Refused> {
        let sort_or_scalar =
            |checker: &mut Checker, value: &Value| -> Result<Option<Json>, Refused> {
                Ok(match value {
                    Value::Nothing => Some(Json::Null),
                    Value::Bool(b) => Some(Json::Bool(*b)),
                    Value::Int(n) => Some(Json::from(*n)),
                    Value::Float(f) => serde_json::Number::from_f64(*f).map(Json::Number),
                    Value::String(text) => Some(Json::String(checker.text(text, what)?)),
                    _ => None,
                })
            };
        if let Some(json) = sort_or_scalar(self, value)? {
            return Ok(json);
        }
        let shape = "a string, a number, a bool, null, or { text, sort }";
        let Value::Record(fields) = value else {
            return Err(wrong_type(what, shape, value));
        };
        let mut cell = Map::new();
        for (key, field) in fields {
            match key.as_str() {
                "text" => match field {
                    Value::String(text) => {
                        cell.insert("text".to_owned(), Json::String(self.text(text, what)?));
                    }
                    other => {
                        return Err(wrong_type(
                            &format!("the `text` of {what}"),
                            "a string",
                            other,
                        ));
                    }
                },
                "sort" => match field {
                    Value::Int(_) | Value::Float(_) | Value::String(_) => {
                        if let Some(json) = sort_or_scalar(self, field)? {
                            cell.insert("sort".to_owned(), json);
                        }
                    }
                    other => {
                        return Err(wrong_type(
                            &format!("the `sort` of {what}"),
                            "a number or a string",
                            other,
                        ));
                    }
                },
                other => {
                    return Err(refused(
                        name::BAD_PROP,
                        format!(
                            "{what} has the field `{}`; a cell record has only `text` and `sort`",
                            shown(other)
                        ),
                    ));
                }
            }
        }
        if !cell.contains_key("text") {
            return Err(refused(name::BAD_PROP, format!("{what} has no `text`")));
        }
        Ok(Json::Object(cell))
    }
}

fn check_table_width(node: &Map<String, Json>, at: &str) -> Result<(), Refused> {
    let columns = node
        .get("columns")
        .and_then(Json::as_array)
        .map_or(0, Vec::len);
    let rows = node.get("rows").and_then(Json::as_array);
    for (r, row) in rows.into_iter().flatten().enumerate() {
        let width = row.as_array().map_or(0, Vec::len);
        if width != columns {
            return Err(refused(
                name::BAD_PROP,
                format!(
                    "row {r} of the table at {at} has {width} cells, and the table has {columns} columns"
                ),
            ));
        }
    }
    Ok(())
}

fn wrong_type(what: &str, expected: &str, got: &Value) -> Refused {
    refused(
        name::BAD_PROP,
        format!("{what} must be {expected}, not {}", got.type_name()),
    )
}

#[derive(Clone, Copy)]
enum Prop {
    Text,
    Bool,
    Tone,
    Children,
    Columns,
    Rows,
}

struct PropSpec {
    name: &'static str,
    kind: Prop,
    required: bool,
}

const fn p(name: &'static str, kind: Prop, required: bool) -> PropSpec {
    PropSpec {
        name,
        kind,
        required,
    }
}

const TEXT: &[PropSpec] = &[p("text", Prop::Text, true), p("tone", Prop::Tone, false)];
const BUTTON: &[PropSpec] = &[
    p("label", Prop::Text, true),
    p("primary", Prop::Bool, false),
    p("disabled", Prop::Bool, false),
];
const INPUT: &[PropSpec] = &[
    p("label", Prop::Text, true),
    p("value", Prop::Text, false),
    p("placeholder", Prop::Text, false),
    p("disabled", Prop::Bool, false),
];
const CONTAINER: &[PropSpec] = &[p("children", Prop::Children, false)];
const TABLE: &[PropSpec] = &[
    p("columns", Prop::Columns, true),
    p("rows", Prop::Rows, false),
    p("sortable", Prop::Bool, false),
];
const PANEL: &[PropSpec] = &[
    p("title", Prop::Text, false),
    p("children", Prop::Children, false),
];

fn props_of(kind: &str) -> &'static [PropSpec] {
    match kind {
        "text" => TEXT,
        "button" => BUTTON,
        "input" => INPUT,
        "table" => TABLE,
        "panel" => PANEL,
        _ => CONTAINER,
    }
}
