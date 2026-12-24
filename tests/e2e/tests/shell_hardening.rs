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
    assert!(
        got.starts_with("Error: drsh::"),
        "{line:?} should fail: {got}"
    );
    Ok(got)
}

/// Run a line that fails with this error message.
fn fails(term: &mut Terminal, line: &str, message: &str) -> Result<(), Error> {
    let got = error_of(term, line)?;
    assert!(
        got.split("\r\n").any(|row| row == format!("  × {message}")),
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
    run(
        &mut term,
        "[[1, 2]] | each { length | $in + 1 }",
        "╭───┬───╮\n│ 0 │ 3 │\n╰───┴───╯",
    )?;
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
    // A call after `|` reads its input as `$in` in its arguments too.
    run(&mut term, "1 | echo $in", "1")?;
    run(
        &mut term,
        "[1 2] | each { |x| ($x * 10) | echo $in } | math sum",
        "30",
    )?;
    run(
        &mut term,
        "{a: 5} | update a { |r| 7 | echo $in } | get a",
        "7",
    )?;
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

// --- The grammar (F2-02 r1, F2-05 r1) ---

#[test]
fn two_commas_in_a_row_are_an_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let message = "two commas in a row; write one between items";
    fails(&mut term, "[1, , 2]", message)?;
    fails(&mut term, "{a: 1,, b: 2}", message)?;
    // One comma, or a trailing one, is fine.
    run(&mut term, "[1, 2,] | math sum", "3")?;
    run(&mut term, "{a: 1, b: 2,} | get b", "2")?;
    Ok(())
}

#[test]
fn floats_take_nushell_forms_and_a_bad_number_says_so() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "1e3", "1000.0")?;
    run(&mut term, ".5", "0.5")?;
    run(&mut term, "-.5 + 1", "0.5")?;
    run(&mut term, "1.5e-3 * 1000", "1.5")?;
    // `1eb` is still a filesize (exabytes), not an exponent.
    run(&mut term, "1eb | describe", "filesize")?;
    let got = error_of(&mut term, "1.")?;
    assert!(got.contains("× `1.` is not a number"), "{got}");
    assert!(got.contains("╰── not a number"), "{got}");
    assert!(
        got.contains("help: a number is like `1`, `-2`, `1.5`, `.5` or `1e3`"),
        "{got}"
    );
    fails(&mut term, "2x", "`2x` is not a number")?;
    Ok(())
}

#[test]
fn the_whole_right_side_of_a_comparison_reads_bare_words_as_strings() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // `a` and `b` are columns too, but on the right of `==` they are text.
    let rows = "[{n: ab, a: x, b: y}, {n: xy, a: x, b: y}]";
    run(
        &mut term,
        &format!("{rows} | where n == a + b | get n.0"),
        "ab",
    )?;
    run(
        &mut term,
        &format!("{rows} | where n == b + a | length"),
        "0",
    )?;
    // After `and`, a bare word is a column again.
    run(
        &mut term,
        &format!("{rows} | where n == a + b and a == x | length"),
        "1",
    )?;
    run(
        &mut term,
        &format!("{rows} | where n == $it.a + $it.b | get n.0"),
        "xy",
    )?;
    Ok(())
}

// --- Typo hints and short flags (F2-04 r2) ---

#[test]
fn a_swapped_pair_of_letters_gets_a_did_you_mean() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    for (typo, near) in [("mkdri", "mkdir"), ("hepl", "help"), ("sl", "ls")] {
        let got = error_of(&mut term, typo)?;
        assert!(
            got.contains(&format!("╰── did you mean `{near}`?")),
            "{typo}: {got}"
        );
    }
    let got = error_of(&mut term, "which mkdri")?;
    assert!(got.contains("╰── did you mean `mkdir`?"), "{got}");
    Ok(())
}

#[test]
fn a_posix_short_flag_hints_at_the_long_flag() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.output_of("mkdir old", WAIT)?;
    let got = error_of(&mut term, "rm -r old")?;
    assert!(got.contains("× `rm` has no flag `-r`"), "{got}");
    assert!(got.contains("╰── did you mean `--recursive`?"), "{got}");
    let got = error_of(&mut term, "[2, 1] | sort-by -r")?;
    assert!(got.contains("╰── did you mean `--reverse`?"), "{got}");
    let got = error_of(&mut term, "ls -la")?;
    assert!(got.contains("× `ls` has no flag `-la`"), "{got}");
    // Nothing was removed.
    run(&mut term, "ls | get name.0", "old")?;
    Ok(())
}

// --- `which` (F2-04 r2) ---

#[test]
fn which_reads_a_subcommand_from_two_words() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "which ls date now | get command",
        "╭───┬──────────╮\n│ 0 │ ls       │\n│ 1 │ date now │\n╰───┴──────────╯",
    )?;
    run(&mut term, "which date | get type.0", "builtin")?;
    Ok(())
}

// --- Equality (F2-02 r2) ---

#[test]
fn an_int_equals_the_same_float_inside_lists_and_records() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "1 == 1.0", "true")?;
    run(&mut term, "[1] == [1.0]", "true")?;
    run(&mut term, "{a: [1, 2]} == {a: [1.0, 2]}", "true")?;
    run(
        &mut term,
        "[{n: 1}, {n: 2}] == [{n: 1.0}, {n: 2.0}]",
        "true",
    )?;
    run(&mut term, "[1] != [1.0]", "false")?;
    run(&mut term, "[1] == [1.5]", "false")?;
    run(&mut term, "[1, 2] == [1]", "false")?;
    run(&mut term, "{a: 1} == {b: 1.0}", "false")?;
    run(
        &mut term,
        "[9007199254740993] == [9007199254740992.0]",
        "false",
    )?;
    Ok(())
}

// --- Filters and text (F2-05 r1) ---

#[test]
fn sort_by_help_shows_the_column_is_optional() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // The help text has blank lines, so wait for its usage line.
    term.send("help sort-by\r")?;
    term.expect(
        "Usage:\r\n  <table> | sort-by [--reverse] [column]...\r\n",
        WAIT,
    )?;
    term.expect("❯", WAIT)?;
    run(&mut term, "[3, 1, 2] | sort-by | first", "1")?;
    Ok(())
}

#[test]
fn get_keeps_a_quoted_name_with_dots_as_one_name() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "{\"a.b\": 1, a: {b: 2}} | get \"a.b\"", "1")?;
    run(&mut term, "{\"a.b\": 1, a: {b: 2}} | get 'a.b'", "1")?;
    // A bare path still splits on its dots.
    run(&mut term, "{\"a.b\": 1, a: {b: 2}} | get a.b", "2")?;
    Ok(())
}

#[test]
fn to_text_of_a_list_with_a_big_string_is_bounded_by_the_text_cap() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // 32 KiB, doubled six times: 2 MiB, past the 1 MiB output cap.
    let start = "x".repeat(32 * 1024);
    term.output_of(&format!("let s = \"{start}\""), WAIT)?;
    for _ in 0..6 {
        term.output_of("let s = $s + $s", WAIT)?;
    }
    run(&mut term, "$s | str length", "2097152")?;
    run(&mut term, "[$s] | to text | str length", "2097152")?;
    run(&mut term, "[$s, b] | to text | lines | length", "2")?;
    run(&mut term, "{k: $s} | to text | str length", "2097155")?;
    Ok(())
}

// --- Rendering (F2-03 r1) ---

#[test]
fn records_with_different_columns_draw_one_table_with_empty_cells() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "[{a: 1, b: x}, {b: y, c: true}]",
        concat!(
            "╭───┬───┬───┬──────╮\n",
            "│ # │ a │ b │  c   │\n",
            "├───┼───┼───┼──────┤\n",
            "│ 0 │ 1 │ x │      │\n",
            "│ 1 │   │ y │ true │\n",
            "╰───┴───┴───┴──────╯",
        ),
    )?;
    // The value is still a list of two records.
    run(&mut term, "[{a: 1}, {b: 2}] | describe", "list")?;
    run(&mut term, "[{a: 1}, {b: 2}] | get 1.b", "2")?;
    Ok(())
}

#[test]
fn the_label_of_an_error_is_cut_to_a_narrow_terminal() -> Result<(), Error> {
    let dream = Dream::start()?;
    // A phone: 46 columns.
    let mut term = dream.terminal_sized(46, 40)?;
    term.expect("❯", WAIT)?;
    let line = "echo aaaaaaaaaaaaaaaaaaaaaaaaa (10 / 0)";
    let got = plain(&term.output_of(line, WAIT)?);
    assert!(got.contains("× division by zero\r\n"), "{got}");
    let marker = got
        .split("\r\n")
        .find(|row| row.contains("╰── "))
        .unwrap_or_default();
    assert!(marker.ends_with('…'), "the label is cut: {got}");
    for row in got.split("\r\n") {
        assert!(row.chars().count() <= 46, "{row:?} is wider than 46: {got}");
    }
    Ok(())
}

#[test]
fn a_table_near_the_output_limit_stays_under_it_with_line_breaks() -> Result<(), Error> {
    let dream = Dream::start()?;
    // Wide rows: about 1,500 bytes each, so 1,000 rows pass 1 MiB.
    let mut term = dream.terminal_sized(2000, 40)?;
    term.expect("❯", WAIT)?;
    term.output_of(&format!("let s = \"{}\"", "x".repeat(1500)), WAIT)?;
    let items = vec!["$s"; 1000].join(" ");
    let got = term.output_of(&format!("[{items}]"), WAIT)?;
    assert!(plain(&got).contains(" more rows"), "the table is cut");
    // What the line printed, with its `\r\n` line breaks and the last one.
    let bytes = got.len() + 2;
    assert!(
        bytes <= 1024 * 1024,
        "{bytes} bytes is past the 1 MiB limit"
    );
    Ok(())
}

#[test]
fn text_with_many_line_breaks_counts_them_toward_the_output_limit() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // 8 KiB of `x` and a line break, doubled seven times: 1 MiB, at the
    // limit. The terminal would get 1.5 MiB, each break as `\r\n`.
    term.output_of(&format!("let s = \"{}\"", "x\\n".repeat(4096)), WAIT)?;
    for _ in 0..7 {
        term.output_of("let s = $s + $s", WAIT)?;
    }
    run(&mut term, "$s | str length", "1048576")?;
    fails(
        &mut term,
        "$s",
        "the output is too big (the limit is 1048576 bytes)",
    )?;
    // The session goes on.
    run(&mut term, "$s | str length", "1048576")?;
    Ok(())
}
