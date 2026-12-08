//! F2-05: the Text builtins (`echo`, `lines`, `split`, `str`, `grep`,
//! `wrap`). They follow Nushell (decision 0006); `grep` follows `grep -F`.

use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain};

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
fn echo_gives_its_value_or_a_list_of_its_values() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "echo a b",
        concat!("╭───┬───╮\n", "│ 0 │ a │\n", "│ 1 │ b │\n", "╰───┴───╯"),
    )?;
    ok(&mut term, "echo a b | describe", "list")?;
    ok(&mut term, "echo a b | length", "2")?;
    ok(&mut term, "echo a", "a")?;
    ok(&mut term, "echo 5 | describe", "int")?;
    ok(&mut term, "echo \"a b\"", "a b")?;
    ok(&mut term, "echo", "")?;
    // Records with the same columns make a table, as with `[ … ]`.
    ok(&mut term, "echo {a: 1} {a: 2} | describe", "table")?;
    Ok(())
}

#[test]
fn lines_splits_text_into_lines() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "\"one\\ntwo\\r\\n\\nfour\\n\" | lines",
        concat!(
            "╭───┬──────╮\n",
            "│ 0 │ one  │\n",
            "│ 1 │ two  │\n",
            "│ 2 │      │\n",
            "│ 3 │ four │\n",
            "╰───┴──────╯",
        ),
    )?;
    ok(&mut term, "\"\" | lines | length", "0")?;
    // Each string of a list.
    ok(
        &mut term,
        "[\"a\\nb\", c] | lines | to json --raw",
        "[\"a\",\"b\",\"c\"]",
    )?;
    fails(
        &mut term,
        "5 | lines",
        "drsh::shell::type_mismatch",
        "`lines` needs a string, or a list of strings as its input, not int",
    )?;
    Ok(())
}

#[test]
fn split_row_chars_and_words() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "\"a,b,,c\" | split row \",\" | to json --raw",
        "[\"a\",\"b\",\"\",\"c\"]",
    )?;
    ok(
        &mut term,
        "\"a::b\" | split row \"::\" | to json --raw",
        "[\"a\",\"b\"]",
    )?;
    ok(
        &mut term,
        "[\"a-b\", c-d] | split row - | to json --raw",
        "[\"a\",\"b\",\"c\",\"d\"]",
    )?;
    ok(
        &mut term,
        "\"héllo\" | split chars | to json --raw",
        "[\"h\",\"é\",\"l\",\"l\",\"o\"]",
    )?;
    ok(
        &mut term,
        "\"Hello, world! It's 2026.\" | split words | to json --raw",
        "[\"Hello\",\"world\",\"It's\",\"2026\"]",
    )?;
    let got = fails(
        &mut term,
        "\"abc\" | split row \"\"",
        "drsh::shell::bad_argument",
        "the separator is empty",
    )?;
    assert!(got.contains("use `split chars`"), "{got}");
    fails(
        &mut term,
        "\"abc\" | split",
        "drsh::parser::missing_value",
        "`split` needs a subcommand: `split row`, `split chars`, `split words`",
    )?;
    Ok(())
}

#[test]
fn str_subcommands_change_and_test_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"Dream OS\" | str upcase", "DREAM OS")?;
    ok(&mut term, "\"Dream OS\" | str downcase", "dream os")?;
    ok(&mut term, "\"  padded \\n\" | str trim", "padded")?;
    ok(&mut term, "\"dream\" | str length", "5")?;
    // Bytes, as in Nushell.
    ok(&mut term, "\"é\" | str length", "2")?;
    ok(&mut term, "\"dream\" | str contains ea", "true")?;
    ok(&mut term, "\"dream\" | str contains EA", "false")?;
    ok(
        &mut term,
        "\"dream\" | str contains --ignore-case EA",
        "true",
    )?;
    ok(&mut term, "\"notes.txt\" | str starts-with notes", "true")?;
    ok(&mut term, "\"notes.txt\" | str starts-with txt", "false")?;
    ok(&mut term, "\"notes.txt\" | str ends-with .txt", "true")?;
    ok(&mut term, "\"notes.txt\" | str ends-with notes", "false")?;
    // The first match, or each with `--all`. The text is plain, not a
    // pattern.
    ok(&mut term, "\"a.b.c\" | str replace . -", "a-b.c")?;
    ok(&mut term, "\"a.b.c\" | str replace --all . -", "a-b-c")?;
    // Each string of a list.
    ok(
        &mut term,
        "[ab, cd] | str upcase | to json --raw",
        "[\"AB\",\"CD\"]",
    )?;
    ok(
        &mut term,
        "[ab, cd] | str contains c | to json --raw",
        "[false,true]",
    )?;
    fails(
        &mut term,
        "5 | str upcase",
        "drsh::shell::type_mismatch",
        "`str upcase` needs a string, or a list of strings as its input, not int",
    )?;
    fails(
        &mut term,
        "\"x\" | str frob",
        "drsh::parser::unknown_command",
        "`str` has no subcommand `frob`",
    )?;
    Ok(())
}

#[test]
fn grep_keeps_the_lines_or_rows_that_contain_a_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // The lines of a string.
    ok(
        &mut term,
        "\"todo: a\\ndone: b\\nTODO: c\" | grep todo | to json --raw",
        "[\"todo: a\"]",
    )?;
    ok(
        &mut term,
        "\"todo: a\\ndone: b\\nTODO: c\" | grep --ignore-case todo | to json --raw",
        "[\"todo: a\",\"TODO: c\"]",
    )?;
    // The text is plain: `.` matches only a dot.
    ok(
        &mut term,
        "[a.b, axb] | grep . | to json --raw",
        "[\"a.b\"]",
    )?;
    // A row of a table matches if any cell does.
    ok(
        &mut term,
        "[{name: ada, lang: rust}, {name: bob, lang: go}] | grep go | get name | to json --raw",
        "[\"bob\"]",
    )?;
    ok(&mut term, "[1, 12, 3] | grep 1 | to json --raw", "[1,12]")?;
    Ok(())
}

#[test]
fn wrap_puts_values_in_a_column() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[1, 2] | wrap n",
        concat!(
            "╭───┬───╮\n",
            "│ # │ n │\n",
            "├───┼───┤\n",
            "│ 0 │ 1 │\n",
            "│ 1 │ 2 │\n",
            "╰───┴───╯",
        ),
    )?;
    ok(&mut term, "5 | wrap n | to json --raw", "{\"n\":5}")?;
    Ok(())
}

#[test]
fn help_and_which_know_the_new_commands() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "which sort-by str math to",
        concat!(
            "╭───┬─────────┬──────┬─────────╮\n",
            "│ # │ command │ path │  type   │\n",
            "├───┼─────────┼──────┼─────────┤\n",
            "│ 0 │ sort-by │      │ builtin │\n",
            "│ 1 │ str     │      │ builtin │\n",
            "│ 2 │ math    │      │ builtin │\n",
            "│ 3 │ to      │      │ builtin │\n",
            "╰───┴─────────┴──────┴─────────╯",
        ),
    )?;
    ok(&mut term, "which \"str upcase\" | get type.0", "builtin")?;
    ok(
        &mut term,
        "help | where family == math | get name | to json --raw",
        "[\"math sum\",\"math avg\",\"math min\",\"math max\"]",
    )?;
    ok(
        &mut term,
        "help | get family | uniq | to json --raw",
        // The topics come last since F3-03a (`help paths`).
        "[\"files\",\"filters\",\"text\",\"formats\",\"math\",\"system\",\"dream\",\"topic\"]",
    )?;
    // `help str` shows the help of each subcommand.
    term.send("help str\r")?;
    for sub in [
        "str upcase: Give text in capital letters",
        "str downcase: ",
        "str contains: ",
        "str trim: ",
        "str replace: ",
        "str length: ",
        "str starts-with: ",
        "str ends-with: ",
    ] {
        term.expect(&format!("\r\n{sub}"), WAIT)?;
    }
    term.expect("❯", WAIT)?;
    term.send("help \"str replace\"\r")?;
    term.expect(
        concat!(
            "str replace: Replace the first match of a text (or each, with --all)\r\n",
            "\r\n",
            "Usage:\r\n",
            "  <string> | str replace [--all] <find> <replace>\r\n",
            "\r\n",
            "Input:\r\n",
            "  a string, or a list of strings\r\n",
            "\r\n",
            "Flags:\r\n",
            "  --all  replace each match, not only the first\r\n",
            "\r\n",
            "Example:\r\n",
            "  \"a-b-c\" | str replace --all \"-\" \"+\"\r\n",
            "    give a+b+c\r\n",
        ),
        WAIT,
    )?;
    term.expect("❯", WAIT)?;
    Ok(())
}

#[test]
fn hostile_text_fails_cleanly_and_fast() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let started = Stopwatch::start();
    let too_much = "Error: drsh::shell::too_much_work\n  × the line does too much work (the limit is 1000000 steps)";
    ok(
        &mut term,
        &format!("let s = \"{}\"", "ab".repeat(30_000)),
        "",
    )?;
    for _ in 0..4 {
        ok(&mut term, "let s = ($s + $s)", "")?;
    }
    // 960,000 bytes: a split into each character is too much work.
    ok(&mut term, "$s | str length", "960000")?;
    ok(&mut term, "$s | split chars", too_much)?;
    ok(&mut term, "$s | split row a", too_much)?;
    // A replacement that would grow the text past the work limit.
    ok(
        &mut term,
        &format!("$s | str replace --all a \"{}\"", "x".repeat(100)),
        too_much,
    )?;
    ok(&mut term, "$s | str upcase | str length", "960000")?;
    assert!(started.elapsed() < Duration::from_secs(30));
    ok(&mut term, "echo \"still here\"", "still here")
}
