//! F2-02: the pipeline language. drsh parses and evaluates each line in Rust:
//! literals, unit literals, lists, records, subexpressions, pipelines,
//! commands with flags, `let` and `$x`, column paths, `where` row conditions
//! and `each` blocks. Hostile lines fail with one clean line, and the
//! session (and every other session) keeps working.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal};

const WAIT: Duration = Duration::from_secs(20);
const CTRL_C: &str = "\x03";

/// A wide session (no wrapping) whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// Run a line, and wait for its one line of output.
fn run(term: &mut Terminal, line: &str, output: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("\r\n{output}\r\n"), WAIT)
}

/// Run a line that succeeds with no output.
fn quiet(term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("\x1b[32m❯\x1b[0m {line}\r\n\r\n"), WAIT)?;
    // The next prompt is ready for input.
    term.expect("❯", WAIT)
}

/// Run a line that fails with this one-line error.
fn fails(term: &mut Terminal, line: &str, message: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(
        &format!("\r\n\x1b[1;31mError:\x1b[0m \x1b[31m{message}\x1b[0m\r\n"),
        WAIT,
    )
}

/// The session still answers, and another session on the same computer
/// answers too.
fn still_answers(dream: &Dream, term: &mut Terminal) -> Result<(), Error> {
    run(term, "echo still here", "still here")?;
    let mut other = session(dream)?;
    run(&mut other, "echo other session", "other session")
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
    run(&mut term, "[null]", "[null]")?;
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
    run(&mut term, "[1, 2, 3]", "[1, 2, 3]")?;
    run(&mut term, "[a b c]", "[\"a\", \"b\", \"c\"]")?;
    run(&mut term, "[]", "[]")?;
    run(&mut term, "[[1, 2], [3]]", "[[1, 2], [3]]")?;
    Ok(())
}

#[test]
fn records_and_tables() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "{name: \"x\", n: 1}", "{name: \"x\", n: 1}")?;
    run(
        &mut term,
        "{a: 1 b: [2kb, true]}",
        "{a: 1, b: [2.0 kB, true]}",
    )?;
    run(
        &mut term,
        "[{name: ada, age: 36}, {name: bob, age: 20}]",
        "[{name: \"ada\", age: 36}, {name: \"bob\", age: 20}]",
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
        "[10, 20, 30]",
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
    run(&mut term, "echo hello dream", "hello dream")?;
    run(&mut term, "echo [1, 2]", "[1, 2]")?;
    // `each` drops empty results, unless `--keep-empty` is set.
    run(&mut term, "[1, 2] | each { |it| null }", "[]")?;
    run(
        &mut term,
        "[1, 2] | each --keep-empty { |it| null }",
        "[null, null]",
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
        "[4, 8]",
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
    run(&mut term, "$evens", "[2, 4]")?;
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
    run(&mut term, "$x.name", "[\"ada\", \"bob\"]")?;
    run(&mut term, "$x.1", "{name: \"bob\", langs: [\"go\"]}")?;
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
        "[\"ada\", \"cy\"]",
    )?;
    run(
        &mut term,
        "$people | where age > 30 and name != \"cy\"",
        "[{name: \"ada\", age: 36}]",
    )?;
    run(
        &mut term,
        "$people | where age < 25 or age >= 51 | each { |p| $p.name }",
        "[\"bob\", \"cy\"]",
    )?;
    run(
        &mut term,
        "$people | where not ($it.age > 30) | each { |p| $p.name }",
        "[\"bob\"]",
    )?;
    run(
        &mut term,
        "$people | where age * 2 - 2 == 70 | each { |p| $p.name }",
        "[\"ada\"]",
    )?;
    run(
        &mut term,
        "[{n: a, size: 2kb}, {n: b, size: 10b}] | where size > 1kb",
        "[{n: \"a\", size: 2.0 kB}]",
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
        "[\"ada\"]",
    )?;
    run(
        &mut term,
        "$people | where $age > age | each { |p| $p.name }",
        "[\"bob\"]",
    )?;
    fails(
        &mut term,
        "$people | where name == ada",
        "there is no column `ada`",
    )?;
    Ok(())
}

// --- each ---

#[test]
fn each_runs_the_block_for_every_row() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "[1, 2, 3] | each { |it| $it * 2 }", "[2, 4, 6]")?;
    run(
        &mut term,
        "[{name: ada}, {name: bob}] | each { |row| $row.name }",
        "[\"ada\", \"bob\"]",
    )?;
    // Records out make a table.
    run(
        &mut term,
        "[1, 2] | each { |n| {n: $n, double: ($n * 2)} }",
        "[{n: 1, double: 2}, {n: 2, double: 4}]",
    )?;
    // A block sees session variables, and its parameter hides one.
    quiet(&mut term, "let it = 100")?;
    run(&mut term, "[1] | each { |it| $it }", "[1]")?;
    run(&mut term, "[1] | each { |n| $n + $it }", "[101]")?;
    fails(
        &mut term,
        "[1] | each",
        "`each` needs a block, like `each { |it| $it }`",
    )?;
    fails(
        &mut term,
        "[1] | each { $it }",
        "a block starts with a parameter, like `{ |it| $it }`",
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
    let lists = format!("{}1{}", "[".repeat(120), "]".repeat(120));
    run(&mut term, &nested("list", 120), &lists)?;
    let records = format!("{}1{}", "{a: ".repeat(120), "}".repeat(120));
    run(&mut term, &nested("record", 120), &records)?;
    run(&mut term, &nested("block", 120), &lists)?;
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
    term.send(&format!("echo {words}\r"))?;
    term.expect(&format!("\r\n{}\r\n", words.trim_end()), WAIT)?;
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
