//! The interim evaluator. It runs a line until the TypeScript runtime and the
//! stdlib (F2-02, F2-03) replace it. It knows two commands:
//!
//! - `echo <text>` prints the text.
//! - `sleep <duration>` waits, through a host timer. The duration is a number
//!   with a unit: `ms`, `s`, `sec` or `min` (`sleep 2s`, `sleep 1.5min`).
//!
//! An empty line succeeds. Anything else fails with `unknown command`.

use crate::theme::Role;

/// How a line ends.
pub enum Outcome {
    /// It is done. `output` ends with a line break, or is empty.
    Done { ok: bool, output: String },
    /// It waits `ms` milliseconds, then succeeds with no output.
    Wait { ms: u64 },
}

pub fn run(line: &str) -> Outcome {
    let line = line.trim();
    let (command, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(c, r)| (c, r.trim()));
    match command {
        "" => Outcome::Done {
            ok: true,
            output: String::new(),
        },
        "echo" => Outcome::Done {
            ok: true,
            output: format!("{rest}\r\n"),
        },
        "sleep" => match duration_ms(rest) {
            Some(ms) => Outcome::Wait { ms },
            None => error("sleep needs one duration, like `sleep 2s`"),
        },
        other => error(&format!("unknown command `{other}`")),
    }
}

fn error(message: &str) -> Outcome {
    Outcome::Done {
        ok: false,
        output: format!(
            "{} {}\r\n",
            Role::ErrorTitle.paint("Error:"),
            Role::ErrorMessage.paint(message)
        ),
    }
}

/// `2s` -> 2000. `None` if it is not one number with a known unit.
fn duration_ms(text: &str) -> Option<u64> {
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    let scale = match unit {
        "ms" => 1.0,
        "s" | "sec" => 1000.0,
        "min" => 60_000.0,
        _ => return None,
    };
    let ms = (number * scale).round();
    // A day is the longest wait; it also keeps the cast below exact.
    (0.0..=86_400_000.0).contains(&ms).then_some(ms as u64)
}
