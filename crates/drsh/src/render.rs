//! Rendering: the value at the end of a line, drawn in Nushell's style.
//!
//! - A table has rounded borders (`╭─┬╮│├┼┤╰┴╯`), a header row and a `#`
//!   index column.
//! - A list is indexed: a `#` column and a value column, with no header.
//! - A record is a key and value table, with no header.
//! - A value inside a cell is summed up: `[list 3 items]`,
//!   `[table 2 rows]`, `{record 2 fields}`.
//! - A string, a number or any other plain value at the top prints as text,
//!   with no table and no color.
//!
//! Every color is a [`Role`]. Numbers and filesizes align right, and the
//! rest align left. Headers are centered.
//!
//! The drawing fits the terminal width. Columns shrink, widest first, down to
//! a small minimum, and a cut cell ends in `…`. If the columns still do not
//! fit, the columns on the right are left out and a last `…` column shows
//! that. Widths come from `unicode-width`, so wide (CJK, emoji) text aligns.
//!
//! A big value is bounded: at most [`MAX_ROWS`] rows are drawn (and fewer
//! if the text would pass the output limit, 1 MiB), then a line such as
//! `… 4000 more rows` follows the table. Each cell is read only up to the
//! terminal width, and each cell is charged as work, so drawing a huge value
//! is cheap.

use std::collections::{HashMap, HashSet};

use unicode_width::UnicodeWidthChar;

use crate::clock;
use crate::error::Error;
use crate::eval::{MAX_OUTPUT, charge, output_too_big};
use crate::theme::Role;
use crate::value::{Value, duration_display, filesize_display, float_display};

/// The most rows (or record fields) that one value draws.
pub const MAX_ROWS: usize = 1000;

/// Room left at the end of the output for the `… N more rows` line.
const NOTE_ROOM: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
    Center,
}

/// One cell: its text (already cut to the terminal width), and how to draw
/// it.
struct Cell {
    text: String,
    /// The display width of `text`, or the terminal width plus one if the
    /// value was cut when it was read (so it always ends in `…`).
    width: usize,
    role: Role,
    align: Align,
}

/// One column of the drawing.
struct Column {
    header: Option<Cell>,
    cells: Vec<Cell>,
    /// The index column: never shrunk, never left out.
    keep: bool,
    natural: usize,
    min: usize,
}

impl Column {
    fn new(header: Option<Cell>, cells: Vec<Cell>, keep: bool, min_cap: usize) -> Column {
        let natural = header
            .iter()
            .chain(&cells)
            .map(|c| c.width)
            .max()
            .unwrap_or(0);
        let header_min = header.as_ref().map_or(0, |h| h.width.min(8));
        let min = natural.min(min_cap.max(header_min));
        Column {
            header,
            cells,
            keep,
            natural,
            min,
        }
    }
}

/// The text for the value at the end of a line, for a terminal `cols`
/// wide. `Err` is the one-line message for a line that goes past a limit.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn display(value: &Value, cols: u16, steps: &mut u64) -> Result<String, Error> {
    let text = draw(value, usize::from(cols.max(1)), steps)?;
    // A table stops adding rows before the limit, but a frame alone (on a
    // terminal thousands of columns wide) can still pass it. The limit is
    // on the text the terminal gets: each line break as `\r\n`, and a last
    // one.
    if text.len() + text.matches('\n').count() + 2 > MAX_OUTPUT {
        return Err(output_too_big());
    }
    Ok(text)
}

#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn draw(value: &Value, avail: usize, steps: &mut u64) -> Result<String, Error> {
    match value {
        Value::Nothing => Ok(String::new()),
        Value::List(items) if items.is_empty() => Ok(empty_box("empty list")),
        Value::Record(fields) if fields.is_empty() => Ok(empty_box("empty record")),
        // Records with different columns: one table of all their columns,
        // with empty cells, as in Nushell. (Records with the same columns
        // are already a table.)
        Value::List(items) if items.iter().all(|i| matches!(i, Value::Record(_))) => {
            let shown = &items[..items.len().min(MAX_ROWS)];
            let mut names: Vec<&str> = Vec::new();
            let mut seen: HashSet<&str> = HashSet::new();
            let mut rows: Vec<HashMap<&str, &Value>> = Vec::with_capacity(shown.len());
            for item in shown {
                let mut row = HashMap::new();
                if let Value::Record(fields) = item {
                    for (key, value) in fields {
                        charge(steps, 1)?;
                        if seen.insert(key) {
                            names.push(key);
                        }
                        row.insert(key.as_str(), value);
                    }
                }
                rows.push(row);
            }
            let cell = |r: usize, c: usize| rows[r].get(names[c]).copied();
            table(&names, cell, shown.len(), items.len(), avail, steps)
        }
        Value::List(items) => {
            let shown = items.len().min(MAX_ROWS);
            let mut index = Vec::with_capacity(shown);
            let mut values = Vec::with_capacity(shown);
            for (i, item) in items.iter().take(shown).enumerate() {
                index.push(index_cell(i));
                values.push(value_cell(item, avail, steps)?);
            }
            let columns = vec![
                Column::new(None, index, true, 0),
                Column::new(None, values, false, 4),
            ];
            Ok(grid(columns, avail, false, 2, items.len(), ("row", "rows")))
        }
        Value::Record(fields) => {
            let shown = fields.len().min(MAX_ROWS);
            let mut keys = Vec::with_capacity(shown);
            let mut values = Vec::with_capacity(shown);
            for (key, item) in fields.iter().take(shown) {
                keys.push(text_cell(
                    key,
                    avail,
                    Role::TableHeader,
                    Align::Left,
                    steps,
                )?);
                values.push(value_cell(item, avail, steps)?);
            }
            let columns = vec![
                Column::new(None, keys, false, 12),
                Column::new(None, values, false, 4),
            ];
            Ok(grid(
                columns,
                avail,
                false,
                2,
                fields.len(),
                ("field", "fields"),
            ))
        }
        Value::Table { columns, rows } => {
            let names: Vec<&str> = columns.iter().map(String::as_str).collect();
            let shown = rows.len().min(MAX_ROWS);
            let cell = |r: usize, c: usize| rows[r].get(c);
            table(&names, cell, shown, rows.len(), avail, steps)
        }
        other => {
            let text = other.render(MAX_OUTPUT).ok_or_else(output_too_big)?;
            charge(steps, 1 + text.len() as u64 / 16)?;
            Ok(terminal_safe(&text))
        }
    }
}

/// A table with a header row and a `#` column: `shown` rows of the
/// `count` there are. `cell(row, column)` gives the value of a row in a
/// column, or `None` if that row has no such column (an empty cell).
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn table<'v>(
    columns: &[&str],
    cell: impl Fn(usize, usize) -> Option<&'v Value>,
    shown: usize,
    count: usize,
    avail: usize,
    steps: &mut u64,
) -> Result<String, Error> {
    // Each column needs at least 4 cells of width (`│ x `), so no more than
    // this many can ever fit.
    let considered = columns.len().min(avail / 4 + 1);
    let mut out = Vec::with_capacity(considered + 1);
    let index = (0..shown).map(index_cell).collect();
    out.push(Column::new(
        Some(plain_cell("#", Role::TableHeader, Align::Right)),
        index,
        true,
        0,
    ));
    for (c, name) in columns.iter().take(considered).enumerate() {
        let header = text_cell(name, avail, Role::TableHeader, Align::Center, steps)?;
        let mut cells = Vec::with_capacity(shown);
        for r in 0..shown {
            cells.push(match cell(r, c) {
                Some(value) => value_cell(value, avail, steps)?,
                None => plain_cell("", Role::Null, Align::Left),
            });
        }
        out.push(Column::new(Some(header), cells, false, 4));
    }
    let hidden = considered < columns.len();
    Ok(grid(out, avail, hidden, 2, count, ("row", "rows")))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A box with one word in it, for an empty list or record.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn empty_box(text: &str) -> String {
    let line = "─".repeat(text.chars().count() + 2);
    let border = |s: &str| Role::TableBorder.paint(s);
    format!(
        "{}\n{} {} {}\n{}",
        border(&format!("╭{line}╮")),
        border("│"),
        Role::Muted.paint(text),
        border("│"),
        border(&format!("╰{line}╯"))
    )
}

fn plain_cell(text: &str, role: Role, align: Align) -> Cell {
    Cell {
        text: text.to_owned(),
        width: text.chars().filter_map(UnicodeWidthChar::width).sum(),
        role,
        align,
    }
}

/// Text printed as it is (a string at the end of a line) keeps its tabs,
/// its line breaks (`\n`, `\r\n`) and its colors (SGR, `ESC [ 1;31 m`, as
/// `table` draws them); every other control character (any other escape
/// sequence, BEL, a lone `\r`, C1 codes) shows as `?`, as in table cells
/// and errors. So text from an app or a file cannot move the cursor, clear
/// the screen, set the title or make a link in the terminal. Text with
/// colors ends with a reset (`ESC [ 0 m`), so its colors (or hidden or
/// inverse text) never reach the prompt after it.
pub(crate) fn terminal_safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut colored = false;
    while let Some(c) = rest.chars().next() {
        if c == '\x1b'
            && let Some(sgr) = sgr_len(rest)
        {
            out.push_str(&rest[..sgr]);
            rest = &rest[sgr..];
            colored = true;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        out.push(match c {
            '\n' | '\t' => c,
            '\r' if rest.starts_with('\n') => c,
            c if c.is_control() => '?',
            c => c,
        });
    }
    if colored {
        out.push_str("\x1b[0m");
    }
    out
}

pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(sgr) = sgr_len(rest) {
            rest = rest.get(sgr..).unwrap_or_default();
            continue;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        if !(c == '\r' && rest.starts_with('\n')) {
            out.push(c);
        }
    }
    out
}

/// The length of the color sequence (`ESC [`, digits, `;` and `:`, then
/// `m`) at the start of `text`, if there is one.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn sgr_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix("\x1b[")?;
    let params = body
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b';' || *b == b':')
        .count();
    (body.as_bytes().get(params) == Some(&b'm')).then_some(2 + params + 1)
}

fn index_cell(i: usize) -> Cell {
    plain_cell(&i.to_string(), Role::IndexColumn, Align::Right)
}

/// A cell for user text: read at most `limit` cells of width, with control
/// characters shown as a space (tab, line breaks) or `?`.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn text_cell(
    text: &str,
    limit: usize,
    role: Role,
    align: Align,
    steps: &mut u64,
) -> Result<Cell, Error> {
    let mut out = String::new();
    let mut width = 0;
    for c in text.chars() {
        let c = match c {
            '\t' | '\n' | '\r' => ' ',
            c if c.is_control() => '?',
            c => c,
        };
        let w = c.width().unwrap_or(0);
        if width + w > limit {
            // Cut when read: the cell always ends in `…` when drawn.
            width = limit + 1;
            break;
        }
        width += w;
        out.push(c);
    }
    charge(steps, 1 + out.len() as u64 / 16)?;
    Ok(Cell {
        text: out,
        width,
        role,
        align,
    })
}

/// The cell for a value inside a table, a list or a record.
fn value_cell(value: &Value, limit: usize, steps: &mut u64) -> Result<Cell, Error> {
    let (text, role, align) = match value {
        Value::Nothing => (String::new(), Role::Null, Align::Left),
        Value::Bool(b) => (b.to_string(), Role::Bool, Align::Left),
        Value::Int(n) => (n.to_string(), Role::Number, Align::Right),
        Value::Float(f) => (float_display(*f), Role::Number, Align::Right),
        Value::String(s) => return text_cell(s, limit, Role::String, Align::Left, steps),
        Value::Filesize(n) => (filesize_display(*n), Role::Filesize, Align::Right),
        Value::Duration(n) => (duration_display(*n), Role::Duration, Align::Left),
        Value::Datetime(t) => (clock::rfc3339(*t), Role::Datetime, Align::Left),
        Value::List(items) => (
            format!("[list {}]", plural(items.len(), "item", "items")),
            Role::Default,
            Align::Left,
        ),
        Value::Table { rows, .. } => (
            format!("[table {}]", plural(rows.len(), "row", "rows")),
            Role::Default,
            Align::Left,
        ),
        Value::Record(fields) => (
            format!("{{record {}}}", plural(fields.len(), "field", "fields")),
            Role::Default,
            Align::Left,
        ),
    };
    text_cell(&text, limit, role, align, steps)
}

/// The width of a drawing with these column widths: `│ a │ b │`, and a last
/// `…` column if `more`.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn total(widths: &[usize], more: bool) -> usize {
    1 + widths.iter().map(|w| w + 3).sum::<usize>() + if more { 4 } else { 0 }
}

/// Choose how many columns to draw and how wide each one is, for a terminal
/// `avail` wide. `hidden` says columns were already left out. At least
/// `min_cols` columns are kept. Returns the widths of the kept columns and
/// whether a `…` column follows them.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn fit(columns: &[Column], avail: usize, hidden: bool, min_cols: usize) -> (Vec<usize>, bool) {
    let n = columns.len();
    let natural: Vec<usize> = columns.iter().map(|c| c.natural).collect();
    if !hidden && total(&natural, false) <= avail {
        return (natural, false);
    }
    let mins: Vec<usize> = columns
        .iter()
        .map(|c| if c.keep { c.natural } else { c.min })
        .collect();
    // Keep as many columns as fit at their smallest.
    let mut k = n;
    while k > min_cols.min(n) && total(&mins[..k], hidden || k < n) > avail {
        k -= 1;
    }
    let more = hidden || k < n;
    let frame = total(&vec![0; k], more);
    let fixed: usize = columns[..k]
        .iter()
        .filter(|c| c.keep)
        .map(|c| c.natural)
        .sum();
    let room = avail.saturating_sub(frame).saturating_sub(fixed);
    let flexible: Vec<usize> = (0..k).filter(|&i| !columns[i].keep).collect();
    let width_at = |i: usize, level: usize| natural[i].min(level).max(mins[i]);
    let used = |level: usize| flexible.iter().map(|&i| width_at(i, level)).sum::<usize>();
    // The highest level at which the flexible columns fit (a water level).
    let (mut low, mut high) = (0, natural.iter().copied().max().unwrap_or(0));
    while low < high {
        let mid = (low + high).div_ceil(2);
        if used(mid) <= room {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut widths: Vec<usize> = (0..k)
        .map(|i| {
            if columns[i].keep {
                natural[i]
            } else {
                width_at(i, low)
            }
        })
        .collect();
    let mut sum = used(low);
    if sum > room {
        // Even the smallest widths do not fit: squeeze the last column.
        if let Some(&last) = flexible.last() {
            let others = sum - widths[last];
            widths[last] = room.saturating_sub(others).max(1);
        }
    } else {
        // Hand out what is left, one cell at a time, left to right.
        for &i in &flexible {
            while sum < room && widths[i] < natural[i] {
                widths[i] += 1;
                sum += 1;
            }
        }
    }
    (widths, more)
}

/// Draw a cell's text in `width` cells: cut with `…` if it is too wide, and
/// padded to its alignment.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn draw_cell(out: &mut String, cell: &Cell, width: usize) {
    if cell.width <= width {
        let pad = width - cell.width;
        let (left, right) = match cell.align {
            Align::Left => (0, pad),
            Align::Right => (pad, 0),
            Align::Center => (pad / 2, pad - pad / 2),
        };
        out.push_str(&" ".repeat(left));
        if !cell.text.is_empty() {
            out.push_str(&cell.role.paint(&cell.text));
        }
        out.push_str(&" ".repeat(right));
        return;
    }
    // Keep what fits in `width - 1` cells, then `…`.
    let mut kept = String::new();
    let mut used = 0;
    for c in cell.text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width.saturating_sub(1) {
            break;
        }
        used += w;
        kept.push(c);
    }
    if !kept.is_empty() {
        out.push_str(&cell.role.paint(&kept));
    }
    if width > 0 {
        out.push_str(&Role::Truncation.paint("…"));
        used += 1;
    }
    out.push_str(&" ".repeat(width.saturating_sub(used)));
}

/// A border line: `╭───┬───╮` and the like.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn border_line(widths: &[usize], left: &str, middle: &str, right: &str) -> String {
    let parts: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
    Role::TableBorder.paint(&format!("{left}{}{right}", parts.join(middle)))
}

/// Fit and draw the columns. `count` is the number of rows (or fields) the
/// value has, which can be more than the cells read.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn grid(
    columns: Vec<Column>,
    avail: usize,
    hidden: bool,
    min_cols: usize,
    count: usize,
    noun: (&str, &str),
) -> String {
    let (mut widths, more) = fit(&columns, avail, hidden, min_cols);
    let kept = widths.len();
    let ellipsis = || plain_cell("…", Role::Truncation, Align::Left);
    if more {
        widths.push(1);
    }
    let bar = Role::TableBorder.paint("│");
    let row_text = |cells: Vec<&Cell>| {
        let mut line = bar.clone();
        for (cell, &w) in cells.iter().zip(&widths) {
            line.push(' ');
            draw_cell(&mut line, cell, w);
            line.push(' ');
            line.push_str(&bar);
        }
        line
    };
    let mut out = border_line(&widths, "╭", "┬", "╮");
    let more_cell = ellipsis();
    if columns.first().is_some_and(|c| c.header.is_some()) {
        let mut cells: Vec<&Cell> = columns[..kept]
            .iter()
            .filter_map(|c| c.header.as_ref())
            .collect();
        if more {
            cells.push(&more_cell);
        }
        out.push('\n');
        out.push_str(&row_text(cells));
        out.push('\n');
        out.push_str(&border_line(&widths, "├", "┼", "┤"));
    }
    let bottom = border_line(&widths, "╰", "┴", "╯");
    let rows = columns.first().map_or(0, |c| c.cells.len());
    let mut drawn = 0;
    // The line breaks so far: the frame's, and one before each row.
    let header_breaks = out.matches('\n').count();
    for r in 0..rows {
        let mut cells: Vec<&Cell> = columns[..kept].iter().map(|c| &c.cells[r]).collect();
        if more {
            cells.push(&more_cell);
        }
        let line = row_text(cells);
        // The terminal gets each line break as `\r\n`: count the `\r`s.
        if out.len() + header_breaks + drawn + line.len() + bottom.len() + 4 + NOTE_ROOM
            > MAX_OUTPUT
        {
            break;
        }
        out.push('\n');
        out.push_str(&line);
        drawn += 1;
    }
    out.push('\n');
    out.push_str(&bottom);
    if drawn < count {
        out.push('\n');
        out.push_str(&Role::Truncation.paint(&format!(
            "… {} more {}",
            count - drawn,
            if count - drawn == 1 { noun.0 } else { noun.1 }
        )));
    }
    out
}
