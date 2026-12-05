//! F2-04: the System builtins return structured values, and `help <cmd>`
//! shows each builtin's help text, which lives in Rust.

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

/// Every builtin, with its usage line.
const BUILTINS: [(&str, &str); 65] = [
    ("ls", "ls [path]"),
    ("cd", "cd [path]"),
    ("pwd", "pwd"),
    ("mkdir", "mkdir <path>..."),
    ("touch", "touch <path>..."),
    ("cp", "cp [--recursive] <from> <to>"),
    ("mv", "mv <from> <to>"),
    ("rm", "rm [--recursive] <path>..."),
    ("open", "open <path>"),
    ("save", "<value> | save [--force] <path>"),
    ("cat", "cat <path>..."),
    ("find", "find [pattern | { |it| condition }]"),
    ("du", "du [path]..."),
    ("where", "<list> | where <condition>"),
    ("each", "<list> | each [--keep-empty] { |it| … }"),
    ("select", "<table> | select <column>..."),
    ("reject", "<table> | reject <column>..."),
    ("get", "<value> | get <path>"),
    ("sort-by", "<table> | sort-by [--reverse] [column]..."),
    ("first", "<list> | first [n]"),
    ("last", "<list> | last [n]"),
    ("skip", "<list> | skip [n]"),
    ("length", "<list> | length"),
    ("reverse", "<list> | reverse"),
    ("uniq", "<list> | uniq"),
    ("group-by", "<table> | group-by [column]"),
    ("flatten", "<value> | flatten"),
    ("columns", "<table> | columns"),
    ("insert", "<table> | insert <column> <value | { |row| … }>"),
    ("update", "<table> | update <column> <value | { |row| … }>"),
    ("echo", "echo [value]..."),
    ("lines", "<string> | lines"),
    ("split row", "<string> | split row <separator>"),
    ("split chars", "<string> | split chars"),
    ("split words", "<string> | split words"),
    ("str upcase", "<string> | str upcase"),
    ("str downcase", "<string> | str downcase"),
    (
        "str contains",
        "<string> | str contains [--ignore-case] <substring>",
    ),
    ("str trim", "<string> | str trim"),
    (
        "str replace",
        "<string> | str replace [--all] <find> <replace>",
    ),
    ("str length", "<string> | str length"),
    ("str starts-with", "<string> | str starts-with <prefix>"),
    ("str ends-with", "<string> | str ends-with <suffix>"),
    ("grep", "<string | list> | grep [--ignore-case] <text>"),
    ("wrap", "<value> | wrap <column>"),
    ("to json", "<value> | to json [--raw]"),
    ("from json", "<string> | from json"),
    ("to toml", "<record> | to toml"),
    ("from toml", "<string> | from toml"),
    ("to text", "<value> | to text"),
    ("table", "<value> | table"),
    ("math sum", "<list> | math sum"),
    ("math avg", "<list> | math avg"),
    ("math min", "<list> | math min"),
    ("math max", "<list> | math max"),
    ("help", "help [command]"),
    ("history", "history"),
    ("clear", "clear"),
    ("ps", "ps"),
    ("kill", "kill <id>"),
    ("which", "which <command>..."),
    ("date now", "date now"),
    ("sys", "sys"),
    ("version", "version"),
    ("describe", "<value> | describe"),
];

#[test]
fn help_lists_the_commands_by_family() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let got = out(&mut term, "help")?;
    let rows: Vec<&str> = got.lines().collect();
    assert_eq!(
        rows[1],
        "│  # │      name       │ family  │                            description                            │"
    );
    for row in [
        "│  0 │ ls              │ files   │ List the files and folders in a folder, as a table                │",
        "│ 12 │ du              │ files   │ Give the size of each path, with everything in it                 │",
        "│ 13 │ where           │ filters │ Keep the rows for which a condition is true                       │",
        "│ 29 │ update          │ filters │ Change a column, to a value or a block's value for each row       │",
        "│ 30 │ echo            │ text    │ Give its argument, or a list of its arguments                     │",
        "│ 41 │ str starts-with │ text    │ Tell if text starts with a prefix                                 │",
        "│ 45 │ to json         │ formats │ Give a value as JSON text                                         │",
        "│ 50 │ table           │ formats │ Draw a value as a table, as text                                  │",
        "│ 51 │ math sum        │ math    │ Add the numbers, filesizes or durations of a list                 │",
        "│ 54 │ math max        │ math    │ Give the largest value of a list                                  │",
        "│ 55 │ help            │ system  │ List the commands, or show the help of one                        │",
        "│ 61 │ date now        │ system  │ Give the current date and time                                    │",
    ] {
        assert!(rows.contains(&row), "{row} in\n{got}");
    }
    // A table value: its columns and one row for each builtin.
    ok(
        &mut term,
        "[(help).0] | to text",
        "{name: \"ls\", family: \"files\", description: \"List the files and folders in a folder, as a table\"}",
    )?;
    for (name, _) in BUILTINS {
        let line = format!("(help | where name == \"{name}\").0.name");
        ok(&mut term, &line, name)?;
    }
    Ok(())
}

#[test]
fn help_shows_the_help_text_of_each_builtin() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("help cp\r")?;
    term.expect(
        concat!(
            "cp: Copy a file or a folder (into a folder, if <to> is one)\r\n",
            "\r\n",
            "Usage:\r\n",
            "  cp [--recursive] <from> <to>\r\n",
            "\r\n",
            "Flags:\r\n",
            "  --recursive  copy a folder and everything in it\r\n",
            "\r\n",
            "Example:\r\n",
            "  cp todo.txt notes\r\n",
            "    copy todo.txt into the folder notes\r\n",
        ),
        WAIT,
    )?;
    term.expect("❯", WAIT)?;
    // Every builtin has help text: a description, its usage and an example.
    for (name, usage) in BUILTINS {
        term.send(&format!("help {name}\r"))?;
        term.expect(&format!("\r\n{name}: "), WAIT)?;
        term.expect(&format!("\r\nUsage:\r\n  {usage}\r\n"), WAIT)?;
        term.expect("\r\nExample:\r\n  ", WAIT)?;
        term.expect("❯", WAIT)?;
    }
    term.send("help save\r")?;
    term.expect("\r\nInput:\r\n  the value to save\r\n", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, "help ls | describe", "string")?;
    let got = fails(
        &mut term,
        "help nope",
        "drsh::parser::unknown_command",
        "`nope` is not a command",
    )?;
    assert!(got.contains("help: run `help` to see the commands"));
    let got = fails(
        &mut term,
        "help lss",
        "drsh::parser::unknown_command",
        "`lss` is not a command",
    )?;
    assert!(got.contains("╰── did you mean `ls`?"));
    Ok(())
}

#[test]
fn history_gives_the_sessions_lines_as_a_table() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "echo a", "a")?;
    ok(&mut term, "echo b", "b")?;
    ok(
        &mut term,
        "history",
        concat!(
            "╭───┬─────────╮\n",
            "│ # │ command │\n",
            "├───┼─────────┤\n",
            "│ 0 │ echo a  │\n",
            "│ 1 │ echo b  │\n",
            "│ 2 │ history │\n",
            "╰───┴─────────╯",
        ),
    )?;
    ok(&mut term, "(history).command.1", "echo b")?;
    // Another session starts with the shared history of all sessions, as
    // in Nushell, then adds its own lines.
    let mut other = session(&dream)?;
    ok(
        &mut other,
        "[(history).command] | to text",
        "[\"echo a\", \"echo b\", \"history\", \"(history).command.1\", \"[(history).command] | to text\"]",
    )?;
    fails(
        &mut term,
        "history 3",
        "drsh::shell::bad_argument",
        "`history` takes no arguments",
    )?;
    Ok(())
}

#[test]
fn clear_clears_the_screen() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "echo before", "before")?;
    term.send("clear\r")?;
    // Clear the screen and the scrollback, then the prompt at the top.
    term.expect("\x1b[H\x1b[2J\x1b[3J", WAIT)?;
    term.expect("❯", WAIT)?;
    assert!(!plain(term.unmatched()).contains("before"));
    fails(
        &mut term,
        "clear all",
        "drsh::shell::bad_argument",
        "`clear` takes no arguments",
    )?;
    Ok(())
}

#[test]
fn ps_lists_the_open_sessions() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut one = session(&dream)?;
    let _two = session(&dream)?;
    let got = out(&mut one, "ps")?;
    let rows: Vec<&str> = got.lines().collect();
    assert_eq!(
        rows[1], "│ # │ id │  kind   │          started          │ idle │",
        "{got}"
    );
    assert_eq!(rows.len(), 6, "a header and two sessions: {got}");
    ok(
        &mut one,
        "[(ps).id (ps).kind] | to text",
        "[1, 2]\n[\"browser\", \"browser\"]",
    )?;
    ok(&mut one, "(ps).0.started | describe", "datetime")?;
    ok(&mut one, "(ps).0.idle | describe", "duration")?;
    fails(
        &mut one,
        "ps all",
        "drsh::shell::bad_argument",
        "`ps` takes no arguments",
    )?;
    Ok(())
}

#[test]
fn a_killed_session_does_not_run_the_keys_it_had_queued() -> Result<(), Error> {
    let dream = Dream::start()?;
    let app = dream.home().join("computers/default/apps/spin");
    std::fs::create_dir_all(&app)?;
    std::fs::write(
        app.join("main.ts"),
        "export default command({ name: \"spin\", description: \"Loop\", run() { for (;;) {} } });\n",
    )?;
    let mut one = session(&dream)?;
    let mut two = session(&dream)?;
    // Session 2 spends 2 s in `spin`; its next line waits in the queue.
    two.send("spin\r")?;
    two.send("echo typed-ahead\r")?;
    // Session 1 waits 0.5 s of the 2 s, then kills session 2.
    one.send("sleep 500ms\r")?;
    one.expect("\x1b8", WAIT)?; // the line ended: its `❯` was repainted
    ok(&mut one, "kill 2", "")?;
    two.expect("Session ended: killed by session 1.", WAIT)?;
    assert!(
        !two.matched().contains("typed-ahead"),
        "the killed session ran its queued line:\n{:?}",
        two.matched()
    );
    Ok(())
}

#[test]
fn kill_ends_another_session_but_not_your_own() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut one = session(&dream)?;
    let mut two = session(&dream)?;
    ok(&mut one, "kill 2", "")?;
    two.expect("Session ended: killed by session 1.", WAIT)?;
    // The killed session leaves the list.
    let mut ids = String::new();
    for _ in 0..50 {
        ids = out(&mut one, "[(ps).id] | to text")?;
        if ids == "[1]" {
            break;
        }
    }
    assert_eq!(ids, "[1]");
    let got = fails(
        &mut one,
        "kill 1",
        "drsh::shell::bad_argument",
        "session 1 is your own session; you cannot kill it",
    )?;
    assert!(got.contains("help: close the tab to end this session"));
    let got = fails(
        &mut one,
        "kill 2",
        "drsh::shell::process_not_found",
        "there is no process 2",
    )?;
    assert!(got.contains("help: run `ps` to see the processes"));
    fails(
        &mut one,
        "kill two",
        "drsh::shell::type_mismatch",
        "`kill` needs a process id, like `kill 2`, not string",
    )?;
    fails(
        &mut one,
        "kill -1",
        "drsh::shell::bad_argument",
        "`-1` is not a process id: a process id is a positive int",
    )?;
    Ok(())
}

#[test]
fn which_tells_where_a_command_comes_from() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "which ls date",
        concat!(
            "╭───┬─────────┬──────┬─────────╮\n",
            "│ # │ command │ path │  type   │\n",
            "├───┼─────────┼──────┼─────────┤\n",
            "│ 0 │ ls      │      │ builtin │\n",
            "│ 1 │ date    │      │ builtin │\n",
            "╰───┴─────────┴──────┴─────────╯",
        ),
    )?;
    fails(
        &mut term,
        "which nope",
        "drsh::parser::unknown_command",
        "`nope` is not a command",
    )?;
    Ok(())
}

#[test]
fn date_now_gives_the_recorded_clock() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "date now | describe", "datetime")?;
    let got = out(&mut term, "date now")?;
    // Like 2026-12-04T20:14:05-08:00.
    let shape: String = got
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert!(
        ["0000-00-00T00:00:00+00:00", "0000-00-00T00:00:00-00:00"].contains(&shape.as_str()),
        "{got}"
    );
    ok(&mut term, "(date now) > (date now)", "false")?;
    fails(
        &mut term,
        "date",
        "drsh::parser::missing_value",
        "`date` needs a subcommand: `date now`",
    )?;
    fails(
        &mut term,
        "date later",
        "drsh::parser::unknown_command",
        "`date` has no subcommand `later`",
    )?;
    Ok(())
}

#[test]
fn sys_gives_a_record_about_the_computer() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "sys | describe", "record")?;
    ok(&mut term, "(sys).version", "0.1.0")?;
    ok(&mut term, "(sys).uptime | describe", "duration")?;
    ok(&mut term, "(sys).sessions", "1")?;
    ok(&mut term, "[(sys).cols (sys).rows] | to text", "120\n40")?;
    let _other = session(&dream)?;
    ok(&mut term, "(sys).sessions", "2")?;
    term.resize(100, 30)?;
    ok(&mut term, "[(sys).cols (sys).rows] | to text", "100\n30")?;
    let got = out(&mut term, "sys")?;
    assert!(got.starts_with("╭──────────┬"), "{got}");
    assert!(got.contains("│ version  │ 0.1.0 "), "{got}");
    fails(
        &mut term,
        "sys info",
        "drsh::shell::bad_argument",
        "`sys` takes no arguments",
    )?;
    Ok(())
}

#[test]
fn version_matches_the_greeting() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let greeting = plain(term.matched());
    let version = out(&mut term, "version")?;
    assert!(version.starts_with("0.1.0"), "{version}");
    assert!(
        greeting.contains(&format!("DreamOS {version}\r\n")),
        "{version} in {greeting}"
    );
    fails(
        &mut term,
        "version 2",
        "drsh::shell::bad_argument",
        "`version` takes no arguments",
    )?;
    Ok(())
}

#[test]
fn describe_gives_the_type_of_its_input() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    for (value, kind) in [
        ("1", "int"),
        ("1.5", "float"),
        ("\"x\"", "string"),
        ("true", "bool"),
        ("1kb", "filesize"),
        ("5sec", "duration"),
        ("[1, 2]", "list"),
        ("{a: 1}", "record"),
        ("[{a: 1}]", "table"),
    ] {
        ok(&mut term, &format!("{value} | describe"), kind)?;
    }
    ok(&mut term, "describe", "nothing")?;
    fails(
        &mut term,
        "describe 1",
        "drsh::shell::bad_argument",
        "`describe` takes no arguments",
    )?;
    Ok(())
}

/// What a socket gets when 64 sessions are open.
const FULL: &str = "Session refused: Dream already has 64 sessions open, the most it allows. Close a tab, or end a session with `kill <id>` (see `ps`), then reload this page.";

#[test]
fn a_65th_session_is_refused_with_a_clear_message() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut open = Vec::new();
    for _ in 0..64 {
        open.push(session(&dream)?);
    }
    ok(&mut open[0], "ps | length", "64")?;
    // One more: the message, then a close with 1013 ("try again later"),
    // and no session key.
    let mut refused = dream.terminal_sized(120, 40)?;
    assert_eq!(refused.close_code(WAIT)?, Some(1013));
    assert_eq!(plain(refused.screen()), format!("{FULL}\r\n"));
    assert!(refused.controls().is_empty(), "{:?}", refused.controls());
    // The open sessions work on.
    ok(&mut open[63], "echo still", "still")?;
    // Once one ends, a new session opens.
    ok(&mut open[0], "kill 64", "")?;
    open[63].expect("Session ended: killed by session 1.", WAIT)?;
    let deadline = std::time::Instant::now() + WAIT;
    let mut again = loop {
        let mut term = dream.terminal_sized(120, 40)?;
        if term.expect("❯", Duration::from_secs(2)).is_ok() {
            break term;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no session after a kill"
        );
    };
    ok(&mut again, "ps | length", "64")?;
    Ok(())
}
