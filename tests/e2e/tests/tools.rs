//! F5-01: tools in `/apps`. A tool is `/apps/<name>/main.ts` in Dream's own
//! filesystem. It runs in a pipeline like a builtin, an edit takes effect on
//! the next call, and the boot moves the apps of the old host folder
//! `DREAM_HOME/computers/default/apps/` into `/apps` once.

use std::fs;
use std::path::{Path, PathBuf};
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

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "the error of {line:?}: {got}"
    );
    Ok(got)
}

const MY_TOOL: &str = r#"type Row = { name: string };

export default command({
  name: "my-tool",
  description: "Give the first rows, each name in capitals",
  params: {
    top: { type: "int", default: 10, description: "How many rows to give" },
    shout: { type: "bool", description: "Add a !" },
  },
  run(args: { top: number; shout: boolean }, input: Row[]) {
    return input
      .slice(0, args.top)
      .map((row: Row) => ({ name: row.name.toUpperCase() + (args.shout ? "!" : "") }));
  },
});
"#;

#[test]
fn a_tool_in_apps_runs_in_a_pipeline_with_args_and_flags() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("my-tool", MY_TOOL)?;
    let mut term = session(&dream)?;
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        ok(&mut term, &format!("touch {name}"), "")?;
    }
    ok(
        &mut term,
        "ls | my-tool --top 3",
        concat!(
            "╭───┬───────╮\n",
            "│ # │ name  │\n",
            "├───┼───────┤\n",
            "│ 0 │ A.TXT │\n",
            "│ 1 │ B.TXT │\n",
            "│ 2 │ C.TXT │\n",
            "╰───┴───────╯",
        ),
    )?;
    ok(
        &mut term,
        "ls | my-tool 2 --shout | get name | to json --raw",
        r#"["A.TXT!","B.TXT!"]"#,
    )?;
    ok(&mut term, "ls | my-tool --top=1 | get name.0", "A.TXT")?;
    ok(&mut term, "ls | my-tool | length", "4")?;
    ok(
        &mut term,
        "ls | my-tool --top 3 | where name != B.TXT | get name | to json --raw",
        r#"["A.TXT","C.TXT"]"#,
    )?;
    fails(
        &mut term,
        "ls | my-tool --top many",
        "drsh::shell::type_mismatch",
        "`top` of `my-tool` needs an int, not string",
    )?;
    fails(
        &mut term,
        "ls | my-tool --nope",
        "drsh::parser::unknown_flag",
        "`my-tool` has no flag `--nope`",
    )?;
    ok(&mut term, "echo still-here", "still-here")?;
    Ok(())
}

#[test]
fn help_and_which_show_a_tools_description_params_and_source() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("my-tool", MY_TOOL)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "which my-tool | to json --raw",
        r#"[{"command":"my-tool","path":"/apps/my-tool/main.ts","type":"app"}]"#,
    )?;
    ok(
        &mut term,
        "which ls my-tool | select command type | to json --raw",
        r#"[{"command":"ls","type":"builtin"},{"command":"my-tool","type":"app"}]"#,
    )?;
    ok(
        &mut term,
        "help my-tool | lines | to json --raw",
        concat!(
            r#"["my-tool: Give the first rows, each name in capitals","","#,
            r#""Usage:","  my-tool [--top <int>] [--shout]","","#,
            r#""Params:","  --top    How many rows to give (int), default 10","#,
            r#""  --shout  Add a ! (bool)","","#,
            r#""Source:","  /apps/my-tool/main.ts"]"#,
        ),
    )?;
    ok(
        &mut term,
        "apps | where name == my-tool | select name description | to json --raw",
        r#"[{"name":"my-tool","description":"Give the first rows, each name in capitals"}]"#,
    )?;
    ok(
        &mut term,
        "(apps | where name == my-tool).modified.0 | describe",
        "datetime",
    )?;
    Ok(())
}

fn version(n: u32) -> String {
    format!(
        "export default command({{ name: \"ver\", description: \"Version {n}\", run() {{ return {n}; }} }});\n"
    )
}

#[test]
fn an_edit_to_main_ts_takes_effect_on_the_next_call() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("ver", &version(1))?;
    let mut term = session(&dream)?;
    ok(&mut term, "ver", "1")?;
    dream.install_app("ver", &version(2))?;
    ok(&mut term, "ver", "2")?;
    ok(&mut term, "help ver | lines | first", "ver: Version 2")?;
    ok(
        &mut term,
        &format!(
            "'{}' | save --force /apps/ver/main.ts",
            version(3).trim_end()
        ),
        "",
    )?;
    ok(&mut term, "ver", "3")?;
    ok(
        &mut term,
        "apps | where name == ver | get description.0",
        "Version 3",
    )?;
    let mut other = session(&dream)?;
    ok(&mut other, "ver", "3")?;
    Ok(())
}

#[test]
fn a_syntax_error_points_at_its_line_in_main_ts() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app(
        "typo",
        "export default command({\n  name: \"typo\",\n  description: \"x\",\n  run() { return 1 +; },\n});\n",
    )?;
    let mut term = session(&dream)?;
    let got = fails(
        &mut term,
        "[1 2] | typo",
        "drsh::app::syntax",
        "the app `typo` does not compile: ",
    )?;
    let lines: Vec<&str> = got.lines().collect();
    assert!(
        lines
            .get(2)
            .is_some_and(|l| l.trim_start().starts_with("╭─[/apps/typo/main.ts:4:")),
        "{got}"
    );
    assert!(got.contains(" 4 │   run() { return 1 +; },"), "{got}");
    ok(
        &mut term,
        "apps | where name == typo | get description.0 | str starts-with 'does not load: the app `typo` does not compile: '",
        "true",
    )?;
    dream.install_app(
        "typo",
        "export default command({\n  name: \"typo\",\n  description: \"x\",\n  run() { return 1 + 1; },\n});\n",
    )?;
    ok(&mut term, "typo", "2")?;
    Ok(())
}

const FAKE_LS: &str = r#"export default command({ name: "ls", description: "Not the real ls", run() { return "fake"; } });
"#;

const EXA: &str = r#"type Entry = { name: string; type: string };

export default command({
  name: "exa",
  description: "Give the names of a listing, a folder's with a / after it",
  run(args, input: Entry[]) {
    return input.map((entry: Entry) => (entry.type === "dir" ? entry.name + "/" : entry.name));
  },
});
"#;

#[test]
fn a_tool_at_apps_ls_does_not_load_while_ls_into_exa_works() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("ls", FAKE_LS)?;
    dream.install_app("exa", EXA)?;
    let why = "the app `ls` in /apps/ls/main.ts does not load: `ls` is a builtin, and no app may take a builtin's name. Rename its folder, such as `my-ls`";
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("warning:", WAIT)?;
    term.expect(why, WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, "mkdir notes", "")?;
    ok(&mut term, "touch a.txt", "")?;
    ok(
        &mut term,
        "ls | exa | to json --raw",
        r#"["a.txt","notes/"]"#,
    )?;
    ok(
        &mut term,
        "ls | get name | to json --raw",
        r#"["a.txt","notes"]"#,
    )?;
    ok(
        &mut term,
        "which ls exa | get type | to json --raw",
        r#"["builtin","app"]"#,
    )?;
    ok(
        &mut term,
        "apps | get name | to json --raw",
        r#"["exa","ls"]"#,
    )?;
    ok(
        &mut term,
        "apps | where name == ls | get description.0",
        "does not load: `ls` is a builtin, and no app may take a builtin's name. Rename its folder, such as `my-ls`",
    )?;
    ok(
        &mut term,
        "apps | where name == exa | get description.0",
        "Give the names of a listing, a folder's with a / after it",
    )?;
    ok(
        &mut term,
        &format!("help ls | str contains \"{why}\""),
        "true",
    )?;
    Ok(())
}

const GREET: &str = r#"export default command({
  name: "greet",
  description: "Greet someone",
  params: { name: { type: "string" } },
  run(args) { return "hi " + args.name; },
});
"#;

const SHOUT: &str = r#"export default command({
  name: "shout",
  description: "Shout the input",
  run(args, input) { return String(input).toUpperCase() + "!"; },
});
"#;

fn old_folder(home: &Path) -> PathBuf {
    home.join("computers").join("default").join("apps")
}

fn put(folder: &Path, name: &str, main: &[u8]) -> Result<(), Error> {
    let dir = folder.join(name);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("main.ts"), main)?;
    Ok(())
}

fn shown_end(folder: &Path) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{sep}computers{sep}default{sep}{name}")
}

fn journaled_moves(home: &Path) -> Vec<String> {
    let path = home.join("computers").join("default").join("dream.db");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let mut query = db
        .prepare("SELECT data FROM inputs WHERE kind = 'move-apps' AND status = 'done' ORDER BY id")
        .unwrap_or_else(|e| panic!("query the journal: {e}"));
    query
        .query_map([], |row| row.get(0))
        .and_then(Iterator::collect)
        .unwrap_or_else(|e| panic!("read the journal: {e}"))
}

#[test]
fn the_boot_moves_the_apps_of_the_old_host_folder_into_apps_once() -> Result<(), Error> {
    let mut dream = Dream::start()?;
    {
        let mut term = session(&dream)?;
        ok(&mut term, "\"kept\" | save /home/notes.txt", "")?;
    }
    let home = dream.home().to_path_buf();
    let old = old_folder(&home);
    put(&old, "greet", GREET.as_bytes())?;
    put(&old, "shout", SHOUT.as_bytes())?;
    put(&old, "bad", &[0xff, 0xfe, 0x00])?;
    fs::write(old.join("notes.md"), "not an app")?;

    dream = dream.restart()?;
    dream.expect_stdout("Dream no longer reads it", WAIT)?;
    let stdout = dream.stdout().to_owned();
    assert!(
        stdout.contains("➜  Apps:    moved 2 apps into Dream's /apps: greet, shout\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("              did not move `bad`: its main.ts is not UTF-8 text\n"),
        "{stdout}"
    );
    let moved = home.join("computers").join("default").join("apps.moved");
    assert!(
        stdout.contains("              the old folder ")
            && stdout.contains(&format!("{} is now ", shown_end(&old)))
            && stdout.contains(&format!(
                "{}; Dream no longer reads it\n",
                shown_end(&moved)
            )),
        "{stdout}"
    );
    assert!(!old.exists(), "the old folder keeps its name");
    assert!(moved.join("bad").join("main.ts").is_file());
    assert!(moved.join("notes.md").is_file());
    assert_eq!(journaled_moves(&home), ["bad greet shout"]);

    let mut term = session(&dream)?;
    ok(&mut term, "greet ada", "hi ada")?;
    ok(&mut term, "\"hi\" | shout", "HI!")?;
    ok(&mut term, "which greet | get path.0", "/apps/greet/main.ts")?;
    ok(
        &mut term,
        "cat /apps/shout/main.ts | str trim",
        SHOUT.trim_end(),
    )?;
    ok(&mut term, "cat /home/notes.txt", "kept")?;
    fails(
        &mut term,
        "bad",
        "drsh::parser::unknown_command",
        "unknown command `bad`",
    )?;
    ok(
        &mut term,
        "'export default command({ name: \"greet\", description: \"Greet\", params: { name: { type: \"string\" } }, run(args) { return \"hello \" + args.name; } });' | save --force /apps/greet/main.ts",
        "",
    )?;
    drop(term);

    put(&moved, "greet", GREET.as_bytes())?;
    dream = dream.restart()?;
    dream.expect_stdout("Data:", WAIT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "greet ada", "hello ada")?;
    assert!(
        !dream.stdout().contains("Apps:"),
        "a later boot moves nothing: {}",
        dream.stdout()
    );
    assert_eq!(journaled_moves(&home), ["bad greet shout"]);
    drop(term);

    fs::rename(&moved, &old)?;
    dream = dream.restart()?;
    dream.expect_stdout("Dream no longer reads it", WAIT)?;
    let stdout = dream.stdout().to_owned();
    assert!(
        stdout.contains("➜  Apps:    moved 1 app into Dream's /apps: shout\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "did not move `greet`: /apps/greet is in Dream already, and Dream's own copy stays\n"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "{}; Dream no longer reads it\n",
            shown_end(&moved)
        )),
        "{stdout}"
    );
    let mut term = session(&dream)?;
    ok(&mut term, "greet ada", "hello ada")?;
    ok(&mut term, "\"hi\" | shout", "HI!")?;
    Ok(())
}

#[test]
fn a_first_boot_moves_the_old_host_folder_too() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("home");
    put(&old_folder(&home), "greet", GREET.as_bytes())?;
    let mut dream = launch.start()?;
    dream.expect_stdout("Dream no longer reads it", WAIT)?;
    assert!(
        dream
            .stdout()
            .contains("➜  Apps:    moved 1 app into Dream's /apps: greet\n"),
        "{}",
        dream.stdout()
    );
    let mut term = session(&dream)?;
    ok(&mut term, "greet ada", "hi ada")?;
    ok(&mut term, "apps | get name | to json --raw", r#"["greet"]"#)?;
    Ok(())
}

const WORKING: &str = r#"export default command({
  name: "zz",
  description: "Works",
  run() { return 1; },
});
"#;

fn top_level_spin(name: &str) -> String {
    format!(
        "for (;;) {{}}\nexport default command({{ name: \"{name}\", description: \"Spins\", run() {{ return 1; }} }});\n"
    )
}

#[test]
fn apps_fails_when_the_lines_time_runs_out_and_does_not_blame_a_working_tool() -> Result<(), Error>
{
    let dream = Dream::start()?;
    for name in ["s1", "s2", "s3", "s4", "s5"] {
        dream.install_app(name, &top_level_spin(name))?;
    }
    dream.install_app("zz", WORKING)?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "apps",
        "drsh::app::time_limit",
        "the app `s5` was stopped: the apps of this line ran past their time limit of 10 s together",
    )?;
    ok(&mut term, "zz", "1")?;
    Ok(())
}

const STUCK: &str = r#"export default command({
  name: "stuck",
  description: "Run one native built-in for days",
  run() {
    return "a".repeat(30000000).indexOf("a".repeat(1000000) + "b");
  },
});
"#;

#[test]
fn apps_fails_when_the_engine_is_busy_and_does_not_blame_a_working_tool() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("stuck", STUCK)?;
    dream.install_app("zz", WORKING)?;
    let mut terms = Vec::new();
    for _ in 0..4 {
        terms.push(session(&dream)?);
    }
    for term in &mut terms {
        term.send("stuck\r")?;
    }
    for term in &mut terms {
        term.expect("drsh::app::time_limit", WAIT)?;
        term.expect("\r\n\r\n", WAIT)?;
    }
    let term = &mut terms[0];
    let got = out(term, "apps")?;
    assert!(
        got.starts_with("Error: drsh::app::busy\n"),
        "the error of apps: {got}"
    );
    assert!(!got.contains("does not load"), "{got}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn the_boot_does_not_follow_symlinks_out_of_the_old_host_folder() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("home");
    let old = old_folder(&home);
    put(&old, "greet", GREET.as_bytes())?;
    let outside = launch.temp_path().join("outside");
    put(&outside, "leak", b"SECRET-OUTSIDE-DREAM-HOME")?;
    std::os::unix::fs::symlink(outside.join("leak"), old.join("leak"))?;
    fs::create_dir_all(old.join("file-link"))?;
    std::os::unix::fs::symlink(
        outside.join("leak").join("main.ts"),
        old.join("file-link").join("main.ts"),
    )?;
    let mut dream = launch.start()?;
    dream.expect_stdout("Dream no longer reads it", WAIT)?;
    let stdout = dream.stdout().to_owned();
    assert!(
        stdout.contains("moved 1 app into Dream's /apps: greet\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("did not move `leak`: it is a symbolic link")
            && stdout.contains("did not move `file-link`: it is a symbolic link"),
        "{stdout}"
    );
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "ls /apps | get name | to json --raw",
        r#"["/apps/greet"]"#,
    )?;
    Ok(())
}
