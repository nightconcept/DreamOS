//! Decode what the terminal sends into editing keys.
//!
//! xterm.js sends each key, with its whole escape sequence, in one message.
//! An escape sequence that a message cuts off is dropped.

/// One key the line editor knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Ctrl-C: cancel the line, or stop the running line.
    CtrlC,
    /// Ctrl-L: clear the screen.
    CtrlL,
}

/// Every key in `text`, in order. Keys the editor does not use are skipped.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn parse(text: &str) -> Vec<Key> {
    let chars: Vec<char> = text.chars().collect();
    let mut keys = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        let key = match c {
            '\r' => {
                // A pasted Windows line end is one Enter.
                if chars.get(i) == Some(&'\n') {
                    i += 1;
                }
                Some(Key::Enter)
            }
            '\n' => Some(Key::Enter),
            '\u{7f}' | '\u{8}' => Some(Key::Backspace),
            '\u{1}' => Some(Key::Home),
            '\u{5}' => Some(Key::End),
            '\u{3}' => Some(Key::CtrlC),
            '\u{c}' => Some(Key::CtrlL),
            '\u{1b}' => {
                let (key, used) = escape(&chars[i..]);
                i += used;
                key
            }
            c if c.is_control() => None,
            c => Some(Key::Char(c)),
        };
        keys.extend(key);
    }
    keys
}

/// Decode the escape sequence after an ESC. Returns the key, if any, and how
/// many chars the sequence used.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn escape(rest: &[char]) -> (Option<Key>, usize) {
    match rest.first() {
        // CSI: ESC [ <params> <final>, for example ESC [ D or ESC [ 3 ~.
        Some('[') => {
            let params_end = rest[1..]
                .iter()
                .position(|c| !(c.is_ascii_digit() || *c == ';'))
                .map(|p| p + 1);
            let Some(end) = params_end else {
                return (None, rest.len());
            };
            let params: String = rest[1..end].iter().collect();
            let first = params.split(';').next().unwrap_or("");
            let key = match rest[end] {
                'A' => Some(Key::Up),
                'B' => Some(Key::Down),
                'C' => Some(Key::Right),
                'D' => Some(Key::Left),
                'H' => Some(Key::Home),
                'F' => Some(Key::End),
                '~' => match first {
                    "1" | "7" => Some(Key::Home),
                    "4" | "8" => Some(Key::End),
                    "3" => Some(Key::Delete),
                    _ => None,
                },
                _ => None,
            };
            (key, end + 1)
        }
        // SS3: ESC O <final>, sent in application cursor mode.
        Some('O') => {
            let key = match rest.get(1) {
                Some('A') => Some(Key::Up),
                Some('B') => Some(Key::Down),
                Some('C') => Some(Key::Right),
                Some('D') => Some(Key::Left),
                Some('H') => Some(Key::Home),
                Some('F') => Some(Key::End),
                _ => None,
            };
            (key, rest.len().min(2))
        }
        // Alt plus a key, or a lone Escape.
        Some(_) => (None, 1),
        None => (None, 0),
    }
}
