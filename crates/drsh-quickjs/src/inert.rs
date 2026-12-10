/// What an app's `term.write` may send to a terminal: `text` with every
/// control sequence and control character dropped that is not known to
/// only draw. A terminal answers some sequences (a cursor position or
/// device status report, a device attributes query, a mode or setting
/// request, a color or clipboard query, a window report) as if keys were
/// typed, and an app that read that answer would start its own turns
/// (`docs/repo/syscalls.md`, "Limits"). What passes:
///
/// - printable text, and BEL, BS, TAB, LF and CR;
/// - CSI sequences that move the cursor, erase, scroll, insert or delete,
///   set colors (SGR), set the scroll region, save or restore the cursor,
///   or set the cursor style, and DEC modes 1, 6, 7, 12, 25, 47, 1047,
///   1048, 1049, 2004 and 2026 (ANSI modes 4 and 20);
/// - OSC 0, 1 and 2 (the title) and 8 (a link);
/// - `ESC 7`, `ESC 8`, `ESC =`, `ESC >`, `ESC D`, `ESC E`, `ESC M`, and the
///   character sets `ESC ( B`, `ESC ( 0`, `ESC ) B` and `ESC ) 0`.
///
/// The 8-bit forms (C1: CSI, OSC, DCS and the like) are dropped whole, and
/// so is a sequence cut off at the end of `text`, so each write leaves the
/// terminal outside any sequence.
pub fn inert(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let (plain, after) = rest
            .split_at_checked(plain_ascii(rest))
            .unwrap_or(("", rest));
        out.push_str(plain);
        rest = after;
        let Some(c) = rest.chars().next() else {
            break;
        };
        let (len, keep) = match c {
            ESC => escape(rest),
            '\u{9b}' => (csi(rest).0, false),
            '\u{9d}' => (osc(rest).0, false),
            '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => (string_end(rest), false),
            c => (c.len_utf8(), inert_char(c)),
        };
        let (piece, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
        if keep {
            out.push_str(piece);
        }
        rest = after;
    }
    out
}

fn plain_ascii(text: &str) -> usize {
    text.bytes()
        .position(|b| !matches!(b, b' '..=b'~' | b'\x07' | b'\x08' | b'\t' | b'\n' | b'\r'))
        .unwrap_or(text.len())
}

const ESC: char = '\x1b';
const DEC_MODES: &[u32] = &[1, 6, 7, 12, 25, 47, 1047, 1048, 1049, 2004, 2026];
const ANSI_MODES: &[u32] = &[4, 20];
const PLAIN_CSI: &str = "@ABCDEFGHIJKLMPSTXZ`abdefgmrsu";

fn inert_char(c: char) -> bool {
    matches!(c, '\x07' | '\x08' | '\t' | '\n' | '\r') || !c.is_control()
}

fn escape(text: &str) -> (usize, bool) {
    let Some(kind) = text.chars().nth(1) else {
        return (text.len(), false);
    };
    match kind {
        '[' => csi(text),
        ']' => osc(text),
        'P' | 'X' | '^' | '_' => (string_end(text), false),
        ' '..='/' => charset(text),
        '0'..='~' => (2, matches!(kind, '7' | '8' | '=' | '>' | 'D' | 'E' | 'M')),
        _ => (1, false),
    }
}

fn body(text: &str) -> &str {
    text.get(2..).unwrap_or_default()
}

fn at(start: usize, i: usize, len: usize) -> usize {
    start.saturating_add(i).saturating_add(len)
}

fn csi(text: &str) -> (usize, bool) {
    let body = body(text);
    for (i, c) in body.char_indices() {
        match c {
            '\x20'..='\x3f' => {}
            '\x40'..='\x7e' => {
                let head = body.get(..i).unwrap_or_default();
                return (at(2, i, 1), csi_draws(head, c));
            }
            _ => return (at(2, i, 0), false),
        }
    }
    (text.len(), false)
}

fn csi_draws(head: &str, last: char) -> bool {
    let (private, rest) = match head.chars().next() {
        Some(p @ ('<' | '=' | '>' | '?')) => (Some(p), head.get(1..).unwrap_or_default()),
        _ => (None, head),
    };
    let split = rest
        .find(|c: char| ('\x20'..='\x2f').contains(&c))
        .unwrap_or(rest.len());
    let (params, between) = rest.split_at_checked(split).unwrap_or((rest, ""));
    if !params
        .chars()
        .all(|c| c.is_ascii_digit() || c == ';' || c == ':')
    {
        return false;
    }
    match (private, between, last) {
        (None, "", 'h' | 'l') => modes(params, ANSI_MODES),
        (Some('?'), "", 'h' | 'l') => modes(params, DEC_MODES),
        (Some('?'), "", 'J' | 'K') | (None, " ", 'q') => true,
        (None, "", c) => PLAIN_CSI.contains(c),
        _ => false,
    }
}

fn modes(params: &str, allowed: &[u32]) -> bool {
    params
        .split(';')
        .all(|p| p.parse::<u32>().is_ok_and(|n| allowed.contains(&n)))
}

fn osc(text: &str) -> (usize, bool) {
    let body = body(text);
    for (i, c) in body.char_indices() {
        let head = body.get(..i).unwrap_or_default();
        match c {
            '\x07' => return (at(2, i, 1), osc_draws(head)),
            ESC if body.get(i..).is_some_and(|s| s.starts_with("\x1b\\")) => {
                return (at(2, i, 2), osc_draws(head));
            }
            c if c.is_control() => return (at(2, i, 0), false),
            _ => {}
        }
    }
    (text.len(), false)
}

fn osc_draws(body: &str) -> bool {
    let number = body.split_once(';').map_or(body, |(number, _)| number);
    matches!(number, "0" | "1" | "2" | "8")
}

fn string_end(text: &str) -> usize {
    let body = body(text);
    for (i, c) in body.char_indices() {
        match c {
            ESC if body.get(i..).is_some_and(|s| s.starts_with("\x1b\\")) => return at(2, i, 2),
            ESC => return at(2, i, 0),
            '\x18' | '\x1a' => return at(2, i, 1),
            _ => {}
        }
    }
    text.len()
}

fn charset(text: &str) -> (usize, bool) {
    let body = text.get(1..).unwrap_or_default();
    for (i, c) in body.char_indices() {
        match c {
            ' '..='/' => {}
            '0'..='~' => {
                let seq = body.get(..=i).unwrap_or_default();
                return (at(1, i, 1), matches!(seq, "(B" | "(0" | ")B" | ")0"));
            }
            _ => return (at(1, i, 0), false),
        }
    }
    (text.len(), false)
}
