//! F2-02: the pipeline language. drsh parses and evaluates each line in Rust:
//! literals, unit literals, lists, records, subexpressions, pipelines,
//! commands with flags, `let` and `$x`, column paths, `where` row conditions
//! and `each` blocks. Hostile lines fail with one clean line, and the
//! session (and every other session) keeps working.

use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);
const CTRL_C: &str = "\x03";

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

/// Run a line that succeeds with no output.
fn quiet(term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("\x1b[32m❯\x1b[0m {line}\r\n\r\n"), WAIT)?;
    // The next prompt is ready for input.
    term.expect("❯", WAIT)
}

/// Run a line that fails with this error message.
fn fails(term: &mut Terminal, line: &str, message: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect("\r\n\x1b[1;31mError:\x1b[0m \x1b[31mdrsh::", WAIT)?;
    term.expect(&format!("\r\n  \x1b[31m× {message}\x1b[0m\r\n"), WAIT)
}

/// The session still answers, and another session on the same computer
/// answers too.
fn still_answers(dream: &Dream, term: &mut Terminal) -> Result<(), Error> {
    run(term, "echo \"still here\"", "still here")?;
    let mut other = session(dream)?;
    run(&mut other, "echo \"other session\"", "other session")
}

// --- Literals ---

#[test]
fn literals_render_as_values() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "\"a quoted string\"", "a quoted string")?;
    run(&mut term, "'single quotes'", "single quotes")?;
    run(&mut term, "42", "42")?;
    run(&mut term, "-7", "-7")?;
    run(&mut term, "1.5", "1.5")?;
    run(&mut term, "true", "true")?;
    run(&mut term, "false", "false")?;
    run(
        &mut term,
        "[null]",
        concat!("╭───┬──╮\n", "│ 0 │  │\n", "╰───┴──╯",),
    )?;
    // `null` alone is nothing, and nothing prints no output.
    quiet(&mut term, "null")?;
    Ok(())
}

#[test]
fn unit_literals_are_filesizes_and_durations() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "1kb", "1.0 kB")?;
    run(&mut term, "1.5mb", "1.5 MB")?;
    run(&mut term, "512b", "512 B")?;
    run(&mut term, "5sec", "5sec")?;
    run(&mut term, "90sec", "1min 30sec")?;
    run(&mut term, "2min + 30sec", "2min 30sec")?;
    run(&mut term, "1kb + 500b", "1.5 kB")?;
    run(&mut term, "2kb > 1kb", "true")?;
    run(&mut term, "1500ms < 1sec", "false")?;
    Ok(())
}

// --- Lists, records, subexpressions ---

#[test]
fn lists_take_commas_or_spaces_and_bare_words_are_strings() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "[1, 2, 3]",
        concat!(
            "╭───┬───╮\n",
            "│ 0 │ 1 │\n",
            "│ 1 │ 2 │\n",
            "│ 2 │ 3 │\n",
            "╰───┴───╯",
        ),
    )?;
    run(
        &mut term,
        "[a b c]",
        concat!(
            "╭───┬───╮\n",
            "│ 0 │ a │\n",
            "│ 1 │ b │\n",
            "│ 2 │ c │\n",
            "╰───┴───╯",
        ),
    )?;
    run(
        &mut term,
        "[]",
        concat!("╭────────────╮\n", "│ empty list │\n", "╰────────────╯",),
    )?;
    run(
        &mut term,
        "[[1, 2], [3]]",
        concat!(
            "╭───┬────────────────╮\n",
            "│ 0 │ [list 2 items] │\n",
            "│ 1 │ [list 1 item]  │\n",
            "╰───┴────────────────╯",
        ),
    )?;
    run(&mut term, "([[1, 2], [3]]).0.1 + ([[1, 2], [3]]).1.0", "5")?;
    Ok(())
}

#[test]
fn records_and_tables() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "{name: \"x\", n: 1}",
        concat!(
            "╭──────┬───╮\n",
            "│ name │ x │\n",
            "│ n    │ 1 │\n",
            "╰──────┴───╯",
        ),
    )?;
    run(
        &mut term,
        "{a: 1 b: [2kb, true]}",
        concat!(
            "╭───┬────────────────╮\n",
            "│ a │              1 │\n",
            "│ b │ [list 2 items] │\n",
            "╰───┴────────────────╯",
        ),
    )?;
    run(
        &mut term,
        "({a: 1 b: [2kb, true]}).b",
        concat!(
            "╭───┬────────╮\n",
            "│ 0 │ 2.0 kB │\n",
            "│ 1 │ true   │\n",
            "╰───┴────────╯",
        ),
    )?;
    run(
        &mut term,
        "[{name: ada, age: 36}, {name: bob, age: 20}]",
        concat!(
            "╭───┬──────┬─────╮\n",
            "│ # │ name │ age │\n",
            "├───┼──────┼─────┤\n",
            "│ 0 │ ada  │  36 │\n",
            "│ 1 │ bob  │  20 │\n",
            "╰───┴──────┴─────╯",
        ),
    )?;
    fails(
        &mut term,
        "{a: 1, a: 2}",
        "the record has the key `a` twice",
    )?;
    Ok(())
}

#[test]
fn subexpressions_give_the_value_of_their_pipeline() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo (1 + 2)", "3")?;
    run(&mut term, "(2 * (3 + 4))", "14")?;
    run(
        &mut term,
        "([1, 2, 3] | each { |it| $it * 10 })",
        concat!(
            "╭───┬────╮\n",
            "│ 0 │ 10 │\n",
            "│ 1 │ 20 │\n",
            "│ 2 │ 30 │\n",
            "╰───┴────╯",
        ),
    )?;
    run(&mut term, "({name: ada}).name", "ada")?;
    Ok(())
}

#[test]
fn arithmetic_follows_precedence_and_types() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "1 + 2 * 3", "7")?;
    run(&mut term, "7 / 2", "3.5")?;
    run(&mut term, "6 / 2", "3")?;
    run(&mut term, "1 + 0.5", "1.5")?;
    run(&mut term, "\"dre\" + \"am\"", "dream")?;
    fails(&mut term, "1 / 0", "division by zero")?;
    fails(&mut term, "1 + \"a\"", "cannot add int and string")?;
    fails(
        &mut term,
        "9223372036854775807 + 1",
        "the result is too big",
    )?;
    Ok(())
}

// --- Commands, flags, pipelines ---

#[test]
fn commands_take_positional_args_and_flags() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // As in Nushell, `echo` with more than one argument gives a list.
    run(
        &mut term,
        "echo hello dream",
        concat!(
            "╭───┬───────╮\n",
            "│ 0 │ hello │\n",
            "│ 1 │ dream │\n",
            "╰───┴───────╯",
        ),
    )?;
    run(&mut term, "echo \"hello dream\"", "hello dream")?;
    run(
        &mut term,
        "echo [1, 2]",
        concat!("╭───┬───╮\n", "│ 0 │ 1 │\n", "│ 1 │ 2 │\n", "╰───┴───╯",),
    )?;
    // `each` drops empty results, unless `--keep-empty` is set.
    run(
        &mut term,
        "[1, 2] | each { |it| null }",
        concat!("╭────────────╮\n", "│ empty list │\n", "╰────────────╯",),
    )?;
    run(
        &mut term,
        "[1, 2] | each --keep-empty { |it| null }",
        concat!("╭───┬──╮\n", "│ 0 │  │\n", "│ 1 │  │\n", "╰───┴──╯",),
    )?;
    fails(&mut term, "echo --loud hi", "`echo` has no flag `--loud`")?;
    fails(
        &mut term,
        "frobnicate --x 1",
        "unknown command `frobnicate`",
    )?;
    Ok(())
}

#[test]
fn pipelines_pass_each_value_to_the_next_command() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "[1, 2, 3, 4] | where $it > 1 | each { |n| $n * 2 } | where $it != 6",
        concat!("╭───┬───╮\n", "│ 0 │ 4 │\n", "│ 1 │ 8 │\n", "╰───┴───╯",),
    )?;
    fails(&mut term, "echo 1 |", "`|` needs a command after it")?;
    fails(&mut term, "| echo 1", "`|` needs a command before it")?;
    fails(
        &mut term,
        "5 | where $it > 1",
        "`where` needs a list or a table as its input, not int",
    )?;
    Ok(())
}

// --- let, $x and column paths ---

#[test]
fn let_keeps_a_variable_for_later_lines() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(&mut term, "let x = 5")?;
    run(&mut term, "$x + 1", "6")?;
    quiet(&mut term, "let x = ($x * 10)")?;
    run(&mut term, "$x", "50")?;
    quiet(
        &mut term,
        "let evens = [1, 2, 3, 4] | where $it / 2 == 2 or $it == 2",
    )?;
    run(
        &mut term,
        "$evens",
        concat!("╭───┬───╮\n", "│ 0 │ 2 │\n", "│ 1 │ 4 │\n", "╰───┴───╯",),
    )?;
    fails(&mut term, "$nope", "the variable `$nope` is not defined")?;
    // Each session has its own variables.
    let mut other = session(&dream)?;
    fails(&mut other, "$x", "the variable `$x` is not defined")?;
    Ok(())
}

#[test]
fn a_line_that_fails_changes_no_variable() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(&mut term, "let x = 1")?;
    fails(&mut term, "let x = (1 / 0)", "division by zero")?;
    run(&mut term, "$x", "1")?;
    fails(&mut term, "let x = (nope)", "unknown command `nope`")?;
    run(&mut term, "$x", "1")?;
    fails(
        &mut term,
        "let y = ([1] | where $it)",
        "the condition of `where` must be true or false, not int",
    )?;
    fails(&mut term, "$y", "the variable `$y` is not defined")?;
    Ok(())
}

#[test]
fn a_line_stopped_with_ctrl_c_changes_no_variable() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // A line that waits keeps its output and its binding until the wait ends.
    term.send("sleep 300ms | echo late\r")?;
    term.expect("sleep 300ms | echo late\r\n", WAIT)?;
    term.expect("late\r\n", WAIT)?;
    term.send("let w = (sleep 200ms | echo 5)\r")?;
    // The line's `❯` turns green when the wait ends, then the prompt follows.
    term.expect("\x1b[32m❯\x1b[0m\x1b8", WAIT)?;
    term.expect("❯", WAIT)?;
    run(&mut term, "$w", "5")?;
    term.send("let z = (sleep 1min | echo 5)\r")?;
    term.expect("let z = (sleep 1min | echo 5)\r\n", WAIT)?;
    term.send(CTRL_C)?;
    term.expect("^C", WAIT)?;
    fails(&mut term, "$z", "the variable `$z` is not defined")?;
    Ok(())
}

#[test]
fn column_paths_read_fields_and_rows() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(
        &mut term,
        "let x = [{name: ada, langs: [rust, ts]}, {name: bob, langs: [go]}]",
    )?;
    run(&mut term, "$x.name.0", "ada")?;
    run(
        &mut term,
        "$x.name",
        concat!(
            "╭───┬─────╮\n",
            "│ 0 │ ada │\n",
            "│ 1 │ bob │\n",
            "╰───┴─────╯",
        ),
    )?;
    run(
        &mut term,
        "$x.1",
        concat!(
            "╭───────┬───────────────╮\n",
            "│ name  │ bob           │\n",
            "│ langs │ [list 1 item] │\n",
            "╰───────┴───────────────╯",
        ),
    )?;
    run(&mut term, "$x.0.langs.1", "ts")?;
    fails(&mut term, "$x.5", "there is no row 5: the table has 2 rows")?;
    fails(&mut term, "$x.age", "there is no column `age`")?;
    fails(&mut term, "$x.0.name.0", "cannot read `.0` of string")?;
    Ok(())
}

// --- where ---

#[test]
fn where_keeps_the_rows_whose_condition_is_true() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(
        &mut term,
        "let people = [{name: ada, age: 36}, {name: bob, age: 20}, {name: cy, age: 51}]",
    )?;
    run(
        &mut term,
        "$people | where age > 30 | each { |p| $p.name }",
        concat!(
            "╭───┬─────╮\n",
            "│ 0 │ ada │\n",
            "│ 1 │ cy  │\n",
            "╰───┴─────╯",
        ),
    )?;
    run(
        &mut term,
        "$people | where age > 30 and name != \"cy\"",
        concat!(
            "╭───┬──────┬─────╮\n",
            "│ # │ name │ age │\n",
            "├───┼──────┼─────┤\n",
            "│ 0 │ ada  │  36 │\n",
            "╰───┴──────┴─────╯",
        ),
    )?;
    run(
        &mut term,
        "$people | where age < 25 or age >= 51 | each { |p| $p.name }",
        concat!(
            "╭───┬─────╮\n",
            "│ 0 │ bob │\n",
            "│ 1 │ cy  │\n",
            "╰───┴─────╯",
        ),
    )?;
    run(
        &mut term,
        "$people | where not ($it.age > 30) | each { |p| $p.name }",
        concat!("╭───┬─────╮\n", "│ 0 │ bob │\n", "╰───┴─────╯",),
    )?;
    run(
        &mut term,
        "$people | where age * 2 - 2 == 70 | each { |p| $p.name }",
        concat!("╭───┬─────╮\n", "│ 0 │ ada │\n", "╰───┴─────╯",),
    )?;
    run(
        &mut term,
        "[{n: a, size: 2kb}, {n: b, size: 10b}] | where size > 1kb",
        concat!(
            "╭───┬───┬────────╮\n",
            "│ # │ n │  size  │\n",
            "├───┼───┼────────┤\n",
            "│ 0 │ a │ 2.0 kB │\n",
            "╰───┴───┴────────╯",
        ),
    )?;
    fails(
        &mut term,
        "$people | where height > 1",
        "there is no column `height`",
    )?;
    Ok(())
}

#[test]
fn in_a_row_condition_a_bare_name_is_a_column_and_dollar_is_a_variable() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(
        &mut term,
        "let people = [{name: ada, age: 36}, {name: bob, age: 20}]",
    )?;
    // The variable `$age` and the column `age` have different spellings.
    quiet(&mut term, "let age = 30")?;
    run(
        &mut term,
        "$people | where age > $age | each { |p| $p.name }",
        concat!("╭───┬─────╮\n", "│ 0 │ ada │\n", "╰───┴─────╯",),
    )?;
    run(
        &mut term,
        "$people | where $age > $it.age | each { |p| $p.name }",
        concat!("╭───┬─────╮\n", "│ 0 │ bob │\n", "╰───┴─────╯",),
    )?;
    // Right after a comparison, a bare word is a string, as in Nushell
    // (F2-05): `where type == dir`.
    run(
        &mut term,
        "$people | where name == ada | each { |p| $p.age }",
        concat!("╭───┬────╮\n", "│ 0 │ 36 │\n", "╰───┴────╯",),
    )?;
    fails(
        &mut term,
        "$people | where $age > age",
        "cannot compare int and string",
    )?;
    Ok(())
}

// --- each ---

#[test]
fn each_runs_the_block_for_every_row() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(
        &mut term,
        "[1, 2, 3] | each { |it| $it * 2 }",
        concat!(
            "╭───┬───╮\n",
            "│ 0 │ 2 │\n",
            "│ 1 │ 4 │\n",
            "│ 2 │ 6 │\n",
            "╰───┴───╯",
        ),
    )?;
    run(
        &mut term,
        "[{name: ada}, {name: bob}] | each { |row| $row.name }",
        concat!(
            "╭───┬─────╮\n",
            "│ 0 │ ada │\n",
            "│ 1 │ bob │\n",
            "╰───┴─────╯",
        ),
    )?;
    // Records out make a table.
    run(
        &mut term,
        "[1, 2] | each { |n| {n: $n, double: ($n * 2)} }",
        concat!(
            "╭───┬───┬────────╮\n",
            "│ # │ n │ double │\n",
            "├───┼───┼────────┤\n",
            "│ 0 │ 1 │      2 │\n",
            "│ 1 │ 2 │      4 │\n",
            "╰───┴───┴────────╯",
        ),
    )?;
    // A block sees session variables, and its parameter hides one.
    quiet(&mut term, "let it = 100")?;
    run(
        &mut term,
        "[1] | each { |it| $it }",
        concat!("╭───┬───╮\n", "│ 0 │ 1 │\n", "╰───┴───╯",),
    )?;
    run(
        &mut term,
        "[1] | each { |n| $n + $it }",
        concat!("╭───┬─────╮\n", "│ 0 │ 101 │\n", "╰───┴─────╯",),
    )?;
    fails(
        &mut term,
        "[1] | each",
        "`each` needs a block, like `each { |it| $it }`",
    )?;
    // A block with no parameter is legal since F3-03a (`$in`, as in
    // Nushell); a parameter that is not one name between bars is not.
    fails(
        &mut term,
        "[1] | each { |it $it }",
        "a block parameter is one name between bars, like `{ |it| $it }`",
    )?;
    Ok(())
}

// --- Malformed lines ---

#[test]
fn malformed_lines_fail_with_one_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    fails(&mut term, "\"abc", "a string has no closing `\"`")?;
    fails(&mut term, "(1", "a `(` has no closing `)`")?;
    fails(&mut term, "[1, 2", "a `[` has no closing `]`")?;
    fails(&mut term, "{a: 1", "a `{` has no closing `}`")?;
    fails(&mut term, ")", "expected a command or a value")?;
    fails(&mut term, "echo 1 )", "unexpected `)`")?;
    fails(&mut term, "$", "`$` needs a variable name, like `$x`")?;
    fails(&mut term, "let = 1", "`let` needs a name, like `let x = 1`")?;
    fails(
        &mut term,
        "99999999999999999999",
        "the number `99999999999999999999` is too big",
    )?;
    fails(
        &mut term,
        "1 < 2 < 3",
        "comparisons do not chain; use `and`, like `a < b and b < c`",
    )?;
    still_answers(&dream, &mut term)
}

// --- Hostile lines ---

/// Each kind of nesting, `depth` levels deep, around `1`.
fn nested(kind: &str, depth: usize) -> String {
    let (open, close) = match kind {
        "paren" => ("(", ")"),
        "list" => ("[", "]"),
        "record" => ("{a: ", "}"),
        "block" => ("[1] | each { |it| ", "}"),
        "not" => ("not ", ""),
        "plus" => ("1 + ", ""),
        _ => unreachable!("a nesting kind"),
    };
    let inner = if kind == "not" { "true" } else { "1" };
    format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
}

const KINDS: [&str; 6] = ["paren", "list", "record", "block", "not", "plus"];
const TOO_DEEP: &str = "the line is nested too deep (the limit is 128 levels)";

#[test]
fn nesting_up_to_the_limit_works() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, &nested("paren", 128), "1")?;
    run(&mut term, &nested("not", 128), "true")?;
    run(&mut term, &nested("plus", 128), "129")?;
    // A nested value shows as a summary in its cell; a column path reads
    // the innermost value.
    let list_of_list = concat!(
        "╭───┬───────────────╮\n",
        "│ 0 │ [list 1 item] │\n",
        "╰───┴───────────────╯",
    );
    let innermost = ".0".repeat(120);
    run(&mut term, &nested("list", 120), list_of_list)?;
    run(
        &mut term,
        &format!("({}){innermost}", nested("list", 120)),
        "1",
    )?;
    run(
        &mut term,
        &nested("record", 120),
        concat!(
            "╭───┬──────────────────╮\n",
            "│ a │ {record 1 field} │\n",
            "╰───┴──────────────────╯",
        ),
    )?;
    run(
        &mut term,
        &format!("({}){}", nested("record", 120), ".a".repeat(120)),
        "1",
    )?;
    run(&mut term, &nested("block", 120), list_of_list)?;
    run(
        &mut term,
        &format!("({}){innermost}", nested("block", 120)),
        "1",
    )?;
    fails(&mut term, &nested("paren", 129), TOO_DEEP)?;
    Ok(())
}

#[test]
fn deep_nesting_of_every_kind_fails_cleanly() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    for kind in KINDS {
        fails(&mut term, &nested(kind, 1_000), TOO_DEEP)?;
        // The deepest nesting that still fits in the size limit.
        let unit = nested(kind, 1).len();
        fails(&mut term, &nested(kind, 60_000 / unit), TOO_DEEP)?;
        // Only openings, never closed.
        let open = nested(kind, 30_000 / unit);
        let open = &open[..open.len() / 2];
        fails(&mut term, open, TOO_DEEP)?;
        run(&mut term, "echo ok", "ok")?;
    }
    still_answers(&dream, &mut term)
}

#[test]
fn huge_lines_fail_cleanly() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let too_long = "the line is too long (the limit is 65536 bytes)";
    fails(&mut term, &format!("echo {}", "a".repeat(70_000)), too_long)?;
    fails(
        &mut term,
        &format!("echo {}", "[".repeat(1_000_000)),
        too_long,
    )?;
    // A long line under the limit runs.
    let words = "x ".repeat(30_000);
    run(&mut term, &format!("echo {words}| length"), "30000")?;
    // A huge unknown command name is cut short in the error.
    fails(
        &mut term,
        &"z".repeat(50_000),
        &format!("unknown command `{}…`", "z".repeat(40)),
    )?;
    still_answers(&dream, &mut term)
}

#[test]
fn lines_that_do_too_much_work_fail_cleanly() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let too_much = "the line does too much work (the limit is 1000000 steps)";
    let zeros = vec!["0"; 1_000].join(", ");
    quiet(&mut term, &format!("let a = [{zeros}]"))?;
    // Copies of a big value.
    let copies = vec!["$a"; 1_100].join(" ");
    fails(&mut term, &format!("let b = [{copies}]"), too_much)?;
    fails(&mut term, "$b", "the variable `$b` is not defined")?;
    // `each` inside `each` over big lists.
    fails(
        &mut term,
        "$a | each { |x| $a | each { |y| $y } }",
        too_much,
    )?;
    // Doubling a variable line by line stops at the budget.
    let tenfold = |name: &str| format!("let d = [{}]", vec![format!("${name}"); 10].join(" "));
    quiet(&mut term, &tenfold("a"))?;
    quiet(&mut term, &tenfold("d"))?;
    fails(&mut term, &tenfold("d"), too_much)?;
    run(&mut term, "$d.0.0.0", "0")?;
    still_answers(&dream, &mut term)
}

#[test]
fn values_nested_too_deep_through_variables_fail_cleanly() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(
        &mut term,
        &format!("let a = {}1{}", "[".repeat(100), "]".repeat(100)),
    )?;
    fails(
        &mut term,
        &format!("let a = {}$a{}", "[".repeat(30), "]".repeat(30)),
        "the value is nested too deep (the limit is 128 levels)",
    )?;
    // The old value is kept.
    run(&mut term, &format!("$a{}", ".0".repeat(100)), "1")?;
    still_answers(&dream, &mut term)
}

// --- Hostile lines, round 2: trees, overflow, memory, exact comparisons ---

const OVERFLOW: &str = "the result is too big";
const TOO_MUCH: &str = "the line does too much work (the limit is 1000000 steps)";
const VALUE_TOO_DEEP: &str = "the value is nested too deep (the limit is 128 levels)";

/// A line that fails with any one-line error. The session and another
/// session still answer.
fn errors(dream: &Dream, term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect("\x1b[1;31mError:\x1b[0m", WAIT)?;
    still_answers(dream, term)
}

/// `(` + s + ` + 1` x k + `)`, p times, around `1`: a chain with no deep
/// brackets, but a deep tree.
fn left_chains(p: usize, k: usize) -> String {
    let mut s = "1".to_owned();
    for _ in 0..p {
        s = format!("({s}{})", " + 1".repeat(k));
    }
    s
}

#[test]
fn operator_chains_cannot_build_a_deep_tree() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(&mut term, "let keep = 42")?;
    // The reviewer's shape: 32 levels of brackets, 96 operators each.
    for (p, k) in [(32, 96), (4, 120), (60, 60), (100, 20), (2, 126)] {
        let line = left_chains(p, k);
        assert!(line.len() < 64 * 1024);
        fails(&mut term, &line, TOO_DEEP)?;
        run(&mut term, "$keep", "42")?;
    }
    // The worst case that fits in the size limit.
    let worst = left_chains(250, 60);
    assert!(worst.len() <= 64 * 1024);
    fails(&mut term, &worst, TOO_DEEP)?;
    // A chain of 64 operators, bracketed in 60 levels, is still fine for
    // the parser's limits only if the whole tree is under the limit.
    run(&mut term, &left_chains(1, 100), "101")?;
    // Chains of `not`, with and without brackets, in other nestings.
    fails(
        &mut term,
        &format!("{}true", "not ".repeat(16_000)),
        TOO_DEEP,
    )?;
    fails(
        &mut term,
        &format!(
            "{}true{}",
            "(not ".repeat(60),
            ")".repeat(60) + &" and true".repeat(60)
        ),
        TOO_DEEP,
    )?;
    // Mixed nesting: a record, a list, a bracket and a block, over and over.
    let unit_open = "{a: [([1] | each { |it| ";
    let unit_close = "}) ]}";
    for n in [33, 1_000] {
        let line = format!("{}1{}", unit_open.repeat(n), unit_close.repeat(n));
        assert!(line.len() < 64 * 1024);
        errors(&dream, &mut term, &line)?;
    }
    run(&mut term, "$keep", "42")?;
    still_answers(&dream, &mut term)
}

#[test]
fn deep_values_built_across_lines_fail_cleanly() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(&mut term, "let a = 1")?;
    // Wrap the variable one level deeper on each line, up to the limit.
    for _ in 0..127 {
        quiet(&mut term, "let a = [$a]")?;
    }
    fails(&mut term, "let a = [$a]", VALUE_TOO_DEEP)?;
    fails(&mut term, "[$a]", VALUE_TOO_DEEP)?;
    fails(&mut term, "{x: $a}", VALUE_TOO_DEEP)?;
    // The variable is kept, and it still reads.
    run(&mut term, &format!("$a{}", ".0".repeat(127)), "1")?;
    // Deep values built by a pipeline of many steps in one line.
    let steps = " | each { |x| [$x] }".repeat(1_500);
    fails(&mut term, &format!("[1]{steps}"), VALUE_TOO_DEEP)?;
    fails(&mut term, &format!("let b = ([1]{steps})"), VALUE_TOO_DEEP)?;
    fails(&mut term, "$b", "the variable `$b` is not defined")?;
    still_answers(&dream, &mut term)
}

#[test]
fn integer_overflow_is_an_error_and_keeps_the_variables() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    quiet(&mut term, "let keep = 42")?;
    let min = "-9223372036854775808";
    let max = "9223372036854775807";
    for line in [
        format!("{min} / -1"),
        format!("{min} * -1"),
        format!("{min} - 1"),
        format!("{max} + 1"),
        format!("{max} * 2"),
        format!("{max}b + 1b"),
        format!("{max}b * 2"),
        format!("{max}b * 2.0"),
        format!("{min}b / -1"),
        format!("{min}b - 1b"),
        format!("{max}ns + 1ns"),
        format!("{min}ns * -1"),
        format!("{min}ns / -1"),
        format!("{min}ns - 1ns"),
        "1eb * 10".to_owned(),
    ] {
        fails(&mut term, &line, OVERFLOW)?;
        run(&mut term, "$keep", "42")?;
    }
    // Exact results at the edge still work.
    run(&mut term, &format!("{min} / 1"), min)?;
    run(&mut term, &format!("{max} - 1 + 1"), max)?;
    // `%` is not an operator, so it is an error, never a crash.
    errors(&dream, &mut term, &format!("{min} % -1"))?;
    run(&mut term, "$keep", "42")?;
    // A failed `let` of an overflow keeps the old value.
    fails(&mut term, &format!("let keep = ({min} / -1)"), OVERFLOW)?;
    run(&mut term, "$keep", "42")?;
    still_answers(&dream, &mut term)
}

#[test]
fn comparisons_of_ints_are_exact() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "9007199254740993 == 9007199254740992", "false")?;
    run(&mut term, "9007199254740993 != 9007199254740992", "true")?;
    run(&mut term, "9007199254740993 > 9007199254740992", "true")?;
    run(&mut term, "9007199254740992 <= 9007199254740993", "true")?;
    run(&mut term, "9007199254740993 == 9007199254740993", "true")?;
    // An int and a float are equal only when they are the same number.
    run(&mut term, "9007199254740993 == 9007199254740992.0", "false")?;
    run(&mut term, "9007199254740993 > 9007199254740992.0", "true")?;
    run(&mut term, "9007199254740992 == 9007199254740992.0", "true")?;
    run(&mut term, "1 == 1.0", "true")?;
    run(&mut term, "1 == 1.5", "false")?;
    run(&mut term, "2 > 1.5", "true")?;
    run(&mut term, "1.5 > 2", "false")?;
    run(&mut term, "-1 < -0.5", "true")?;
    run(
        &mut term,
        "9223372036854775807 < 9223372036854775808.0",
        "true",
    )?;
    run(
        &mut term,
        "9223372036854775807 == 9223372036854775808.0",
        "false",
    )?;
    run(
        &mut term,
        "[9007199254740992, 9007199254740993] | where $it == 9007199254740993",
        concat!(
            "╭───┬──────────────────╮\n",
            "│ 0 │ 9007199254740993 │\n",
            "╰───┴──────────────────╯",
        ),
    )?;
    Ok(())
}

#[test]
fn memory_is_bounded_by_the_work_limit() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let started = Stopwatch::start();
    // A 60,000-character key: copying the record costs by the key's size.
    let key = "k".repeat(60_000);
    term.send(&format!("let r = {{\"{key}\": 1}}\r"))?;
    run(&mut term, "echo synced", "synced")?;
    let copies = vec!["$r"; 1_000].join(" ");
    fails(&mut term, &format!("let a = [{copies} 1]"), TOO_MUCH)?;
    fails(&mut term, "$a", "the variable `$a` is not defined")?;
    // The same shape with a shorter key builds a big list, and a line of
    // about 2.4 KB that would copy it 400 times (about 24 GB) is refused.
    let key = "k".repeat(4_000);
    term.send(&format!("let r = {{\"{key}\": 1}}\r"))?;
    run(&mut term, "echo synced", "synced")?;
    term.send(&format!("let a = [{copies} 1]\r"))?;
    run(&mut term, "echo synced", "synced")?;
    let copies = vec!["$a"; 400].join(" ");
    let line = format!("let b = [{copies}]");
    assert!(line.len() < 3_000);
    fails(&mut term, &line, TOO_MUCH)?;
    // A table's column names count as well, each time a row is read.
    fails(
        &mut term,
        "let c = ($a | each { |x| [$x $x $x $x $x $x $x $x $x $x] })",
        TOO_MUCH,
    )?;
    assert!(started.elapsed() < Duration::from_secs(15));
    still_answers(&dream, &mut term)
}

#[test]
fn output_is_capped_per_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let big = "x".repeat(60_000);
    term.send(&format!("let s = \"{big}\"\r"))?;
    run(&mut term, "echo synced", "synced")?;
    for _ in 0..5 {
        quiet(&mut term, "let s = ($s + $s)")?;
    }
    let too_big = "the output is too big (the limit is 1048576 bytes)";
    fails(&mut term, "$s", too_big)?;
    fails(&mut term, "echo $s", too_big)?;
    // A table cell is cut to the terminal width, so a table stays small.
    run(
        &mut term,
        "[$s]",
        &format!(
            "╭───┬{}╮\n│ 0 │ {}… │\n╰───┴{}╯",
            "─".repeat(394),
            "x".repeat(391),
            "─".repeat(394)
        ),
    )?;
    fails(&mut term, "[$s $s] | to text", too_big)?;
    still_answers(&dream, &mut term)
}

/// What a `let` past the session's variable limit says.
const VARIABLES_FULL: &str = "the session variables would take more than 16 MiB together (the limit); give one you no longer need a small value, like `let big = null`";

#[test]
fn the_session_variables_together_stay_under_16_mib() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // $s is 1 MiB of text.
    quiet(&mut term, &format!("let s = \"{}\"", "a".repeat(32 * 1024)))?;
    for _ in 0..5 {
        quiet(&mut term, "let s = $s + $s")?;
    }
    // $s and 14 copies fit in 16 MiB; one more does not.
    for i in 1..=14 {
        quiet(&mut term, &format!("let v{i} = $s"))?;
    }
    term.send("let v15 = $s\r")?;
    term.expect(
        "\x1b[1;31mError:\x1b[0m \x1b[31mdrsh::shell::variables_full",
        WAIT,
    )?;
    term.expect(&format!("× {VARIABLES_FULL}"), WAIT)?;
    fails(&mut term, "$v15", "the variable `$v15` is not defined")?;
    // The variables before it are all there, and a new value for an old
    // name counts once.
    run(&mut term, "$v14 | str length", "1048576")?;
    quiet(&mut term, "let v14 = $s")?;
    // A small value makes room.
    quiet(&mut term, "let v1 = null")?;
    quiet(&mut term, "let v15 = $s")?;
    run(&mut term, "$v15 | str length", "1048576")?;
    still_answers(&dream, &mut term)
}
