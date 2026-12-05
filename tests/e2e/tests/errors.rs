//! F2-03: errors render in Nushell's style: the name, the message, the
//! source line, and a `╰──` marker under the span that the parser found.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// A session 80 columns wide whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(80, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// Run a line, and check its whole output without colors. Rows are
/// separated by `\n` in `output`.
fn fails(term: &mut Terminal, line: &str, output: &str) -> Result<String, Error> {
    let raw = term.output_of(line, WAIT)?;
    assert_eq!(
        plain(&raw),
        output.replace('\n', "\r\n"),
        "the error of {line:?}"
    );
    Ok(raw)
}

#[test]
fn a_parse_error_underlines_the_token() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let raw = fails(
        &mut term,
        "[1, 2",
        concat!(
            "Error: drsh::parser::unclosed_delimiter\n",
            "  × a `[` has no closing `]`\n",
            "   ╭─[input:1:1]\n",
            " 1 │ [1, 2\n",
            "   · ┬\n",
            "   · ╰── this `[` is not closed\n",
            "   ╰────",
        ),
    )?;
    // The roles of the design.md error table.
    for part in [
        "\x1b[1;31mError:\x1b[0m",                         // title: red, bold
        "\x1b[31mdrsh::parser::unclosed_delimiter\x1b[0m", // name: red
        "\x1b[31m× a `[` has no closing `]`\x1b[0m",       // message: red
        "\x1b[38;5;20m╭─[input:1:1]\x1b[0m",               // gutter: muted
        "\x1b[38;5;20m1 │\x1b[0m \x1b[39m[1, 2\x1b[0m",    // source: default
        "\x1b[1;31m┬\x1b[0m",                              // marker: red, bold
        "\x1b[1;31m╰── this `[` is not closed\x1b[0m",     // label: red, bold
        "\x1b[38;5;20m╰────\x1b[0m",
    ] {
        assert!(raw.contains(part), "{part:?} in {raw:?}");
    }
    fails(
        &mut term,
        "echo \"abc",
        concat!(
            "Error: drsh::parser::unclosed_delimiter\n",
            "  × a string has no closing `\"`\n",
            "   ╭─[input:1:6]\n",
            " 1 │ echo \"abc\n",
            "   ·      ┬\n",
            "   ·      ╰── this string is not closed\n",
            "   ╰────",
        ),
    )?;
    fails(
        &mut term,
        "echo 1 | each --fast { |x| $x }",
        concat!(
            "Error: drsh::parser::unknown_flag\n",
            "  × `each` has no flag `--fast`\n",
            "   ╭─[input:1:15]\n",
            " 1 │ echo 1 | each --fast { |x| $x }\n",
            "   ·               ───┬──\n",
            "   ·                  ╰── unknown flag\n",
            "   ╰────",
        ),
    )?;
    // The session keeps working.
    term.send("echo ok\r")?;
    term.expect("\x1b[32m❯\x1b[0m echo ok", WAIT)?;
    Ok(())
}

#[test]
fn a_runtime_error_points_at_the_failing_expression() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "echo (1 / 0)",
        concat!(
            "Error: drsh::shell::division_by_zero\n",
            "  × division by zero\n",
            "   ╭─[input:1:7]\n",
            " 1 │ echo (1 / 0)\n",
            "   ·       ──┬──\n",
            "   ·         ╰── division by zero\n",
            "   ╰────",
        ),
    )?;
    // Inside a block: the expression that failed, not the whole call.
    fails(
        &mut term,
        "[1 2] | each { |n| $n + \"a\" }",
        concat!(
            "Error: drsh::shell::type_mismatch\n",
            "  × cannot add int and string\n",
            "   ╭─[input:1:20]\n",
            " 1 │ [1 2] | each { |n| $n + \"a\" }\n",
            "   ·                    ────┬───\n",
            "   ·                        ╰── int and string\n",
            "   ╰────",
        ),
    )?;
    term.send("let people = [{name: ada}]\r")?;
    term.expect("❯", WAIT)?;
    fails(
        &mut term,
        "$people | where age > 30",
        concat!(
            "Error: drsh::shell::column_not_found\n",
            "  × there is no column `age`\n",
            "   ╭─[input:1:17]\n",
            " 1 │ $people | where age > 30\n",
            "   ·                 ─┬─\n",
            "   ·                  ╰── no column `age`\n",
            "   ╰────",
        ),
    )?;
    let raw = fails(
        &mut term,
        "$nope.name",
        concat!(
            "Error: drsh::shell::variable_not_found\n",
            "  × the variable `$nope` is not defined\n",
            "   ╭─[input:1:1]\n",
            " 1 │ $nope.name\n",
            "   · ─────┬────\n",
            "   ·      ╰── not defined\n",
            "   ╰────\n",
            "  help: `let` defines a variable, like `let x = 1`",
        ),
    )?;
    assert!(
        raw.contains("\x1b[36mhelp:\x1b[0m \x1b[39m`let` defines"),
        "{raw:?}"
    );
    // A limit is about the whole line: it has no source line.
    fails(
        &mut term,
        &format!("{}1{}", "(".repeat(200), ")".repeat(200)),
        concat!(
            "Error: drsh::parser::nested_too_deep\n",
            "  × the line is nested too deep (the limit is 128 levels)",
        ),
    )?;
    Ok(())
}

#[test]
fn an_unknown_command_suggests_help_and_the_closest_builtin() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "hello world",
        concat!(
            "Error: drsh::parser::unknown_command\n",
            "  × unknown command `hello`\n",
            "   ╭─[input:1:1]\n",
            " 1 │ hello world\n",
            "   · ──┬──\n",
            "   ·   ╰── unknown command\n",
            "   ╰────\n",
            "  help: run `help` to see the commands",
        ),
    )?;
    fails(
        &mut term,
        "[3 1 2] | ech hi",
        concat!(
            "Error: drsh::parser::unknown_command\n",
            "  × unknown command `ech`\n",
            "   ╭─[input:1:11]\n",
            " 1 │ [3 1 2] | ech hi\n",
            "   ·           ─┬─\n",
            "   ·            ╰── did you mean `echo`?\n",
            "   ╰────\n",
            "  help: run `help` to see the commands",
        ),
    )?;
    fails(
        &mut term,
        "[1] | wher $it > 0",
        concat!(
            "Error: drsh::parser::unknown_command\n",
            "  × unknown command `wher`\n",
            "   ╭─[input:1:7]\n",
            " 1 │ [1] | wher $it > 0\n",
            "   ·       ──┬─\n",
            "   ·         ╰── did you mean `where`?\n",
            "   ╰────\n",
            "  help: run `help` to see the commands",
        ),
    )?;
    Ok(())
}

#[test]
fn a_long_line_is_cut_around_the_span() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let line = format!("echo {} | frob {}", "x".repeat(30), "y".repeat(100));
    fails(
        &mut term,
        &line,
        &format!(
            concat!(
                "Error: drsh::parser::unknown_command\n",
                "  × unknown command `frob`\n",
                "   ╭─[input:1:39]\n",
                " 1 │ echo {} | frob {}…\n",
                "   ·                                       ──┬─\n",
                "   ·                                         ╰── unknown command\n",
                "   ╰────\n",
                "  help: run `help` to see the commands",
            ),
            "x".repeat(30),
            "y".repeat(31)
        ),
    )?;
    let line = format!("echo {} | frob", "x".repeat(100));
    fails(
        &mut term,
        &line,
        &format!(
            concat!(
                "Error: drsh::parser::unknown_command\n",
                "  × unknown command `frob`\n",
                "   ╭─[input:1:109]\n",
                " 1 │ …{} | frob\n",
                "   ·                          ──┬─\n",
                "   ·                            ╰── unknown command\n",
                "   ╰────\n",
                "  help: run `help` to see the commands",
            ),
            "x".repeat(21)
        ),
    )?;
    Ok(())
}
