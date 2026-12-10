//! F9-04: the ABI golden tests. For each syscall ABI version a kernel
//! serves, its calls give these exact results. `just kernel-release` runs
//! the tests of each version (`abi_1_0_`, `abi_1_1_`, `abi_1_2_`) against a candidate
//! kernel and writes the outcome into its test receipt.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(160, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    let got = plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n");
    assert_eq!(got, expected, "the golden output of {line:?}");
    Ok(())
}

const PLAIN_1_0: &str = r#"export default command({
  name: "plain",
  description: "An app of ABI 1.0, which makes no syscalls",
  abi: "1.0",
  caps: [],
  params: { n: { type: "int" } },
  run(args: { n: number }) {
    return { n: args.n * 2, list: [1, "two", true] };
  },
});
"#;

const SYS_1_0: &str = r#"export default command({
  name: "older",
  description: "An app of ABI 1.0 that tries a syscall of 1.1",
  abi: "1.0",
  caps: ["fs.read"],
  run() {
    try {
      return sys.fs.read("~/a.txt");
    } catch (e) {
      return `${e.code}`;
    }
  },
});
"#;

#[test]
fn abi_1_0_the_shells_file_calls_give_their_golden_results() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "mkdir docs", "")?;
    ok(&mut term, "\"one\" | save docs/a.txt", "")?;
    ok(&mut term, "open docs/a.txt", "one")?;
    ok(&mut term, "cp docs/a.txt docs/b.txt", "")?;
    ok(&mut term, "mv docs/b.txt docs/c.txt", "")?;
    ok(
        &mut term,
        "ls docs | get name | to text",
        "docs/a.txt\ndocs/c.txt",
    )?;
    ok(&mut term, "ls docs | get size | to text", "3 B\n3 B")?;
    ok(&mut term, "rm docs/c.txt", "")?;
    ok(&mut term, "ls docs | length", "1")?;
    ok(&mut term, "cd docs; pwd", "/home/docs")?;
    Ok(())
}

#[test]
fn abi_1_0_an_app_of_1_0_runs_and_cannot_reach_the_calls_of_1_1() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("plain", PLAIN_1_0)?;
    dream.install_app("older", SYS_1_0)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "plain 21 | to json --raw",
        r#"{"n":42,"list":[1,"two",true]}"#,
    )?;
    ok(&mut term, "older", "abi")?;
    ok(&mut term, "help plain | str contains \"ABI 1.0\"", "true")?;
    Ok(())
}

const SYS_1_1: &str = r#"export default command({
  name: "golden",
  description: "Make each syscall of ABI 1.1 that changes or reads files",
  abi: "1.1",
  caps: ["fs.read", "fs.write", "app", "audit"],
  run() {
    const out: string[] = [];
    sys.fs.mkdir("~/g");
    sys.fs.write("~/g/a.txt", "alpha");
    out.push(sys.fs.read("~/g/a.txt"));
    sys.fs.copy("~/g/a.txt", "~/g/b.txt");
    sys.fs.move("~/g/b.txt", "~/g/c.txt");
    out.push(sys.fs.list("~/g").map((e) => `${e.name}:${e.type}`).join(","));
    out.push(`${sys.fs.stat("~/g/c.txt").type}`);
    sys.fs.remove("~/g/c.txt");
    out.push(`${sys.fs.list("~/g").length}`);
    const me = sys.proc.self();
    out.push(`${me.app} ${me.abi} ${me.caps.join(",")}`);
    out.push(sys.app.list().join(","));
    out.push(`${sys.app.run("child", { n: 4 })}`);
    try {
      sys.fs.read("~/g/missing.txt");
    } catch (e) {
      out.push(`${e instanceof SysError} ${e.code}`);
    }
    const calls = sys.audit.list().filter((r) => r.app === "golden").map((r) => r.call);
    out.push([...new Set(calls)].join(","));
    return out;
  },
});
"#;

const CHILD_1_1: &str = r#"export default command({
  name: "child",
  description: "Square a number",
  abi: "1.1",
  caps: [],
  params: { n: { type: "int" } },
  run(args: { n: number }) {
    return args.n * args.n;
  },
});
"#;

#[test]
fn abi_1_1_the_syscalls_of_apps_give_their_golden_results() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("golden", SYS_1_1)?;
    dream.install_app("child", CHILD_1_1)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "golden | to text",
        "alpha\na.txt:file,c.txt:file\nfile\n1\ngolden 1.1 fs.read,fs.write,app,audit\nchild,golden\n16\ntrue not_found\nfs.mkdir,fs.write,fs.read,fs.copy,fs.move,fs.list,fs.stat,fs.remove,proc.self,app.list,app.run,app.spawn,app.exit",
    )?;
    ok(&mut term, "open ~/g/a.txt", "alpha")?;
    Ok(())
}

const PROCESS_1_2: &str = r#"export default app({
  name: "tally",
  description: "An app with a state: the calls of ABI 1.2 keep it",
  init() {
    return { state: { n: 0, seen: [] }, effects: [] };
  },
  update(state: { n: number; seen: string[] }, msg: { add: number; tag: string }) {
    return { state: { n: state.n + msg.add, seen: [...state.seen, msg.tag] }, effects: [] };
  },
  view(state: { n: number }) {
    return `tally ${state.n}`;
  },
});
"#;

#[test]
fn abi_1_2_the_calls_of_apps_with_a_state_give_their_golden_results() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("tally", PROCESS_1_2)?;
    let mut term = session(&dream)?;
    ok(&mut term, "run tally", "tally 0")?;
    ok(
        &mut term,
        "app send tally {add: 2, tag: a} | to json --raw",
        r#"{"n":2,"seen":["a"]}"#,
    )?;
    ok(
        &mut term,
        "app send tally {add: 3, tag: b} | to json --raw",
        r#"{"n":5,"seen":["a","b"]}"#,
    )?;
    ok(
        &mut term,
        "app state tally | to json --raw",
        r#"{"n":5,"seen":["a","b"]}"#,
    )?;
    ok(
        &mut term,
        "ps | where kind == app | select kind name | to json --raw",
        r#"[{"kind":"app","name":"tally"}]"#,
    )?;
    ok(
        &mut term,
        "open /apps/tally/state.json | columns | to json --raw",
        r#"["running","started","updated","state"]"#,
    )?;
    ok(
        &mut term,
        "open /apps/tally/state.json | get running",
        "true",
    )?;
    ok(&mut term, "kill tally", "")?;
    ok(&mut term, "ps | where kind == app | length", "0")?;
    ok(
        &mut term,
        "open /apps/tally/state.json | get running",
        "false",
    )?;
    ok(
        &mut term,
        "app state tally | to json --raw",
        r#"{"n":5,"seen":["a","b"]}"#,
    )?;
    ok(&mut term, "run tally", "tally 5")?;
    Ok(())
}
