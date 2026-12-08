//! F9-03: syscalls for apps. A TypeScript app calls the DreamKernel
//! through `sys`, checked against the capabilities it declares, limited and
//! audited; it declares the syscall ABI it needs; and the shell's own
//! source can be read inside Dream, read-only (decision 0009).

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

fn fails_with_one_error(
    term: &mut Terminal,
    line: &str,
    name: &str,
    message: &str,
) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "the error of {line:?}: {got}"
    );
    assert_eq!(
        got.matches("Error: ").count(),
        1,
        "one error for {line:?}: {got}"
    );
    Ok(got)
}

fn still_works(term: &mut Terminal) -> Result<(), Error> {
    ok(term, "echo still-here", "still-here")
}

fn whole_text_through_rpc(dream: &Dream, line: &str) -> Result<String, Error> {
    let result = dream.rpc_result("shell.run", serde_json::json!({ "line": line }))?;
    Ok(result["text"].as_str().unwrap_or_default().to_owned())
}

#[test]
fn help_source_shows_the_code_of_a_builtin() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let ls = whole_text_through_rpc(&dream, "help --source ls")?;
    let mut lines = ls.lines();
    let place = lines.next().unwrap_or_default();
    assert!(
        place.starts_with("/sys/src/drsh/src/commands.rs:"),
        "the place of ls: {ls}"
    );
    assert!(ls.contains("fn ls(&mut self"), "the code of ls: {ls}");
    assert!(ls.contains("/// `ls [path]`"), "its doc comment: {ls}");
    let line: usize = place
        .rsplit(':')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_default();
    ok(
        &mut term,
        &format!(
            "open /sys/src/drsh/src/commands.rs | lines | get {} | str trim",
            line - 1
        ),
        "/// `ls [path]`",
    )?;
    assert!(whole_text_through_rpc(&dream, "help --source where")?.contains("fn filter(&mut self"));
    let pwd = whole_text_through_rpc(&dream, "help --source pwd")?;
    assert!(pwd.contains("\"pwd\" =>"), "{pwd}");
    assert!(
        whole_text_through_rpc(&dream, "help --source str upcase")?.contains("fn str(&mut self")
    );
    fails_with_one_error(
        &mut term,
        "help --source nope",
        "drsh::parser::unknown_command",
        "`nope` is not a command",
    )?;
    still_works(&mut term)
}

#[test]
fn the_shell_source_is_a_read_only_tree_in_sys() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "ls /sys/src | get name | to text",
        "/sys/src/drsh",
    )?;
    let listing = out(&mut term, "ls /sys/src/drsh | get name | to text")?;
    for name in ["Cargo.toml", "build.rs", "src"] {
        assert!(
            listing.contains(&format!("/sys/src/drsh/{name}")),
            "{listing}"
        );
    }
    ok(
        &mut term,
        "ls /sys/src/drsh/src | where name == /sys/src/drsh/src/commands.rs | get type.0",
        "file",
    )?;
    ok(
        &mut term,
        "cat /sys/src/drsh/Cargo.toml | lines | first",
        "[package]",
    )?;
    ok(
        &mut term,
        "cat /sys/src/drsh/src/lib.rs | str contains \"drsh, the Dream shell\"",
        "true",
    )?;
    for line in [
        "\"x\" | save --force /sys/src/drsh/src/commands.rs",
        "rm /sys/src/drsh/src/commands.rs",
        "touch /sys/src/drsh/src/new.rs",
        "mv /sys/src/drsh/build.rs ~/build.rs",
    ] {
        let error = out(&mut term, line)?;
        assert!(
            error.starts_with("Error: drsh::shell::read_only"),
            "{line}: {error}"
        );
    }
    ok(&mut term, "cp /sys/src/drsh/build.rs ~/build.rs", "")?;
    ok(
        &mut term,
        "\"a copy that changed\" | save --force ~/build.rs",
        "",
    )?;
    ok(&mut term, "open ~/build.rs", "a copy that changed")?;
    ok(
        &mut term,
        "open /sys/src/drsh/build.rs | str contains \"a copy that changed\"",
        "false",
    )?;
    still_works(&mut term)
}
