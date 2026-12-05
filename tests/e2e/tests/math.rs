//! F2-05: the Math builtins (`math sum`, `math avg`, `math min`,
//! `math max`). They follow Nushell (decision 0006). An overflow, or a
//! float that would be Infinity or NaN, is a clean error.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// A session 120 columns wide whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// The plain output of a line, with rows separated by `\n`.
fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

/// Run a line and check its whole plain output.
fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

/// Run a line that fails, and check the error's name and message.
fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}\n")),
        "the error of {line:?}: {got}"
    );
    Ok(got)
}

#[test]
fn math_sum_adds_numbers_filesizes_and_durations() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[1, 2, 3] | math sum", "6")?;
    ok(&mut term, "[1, 2.5] | math sum", "3.5")?;
    ok(&mut term, "[1kb, 500b] | math sum", "1.5 kB")?;
    ok(&mut term, "[1sec, 500ms] | math sum", "1sec 500ms")?;
    // As in Nushell, the sum of nothing is 0.
    ok(&mut term, "[] | math sum", "0")?;
    fails(
        &mut term,
        "[1, 1kb] | math sum",
        "drsh::shell::type_mismatch",
        "cannot add int and filesize",
    )?;
    fails(
        &mut term,
        "[a, b] | math sum",
        "drsh::shell::type_mismatch",
        "`math sum` needs a list of numbers, filesizes or durations, not of string",
    )?;
    let got = fails(
        &mut term,
        "[{n: 1}] | math sum",
        "drsh::shell::type_mismatch",
        "`math sum` needs a list as its input, not table",
    )?;
    assert!(got.contains("use `get <column>`"), "{got}");
    Ok(())
}

#[test]
fn math_avg_gives_the_average() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[2, 4] | math avg", "3")?;
    ok(&mut term, "[1, 2] | math avg", "1.5")?;
    ok(&mut term, "[1.0, 2.0, 4.5] | math avg", "2.5")?;
    ok(&mut term, "[1kb, 2kb] | math avg", "1.5 kB")?;
    ok(&mut term, "[1sec, 2sec] | math avg", "1sec 500ms")?;
    fails(
        &mut term,
        "[] | math avg",
        "drsh::shell::bad_argument",
        "`math avg` got an empty list",
    )?;
    Ok(())
}

#[test]
fn math_min_and_max() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[3, 1.5, 2] | math min", "1.5")?;
    ok(&mut term, "[3, 1.5, 2] | math max", "3")?;
    ok(&mut term, "[2kb, 1kb, 3kb] | math max", "3.0 kB")?;
    ok(&mut term, "[pear, apple, fig] | math min", "apple")?;
    ok(&mut term, "[1sec, 1min] | math max", "1min")?;
    fails(
        &mut term,
        "[1, a] | math min",
        "drsh::shell::type_mismatch",
        "cannot compare int and string",
    )?;
    fails(
        &mut term,
        "[] | math max",
        "drsh::shell::bad_argument",
        "`math max` got an empty list",
    )?;
    Ok(())
}

#[test]
fn math_overflow_and_non_numbers_are_clean_errors() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "[9223372036854775807, 1] | math sum",
        "drsh::shell::overflow",
        "the result is too big",
    )?;
    fails(
        &mut term,
        "[9223372036854775807, 9223372036854775807] | math avg",
        "drsh::shell::overflow",
        "the result is too big",
    )?;
    fails(
        &mut term,
        "[7eib, 7eib] | math sum",
        "drsh::shell::overflow",
        "the result is too big",
    )?;
    // Floats that would add up to Infinity.
    let max = format!("1{}.0", "0".repeat(308));
    fails(
        &mut term,
        &format!("[{max}, {max}] | math sum"),
        "drsh::shell::overflow",
        "the result is too big",
    )?;
    // A float that is already Infinity is refused.
    ok(&mut term, &format!("let inf = ({max} * 10.0)"), "")?;
    for op in ["sum", "avg", "min", "max"] {
        fails(
            &mut term,
            &format!("[1.0, $inf] | math {op}"),
            "drsh::shell::bad_argument",
            &format!("`math {op}` got a float that is not a number (NaN or Infinity)"),
        )?;
    }
    ok(&mut term, "echo \"still here\"", "still here")
}
