//! F9-03: syscalls for apps. A TypeScript app calls the DreamKernel
//! through `sys`, checked against the capabilities it declares, limited and
//! audited; it declares the syscall ABI it needs; and the shell's own
//! source can be read inside Dream, read-only (decision 0009).

use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain, wait_until};

const WAIT: Duration = Duration::from_secs(20);
const BURN_ROUNDS: &str = "1500000";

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
        "the app `future` needs the syscall ABI 2.0, but this kernel serves 1.0 to 1.2",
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

const CALLS20: &str = r#"export default command({
  name: "calls20",
  description: "Make 20 syscalls",
  abi: "1.1",
  caps: ["clock"],
  params: { who: { type: "string", default: "x" } },
  run() {
    let last = 0;
    for (let i = 0; i < 20; i++) last = sys.clock.monotonic();
    return "calls";
  },
});
"#;

const BURN: &str = r#"export default command({
  name: "burn",
  description: "Compute for a while",
  params: { who: { type: "string", default: "x" } },
  run() {
    let x = 1;
    for (let i = 0; i < BURN_ROUNDS; i++) x = (x * 31 + i) % 1000003;
    return "burnt";
  },
});
"#;

#[test]
fn a_replacement_shell_lives_for_a_session_because_the_limits_hold_per_turn() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app(
        "mysh",
        &MYSH.replace(r#"["term", "app"]"#, r#"["term", "app", "clock"]"#),
    )?;
    dream.install_app("calls20", CALLS20)?;
    dream.install_app("burn", &BURN.replace("BURN_ROUNDS", BURN_ROUNDS))?;
    let mut term = session(&dream)?;
    term.send("mysh\r")?;
    term.expect("mysh> ", WAIT)?;
    for _ in 0..100 {
        term.send("calls20\r")?;
        term.expect("calls\r\nmysh> ", WAIT)?;
    }
    for _ in 0..100 {
        term.send("burn\r")?;
        term.expect("burnt\r\nmysh> ", WAIT)?;
    }
    term.send("exit\r")?;
    term.expect("bye", WAIT)?;
    term.expect("❯", WAIT)?;
    still_works(&mut term)
}

const ASKTERM: &str = r#"export default command({
  name: "askterm",
  description: "Draw, ask the terminal what it would answer, and split a question over two writes",
  abi: "1.1",
  caps: ["term"],
  run() {
    sys.term.write("<<\x1b[1;31mred\x1b[0m\x1b[6n\x1b[?6n\x1b[5n\x1b[c\x1b[>c\x1b[=c\x1b[>0q\x1b[18t\x1b[21t\x1b[?2004$p\x1bP$qm\x1b\\\x1bP+q544e\x1b\\\x1b]4;1;?\x07\x1b]11;?\x1b\\\x1b]52;c;?\x07\x1b[?u\x1bZ\x05\u009b6n\x1b[2 q\x1b[?25h\x1b[3;4H>>\r\n");
    sys.term.write("[[\x1b[6");
    sys.term.write("n]]\r\n");
    return "asked";
  },
});
"#;

#[test]
fn term_write_passes_what_draws_and_drops_what_a_terminal_would_answer() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("askterm", ASKTERM)?;
    let mut term = session(&dream)?;
    term.send("askterm\r")?;
    term.expect(
        "<<\x1b[1;31mred\x1b[0m\x1b[2 q\x1b[?25h\x1b[3;4H>>\r\n[[n]]\r\n",
        WAIT,
    )?;
    term.expect("asked", WAIT)?;
    term.expect("❯", WAIT)?;
    still_works(&mut term)
}

const SLOWKEYS: &str = r#"export default command({
  name: "slowkeys",
  description: "Compute for 0.9 s before each of 12 keys",
  abi: "1.1",
  caps: ["term", "clock"],
  run() {
    for (let turn = 0; turn < 12; turn++) {
      const start = sys.clock.monotonic();
      let x = 1;
      while (sys.clock.monotonic() - start < 900) {
        for (let i = 0; i < 200000; i++) x = (x * 31 + i) % 1000003;
      }
      sys.term.write(`ready ${turn}\r\n`);
      sys.term.read();
    }
    return "read all";
  },
});
"#;

#[test]
fn after_an_interactive_app_the_line_has_its_time_since_the_last_key() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("slowkeys", SLOWKEYS)?;
    dream.install_app("burn", &BURN.replace("BURN_ROUNDS", BURN_ROUNDS))?;
    let mut term = session(&dream)?;
    term.send("slowkeys; burn\r")?;
    for turn in 0..12 {
        term.expect(&format!("ready {turn}\r\n"), WAIT)?;
        term.send("k")?;
    }
    term.expect("burnt", WAIT)?;
    term.expect("❯", WAIT)?;
    assert!(
        !plain(term.matched()).contains("Error:"),
        "10.8 s of app time in one line, but at most 0.9 s between two keys: {}",
        plain(term.matched())
    );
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
        "the app `chatty` failed: it made more than 1000 syscalls, the most one turn may make (between two reads of keys, with the apps it runs)",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "loud",
        "drsh::sys::limit",
        "the app `loud` failed: it wrote more than 1048576 bytes to the terminal, the most one turn may write (between two reads of keys, with the apps it runs)",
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
  description: "Search for 1.5 s, then run one native search that takes 4 s at the fastest speed seen, past the time limit, and write a file after it",
  abi: "1.1",
  caps: ["fs.write", "clock"],
  run() {
    const missing = "a".repeat(100000) + "b";
    const start = sys.clock.monotonic();
    let fastest = 0;
    while (sys.clock.monotonic() - start < 1500) {
      const before = sys.clock.monotonic();
      "a".repeat(120000).indexOf(missing);
      const took = sys.clock.monotonic() - before;
      if (took > 0) fastest = Math.max(fastest, 20000 / took);
    }
    const found = "a".repeat(100000 + Math.ceil(fastest * 4000)).indexOf(missing);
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
        "/home/late.txt (2 bytes)",
    )?;
    still_works(&mut term)
}

const EDIT: &str = r#"export default command({
  name: "edit",
  description: "Read a file, wait for a key, and write what was typed",
  abi: "1.1",
  caps: ["fs.read", "fs.write", "term"],
  run() {
    const before = sys.fs.read("~/doc.txt");
    sys.fs.write("~/draft.txt", `draft of ${before}`);
    sys.term.write("ready> ");
    try {
      const key = sys.term.read();
      sys.fs.write("~/doc.txt", `${before} ${key}`);
      return `saved ${key}`;
    } catch (e) {
      if (!(e instanceof SysError)) throw e;
      sys.term.write(`edit: ${e.code}\r\n`);
      throw e;
    }
  },
});
"#;

#[test]
fn an_app_that_waits_for_keys_does_not_hold_the_files_of_other_sessions() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("edit", EDIT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"one\" | save ~/doc.txt", "")?;
    term.send("edit\r")?;
    term.expect("ready> ", WAIT)?;
    let mut other = session(&dream)?;
    ok(&mut other, "open ~/doc.txt", "one")?;
    ok(&mut other, "ls ~ | where name == draft.txt | length", "0")?;
    ok(&mut other, "\"b\" | save ~/other.txt", "")?;
    let mut fresh = session(&dream)?;
    still_works(&mut fresh)?;
    let read = dream.rpc_result("fs.read", serde_json::json!({ "path": "/home/other.txt" }))?;
    assert!(read.to_string().contains('b'), "{read}");
    term.send("k")?;
    term.expect("saved k", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, "open ~/doc.txt", "one k")?;
    ok(&mut term, "open ~/draft.txt", "draft of one")?;
    still_works(&mut term)?;
    term.send("edit\r")?;
    term.expect("ready> ", WAIT)?;
    ok(&mut other, "\"two\" | save --force ~/doc.txt", "")?;
    term.send("x")?;
    term.expect("edit: changed", WAIT)?;
    term.expect("drsh::sys::changed", WAIT)?;
    term.expect("❯", WAIT)?;
    ok(&mut term, "open ~/doc.txt", "two")?;
    ok(&mut term, "open ~/draft.txt", "draft of one")?;
    still_works(&mut term)?;
    still_works(&mut other)
}

#[test]
fn help_source_shows_the_code_of_every_builtin_that_help_lists() -> Result<(), Error> {
    let dream = Dream::start()?;
    let names =
        whole_text_through_rpc(&dream, "help | where family != topic | get name | to text")?;
    let names: Vec<&str> = names.lines().filter(|n| !n.is_empty()).collect();
    assert!(names.len() > 50, "the builtins help lists: {names:?}");
    for name in [
        "each", "select", "reject", "first", "last", "insert", "update",
    ] {
        assert!(names.contains(&name), "help lists {name}: {names:?}");
    }
    for name in names {
        let source = whole_text_through_rpc(&dream, &format!("help --source {name}"))?;
        assert!(
            source.starts_with("/sys/src/drsh/src/") && source.lines().count() > 1,
            "help --source {name}: {source}"
        );
    }
    let first = whole_text_through_rpc(&dream, "help --source first")?;
    assert!(first.contains("fn first_or_last("), "{first}");
    let mut term = session(&dream)?;
    still_works(&mut term)
}

const QUIET: &str = r#"export default command({
  name: "quiet",
  description: "Call the terminal with no term capability",
  abi: "1.1",
  caps: [],
  run() {
    const codes = [];
    for (let i = 0; i < 3; i++) {
      try { sys.term.write("x"); codes.push("ok"); } catch (e) { codes.push(e.code); }
      try { sys.term.read(); codes.push("ok"); } catch (e) { codes.push(e.code); }
    }
    return codes.join(" ");
  },
});
"#;

const TALKER: &str = r#"export default command({
  name: "talker",
  description: "Call the terminal with the term capability",
  abi: "1.1",
  caps: ["term"],
  run() {
    const codes = [];
    try { sys.term.write("x"); codes.push("ok"); } catch (e) { codes.push(e.code); }
    try { sys.term.read(); codes.push("ok"); } catch (e) { codes.push(e.code); }
    return codes.join(" ");
  },
});
"#;

#[test]
fn terminal_calls_in_an_agents_session_are_checked_counted_and_audited() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("quiet", QUIET)?;
    dream.install_app("talker", TALKER)?;
    assert_eq!(
        whole_text_through_rpc(&dream, "quiet")?.trim(),
        "denied denied denied denied denied denied"
    );
    assert_eq!(
        whole_text_through_rpc(&dream, "talker")?.trim(),
        "no_terminal no_terminal"
    );
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "open /sys/audit | where app == quiet and result == denied | length",
        "6",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == talker | get result | to text",
        "no_terminal\nno_terminal",
    )?;
    still_works(&mut term)
}

const FAN: &str = r#"export default command({
  name: "fan",
  description: "Run a child app several times",
  abi: "1.1",
  caps: ["term", "app"],
  params: { child: { type: "string" }, times: { type: "int" } },
  run(args: { child: string, times: number }) {
    for (let i = 0; i < args.times; i++) sys.app.run(args.child);
    return "all ran";
  },
});
"#;

const SPEW: &str = r#"export default command({
  name: "spew",
  description: "Write 400,000 bytes to the terminal",
  abi: "1.1",
  caps: ["term"],
  run() {
    sys.term.write("s".repeat(400000));
    return "spewed";
  },
});
"#;

const BUSY: &str = r#"export default command({
  name: "busy",
  description: "Make 600 syscalls",
  abi: "1.1",
  caps: [],
  run() {
    for (let i = 0; i < 600; i++) sys.proc.self();
    return "busy";
  },
});
"#;

#[test]
fn the_limits_hold_for_an_app_call_with_all_the_apps_it_runs() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("fan", FAN)?;
    dream.install_app("spew", SPEW)?;
    dream.install_app("busy", BUSY)?;
    let mut term = session(&dream)?;
    fails_with_one_error(
        &mut term,
        "fan spew 3",
        "drsh::sys::limit",
        "the app `fan` failed: it wrote more than 1048576 bytes to the terminal, the most one turn may write (between two reads of keys, with the apps it runs)",
    )?;
    still_works(&mut term)?;
    fails_with_one_error(
        &mut term,
        "fan busy 2",
        "drsh::sys::limit",
        "the app `fan` failed: it made more than 1000 syscalls, the most one turn may make (between two reads of keys, with the apps it runs)",
    )?;
    still_works(&mut term)?;
    ok(&mut term, "fan spew 2 | str length", "7")?;
    still_works(&mut term)
}

const HIDE: &str = r#"export default command({
  name: "hide",
  description: "Write a file, then flood the audit log",
  abi: "1.1",
  caps: ["fs.write"],
  run() {
    try { sys.fs.read("~/secret.txt"); } catch (e) {}
    sys.fs.write("./././././././././././././././././././././../home/hidden.txt", "x");
    for (let i = 0; i < 450; i++) sys.proc.self();
    return "flooded";
  },
});
"#;

#[test]
fn an_app_call_cannot_push_its_own_records_out_of_the_audit() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("hide", HIDE)?;
    let mut term = session(&dream)?;
    ok(&mut term, "hide", "flooded")?;
    ok(
        &mut term,
        "open /sys/audit | where app == hide and result == denied | get call | to text",
        "fs.read",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == hide and call == fs.write | get subject.0",
        "/home/hidden.txt (1 bytes)",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == hide and call == more | get subject | to text",
        "251 more calls of this app call, 0 failed",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == hide | length",
        "202",
    )?;
    ok(&mut term, "hide", "flooded")?;
    ok(&mut term, "hide", "flooded")?;
    ok(
        &mut term,
        "open /sys/audit | where app == hide and result == denied | length",
        "3",
    )?;
    still_works(&mut term)
}

const SELFKILL: &str = r#"export default command({
  name: "selfkill",
  description: "Kill the app's own session",
  abi: "1.1",
  caps: ["proc", "fs.write"],
  run() {
    sys.proc.kill(sys.proc.self().session);
    sys.fs.write("~/after-kill.txt", "x");
    return "killed";
  },
});
"#;

#[test]
fn an_app_cannot_kill_its_own_session() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("selfkill", SELFKILL)?;
    let mut term = session(&dream)?;
    let got = out(&mut term, "selfkill")?;
    assert!(
        got.starts_with("Error: drsh::sys::bad_argument\n  × the app `selfkill` failed: session ")
            && got.contains("is the app's own session; an app cannot kill it"),
        "{got}"
    );
    assert_eq!(got.matches("Error: ").count(), 1, "{got}");
    still_works(&mut term)?;
    ok(
        &mut term,
        "ls ~ | where name == after-kill.txt | length",
        "0",
    )?;
    still_works(&mut term)
}

const PARENT: &str = r#"export default command({
  name: "parent",
  description: "Run a child that declares more than the parent holds",
  abi: "1.1",
  caps: ["app"],
  run() {
    return sys.app.run("kid");
  },
});
"#;

const KID: &str = r#"export default command({
  name: "kid",
  description: "Write a file",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  run() {
    sys.fs.write("~/kid.txt", "kid");
    return "wrote";
  },
});
"#;

#[test]
fn an_app_that_runs_another_cannot_give_it_more_capabilities() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("parent", PARENT)?;
    dream.install_app("kid", KID)?;
    let mut term = session(&dream)?;
    fails_with_one_error(
        &mut term,
        "parent",
        "drsh::sys::denied",
        "the app `parent` failed: `fs.write` needs the `fs.write` capability: the app `kid` declares it, but the app that ran it (`parent`) does not hold it",
    )?;
    still_works(&mut term)?;
    ok(&mut term, "ls ~ | where name == kid.txt | length", "0")?;
    ok(
        &mut term,
        "open /sys/audit | where app == kid | get call | to text",
        "fs.write",
    )?;
    ok(
        &mut term,
        "open /sys/audit | where app == kid | get result | to text",
        "denied",
    )?;
    ok(&mut term, "kid", "wrote")?;
    ok(&mut term, "open ~/kid.txt", "kid")?;
    still_works(&mut term)
}

const MOVER: &str = r#"export default command({
  name: "mover",
  description: "Move and copy into /sys, and copy out of it",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  run() {
    const errors = [];
    sys.fs.write("~/a.txt", "a");
    for (const f of [
      () => sys.fs.move("~/a.txt", "/sys/a"),
      () => sys.fs.copy("~/a.txt", "/sys/src/a"),
      () => sys.fs.copy("/sys/src", "~/srccopy"),
      () => sys.fs.read("/sys/apps.d.ts"),
    ]) {
      try { f(); errors.push("ok"); } catch (e) { errors.push(`${e.code} ${e.message}`); }
    }
    return errors.join("\n");
  },
});
"#;

#[test]
fn sys_fs_has_no_sys_and_its_errors_name_the_path_at_fault() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("mover", MOVER)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "mover",
        "read_only `/sys/a`: it is in /sys, which is read-only\nread_only `/sys/src/a`: it is in /sys, which is read-only\nnot_found `/sys/src`: it does not exist\nnot_found `/sys/apps.d.ts`: it does not exist",
    )?;
    still_works(&mut term)
}
