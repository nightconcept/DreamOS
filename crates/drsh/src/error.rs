//! Errors: a name, a message, and the span of the line where it happened.
//!
//! The lexer and the parser give every token and every syntax tree node a
//! [`Span`] (byte offsets into the line). A parse error takes the span of the
//! token it is about. A runtime error takes the span of the innermost
//! expression that failed (see [`Error::at`]). An error about the line as a
//! whole, such as a limit, has no span.
//!
//! [`Error::render`] draws it in Nushell's style:
//!
//! ```text
//! Error: drsh::shell::division_by_zero
//!   × division by zero
//!    ╭─[input:1:1]
//!  1 │ 1 / 0
//!    · ──┬──
//!    ·   ╰── division by zero
//!    ╰────
//!   help: …
//! ```

use std::fmt::Write as _;

use unicode_width::UnicodeWidthChar;

use crate::theme::Role;

/// A part of the line: byte offsets, `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span { start, end }
    }

    /// The span from the start of `self` to the end of `other`.
    pub fn to(self, other: Span) -> Span {
        Span::new(self.start.min(other.start), self.end.max(other.end))
    }
}

/// The error names, as `Error:` shows them.
pub mod name {
    pub const UNKNOWN_COMMAND: &str = "drsh::parser::unknown_command";
    pub const UNCLOSED: &str = "drsh::parser::unclosed_delimiter";
    pub const UNEXPECTED: &str = "drsh::parser::unexpected_token";
    pub const MISSING: &str = "drsh::parser::missing_value";
    pub const BAD_FLAG: &str = "drsh::parser::unknown_flag";
    pub const BAD_NUMBER: &str = "drsh::parser::not_a_number";
    pub const SYNTAX: &str = "drsh::parser::syntax";
    pub const TOO_DEEP: &str = "drsh::parser::nested_too_deep";
    pub const TOO_LONG: &str = "drsh::parser::line_too_long";
    pub const CONTROL_CHARACTER: &str = "drsh::parser::control_character";
    pub const TYPE_MISMATCH: &str = "drsh::shell::type_mismatch";
    pub const DIVISION_BY_ZERO: &str = "drsh::shell::division_by_zero";
    pub const OVERFLOW: &str = "drsh::shell::overflow";
    pub const VARIABLE_NOT_FOUND: &str = "drsh::shell::variable_not_found";
    pub const COLUMN_NOT_FOUND: &str = "drsh::shell::column_not_found";
    pub const ROW_NOT_FOUND: &str = "drsh::shell::row_not_found";
    pub const BAD_ARGUMENT: &str = "drsh::shell::bad_argument";
    pub const TOO_MUCH_WORK: &str = "drsh::shell::too_much_work";
    pub const VALUE_TOO_DEEP: &str = "drsh::shell::value_too_deep";
    pub const OUTPUT_TOO_BIG: &str = "drsh::shell::output_too_big";
    pub const VARIABLES_FULL: &str = "drsh::shell::variables_full";
    pub const INTERNAL: &str = "drsh::shell::internal";
    pub const OUT_OF_FUEL: &str = "drsh::shell::out_of_fuel";
    pub const KERNEL_TRAP: &str = "dream::kernel::trap";
    pub const KERNEL_FUEL: &str = "dream::kernel::out_of_fuel";
    pub const KERNEL_RESTARTED: &str = "dream::kernel::restarted";
    pub const KERNEL_SWAP: &str = "dream::kernel::swap";
    pub const NOT_FOUND: &str = "drsh::shell::not_found";
    pub const NOT_A_FOLDER: &str = "drsh::shell::not_a_folder";
    pub const IS_A_FOLDER: &str = "drsh::shell::is_a_folder";
    pub const ALREADY_EXISTS: &str = "drsh::shell::already_exists";
    pub const FS_LIMIT: &str = "drsh::shell::filesystem_limit";
    pub const PROTECTED: &str = "drsh::shell::protected";
    pub const READ_ONLY: &str = "drsh::shell::read_only";
    pub const DENIED: &str = "drsh::shell::denied";
    pub const BAD_PATH: &str = "drsh::shell::bad_path";
    pub const CANNOT_PARSE: &str = "drsh::shell::cannot_parse";
    pub const CANNOT_SAVE: &str = "drsh::shell::cannot_save";
    pub const FILES_CHANGED: &str = "drsh::shell::files_changed";
    pub const NO_SUCH_PROCESS: &str = "drsh::shell::process_not_found";
    pub const BUSY: &str = "drsh::shell::busy";
}

/// A line that failed. It is boxed, so a `Result` that may hold one stays
/// small on the stack of the parser and the evaluator, which recurse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(Box<Detail>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Detail {
    name: &'static str,
    message: String,
    span: Option<Span>,
    /// The text after `╰──`. The message, when it is `None`.
    label: Option<String>,
    help: Option<String>,
    /// The error is about the whole line (a limit), so [`Error::at`] adds no
    /// span.
    whole: bool,
    /// The error is in a file, not in the line: an app's `main.ts`.
    file: Option<File>,
}

/// A place in a file that an error shows instead of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct File {
    path: String,
    /// The 1-based line number.
    number: usize,
    /// The text of that line.
    text: String,
    /// The span in `text`.
    span: Span,
}

impl Error {
    #[cold]
    pub fn new(name: &'static str, message: impl Into<String>) -> Error {
        Error(Box::new(Detail {
            name,
            message: message.into(),
            span: None,
            label: None,
            help: None,
            whole: false,
            file: None,
        }))
    }

    /// An error about the whole line, such as a limit. It never gets a span.
    #[cold]
    pub fn whole(name: &'static str, message: impl Into<String>) -> Error {
        let mut error = Error::new(name, message);
        error.0.whole = true;
        error
    }

    /// Point at `span`, unless the error already points somewhere (a more
    /// precise place, set deeper down) or is about the whole line.
    pub fn at(mut self, span: Span) -> Error {
        if self.0.span.is_none() && !self.0.whole {
            self.0.span = Some(span);
        }
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Error {
        self.0.label = Some(label.into());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Error {
        self.0.help = Some(help.into());
        self
    }

    /// Point at line `line`, column `column` (1-based, in characters) of
    /// the file at `path`, whose text is `text`, with `label`. The span
    /// covers the word that starts there.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn in_file(
        mut self,
        path: &str,
        text: &str,
        line: usize,
        column: usize,
        label: &str,
    ) -> Error {
        let row = text.lines().nth(line.saturating_sub(1)).unwrap_or("");
        let start = row
            .char_indices()
            .nth(column.saturating_sub(1))
            .map_or(row.len(), |(i, _)| i);
        let word = row[start..]
            .char_indices()
            .find(|&(_, c)| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .map_or(row.len() - start, |(i, _)| i);
        let end = start + word.max(row[start..].chars().next().map_or(0, char::len_utf8));
        self.0.file = Some(File {
            path: path.to_owned(),
            number: line.max(1),
            text: row.to_owned(),
            span: Span::new(start, end),
        });
        self.0.label = Some(label.to_owned());
        self
    }

    /// The name, like `drsh::app::interrupted`.
    pub fn name(&self) -> &'static str {
        self.0.name
    }

    /// The message, after `×`.
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The text for the terminal, for an error in `line`, on a terminal
    /// `cols` wide. Each row ends with `\r\n`.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn render(&self, line: &str, cols: u16) -> String {
        let error = &self.0;
        let gutter = |s: &str| Role::ErrorGutter.paint(s);
        let mut out = String::new();
        let _ = write!(
            out,
            "{} {}\r\n  {}\r\n",
            Role::ErrorTitle.paint("Error:"),
            Role::ErrorMessage.paint(error.name),
            Role::ErrorMessage.paint(&format!("× {}", error.message))
        );
        let shown = match &error.file {
            Some(file) => Some((
                file.path.as_str(),
                file.number,
                file.text.as_str(),
                file.span,
            )),
            None => error.span.map(|span| ("input", 1, line, span)),
        };
        if let Some((path, number, text, span)) = shown {
            let number = number.to_string();
            let pad = " ".repeat(number.len() + 2);
            let source = Source::new(
                text,
                span,
                usize::from(cols).saturating_sub(number.len() + 4),
            );
            let label = error.label.as_deref().unwrap_or(&error.message);
            let _ = write!(
                out,
                "{pad}{}\r\n {} {}\r\n{pad}{} {}\r\n{pad}{} {}\r\n{pad}{}\r\n",
                gutter(&format!("╭─[{path}:{number}:{}]", source.column)),
                gutter(&format!("{number} │")),
                Role::ErrorSource.paint(&source.text),
                gutter("·"),
                Role::ErrorSpan.paint(&source.underline()),
                gutter("·"),
                Role::ErrorSpan.paint(&source.marker(label)),
                gutter("╰────"),
            );
        }
        if let Some(help) = &error.help {
            let _ = write!(
                out,
                "  {} {}\r\n",
                Role::HelpLabel.paint("help:"),
                Role::HelpText.paint(help)
            );
        }
        out
    }
}

/// The source line as it is shown: cut to the terminal width around the
/// span, and the span's place in it.
struct Source {
    text: String,
    /// The 1-based character column of the span's start in the whole line.
    column: usize,
    /// The cell where the span starts in `text`, and its width in cells.
    at: usize,
    width: usize,
    /// The cells there are for a row of the source, its underline or its
    /// label.
    room: usize,
}

impl Source {
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn new(line: &str, span: Span, room: usize) -> Source {
        let room = room.max(8);
        // Each character, shown safely (no control characters), with its
        // cell and its byte offset.
        let mut chars = Vec::new();
        let mut cell = 0;
        for (byte, c) in line.char_indices() {
            let c = match c {
                '\t' => ' ',
                c if c.is_control() => '?',
                c => c,
            };
            let w = c.width().unwrap_or(0);
            chars.push((byte, cell, c, w));
            cell += w;
        }
        let total = cell;
        let cell_of = |byte: usize| {
            chars
                .iter()
                .find(|&&(b, ..)| b >= byte)
                .map_or(total, |&(_, cell, ..)| cell)
        };
        let start = cell_of(span.start);
        let end = cell_of(span.end).max(start + 1);
        let column = line
            .get(..span.start.min(line.len()))
            .map_or(1, |head| head.chars().count() + 1);
        // The window of cells to show: all of it, or `room` cells with the
        // span's start a third of the way in.
        let from = if total < room || start < room * 2 / 3 {
            0
        } else {
            start - room / 3
        };
        let to = from + room;
        let mut text = String::new();
        let mut used = from;
        if from > 0 {
            text.push('…');
            used += 1;
        }
        for &(_, cell, c, w) in &chars {
            if cell < used {
                continue;
            }
            // A wide character cut by the `…` leaves a gap: keep the cells.
            text.push_str(&" ".repeat(cell - used));
            let last = cell + w > to || (cell + w == to && total > to);
            if last {
                text.push('…');
                break;
            }
            text.push(c);
            used = cell + w;
        }
        let at = start - from;
        Source {
            text,
            column,
            at,
            width: (end - start).min(room.saturating_sub(at)).max(1),
            room,
        }
    }

    /// `──┬──` under the span.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn underline(&self) -> String {
        let mid = self.width / 2;
        format!(
            "{}{}┬{}",
            " ".repeat(self.at),
            "─".repeat(mid),
            "─".repeat(self.width - mid - 1)
        )
    }

    /// `╰── label` under the `┬`, with the label cut to the room left (it
    /// ends in `…`), so the row never wraps on a narrow terminal. The `×`
    /// line above always has the whole message.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn marker(&self, label: &str) -> String {
        let indent = self.at + self.width / 2;
        let left = self.room.saturating_sub(indent + 4);
        let full: usize = label.chars().filter_map(UnicodeWidthChar::width).sum();
        let mut shown = String::new();
        if full <= left {
            shown.push_str(label);
        } else {
            let mut used = 0;
            for c in label.chars() {
                let w = c.width().unwrap_or(0);
                if used + w + 1 > left {
                    break;
                }
                used += w;
                shown.push(c);
            }
            shown.push('…');
        }
        format!("{}╰── {shown}", " ".repeat(indent))
    }
}
