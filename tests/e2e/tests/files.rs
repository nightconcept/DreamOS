//! F2-04: the Files builtins work on Dream's own filesystem (never the
//! host's), return structured values, and fail with clear errors.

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

/// The names in the current folder, compact: `["a", "b"]`.
const NAMES: &str = "[(ls).name] | to text";

#[test]
fn ls_lists_a_folder_as_a_table() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // A fresh computer starts in an empty /home.
    ok(
        &mut term,
        "ls",
        "╭────────────╮\n│ empty list │\n╰────────────╯",
    )?;
    ok(&mut term, "mkdir notes", "")?;
    ok(&mut term, "\"hello\" | save notes/a.txt", "")?;
    ok(&mut term, "touch b.txt", "")?;
    ok(
        &mut term,
        "ls | each { |f| {name: $f.name, type: $f.type, size: $f.size} }",
        concat!(
            "╭───┬───────┬──────┬──────╮\n",
            "│ # │ name  │ type │ size │\n",
            "├───┼───────┼──────┼──────┤\n",
            "│ 0 │ b.txt │ file │  0 B │\n",
            "│ 1 │ notes │ dir  │  0 B │\n",
            "╰───┴───────┴──────┴──────╯",
        ),
    )?;
    // The columns of a row, with a datetime for `modified`.
    ok(
        &mut term,
        "[(ls).0.modified] | to text | describe",
        "string",
    )?;
    ok(&mut term, "(ls).0.modified | describe", "datetime")?;
    // A folder's entries are named below the path as typed.
    ok(
        &mut term,
        "[(ls notes).name (ls notes).size] | to text",
        "[\"notes/a.txt\"]\n[5 B]",
    )?;
    ok(&mut term, "[(ls b.txt).name] | to text", "[\"b.txt\"]")?;
    fails(
        &mut term,
        "ls nope",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    Ok(())
}

#[test]
fn cd_and_pwd_move_through_folders_and_the_prompt_follows() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "pwd", "/home")?;
    ok(&mut term, "mkdir notes/2026", "")?;
    term.send("cd notes\r")?;
    // The prompt's folder segment and the title show the new folder.
    term.expect("\x1b]2;dream — ~/notes\x07", WAIT)?;
    term.expect("~/notes", WAIT)?;
    ok(&mut term, "pwd", "/home/notes")?;
    ok(&mut term, "cd 2026 | pwd", "/home/notes/2026")?;
    ok(&mut term, "cd ../..", "")?;
    ok(&mut term, "pwd", "/home")?;
    ok(&mut term, "cd /", "")?;
    ok(&mut term, "pwd", "/")?;
    ok(&mut term, "cd ~/notes", "")?;
    ok(&mut term, "pwd", "/home/notes")?;
    // With no path, cd goes home.
    ok(&mut term, "cd", "")?;
    ok(&mut term, "pwd", "/home")?;
    ok(&mut term, "touch f.txt", "")?;
    fails(
        &mut term,
        "cd f.txt",
        "drsh::shell::not_a_folder",
        "`f.txt` is not a folder, or a part of it is a file",
    )?;
    fails(
        &mut term,
        "cd nope",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    fails(
        &mut term,
        "pwd extra",
        "drsh::shell::bad_argument",
        "`pwd` takes no arguments",
    )?;
    // A failed cd stays where it was.
    ok(&mut term, "pwd", "/home")?;
    Ok(())
}

#[test]
fn a_deep_folder_is_shortened_in_the_prompt() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir a/b/c/d", "")?;
    ok(&mut term, "cd a/b", "")?;
    term.send("cd c/d\r")?;
    // ~/a/b/c/d has 5 parts: the prompt keeps the last 3 after `…/`.
    term.expect("\x1b]2;dream — …/b/c/d\x07", WAIT)?;
    term.expect("\u{f07c}  …/b/c/d\x1b[0m", WAIT)?;
    ok(&mut term, "pwd", "/home/a/b/c/d")?;
    Ok(())
}

#[test]
fn mkdir_makes_folders_and_their_parents() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir x/y/z w", "")?;
    ok(&mut term, NAMES, "[\"w\", \"x\"]")?;
    ok(
        &mut term,
        "[(ls x/y).name (ls x/y).type] | to text",
        "[\"x/y/z\"]\n[\"dir\"]",
    )?;
    // A folder that exists is fine.
    ok(&mut term, "mkdir x", "")?;
    ok(&mut term, "touch f", "")?;
    fails(
        &mut term,
        "mkdir f",
        "drsh::shell::already_exists",
        "`f` already exists",
    )?;
    fails(
        &mut term,
        "mkdir",
        "drsh::shell::bad_argument",
        "`mkdir` needs at least 1 argument",
    )?;
    Ok(())
}

#[test]
fn touch_makes_empty_files() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "touch a.txt b.txt", "")?;
    ok(
        &mut term,
        "[(ls).name (ls).size] | to text",
        "[\"a.txt\", \"b.txt\"]\n[0 B, 0 B]",
    )?;
    // Touching a file keeps its text.
    ok(&mut term, "\"keep\" | save --force a.txt", "")?;
    ok(&mut term, "touch a.txt", "")?;
    ok(&mut term, "cat a.txt", "keep")?;
    fails(
        &mut term,
        "touch nope/a.txt",
        "drsh::shell::not_found",
        "`nope/a.txt` does not exist",
    )?;
    Ok(())
}

#[test]
fn cp_copies_files_and_folders() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"one\" | save a.txt", "")?;
    ok(&mut term, "cp a.txt b.txt", "")?;
    ok(&mut term, "cat b.txt", "one")?;
    // Into a folder, under the same name.
    ok(&mut term, "mkdir d", "")?;
    ok(&mut term, "cp a.txt d", "")?;
    ok(&mut term, "cat d/a.txt", "one")?;
    // A file replaces a file.
    ok(&mut term, "\"two\" | save c.txt", "")?;
    ok(&mut term, "cp c.txt b.txt", "")?;
    ok(&mut term, "cat b.txt", "two")?;
    // A folder needs --recursive.
    let error = fails(
        &mut term,
        "cp d e",
        "drsh::shell::is_a_folder",
        "`d` is a folder",
    )?;
    assert!(error.contains("help: use `cp --recursive` to copy a folder"));
    ok(&mut term, "cp --recursive d e", "")?;
    ok(&mut term, "cat e/a.txt", "one")?;
    // The copy is its own: changing it leaves the first.
    ok(&mut term, "\"new\" | save --force e/a.txt", "")?;
    ok(&mut term, "cat d/a.txt", "one")?;
    fails(
        &mut term,
        "cp nope x",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    Ok(())
}

#[test]
fn mv_moves_and_renames() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"text\" | save a.txt", "")?;
    ok(&mut term, "mv a.txt b.txt", "")?;
    ok(&mut term, NAMES, "[\"b.txt\"]")?;
    ok(&mut term, "mkdir d", "")?;
    ok(&mut term, "mv b.txt d", "")?;
    ok(&mut term, "cat d/b.txt", "text")?;
    ok(&mut term, "mv d e", "")?;
    ok(&mut term, NAMES, "[\"e\"]")?;
    ok(&mut term, "cat e/b.txt", "text")?;
    fails(
        &mut term,
        "mv e e/inner",
        "drsh::shell::bad_argument",
        "cannot move `e` into itself",
    )?;
    fails(
        &mut term,
        "mv nope x",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    Ok(())
}

#[test]
fn rm_removes_files_and_folders_with_recursive() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "touch a b", "")?;
    ok(&mut term, "mkdir d/inner", "")?;
    ok(&mut term, "rm a b", "")?;
    ok(&mut term, NAMES, "[\"d\"]")?;
    let error = fails(
        &mut term,
        "rm d",
        "drsh::shell::is_a_folder",
        "`d` is a folder",
    )?;
    assert!(error.contains("help: use `rm --recursive` to remove a folder"));
    ok(&mut term, "rm --recursive d", "")?;
    ok(&mut term, NAMES, "[]")?;
    fails(
        &mut term,
        "rm --recursive /home",
        "drsh::shell::protected",
        "`/home` is a system folder: it cannot be removed or moved",
    )?;
    fails(
        &mut term,
        "rm nope",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    Ok(())
}

#[test]
fn open_parses_json_and_toml_and_reads_other_files_as_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        r#"'{"items": [{"n": 1}, {"n": 2.5}], "ok": true, "none": null}' | save data.json"#,
        "",
    )?;
    ok(&mut term, "(open data.json).items.1.n", "2.5")?;
    ok(&mut term, "(open data.json).items | describe", "table")?;
    ok(&mut term, "(open data.json).ok", "true")?;
    ok(
        &mut term,
        "\"name = 'dream'\\nport = 7777\" | save conf.toml",
        "",
    )?;
    ok(&mut term, "(open conf.toml).port + 1", "7778")?;
    ok(&mut term, "(open conf.toml).name", "dream")?;
    ok(&mut term, "\"plain {text}\" | save notes.txt", "")?;
    ok(&mut term, "open notes.txt | describe", "string")?;
    ok(&mut term, "open notes.txt", "plain {text}")?;
    ok(&mut term, "\"{not json\" | save bad.json", "")?;
    let error = fails(
        &mut term,
        "open bad.json",
        "drsh::shell::cannot_parse",
        "`bad.json` is not valid JSON: key must be a string at line 1 column 2",
    )?;
    assert!(error.contains("help: use `cat` to read it as text"));
    Ok(())
}

#[test]
fn save_writes_text_as_it_is_and_values_by_extension() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"hello\" | save a.txt", "")?;
    ok(&mut term, "cat a.txt", "hello")?;
    ok(&mut term, "{name: ada, tags: [x, y]} | save r.json", "")?;
    ok(
        &mut term,
        "cat r.json",
        "{\n  \"name\": \"ada\",\n  \"tags\": [\n    \"x\",\n    \"y\"\n  ]\n}",
    )?;
    ok(&mut term, "{name: ada, n: 3} | save r.toml", "")?;
    ok(&mut term, "cat r.toml", "name = \"ada\"\nn = 3")?;
    // A value saved as JSON reads back the same.
    ok(&mut term, "[{a: 1}, {a: 2}] | save t.json", "")?;
    ok(&mut term, "(open t.json) == [{a: 1}, {a: 2}]", "true")?;
    let error = fails(
        &mut term,
        "\"again\" | save a.txt",
        "drsh::shell::already_exists",
        "`a.txt` already exists",
    )?;
    assert!(error.contains("help: use `save --force` to replace it"));
    ok(&mut term, "\"again\" | save --force a.txt", "")?;
    ok(&mut term, "cat a.txt", "again")?;
    fails(
        &mut term,
        "[1, 2] | save list.txt",
        "drsh::shell::cannot_save",
        "cannot save list: only text can be saved to `list.txt`; name the file .json or .toml to save list",
    )?;
    fails(
        &mut term,
        "[1, 2] | save list.toml",
        "drsh::shell::cannot_save",
        "cannot save list: TOML needs a record at the top, not list",
    )?;
    fails(
        &mut term,
        "save empty.txt",
        "drsh::shell::bad_argument",
        "`save` needs a value as its input, like `\"hi\" | save note.txt`",
    )?;
    Ok(())
}

#[test]
fn cat_gives_raw_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"[1, 2]\" | save a.json", "")?;
    // Raw text, not parsed.
    ok(&mut term, "cat a.json | describe", "string")?;
    ok(&mut term, "\"b\" | save b.txt", "")?;
    ok(&mut term, "cat a.json b.txt", "[1, 2]b")?;
    ok(&mut term, "mkdir d", "")?;
    let error = fails(
        &mut term,
        "cat d",
        "drsh::shell::is_a_folder",
        "`d` is a folder",
    )?;
    assert!(error.contains("help: use `ls` to list a folder"));
    Ok(())
}

#[test]
fn find_walks_below_the_folder_by_pattern_or_condition() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir notes/old", "")?;
    ok(&mut term, "\"a long enough text\" | save notes/big.txt", "")?;
    ok(&mut term, "touch notes/old/a.txt todo.md", "")?;
    ok(
        &mut term,
        "[(find).name] | to text",
        "[\"notes\", \"notes/big.txt\", \"notes/old\", \"notes/old/a.txt\", \"todo.md\"]",
    )?;
    ok(
        &mut term,
        "[(find *.txt).name] | to text",
        "[\"notes/big.txt\", \"notes/old/a.txt\"]",
    )?;
    ok(
        &mut term,
        "[(find { |it| $it.size > 10b }).name] | to text",
        "[\"notes/big.txt\"]",
    )?;
    ok(
        &mut term,
        "[(find { |it| $it.type == dir }).name] | to text",
        "[\"notes\", \"notes/old\"]",
    )?;
    ok(&mut term, "cd notes", "")?;
    ok(&mut term, "[(find a*).name] | to text", "[\"old/a.txt\"]")?;
    fails(
        &mut term,
        "find { |it| $it.size }",
        "drsh::shell::type_mismatch",
        "the block of `find` must give true or false, not filesize",
    )?;
    Ok(())
}

#[test]
fn du_gives_the_size_of_each_path() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir d/e", "")?;
    ok(&mut term, "\"12345\" | save d/a.txt", "")?;
    ok(&mut term, "\"123\" | save d/e/b.txt", "")?;
    ok(&mut term, "\"1\" | save c.txt", "")?;
    ok(
        &mut term,
        "du",
        concat!(
            "╭───┬───────┬──────╮\n",
            "│ # │ path  │ size │\n",
            "├───┼───────┼──────┤\n",
            "│ 0 │ c.txt │  1 B │\n",
            "│ 1 │ d     │  8 B │\n",
            "╰───┴───────┴──────╯",
        ),
    )?;
    ok(&mut term, "[(du d/e).size] | to text", "[3 B]")?;
    fails(
        &mut term,
        "du nope",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    Ok(())
}

#[test]
fn every_session_of_the_computer_shares_the_files() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut one = session(&dream)?;
    let mut two = session(&dream)?;
    ok(&mut one, "\"from one\" | save shared.txt", "")?;
    ok(&mut two, "cat shared.txt", "from one")?;
    // Each session has its own folder.
    ok(&mut two, "mkdir d", "")?;
    ok(&mut two, "cd d", "")?;
    ok(&mut one, "pwd", "/home")?;
    ok(&mut two, "pwd", "/home/d")?;
    Ok(())
}

#[test]
fn paths_stay_inside_dreams_own_filesystem() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // `..` above the root stays at the root, which holds only Dream's
    // layout (F3-01).
    ok(
        &mut term,
        "[(ls /../../..).name] | to text",
        concat!(
            "[\"/../../../apps\", \"/../../../config\", \"/../../../home\", ",
            "\"/../../../sys\", \"/../../../tmp\"]",
        ),
    )?;
    ok(
        &mut term,
        "[(ls /).name] | to text",
        "[\"/apps\", \"/config\", \"/home\", \"/sys\", \"/tmp\"]",
    )?;
    // Host paths do not exist here.
    fails(
        &mut term,
        "cat /etc/passwd",
        "drsh::shell::not_found",
        "`/etc/passwd` does not exist",
    )?;
    for line in [
        r"cat 'C:\Windows\win.ini'",
        "cat 'C:/Windows/win.ini'",
        "cat 'file:///etc/passwd'",
        r"cat '..\..\secret'",
    ] {
        let got = out(&mut term, line)?;
        assert!(
            got.starts_with("Error: drsh::shell::bad_path\n"),
            "{line}: {got}"
        );
        assert!(
            got.contains(
                "is not a Dream path: Dream paths use `/`, and never reach the host's files"
            ),
            "{line}: {got}"
        );
    }
    // Nothing reached the host's disk.
    ok(&mut term, "\"x\" | save in-dream.txt", "")?;
    assert!(!dream.home().join("in-dream.txt").exists());
    Ok(())
}

#[test]
fn a_line_that_fails_changes_no_file() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "mkdir made | cat nope",
        "drsh::shell::not_found",
        "`nope` does not exist",
    )?;
    ok(&mut term, NAMES, "[]")?;
    // A waiting line stopped with Ctrl-C changes nothing either.
    term.send("mkdir waited | sleep 10sec\r")?;
    term.expect("sleep 10sec", WAIT)?;
    term.send("\x03")?;
    term.expect("^C", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, NAMES, "[]")?;
    // A waiting line that ends keeps its changes.
    term.send("mkdir kept | sleep 10ms\r")?;
    term.expect("sleep 10ms", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, NAMES, "[\"kept\"]")?;
    Ok(())
}

#[test]
fn files_and_the_filesystem_have_size_limits() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // 64 KiB of text, doubled to 1 MiB, then one byte more.
    let chunk = "a".repeat(32 * 1024);
    ok(&mut term, &format!("let s = \"{chunk}\""), "")?;
    for _ in 0..5 {
        ok(&mut term, "let s = $s + $s", "")?;
    }
    ok(&mut term, "$s | save one-mib.txt", "")?;
    ok(&mut term, "[(ls one-mib.txt).size] | to text", "[1.0 MB]")?;
    fails(
        &mut term,
        "$s + x | save too-big.txt",
        "drsh::shell::filesystem_limit",
        "the file is too big (the limit is 1 MiB for one file)",
    )?;
    // 16 MiB in all: the 16th copy of 1 MiB (plus names) does not fit.
    for i in 1..15 {
        ok(&mut term, &format!("cp one-mib.txt copy-{i}.txt"), "")?;
    }
    let got = fails(
        &mut term,
        "cp one-mib.txt copy-15.txt",
        "drsh::shell::filesystem_limit",
        "Dream's filesystem is full (the limit is 16 MiB)",
    )?;
    assert!(got.contains("help: remove files you do not need, with `rm`"));
    ok(&mut term, "rm copy-1.txt", "")?;
    ok(&mut term, "cp one-mib.txt copy-15.txt", "")?;
    Ok(())
}

/// The error a waiting line gives when another session changed a path it
/// used before it could commit.
const CHANGED: &str =
    "files changed by another session while this line waited; nothing was saved — run it again";

/// Start a line that waits in `term`, without waiting for it to end.
fn start_waiting(term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("❯\x1b[0m {line}"), WAIT)
}

/// Wait for the waiting line in `term` to end, and give its plain output.
/// When it ends, the shell repaints its `❯` (between `ESC 7` and `ESC 8`),
/// then prints its output and the next prompt's info line.
fn end_of_wait(term: &mut Terminal) -> Result<String, Error> {
    term.expect("\x1b8", WAIT)?;
    let start = term.matched().len();
    term.expect("\x1b[J", WAIT)?;
    let text = plain(&term.matched()[start..]).replace("\r\n", "\n");
    // Drop the info line, the last line that is not blank.
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines.pop();
    Ok(lines.join("\n").trim().to_owned())
}

/// The names in a compact list, like `["a", "b"]`.
fn names(text: &str) -> Vec<String> {
    let list = text.trim_start_matches('[').trim_end_matches(']');
    list.split(", ")
        .filter(|n| !n.is_empty())
        .map(|n| n.trim_matches('"').to_owned())
        .collect()
}

#[test]
fn a_waiting_line_never_overwrites_another_sessions_files() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut b = session(&dream)?;
    // A touches a folder and waits. B saves a file in it meanwhile. A's
    // touch changes only the folder's time, so both are kept.
    ok(&mut a, "mkdir proj", "")?;
    start_waiting(&mut a, "touch proj | sleep 2sec")?;
    ok(&mut b, "\"important work\" | save proj/b-file.txt", "")?;
    ok(
        &mut b,
        "[(ls proj).name] | to text",
        "[\"proj/b-file.txt\"]",
    )?;
    assert_eq!(end_of_wait(&mut a)?, "");
    ok(&mut b, "cat proj/b-file.txt", "important work")?;
    ok(&mut a, "cat proj/b-file.txt", "important work")?;
    Ok(())
}

#[test]
fn a_waiting_line_fails_cleanly_when_its_files_changed() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut b = session(&dream)?;
    ok(&mut a, "\"note\" | save note.txt", "")?;
    ok(&mut a, "mkdir d", "")?;
    // A moves the note into d and waits. B replaces d with a file.
    start_waiting(&mut a, "mv note.txt d | sleep 2sec")?;
    ok(&mut b, "rm --recursive d", "")?;
    ok(&mut b, "\"f\" | save d", "")?;
    let got = end_of_wait(&mut a)?;
    assert!(
        got.starts_with(&format!("Error: drsh::shell::files_changed\n  × {CHANGED}")),
        "{got}"
    );
    // Nothing is lost: A's line changed nothing, and B's file stays.
    ok(&mut a, "cat note.txt", "note")?;
    ok(&mut a, "cat d", "f")?;
    ok(&mut a, NAMES, "[\"d\", \"note.txt\"]")?;
    Ok(())
}

/// `"f0 f1 … f<n>"`: the names of `n + 1` files.
fn many(n: usize) -> String {
    (0..=n)
        .map(|i| format!("f{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_waiting_line_with_many_paths_commits_when_nothing_else_did() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    // More paths than a line tracks one by one: it still commits alone.
    start_waiting(&mut a, &format!("touch {} | sleep 1sec", many(200)))?;
    assert_eq!(end_of_wait(&mut a)?, "");
    ok(&mut a, "echo (ls).name.0", "f0")?;
    ok(&mut a, "echo (ls).name.200", "f99")?;
    start_waiting(&mut a, &format!("rm {} | sleep 1sec", many(200)))?;
    assert_eq!(end_of_wait(&mut a)?, "");
    ok(&mut a, NAMES, "[]")?;
    // Past the tracked paths too.
    start_waiting(&mut a, &format!("touch {} | sleep 1sec", many(300)))?;
    assert_eq!(end_of_wait(&mut a)?, "");
    ok(&mut a, "echo (ls).name.300", "f99")?;
    Ok(())
}

#[test]
fn a_waiting_line_with_many_paths_fails_on_any_other_commit() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut b = session(&dream)?;
    ok(&mut b, "mkdir elsewhere", "")?;
    // Over 256 paths: tracked as the whole filesystem.
    start_waiting(&mut a, &format!("touch {} | sleep 2sec", many(300)))?;
    // B commits to a path that A never used.
    ok(&mut b, "\"x\" | save elsewhere/x.txt", "")?;
    let got = end_of_wait(&mut a)?;
    assert!(
        got.starts_with(&format!("Error: drsh::shell::files_changed\n  × {CHANGED}")),
        "{got}"
    );
    // Nothing of A was saved, and B's file stays.
    ok(&mut a, NAMES, "[\"elsewhere\"]")?;
    ok(&mut a, "cat elsewhere/x.txt", "x")?;
    Ok(())
}

#[test]
fn a_line_that_changes_many_paths_conflicts_only_with_lines_in_its_folder() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut c = session(&dream)?;
    let mut d = session(&dream)?;
    ok(&mut a, "mkdir q", "")?;
    // C waits on a file outside q; D waits on a file in q.
    start_waiting(&mut c, "\"c\" | save c.txt | sleep 2sec")?;
    start_waiting(&mut d, "\"d\" | save q/d.txt | sleep 2sec")?;
    // A changes 301 paths in q in one line, touching and then saving each:
    // it is logged as a change of q, not of the whole filesystem.
    let paths: Vec<String> = (0..=300).map(|i| format!("q/f{i}")).collect();
    ok(&mut a, &format!("touch {}", paths.join(" ")), "")?;
    assert_eq!(end_of_wait(&mut c)?, "");
    let got = end_of_wait(&mut d)?;
    assert!(
        got.starts_with(&format!("Error: drsh::shell::files_changed\n  × {CHANGED}")),
        "{got}"
    );
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "ls q | length", "301")?;
    ok(&mut term, "cat c.txt", "c")?;
    ok(&mut term, NAMES, "[\"c.txt\", \"q\"]")?;
    Ok(())
}

#[test]
fn racing_copies_moves_and_removes_of_two_sessions_never_tear() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut b = session(&dream)?;
    ok(&mut a, "mkdir src", "")?;
    ok(&mut a, "\"in src\" | save src/f.txt", "")?;
    ok(&mut a, "\"x\" | save x.txt", "")?;
    ok(&mut a, "\"old\" | save g.txt", "")?;
    // Each pair overlaps: B's change wins, and A's line fails whole.
    for (a_line, b_line) in [
        ("cp --recursive src dst | sleep 1sec", "rm --recursive src"),
        ("mv x.txt y.txt | sleep 1sec", "mv x.txt z.txt"),
        ("rm g.txt | sleep 1sec", "\"new\" | save --force g.txt"),
    ] {
        start_waiting(&mut a, a_line)?;
        ok(&mut b, b_line, "")?;
        let got = end_of_wait(&mut a)?;
        assert!(got.contains(CHANGED), "{a_line}: {got}");
    }
    ok(&mut a, NAMES, "[\"g.txt\", \"z.txt\"]")?;
    ok(&mut a, "cat g.txt", "new")?;
    // Lines that use other paths both commit.
    start_waiting(&mut a, "\"a\" | save a.txt | sleep 1sec")?;
    ok(&mut b, "\"b\" | save b.txt", "")?;
    assert_eq!(end_of_wait(&mut a)?, "");
    ok(&mut a, "cat a.txt b.txt", "ab")?;
    // A burst: both sessions send all their lines at once, on the same
    // paths, while a third session waits on a copy of `d`. Every folder
    // ends whole, the waiting copy commits, and all stay responsive.
    ok(&mut a, "mkdir d", "")?;
    ok(&mut a, "\"f\" | save d/f.txt", "")?;
    let mut c = session(&dream)?;
    start_waiting(&mut c, "cp --recursive d w | sleep 1sec")?;
    for i in 0..15 {
        a.send(&format!("cp --recursive d c{i}\r"))?;
        b.send(&format!("mv c{i} m{i}\r"))?;
        a.send(&format!("rm --recursive m{i}\r"))?;
        b.send(&format!("cp --recursive d c{i}\r"))?;
    }
    assert_eq!(end_of_wait(&mut c)?, "");
    ok(&mut a, "echo done", "done")?;
    ok(&mut b, "echo done", "done")?;
    // Every folder, at any depth, holds exactly its one f.txt.
    let dirs = names(&out(
        &mut a,
        "[(find { |it| $it.type == \"dir\" }).name] | to text",
    )?);
    let files = names(&out(&mut a, "[(find f.txt).name] | to text")?);
    let mut whole: Vec<String> = dirs.iter().map(|d| format!("{d}/f.txt")).collect();
    whole.sort();
    let mut files = files;
    files.sort();
    assert_eq!(files, whole, "each folder has its f.txt");
    assert!(dirs.contains(&"d".to_owned()), "{dirs:?}");
    assert!(dirs.contains(&"w".to_owned()), "{dirs:?}");
    Ok(())
}

#[test]
fn kill_drops_the_changes_of_a_waiting_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut one = session(&dream)?;
    let mut two = session(&dream)?;
    start_waiting(&mut one, "\"pending\" | save p.txt | sleep 1sec")?;
    ok(&mut two, "kill 1", "")?;
    one.expect("Session ended: killed by session 2.", WAIT)?;
    // Well past the end of the wait, nothing was saved.
    start_waiting(&mut two, "sleep 2sec")?;
    assert_eq!(end_of_wait(&mut two)?, "");
    ok(&mut two, NAMES, "[]")?;
    Ok(())
}

/// Make `one.txt` of exactly 1 MiB in `term`'s folder.
fn one_mib(term: &mut Terminal) -> Result<(), Error> {
    let chunk = "a".repeat(32 * 1024);
    ok(term, &format!("let s = \"{chunk}\""), "")?;
    for _ in 0..5 {
        ok(term, "let s = $s + $s", "")?;
    }
    ok(term, "$s | save one.txt", "")
}

#[test]
fn du_and_a_big_recursive_copy_work_on_a_full_filesystem() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    one_mib(&mut term)?;
    ok(&mut term, "mkdir big", "")?;
    for i in 1..=14 {
        ok(&mut term, &format!("cp one.txt big/c{i:02}"), "")?;
    }
    // And half a MiB: 15.5 MiB of the 16, more bytes than the line's work
    // limit would allow to read. `du` reads only sizes, so it works.
    ok(
        &mut term,
        &format!("let h = \"{}\"", "b".repeat(32 * 1024)),
        "",
    )?;
    for _ in 0..4 {
        ok(&mut term, "let h = $h + $h", "")?;
    }
    ok(&mut term, "$h | save half.txt", "")?;
    ok(&mut term, "du / | get path | to text", "/")?;
    ok(&mut term, "du /home | get size | to text", "16.3 MB")?;
    // Too big to copy: the filesystem limit says so, not the work limit.
    fails(
        &mut term,
        "cp --recursive big big2",
        "drsh::shell::filesystem_limit",
        "Dream's filesystem is full (the limit is 16 MiB)",
    )?;
    // A copy of 7 MiB fits, and is inside the work limit.
    let extra: Vec<String> = (8..=14).map(|i| format!("big/c{i:02}")).collect();
    ok(
        &mut term,
        &format!("rm one.txt half.txt {}", extra.join(" ")),
        "",
    )?;
    ok(&mut term, "cp --recursive big big2", "")?;
    ok(&mut term, "ls big2 | length", "7")?;
    ok(&mut term, "du / | get path | to text", "/")?;
    Ok(())
}

#[test]
fn a_waiting_line_checks_the_limits_again_when_it_commits() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut a = session(&dream)?;
    let mut b = session(&dream)?;
    one_mib(&mut a)?;
    // A makes 7 copies of 1 MiB and waits. They fit now.
    let copies: Vec<String> = (1..=7).map(|i| format!("cp one.txt a{i}")).collect();
    start_waiting(&mut a, &format!("{} | sleep 2sec", copies.join(" | ")))?;
    // B makes 9 meanwhile, in one line: it holds the filesystem from its
    // first copy to its commit, so A's commit, which needs the filesystem
    // too, comes after it however slow the machine is. (Nine lines would
    // race A's 2 s wait, one commit each.) A's 7 would now pass 16 MiB.
    let copies: Vec<String> = (1..=9).map(|i| format!("cp one.txt b{i}")).collect();
    ok(&mut b, &copies.join(" | "), "")?;
    let got = end_of_wait(&mut a)?;
    assert!(
        got.starts_with(
            "Error: drsh::shell::filesystem_limit\n  × Dream's filesystem is full (the limit is 16 MiB); nothing was saved"
        ),
        "{got}"
    );
    // Only B's copies are there.
    ok(
        &mut a,
        "[(ls).name] | to text",
        concat!(
            "[\"b1\", \"b2\", \"b3\", \"b4\", \"b5\", \"b6\", \"b7\", ",
            "\"b8\", \"b9\", \"one.txt\"]"
        ),
    )?;
    Ok(())
}

#[test]
fn touch_on_a_big_folder_copies_nothing() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    one_mib(&mut term)?;
    ok(&mut term, "mkdir big", "")?;
    for i in 1..=4 {
        ok(&mut term, &format!("cp one.txt big/f{i}"), "")?;
    }
    // 300 touches of a 4 MiB folder in one line: only the time changes.
    let started = dream_e2e::Stopwatch::start();
    ok(&mut term, &format!("touch{}", " big".repeat(300)), "")?;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
    ok(
        &mut term,
        "[(ls big).name] | to text",
        "[\"big/f1\", \"big/f2\", \"big/f3\", \"big/f4\"]",
    )?;
    // The root can be touched too: only its time changes.
    ok(&mut term, "touch /", "")?;
    Ok(())
}

#[test]
fn the_path_limit_holds_for_the_absolute_path() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // 16 folders of 252-byte names: /home/… is 4,053 bytes.
    let name = "n".repeat(252);
    let deep = vec![name.as_str(); 16].join("/");
    ok(&mut term, &format!("mkdir {deep}"), "")?;
    ok(&mut term, &format!("cd {deep}"), "")?;
    ok(&mut term, "\"fits\" | save x.txt", "")?;
    // One more such name passes 4,096 bytes, though it is short as typed.
    for line in [format!("mkdir {name}"), format!("\"deep\" | save {name}")] {
        fails(
            &mut term,
            &line,
            "drsh::shell::bad_path",
            "the path is too long (the limit is 4096 bytes)",
        )?;
    }
    Ok(())
}

#[test]
fn copy_and_move_to_the_same_path_or_into_itself_say_so() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"keep\" | save a.txt", "")?;
    for (line, to) in [
        ("mv a.txt a.txt", "a.txt"),
        ("cp a.txt a.txt", "a.txt"),
        ("mv a.txt .", "./a.txt"),
        ("cp a.txt /home", "/home/a.txt"),
    ] {
        fails(
            &mut term,
            line,
            "drsh::shell::bad_argument",
            &format!("`a.txt` and `{to}` are the same path"),
        )?;
    }
    ok(&mut term, "cat a.txt", "keep")?;
    fails(
        &mut term,
        "cp --recursive /home /home/r",
        "drsh::shell::bad_argument",
        "cannot copy `/home` into itself",
    )?;
    fails(
        &mut term,
        "cp --recursive / /home/r",
        "drsh::shell::bad_argument",
        "cannot copy `/` into itself",
    )?;
    fails(
        &mut term,
        "mv /home /moved",
        "drsh::shell::protected",
        "`/home` is a system folder: it cannot be removed or moved",
    )?;
    ok(&mut term, NAMES, "[\"a.txt\"]")?;
    Ok(())
}
