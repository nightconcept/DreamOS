//! F9-03: syscalls for apps. A TypeScript app calls the DreamKernel
//! through `sys`, checked against the capabilities it declares, limited and
//! audited; it declares the syscall ABI it needs; and the shell's own
//! source can be read inside Dream, read-only (decision 0009).

use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain, wait_until};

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

const NOTES: &str = r#"export default command({
  name: "notes",
  description: "Write a note and list the notes, through sys",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  params: { text: { type: "string" } },
  run(args: { text: string }) {
    if (sys.fs.list("~").every((e) => e.name !== "notes")) sys.fs.mkdir("~/notes");
    const count = sys.fs.list("~/notes").length;
    sys.fs.write(`~/notes/${count + 1}.txt`, args.text);
    return sys.fs.list("~/notes").map((e) => `${e.name} ${e.type} ${sys.fs.read(`~/notes/${e.name}`)}`);
  },
});
"#;

#[test]
fn an_app_lists_and_writes_files_through_sys() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("notes", NOTES)?;
    let mut term = session(&dream)?;
    ok(&mut term, "notes first | to text", "1.txt file first")?;
    ok(
        &mut term,
        "notes second | to text",
        "1.txt file first\n2.txt file second",
    )?;
    ok(&mut term, "open ~/notes/2.txt", "second")?;
    ok(
        &mut term,
        "open /sys/audit | where app == notes | get call | uniq | to text",
        "fs.list\nfs.mkdir\nfs.write\nfs.read",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == notes | get result | uniq | to text",
        "ok",
    )?;
    ok(
        &mut term,
        "help notes | str contains \"ABI 1.1, capabilities: fs.read, fs.write\"",
        "true",
    )?;
    still_works(&mut term)
}

const SNOOP: &str = r#"export default command({
  name: "snoop",
  description: "Read a file it did not ask to read",
  abi: "1.1",
  caps: ["clock"],
  run() {
    return sys.fs.read("~/secret.txt");
  },
});
"#;

const CATCHER: &str = r#"export default command({
  name: "catcher",
  description: "Catch a denied call and say its code",
  abi: "1.1",
  caps: [],
  run() {
    try {
      sys.fs.write("~/x.txt", "x");
      return "written";
    } catch (e) {
      return `${e instanceof SysError} ${e.code}`;
    }
  },
});
"#;

#[test]
fn an_app_is_denied_a_capability_it_did_not_declare() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("snoop", SNOOP)?;
    dream.install_app("catcher", CATCHER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"hidden\" | save ~/secret.txt", "")?;
    fails_with_one_error(
        &mut term,
        "snoop",
        "drsh::sys::denied",
        "the app `snoop` failed: `fs.read` needs the `fs.read` capability, which the app does not declare: add \"fs.read\" to `caps` in its command({ … })",
    )?;
    still_works(&mut term)?;
    ok(&mut term, "catcher", "true denied")?;
    ok(&mut term, "ls ~ | where name == /home/x.txt | length", "0")?;
    ok(
        &mut term,
        "open /sys/audit | where result == denied | get call | to text",
        "fs.read\nfs.write",
    )?;
    still_works(&mut term)
}

const FUTURE: &str = r#"export default command({
  name: "future",
  description: "Need a syscall ABI this kernel does not serve",
  abi: "2.0",
  run() {
    return "ran";
  },
});
"#;

const OLDEN: &str = r#"export default command({
  name: "olden",
  description: "Declare ABI 1.0 and call a syscall of 1.1",
  abi: "1.0",
  caps: ["fs.read"],
  run() {
    return sys.fs.list("~");
  },
});
"#;

#[test]
fn an_app_that_needs_another_abi_fails_at_load_naming_both_versions() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("future", FUTURE)?;
    dream.install_app("olden", OLDEN)?;
    let mut term = session(&dream)?;
    fails_with_one_error(
        &mut term,
        "future",
        "drsh::app::abi",
        "the app `future` needs the syscall ABI 2.0, but this kernel serves 1.0 to 1.1",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "olden",
        "drsh::sys::abi",
        "the app `olden` failed: `fs.list` is in the syscall ABI 1.1, and the app declares 1.0: declare `abi: \"1.1\"` in its command({ … })",
    )?;
    still_works(&mut term)
}

const HELLO: &str = r#"export default command({
  name: "hello",
  description: "Greet someone",
  params: { who: { type: "string", default: "world" } },
  run(args: { who: string }) {
    return `hello, ${args.who}`;
  },
});
"#;

const MYSH: &str = r#"export default command({
  name: "mysh",
  description: "A small shell: read a line, run the app it names",
  abi: "1.1",
  caps: ["term", "app"],
  run() {
    const { cols } = sys.term.size();
    sys.term.write(`mysh, ${cols} columns wide\r\n`);
    for (;;) {
      const line = sys.term.readLine("mysh> ");
      if (line === "exit") return "bye";
      if (line === "apps") {
        sys.term.write(`${sys.app.list().join(" ")}\r\n`);
        continue;
      }
      const [name, who] = line.split(" ");
      try {
        const value = sys.app.run(name, who === undefined ? {} : { who });
        sys.term.write(`${value}\r\n`);
      } catch (e) {
        if (!(e instanceof SysError)) throw e;
        sys.term.write(`mysh: ${e.code}\r\n`);
      }
    }
  },
});
"#;

#[test]
fn a_small_replacement_shell_reads_input_and_runs_other_apps() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("hello", HELLO)?;
    dream.install_app("mysh", MYSH)?;
    let mut term = session(&dream)?;
    term.send("mysh\r")?;
    term.expect("mysh, 120 columns wide", WAIT)?;
    term.expect("mysh> ", WAIT)?;
    term.send("apps\r")?;
    term.expect("hello mysh\r\nmysh> ", WAIT)?;
    term.send("hello\r")?;
    term.expect("hello, world\r\nmysh> ", WAIT)?;
    term.send("hellx")?;
    term.send("\x7fo Dream\r")?;
    term.expect("hello, Dream\r\nmysh> ", WAIT)?;
    term.send("nope\r")?;
    term.expect("mysh: not_an_app\r\nmysh> ", WAIT)?;
    term.send("ls\r")?;
    term.expect("mysh: not_an_app\r\nmysh> ", WAIT)?;
    term.send("exit\r")?;
    term.expect("bye", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(
        &mut term,
        "open /sys/audit | where call == app.run | get subject | to text",
        "hello\nhello\nnope\nls",
    )?;
    still_works(&mut term)?;
    let agent = dream.rpc("shell.run", serde_json::json!({ "line": "mysh" }))?;
    assert!(
        agent.to_string().contains("drsh::sys::no_terminal"),
        "an agent's session has no terminal: {agent}"
    );
    term.send("mysh\r")?;
    term.expect("mysh> ", WAIT)?;
    term.send("\x03")?;
    term.expect("drsh::app::interrupted", WAIT)?;
    term.expect("❯", WAIT)?;
    still_works(&mut term)
}

const POKE: &str = r#"export default command({
  name: "poke",
  description: "Write a file at any path",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  params: { path: { type: "string" } },
  run(args: { path: string }) {
    sys.fs.write(args.path, "poked");
    return sys.fs.read(args.path);
  },
});
"#;

#[test]
fn bad_paths_through_sys_fail_with_one_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("poke", POKE)?;
    let mut term = session(&dream)?;
    for (path, name) in [
        (r"C:\\Windows\\x.txt", "drsh::sys::bad_path"),
        ("file:///etc/passwd", "drsh::sys::bad_path"),
        ("~/a\\tb", "drsh::sys::bad_path"),
        ("/sys/info", "drsh::sys::read_only"),
        ("/sys/src/drsh/build.rs", "drsh::sys::read_only"),
        ("/nowhere/x.txt", "drsh::sys::not_found"),
    ] {
        let line = format!("poke \"{path}\"");
        let got = out(&mut term, &line)?;
        assert!(
            got.starts_with(&format!("Error: {name}\n  × the app `poke` failed: ")),
            "{line}: {got}"
        );
        assert_eq!(got.matches("Error: ").count(), 1, "{line}: {got}");
        still_works(&mut term)?;
    }
    ok(&mut term, "poke ../../../../escaped.txt", "poked")?;
    ok(&mut term, "open /escaped.txt", "poked")?;
    ok(&mut term, "open /sys/info | describe", "record")?;
    still_works(&mut term)
}

const CHATTY: &str = r#"export default command({
  name: "chatty",
  description: "Make too many syscalls",
  abi: "1.1",
  caps: ["clock"],
  run() {
    let last = 0;
    for (let i = 0; i < 20000; i++) last = sys.clock.monotonic();
    return last;
  },
});
"#;

const LOUD: &str = r#"export default command({
  name: "loud",
  description: "Write too much to the terminal",
  abi: "1.1",
  caps: ["term"],
  run() {
    sys.term.write("a".repeat(1100000));
    return "written";
  },
});
"#;

const DEEP: &str = r#"export default command({
  name: "deep",
  description: "Run itself, deeper and deeper",
  abi: "1.1",
  caps: ["app"],
  params: { n: { type: "int", default: 1 } },
  run(args: { n: number }) {
    return sys.app.run("deep", { n: args.n + 1 });
  },
});
"#;

const EARLY: &str = r#"const at = sys.clock.now();
export default command({
  name: "early",
  description: "Make a syscall while main.ts loads",
  abi: "1.1",
  caps: ["clock"],
  run() {
    return at;
  },
});
"#;

#[test]
fn syscall_limits_stop_an_abusive_app_with_one_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("chatty", CHATTY)?;
    dream.install_app("loud", LOUD)?;
    dream.install_app("deep", DEEP)?;
    dream.install_app("early", EARLY)?;
    let mut term = session(&dream)?;
    fails_with_one_error(
        &mut term,
        "chatty",
        "drsh::sys::limit",
        "the app `chatty` failed: it made more than 10000 syscalls, the most one app call may make",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "loud",
        "drsh::sys::limit",
        "the app `loud` failed: it wrote more than 1048576 bytes to the terminal, the most one app call may write",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "deep",
        "drsh::sys::limit",
        "the app `deep` failed: the app `deep` cannot run: apps may run apps at most 8 deep",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "early",
        "drsh::sys::ended",
        "the app `early` failed: no app call runs: syscalls work only inside `run`, not while main.ts loads",
    )?;
    still_works(&mut term)?;
    ok(
        &mut term,
        "open /sys/audit | where result == limit | get call | uniq | to text",
        "clock.monotonic\nterm.write\napp.spawn",
    )?;
    ok(&mut term, "ps | where kind == app | length", "0")?;
    still_works(&mut term)
}

const LATE: &str = r#"export default command({
  name: "late",
  description: "Write a file after a long native built-in, past its time limit",
  abi: "1.1",
  caps: ["fs.write"],
  run() {
    const found = "a".repeat(8000000).indexOf("a".repeat(200000) + "b");
    sys.fs.write("~/late.txt", `${found}`);
    return found;
  },
});
"#;

#[test]
fn a_syscall_after_the_apps_call_ended_is_refused_and_audited() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("late", LATE)?;
    let mut term = session(&dream)?;
    fails_with_one_error(
        &mut term,
        "late",
        "drsh::app::time_limit",
        "the app `late` was stopped: it ran past its time limit of 2 s",
    )?;
    still_works(&mut term)?;
    let started = Stopwatch::start();
    wait_until(
        "the late write's audit record",
        Duration::from_secs(60),
        || {
            whole_text_through_rpc(
                &dream,
                "open /sys/audit | where call == fs.write and result == ended | length",
            )
            .is_ok_and(|n| n.trim() == "1")
        },
    )?;
    assert!(started.elapsed() < Duration::from_secs(60));
    ok(&mut term, "ls ~ | where name == late.txt | length", "0")?;
    ok(
        &mut term,
        "open /sys/audit | where call == fs.write | get subject.0",
        "~/late.txt (2 bytes)",
    )?;
    still_works(&mut term)
}
