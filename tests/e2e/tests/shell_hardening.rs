//! F3-03a: hardening of the shell language, rendering and help. Each test
//! closes one row of the "Hardening backlog" in `docs/repo/threat-model.md`.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// A wide session (no wrapping) whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// Run a line, and check all of its output, without colors. Rows of the
/// output are separated by `\n` in `output`.
fn run(term: &mut Terminal, line: &str, output: &str) -> Result<(), Error> {
    let got = plain(&term.output_of(line, WAIT)?);
    assert_eq!(got, output.replace('\n', "\r\n"), "the output of {line:?}");
    Ok(())
}

/// Run a line that fails, and give its whole error text, without colors.
fn error_of(term: &mut Terminal, line: &str) -> Result<String, Error> {
    let got = plain(&term.output_of(line, WAIT)?);
    assert!(got.starts_with("Error: drsh::"), "{line:?} should fail: {got}");
    Ok(got)
}

/// Run a line that fails with this error message.
fn fails(term: &mut Terminal, line: &str, message: &str) -> Result<(), Error> {
    let got = error_of(term, line)?;
    assert!(
        got.contains(&format!("× {message}\r\n")),
        "{line:?} should fail with {message:?}: {got}"
    );
    Ok(())
}

// --- `$in` (F2-05 r1) ---

#[test]
fn in_is_the_input_of_a_block() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // With a parameter, and without one, as in Nushell.
    run(&mut term, "{a: 1} | update a { |r| $in + 1 } | get a", "2")?;
    run(&mut term, "{a: 1} | update a { $in + 10 } | get a", "11")?;
    run(&mut term, "[1, 2] | each { $in * 2 } | math sum", "6")?;
    run(&mut term, "{a: 1} | insert b { $in.a + 1 } | get b", "2")?;
    // A call first in the block takes the input, and `$in` still reads it.
    run(&mut term, "[[1, 2]] | each { length | $in + 1 }", "╭───┬───╮\n│ 0 │ 3 │\n╰───┴───╯")?;
    // A record value is still a value, not a block.
    run(&mut term, "{a: 1} | update a {b: 2} | get a.b", "2")?;
    Ok(())
}

#[test]
fn in_is_the_input_of_a_value_step_and_the_row_of_where() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "1 | $in + 1", "2")?;
    run(&mut term, "[1, 2, 3] | $in.1", "2")?;
    run(&mut term, "[1, 2, 3] | where $in > 1 | math sum", "5")?;
    // At the start of a line there is no input: nothing.
    run(&mut term, "$in | describe", "nothing")?;
    Ok(())
}

#[test]
fn in_cannot_be_bound() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let reserved =
        "`in` is a reserved name: `$in` is always the input of a block or a pipeline step";
    fails(&mut term, "let in = 1", reserved)?;
    fails(&mut term, "[1] | each { |in| $in }", reserved)?;
    Ok(())
}
