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

/// The names in the current folder, compact: `got ["a", "b"]`.
const NAMES: &str = "echo got (ls).name";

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
    ok(&mut term, "echo got (ls).0.modified | describe", "string")?;
    ok(&mut term, "(ls).0.modified | describe", "datetime")?;
    // A folder's entries are named below the path as typed.
    ok(
        &mut term,
        "echo got (ls notes).name (ls notes).size",
        "got [\"notes/a.txt\"] [5 B]",
    )?;
    ok(&mut term, "echo got (ls b.txt).name", "got [\"b.txt\"]")?;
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
    ok(&mut term, NAMES, "got [\"w\", \"x\"]")?;
    ok(
        &mut term,
        "echo got (ls x/y).name (ls x/y).type",
        "got [\"x/y/z\"] [\"dir\"]",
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
        "echo got (ls).name (ls).size",
        "got [\"a.txt\", \"b.txt\"] [0 B, 0 B]",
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
    ok(&mut term, NAMES, "got [\"b.txt\"]")?;
    ok(&mut term, "mkdir d", "")?;
    ok(&mut term, "mv b.txt d", "")?;
    ok(&mut term, "cat d/b.txt", "text")?;
    ok(&mut term, "mv d e", "")?;
    ok(&mut term, NAMES, "got [\"e\"]")?;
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
    ok(&mut term, NAMES, "got [\"d\"]")?;
    let error = fails(
        &mut term,
        "rm d",
        "drsh::shell::is_a_folder",
        "`d` is a folder",
    )?;
    assert!(error.contains("help: use `rm --recursive` to remove a folder"));
    ok(&mut term, "rm --recursive d", "")?;
    ok(&mut term, NAMES, "got []")?;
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
        "echo got (find).name",
        "got [\"notes\", \"notes/big.txt\", \"notes/old\", \"notes/old/a.txt\", \"todo.md\"]",
    )?;
    ok(
        &mut term,
        "echo got (find *.txt).name",
        "got [\"notes/big.txt\", \"notes/old/a.txt\"]",
    )?;
    ok(
        &mut term,
        "echo got (find { |it| $it.size > 10b }).name",
        "got [\"notes/big.txt\"]",
    )?;
    ok(
        &mut term,
        "echo got (find { |it| $it.type == dir }).name",
        "got [\"notes\", \"notes/old\"]",
    )?;
    ok(&mut term, "cd notes", "")?;
    ok(&mut term, "echo got (find a*).name", "got [\"old/a.txt\"]")?;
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
    ok(&mut term, "echo got (du d/e).size", "got [3 B]")?;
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
    // `..` above the root stays at the root, which holds only /home.
    ok(
        &mut term,
        "echo got (ls /../../..).name",
        "got [\"/../../../home\"]",
    )?;
    ok(&mut term, "echo got (ls /).name", "got [\"/home\"]")?;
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
    ok(&mut term, NAMES, "got []")?;
    // A waiting line stopped with Ctrl-C changes nothing either.
    term.send("mkdir waited | sleep 10sec\r")?;
    term.expect("sleep 10sec", WAIT)?;
    term.send("\x03")?;
    term.expect("^C", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, NAMES, "got []")?;
    // A waiting line that ends keeps its changes.
    term.send("mkdir kept | sleep 10ms\r")?;
    term.expect("sleep 10ms", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, NAMES, "got [\"kept\"]")?;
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
    ok(&mut term, "echo got (ls one-mib.txt).size", "got [1.0 MB]")?;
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
