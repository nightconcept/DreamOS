//! F3-06: `;` separates commands. A line is one or more pipelines, run in
//! order. The whole line is still one journal entry and one commit, and an
//! error in one pipeline stops the line and undoes the line's changes.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

/// Run a line, and check all of its plain output (rows split by `\n`).
fn run(term: &mut Terminal, line: &str, output: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, output, "the output of {line:?}");
    Ok(())
}

/// One row count of `dream.db`, read beside the running dream.
fn count(dream: &Dream, sql: &str) -> i64 {
    let path = dream
        .home()
        .join("computers")
        .join("default")
        .join("dream.db");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    db.query_row(sql, [], |r| r.get(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

const NAMES: &str = "(ls).name | to json --raw";

#[test]
fn a_semicolon_starts_the_next_pipeline_on_the_same_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "mkdir d; touch d/x", "")?;
    run(&mut term, "(ls d).name | to json --raw", "[\"d/x\"]")?;
    // No spaces are needed around `;`, as in Nushell.
    run(&mut term, "mkdir e;touch e/y", "")?;
    run(&mut term, "(ls e).name | to json --raw", "[\"e/y\"]")?;
    // A later pipeline sees what an earlier one did: the folder, a variable.
    run(&mut term, "cd d; pwd", "/home/d")?;
    run(&mut term, "cd ..; let n = 4; $n + 1", "5")?;
    // A `let` of the line is kept after it.
    run(&mut term, "$n", "4")?;
    Ok(())
}

#[test]
fn each_pipelines_output_shows_in_order_and_the_last_is_the_result() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo one; echo two; 2 + 3", "one\ntwo\n5")?;
    // A pipeline with no output adds nothing.
    run(&mut term, "echo one; null; echo two", "one\ntwo")?;
    run(&mut term, "[1] | to json --raw; [2, 3] | length", "[1]\n2")?;
    Ok(())
}

#[test]
fn an_error_stops_the_line_and_the_whole_line_changes_nothing() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "\"keep\" | save keep.txt", "")?;
    let commits = count(&dream, "SELECT COUNT(*) FROM commits");
    // The second pipeline fails. The third never runs, and the first
    // one's changes are undone (a line is atomic). Only the error shows.
    let got = out(
        &mut term,
        "echo shown-before; mkdir d; cp missing.txt d/x; \"late\" | save late.txt",
    )?;
    assert!(got.starts_with("Error: drsh::shell::not_found"), "{got}");
    assert_eq!(count(&dream, "SELECT COUNT(*) FROM commits"), commits);
    run(&mut term, NAMES, "[\"keep.txt\"]")?;
    run(&mut term, "cat keep.txt", "keep")?;
    // A `let` of a failed line is not kept either.
    let got = out(&mut term, "let z = 1; cat missing.txt")?;
    assert!(got.starts_with("Error: drsh::shell::"), "{got}");
    let got = out(&mut term, "$z")?;
    assert!(got.contains("the variable `$z` is not defined"), "{got}");
    // A syntax error in a later pipeline stops the line before it runs.
    let got = out(&mut term, "mkdir early; echo (")?;
    assert!(got.starts_with("Error: drsh::"), "{got}");
    run(&mut term, NAMES, "[\"keep.txt\"]")?;
    Ok(())
}

#[test]
fn a_semicolon_in_quotes_blocks_and_records_is_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo \"a;b\"", "a;b")?;
    run(&mut term, "echo 'a; b'", "a; b")?;
    run(&mut term, "echo \"a;b\"; echo 'c;d'", "a;b\nc;d")?;
    run(&mut term, "(echo a;b)", "a;b")?;
    run(&mut term, "[1] | each { echo a;b } | get 0", "a;b")?;
    run(&mut term, "{k: a;b} | get k", "a;b")?;
    run(&mut term, "[a;b, c] | to json --raw", "[\"a;b\",\"c\"]")?;
    // After the bracket closes, `;` separates again.
    run(&mut term, "(echo a); echo b", "a\nb")?;
    run(
        &mut term,
        "[1] | each { echo a;b } | get 0; echo z",
        "a;b\nz",
    )?;
    Ok(())
}

#[test]
fn a_trailing_semicolon_and_a_double_one_are_empty_pipelines() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo a;", "a")?;
    run(&mut term, "echo a;;echo b", "a\nb")?;
    run(&mut term, "echo a; ; echo b;;", "a\nb")?;
    run(&mut term, ";echo a", "a")?;
    run(&mut term, ";", "")?;
    run(&mut term, ";;", "")?;
    // `|` still needs a command after it, before a `;` too.
    let got = out(&mut term, "echo a |; echo b")?;
    assert!(got.starts_with("Error: drsh::"), "{got}");
    assert!(got.contains("`|` needs a command after it"), "{got}");
    Ok(())
}

#[test]
fn one_line_is_one_history_entry_and_one_commit() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo ready", "ready")?;
    let commits = count(&dream, "SELECT COUNT(*) FROM commits");
    let lines = count(&dream, "SELECT COUNT(*) FROM lines");
    let line = "mkdir d; \"a\" | save d/a.txt; cp d/a.txt d/b.txt";
    run(&mut term, line, "")?;
    assert_eq!(count(&dream, "SELECT COUNT(*) FROM commits"), commits + 1);
    assert_eq!(count(&dream, "SELECT COUNT(*) FROM lines"), lines + 1);
    assert_eq!(
        count(
            &dream,
            &format!(
                "SELECT COUNT(*) FROM lines WHERE line = '{}'",
                line.replace('\'', "''")
            )
        ),
        1
    );
    run(
        &mut term,
        "(ls d).name | to json --raw",
        "[\"d/a.txt\",\"d/b.txt\"]",
    )?;
    Ok(())
}

#[test]
fn a_crash_cannot_save_half_of_a_line() -> Result<(), Error> {
    // The fault fires on the line that holds this text, at each point of
    // the commit. Either all of the line's changes survive or none.
    for (point, kept) in [
        ("accept", false),
        ("before-commit", false),
        ("mid-commit", false),
        ("after-commit", true),
    ] {
        let mut dream = Dream::launch()?
            .env("DREAM_FAULT", format!("{point}:cp base.txt dir/b"))
            .start()?;
        let mut term = session(&dream)?;
        run(&mut term, "\"base\" | save base.txt", "")?;
        term.send("mkdir dir; cp base.txt dir/a.txt; cp base.txt dir/b.txt\r")?;
        let status = dream.wait_exit(WAIT)?;
        assert!(!status.success(), "{point}: {status:?}");
        let dream = dream.restart()?;
        let mut term = session(&dream)?;
        if kept {
            run(&mut term, "cat dir/a.txt dir/b.txt", "basebase")?;
        } else {
            run(&mut term, NAMES, "[\"base.txt\"]")?;
        }
    }
    Ok(())
}

#[test]
fn the_line_limits_hold_for_the_whole_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // Output: a text that fits alone does not fit twice in one line.
    let big = "x".repeat(60_000);
    term.send(&format!("let s = \"{big}\"\r"))?;
    run(&mut term, "echo synced", "synced")?;
    for _ in 0..4 {
        term.output_of("let s = ($s + $s)", WAIT)?;
    }
    let one = out(&mut term, "$s")?;
    assert_eq!(one.trim_end().len(), 960_000);
    let got = out(&mut term, "$s; $s")?;
    assert!(
        got.contains("the output is too big (the limit is 1048576 bytes)"),
        "{}",
        &got[..got.len().min(300)]
    );
    // Steps: each half is fine, both together do too much work.
    let zeros = vec!["0"; 300].join(", ");
    term.output_of(&format!("let a = [{zeros}]"), WAIT)?;
    let work = "$a | each { |x| $a | each { |y| $y } } | length";
    run(&mut term, work, "300")?;
    let got = out(&mut term, &format!("{work}; {work}; {work}; {work}"))?;
    assert!(
        got.contains("the line does too much work (the limit is 1000000 steps)"),
        "{}",
        &got[..got.len().min(300)]
    );
    Ok(())
}
