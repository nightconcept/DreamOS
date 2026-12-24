//! The line editor (the input line after `❯ `) and the session history.

use std::fmt::Write as _;

use unicode_width::UnicodeWidthChar;

use crate::theme::Role;
use dream_kernel::budget::{MAX_HISTORY, MAX_HISTORY_BYTES};

/// `❯` and one space: the cells before the input.
pub const SYMBOL: &str = "❯";
const SYMBOL_CELLS: usize = 2;

/// The input line: its text, the cursor, and where the terminal cursor is.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    buf: Vec<char>,
    /// The cursor, as an index into `buf`.
    cursor: usize,
    /// The terminal row of the cursor, counted from the row where `❯` is.
    row: usize,
    dirty: Dirty,
}

/// What changed since the line was last drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Dirty {
    #[default]
    Clean,
    /// Only text typed at the end of the line: write just that text.
    Append(String),
    /// Anything else: draw the whole line again.
    Full,
}

fn cells(chars: &[char]) -> usize {
    chars.iter().map(|c| c.width().unwrap_or(0)).sum()
}

impl Editor {
    /// The cells from the `❯` to the end of the text.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn cells(&self) -> usize {
        SYMBOL_CELLS + cells(&self.buf)
    }

    pub fn text(&self) -> String {
        self.buf.iter().collect()
    }

    /// The cursor, in characters from the start of the line.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// A line typed in another build of the shell, with its cursor, to
    /// draw again in full.
    pub fn resumed(text: &str, cursor: usize) -> Editor {
        let buf: Vec<char> = text.chars().collect();
        Editor {
            cursor: cursor.min(buf.len()),
            buf,
            row: 0,
            dirty: Dirty::Full,
        }
    }

    /// Replace the line, with the cursor at the end (history recall).
    pub fn set(&mut self, text: &str) {
        self.buf = text.chars().collect();
        self.cursor = self.buf.len();
        self.dirty = Dirty::Full;
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn insert(&mut self, c: char) {
        let at_end = self.cursor == self.buf.len();
        self.buf.insert(self.cursor, c);
        self.cursor += 1;
        self.dirty = match std::mem::take(&mut self.dirty) {
            Dirty::Clean if at_end => Dirty::Append(c.to_string()),
            Dirty::Append(mut s) if at_end => {
                s.push(c);
                Dirty::Append(s)
            }
            _ => Dirty::Full,
        };
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.buf.remove(self.cursor);
            self.dirty = Dirty::Full;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.buf.len() {
            self.buf.remove(self.cursor);
            self.dirty = Dirty::Full;
        }
    }

    pub fn left(&mut self) {
        self.move_to(self.cursor.saturating_sub(1));
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn right(&mut self) {
        self.move_to((self.cursor + 1).min(self.buf.len()));
    }

    pub fn home(&mut self) {
        self.move_to(0);
    }

    pub fn end(&mut self) {
        self.move_to(self.buf.len());
    }

    fn move_to(&mut self, cursor: usize) {
        if cursor != self.cursor {
            self.cursor = cursor;
            self.dirty = Dirty::Full;
        }
    }

    /// The terminal cursor is now at the start of a fresh line, where the
    /// next draw puts `❯`.
    pub fn forget_position(&mut self) {
        self.row = 0;
        self.dirty = Dirty::Full;
    }

    /// Draw what changed since the last draw.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn flush(&mut self, symbol: Role, cols: u16) -> String {
        match std::mem::take(&mut self.dirty) {
            Dirty::Clean => String::new(),
            Dirty::Append(text) => {
                let cols = usize::from(cols.max(1));
                let end = SYMBOL_CELLS + cells(&self.buf);
                if end.is_multiple_of(cols) {
                    // The text ends in the last column: the full draw moves
                    // the cursor onto the next row.
                    self.draw(symbol, cols)
                } else {
                    self.row = end / cols;
                    text
                }
            }
            Dirty::Full => self.draw(symbol, usize::from(cols.max(1))),
        }
    }

    /// Draw the whole line now.
    pub fn flush_full(&mut self, symbol: Role, cols: u16) -> String {
        self.dirty = Dirty::Clean;
        self.draw(symbol, usize::from(cols.max(1)))
    }

    /// Go to the start of the line, clear to the end of the screen, write
    /// `❯ ` and the text, then put the cursor in its place. A line longer than
    /// the terminal wraps onto more rows.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn draw(&mut self, symbol: Role, cols: usize) -> String {
        let mut s = String::new();
        if self.row > 0 {
            let _ = write!(s, "\x1b[{}A", self.row);
        }
        s.push_str("\r\x1b[J");
        s.push_str(&symbol.paint(SYMBOL));
        s.push(' ');
        s.extend(&self.buf);
        let end = SYMBOL_CELLS + cells(&self.buf);
        let mut row = end / cols;
        if end.is_multiple_of(cols) {
            // The terminal waits in the last column of the row above. Move
            // to the start of the next row, so the cursor is where we count.
            s.push_str("\r\n");
        }
        let target = SYMBOL_CELLS + cells(&self.buf[..self.cursor]);
        let (target_row, target_col) = (target / cols, target % cols);
        if row > target_row {
            let _ = write!(s, "\x1b[{}A", row - target_row);
            row = target_row;
        }
        let end_col = if end.is_multiple_of(cols) {
            0
        } else {
            end % cols
        };
        if row != target_row || end_col != target_col {
            s.push('\r');
            if target_col > 0 {
                let _ = write!(s, "\x1b[{target_col}C");
            }
        }
        self.row = target_row;
        s
    }
}

/// The history of a session, for Up and Down: the shared history it
/// started with, then its own lines. It keeps the newest [`MAX_HISTORY`]
/// lines that fit in [`MAX_HISTORY_BYTES`].
#[derive(Clone, Debug, Default)]
pub struct History {
    lines: Vec<String>,
    /// The bytes of `lines`.
    bytes: usize,
    /// How many lines were ever added, the dropped ones too.
    count: u64,
    /// The entry shown now, or `None` for the line being typed.
    pos: Option<usize>,
    /// The line being typed, kept while Up and Down walk the history.
    draft: String,
}

impl History {
    /// A history that holds `lines`, oldest first (the shared history).
    /// The history another build of the shell had: its lines, and how
    /// many lines it ever had.
    pub fn resumed(lines: Vec<String>, count: u64) -> History {
        let mut history = History::from_lines(lines);
        history.count = history.count.max(count);
        history
    }

    pub fn from_lines(lines: Vec<String>) -> History {
        let mut history = History {
            bytes: lines.iter().map(String::len).sum(),
            count: lines.len() as u64,
            lines,
            ..History::default()
        };
        history.trim();
        history
    }

    /// How many lines were ever added (dropped ones too): the lines after
    /// the first `n` of them are the newest `count() - n`.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Drop the oldest lines past the limits.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn trim(&mut self) {
        let mut cut = 0;
        while self.lines.len() - cut > MAX_HISTORY
            || (self.bytes > MAX_HISTORY_BYTES && cut < self.lines.len())
        {
            self.bytes -= self.lines[cut].len();
            cut += 1;
        }
        self.lines.drain(..cut);
    }

    /// The run lines, oldest first.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Add a run line. Blank lines and repeats of the last line are skipped.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn push(&mut self, line: &str) {
        if !line.trim().is_empty() && self.lines.last().map(String::as_str) != Some(line) {
            self.lines.push(line.to_owned());
            self.bytes += line.len();
            self.count += 1;
            self.trim();
        }
        self.reset();
    }

    /// Stop walking: the next Up starts from the newest entry.
    pub fn reset(&mut self) {
        self.pos = None;
        self.draft.clear();
    }

    /// The previous entry. `current` is the line on screen, kept as the
    /// draft when the walk starts.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn up(&mut self, current: &str) -> Option<String> {
        let pos = match self.pos {
            None if self.lines.is_empty() => return None,
            None => {
                self.draft = current.to_owned();
                self.lines.len() - 1
            }
            Some(0) => return None,
            Some(p) => p - 1,
        };
        self.pos = Some(pos);
        Some(self.lines[pos].clone())
    }

    /// The next entry, and after the newest, the draft.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    pub fn down(&mut self) -> Option<String> {
        let pos = self.pos?;
        if pos + 1 < self.lines.len() {
            self.pos = Some(pos + 1);
            Some(self.lines[pos + 1].clone())
        } else {
            self.pos = None;
            Some(std::mem::take(&mut self.draft))
        }
    }
}
