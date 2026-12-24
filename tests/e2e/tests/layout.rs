//! F3-01: Dream's own filesystem layout. A fresh computer boots with
//! `/home`, `/apps`, `/sys`, `/config` and `/tmp`. `/sys` holds live views
//! that are read-only and never stored, and `/tmp` is empty at each boot.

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
fn a_fresh_computer_boots_with_dreams_layout() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[(ls /).name (ls /).type] | to text",
        concat!(
            "[\"/apps\", \"/config\", \"/home\", \"/sys\", \"/tmp\"]\n",
            "[\"dir\", \"dir\", \"dir\", \"dir\", \"dir\"]",
        ),
    )?;
    // The shell starts in /home, which is empty.
    ok(&mut term, "pwd", "/home")?;
    ok(&mut term, "[(ls).name] | to text", "[]")?;
    ok(&mut term, "[(ls /apps).name] | to text", "[]")?;
    ok(&mut term, "[(ls /tmp).name] | to text", "[]")?;
    ok(
        &mut term,
        "[(ls /config).name] | to text",
        "[\"/config/shell.toml\"]",
    )?;
    ok(
        &mut term,
        "[(ls /sys).name] | to text",
        "[\"/sys/apps.d.ts\", \"/sys/audit\", \"/sys/history\", \"/sys/info\", \"/sys/procs\", \"/sys/src\"]",
    )?;
    Ok(())
}

#[test]
fn sys_views_are_made_from_live_state() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let _other = session(&dream)?;
    // /sys/procs is the table of `ps`: both sessions.
    ok(
        &mut term,
        "open /sys/procs | get id | to json --raw",
        "[1,2]",
    )?;
    ok(&mut term, "open /sys/procs | describe", "table")?;
    // /sys/history is this session's lines, this one last.
    ok(&mut term, "echo one", "one")?;
    ok(
        &mut term,
        "open /sys/history | get command | to json --raw",
        concat!(
            "[\"open /sys/procs | get id | to json --raw\",",
            "\"open /sys/procs | describe\",\"echo one\",",
            "\"open /sys/history | get command | to json --raw\"]",
        ),
    )?;
    // /sys/info is the record of `sys`.
    ok(
        &mut term,
        "open /sys/info | columns | to json --raw",
        "[\"version\",\"build\",\"uptime\",\"sessions\",\"cols\",\"rows\"]",
    )?;
    ok(&mut term, "open /sys/info | get sessions", "2")?;
    ok(&mut term, "open /sys/info | get cols", "120")?;
    // `cat` gives the same view as JSON text.
    ok(
        &mut term,
        "cat /sys/info | from json | get version",
        "0.1.0",
    )?;
    ok(
        &mut term,
        "cat /sys/procs | from json | get kind | to json --raw",
        "[\"browser\",\"browser\"]",
    )?;
    // The views are files of a folder that `ls`, `cd` and `find` see.
    ok(&mut term, "cd /sys", "")?;
    ok(
        &mut term,
        "[(ls).name (ls).type] | to text",
        "[\"apps.d.ts\", \"audit\", \"history\", \"info\", \"procs\", \"src\"]\n[\"file\", \"file\", \"file\", \"file\", \"file\", \"dir\"]",
    )?;
    ok(&mut term, "(ls info).0.size > 0b", "true")?;
    ok(
        &mut term,
        "[(find | first 7).name] | to text",
        "[\"apps.d.ts\", \"audit\", \"history\", \"info\", \"procs\", \"src\", \"src/drsh\"]",
    )?;
    fails(
        &mut term,
        "open /sys/nope",
        "drsh::shell::not_found",
        "`/sys/nope` does not exist",
    )?;
    // A copy out of /sys is a stored snapshot.
    ok(&mut term, "cp /sys/info ~/info.json", "")?;
    ok(&mut term, "open ~/info.json | get sessions", "2")?;
    ok(&mut term, "cp --recursive /sys ~/snapshot", "")?;
    ok(
        &mut term,
        "[(ls ~/snapshot).name] | to text",
        "[\"~/snapshot/apps.d.ts\", \"~/snapshot/audit\", \"~/snapshot/history\", \"~/snapshot/info\", \"~/snapshot/procs\", \"~/snapshot/src\"]",
    )?;
    ok(
        &mut term,
        "open ~/snapshot/info | from json | get sessions",
        "2",
    )?;
    Ok(())
}

#[test]
fn writes_to_sys_fail_with_a_clear_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "touch a.txt", "")?;
    let error = fails(
        &mut term,
        "\"x\" | save --force /sys/info",
        "drsh::shell::read_only",
        "`/sys/info` is in /sys, which is read-only: its files are live views of the system",
    )?;
    assert!(
        error.contains("help: to keep a copy, save it elsewhere, like `cp /sys/info ~/info.json`"),
        "{error}"
    );
    let read_only = |path: &str| {
        format!("`{path}` is in /sys, which is read-only: its files are live views of the system")
    };
    for (line, path) in [
        ("\"x\" | save /sys/new.txt", "/sys/new.txt"),
        ("\"x\" | save /sys/info", "/sys/info"),
        ("touch /sys/procs", "/sys/procs"),
        ("touch /sys/new.txt", "/sys/new.txt"),
        ("mkdir /sys/notes", "/sys/notes"),
        ("rm /sys/history", "/sys/history"),
        ("rm --recursive /sys", "/sys"),
        ("mv /sys/info ~/info.json", "/sys/info"),
        ("mv a.txt /sys", "/sys/a.txt"),
        ("mv a.txt /sys/b.txt", "/sys/b.txt"),
        ("cp a.txt /sys/info", "/sys/info"),
        ("cp a.txt /sys", "/sys/a.txt"),
        ("mv /sys /home/sys", "/sys"),
    ] {
        fails(&mut term, line, "drsh::shell::read_only", &read_only(path))?;
    }
    // A failed line changes nothing: a.txt is still here, and /sys still
    // holds only its views.
    fails(
        &mut term,
        "touch b.txt | mv a.txt /sys",
        "drsh::shell::read_only",
        &read_only("/sys/a.txt"),
    )?;
    ok(&mut term, "[(ls).name] | to text", "[\"a.txt\"]")?;
    ok(
        &mut term,
        "[(ls /sys).name] | to text",
        "[\"/sys/apps.d.ts\", \"/sys/audit\", \"/sys/history\", \"/sys/info\", \"/sys/procs\", \"/sys/src\"]",
    )?;
    Ok(())
}

#[test]
fn the_top_folders_cannot_be_removed_or_moved() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    for top in ["/home", "/apps", "/config", "/tmp"] {
        fails(
            &mut term,
            &format!("rm --recursive {top}"),
            "drsh::shell::protected",
            &format!("`{top}` is a system folder: it cannot be removed or moved"),
        )?;
        fails(
            &mut term,
            &format!("mv {top} /moved"),
            "drsh::shell::protected",
            &format!("`{top}` is a system folder: it cannot be removed or moved"),
        )?;
    }
    // What is in them can change.
    ok(&mut term, "\"x\" | save /tmp/scratch.txt", "")?;
    ok(&mut term, "rm /tmp/scratch.txt", "")?;
    Ok(())
}

/// An app that doubles its input, as one line of drsh text.
const DOUBLE: &str = "export default command({\\n  name: \\\"double\\\",\\n  description: \\\"Double a number\\\",\\n  params: {},\\n  run(args, input) { return input * 2; },\\n});\\n";

#[test]
fn apps_in_slash_apps_are_on_the_command_path() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir /apps/double", "")?;
    ok(
        &mut term,
        &format!("\"{DOUBLE}\" | save /apps/double/main.ts"),
        "",
    )?;
    ok(&mut term, "21 | double", "42")?;
    ok(
        &mut term,
        "which double | to json --raw",
        "[{\"command\":\"double\",\"path\":\"/apps/double/main.ts\",\"type\":\"app\"}]",
    )?;
    // Another session finds it too.
    let mut other = session(&dream)?;
    ok(
        &mut other,
        "[1 2] | each { |n| $n | double } | to json --raw",
        "[2,4]",
    )?;
    // A folder without a main.ts is not an app.
    ok(&mut term, "mkdir /apps/empty", "")?;
    fails(
        &mut term,
        "empty",
        "drsh::parser::unknown_command",
        "unknown command `empty`",
    )?;
    Ok(())
}

#[test]
fn tmp_is_empty_after_a_restart() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir /tmp/build", "")?;
    ok(&mut term, "\"scratch\" | save /tmp/build/a.txt", "")?;
    ok(&mut term, "\"kept\" | save /home/notes.txt", "")?;
    drop(term);
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    // /tmp is there, and empty, while /home is kept (F3-02).
    ok(&mut term, "[(ls /tmp).name] | to text", "[]")?;
    ok(&mut term, "cat /home/notes.txt", "kept")?;
    ok(
        &mut term,
        "[(ls /).name] | to text",
        "[\"/apps\", \"/config\", \"/home\", \"/sys\", \"/tmp\"]",
    )?;
    Ok(())
}

#[test]
fn help_paths_explains_the_layout_in_five_lines() -> Result<(), Error> {
    let dream = Dream::start()?;
    // Five rows on the default 80-column terminal: no line wraps.
    let mut term = dream.terminal()?;
    term.expect("❯", WAIT)?;
    ok(
        &mut term,
        "help paths",
        concat!(
            "/home    your files. The shell starts here.\n",
            "/apps    your TypeScript apps, as commands: /apps/<name>/main.ts\n",
            "/sys     live views, read-only: procs, history, info. Never stored.\n",
            "/config  the shell and system config: /config/shell.toml\n",
            "/tmp     scratch space, empty at each boot.",
        ),
    )?;
    Ok(())
}
