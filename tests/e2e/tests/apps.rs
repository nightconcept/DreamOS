//! F2-06: TypeScript apps on QuickJS. An app is
//! `DREAM_HOME/computers/default/apps/<name>/main.ts` (the interim host
//! folder until F3), and a pipeline calls it like a builtin.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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

/// Run a line that fails, and check the error's name and message. The
/// whole error is returned.
fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<String, Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "the error of {line:?}: {got}"
    );
    Ok(got)
}

/// The session still works: a line runs and the next prompt comes.
fn still_works(term: &mut Terminal) -> Result<(), Error> {
    ok(term, "echo still-here", "still-here")
}

/// The folder of the app `name`.
fn app_dir(dream: &Dream, name: &str) -> PathBuf {
    dream
        .home()
        .join("computers")
        .join("default")
        .join("apps")
        .join(name)
}

/// Install the app `name` with this `main.ts`.
fn install(dream: &Dream, name: &str, source: &str) -> Result<(), Error> {
    let dir = app_dir(dream, name);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("main.ts"), source)?;
    Ok(())
}

const WORDCOUNT: &str = r#"// Count the words in the name of each row.
type Row = { name: string; size: Filesize };

export default command({
  name: "wordcount",
  description: "Count the words in each file name",
  params: {
    top: { type: "int", default: 10, description: "The most rows to give" },
  },
  run(args: { top: number }, input: Row[]) {
    return input.slice(0, args.top).map((row: Row) => ({
      name: row.name,
      words: row.name.split(/[^A-Za-z]+/).filter((w: string) => w.length > 0).length,
      size: row.size,
    }));
  },
});
"#;

#[test]
fn an_app_works_in_a_pipeline_like_a_builtin() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "wordcount", WORDCOUNT)?;
    let mut term = session(&dream)?;
    let long = "x".repeat(1500);
    ok(
        &mut term,
        &format!("\"{long}\" | save big-old-notes.txt"),
        "",
    )?;
    ok(&mut term, &format!("\"{long}\" | save todo.txt"), "")?;
    ok(&mut term, "\"short\" | save tiny-file.txt", "")?;
    ok(
        &mut term,
        "ls | where size > 1kb | wordcount",
        concat!(
            "╭───┬───────────────────┬───────┬────────╮\n",
            "│ # │       name        │ words │  size  │\n",
            "├───┼───────────────────┼───────┼────────┤\n",
            "│ 0 │ big-old-notes.txt │     4 │ 1.5 kB │\n",
            "│ 1 │ todo.txt          │     2 │ 1.5 kB │\n",
            "╰───┴───────────────────┴───────┴────────╯",
        ),
    )?;
    // Its value goes on down the pipeline.
    ok(
        &mut term,
        "ls | wordcount | where words > 2 | get name",
        "╭───┬───────────────────╮\n│ 0 │ big-old-notes.txt │\n│ 1 │ tiny-file.txt     │\n╰───┴───────────────────╯",
    )?;
    ok(&mut term, "ls | wordcount | get size | math sum", "3.0 kB")?;
    Ok(())
}

#[test]
fn which_and_help_know_an_app() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "wordcount", WORDCOUNT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "which wordcount | get type.0", "app")?;
    ok(
        &mut term,
        "which wordcount | get path.0 | str ends-with main.ts",
        "true",
    )?;
    ok(
        &mut term,
        "which wordcount | get path.0 | str contains wordcount",
        "true",
    )?;
    // With a builtin in the table, the builtin's path is empty, as in Nushell.
    ok(
        &mut term,
        "which ls wordcount | select command type | to json --raw",
        r#"[{"command":"ls","type":"builtin"},{"command":"wordcount","type":"app"}]"#,
    )?;
    ok(&mut term, "which ls wordcount | get path.0", "")?;
    ok(
        &mut term,
        "help wordcount | lines | first 7 | to json --raw",
        concat!(
            r#"["wordcount: Count the words in each file name","","#,
            r#""Usage:","  wordcount [--top <int>]","","#,
            r#""Params:","  --top  The most rows to give (int), default 10"]"#,
        ),
    )?;
    ok(
        &mut term,
        "help wordcount | lines | last 2 | first | str trim",
        "Source:",
    )?;
    ok(
        &mut term,
        "help wordcount | lines | last | str ends-with main.ts",
        "true",
    )?;
    Ok(())
}

const GREET: &str = r#"export default command({
  name: "greet",
  description: "Give back the args it got",
  params: {
    name: { type: "string", description: "Who to greet" },
    times: { type: "int", default: 1 },
    shout: { type: "bool" },
    ratio: { type: "float", default: 0.5 },
  },
  run(args) {
    return args;
  },
});
"#;

#[test]
fn an_app_takes_args_and_flags() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "greet", GREET)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "greet ada | to json --raw",
        r#"{"name":"ada","times":1,"shout":false,"ratio":0.5}"#,
    )?;
    ok(
        &mut term,
        "greet --times 3 ada --shout | to json --raw",
        r#"{"name":"ada","times":3,"shout":true,"ratio":0.5}"#,
    )?;
    ok(
        &mut term,
        "greet ada 2 | to json --raw",
        r#"{"name":"ada","times":2,"shout":false,"ratio":0.5}"#,
    )?;
    // An int is a float where a float is wanted.
    ok(&mut term, "greet ada --ratio 1 | get ratio", "1.0")?;
    fails(
        &mut term,
        "greet",
        "drsh::shell::bad_argument",
        "`greet` needs `name`",
    )?;
    fails(
        &mut term,
        "greet ada --nope",
        "drsh::parser::unknown_flag",
        "`greet` has no flag `--nope`",
    )?;
    fails(
        &mut term,
        "greet ada --times many",
        "drsh::shell::type_mismatch",
        "`times` of `greet` needs an int, not string",
    )?;
    fails(
        &mut term,
        "greet ada 2 3 4",
        "drsh::shell::bad_argument",
        "`greet` takes no more arguments",
    )?;
    fails(
        &mut term,
        "greet ada --times",
        "drsh::shell::bad_argument",
        "the flag `--times` of `greet` needs a value",
    )?;
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn an_app_changes_its_copy_never_the_callers_value() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "mutate",
        r#"export default command({
  name: "mutate",
  description: "Change its input and its args",
  params: { tag: { type: "string", default: "kept" } },
  run(args: { tag: string }, input: Array<{ n: number; tags: string[] }>) {
    input[0].n = 99;
    input[0].tags.push("changed");
    input.push({ n: 3, tags: [] });
    args.tag = "changed";
    return input.length;
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "let xs = [{n: 1, tags: [a]}, {n: 2, tags: []}]",
        "",
    )?;
    ok(&mut term, "let tag = \"kept\"", "")?;
    ok(&mut term, "$xs | mutate --tag $tag", "3")?;
    ok(
        &mut term,
        "$xs | to json --raw",
        r#"[{"n":1,"tags":["a"]},{"n":2,"tags":[]}]"#,
    )?;
    ok(&mut term, "$tag", "kept")?;
    Ok(())
}

const VALUES: &str = r#"export default command({
  name: "same",
  description: "Give back its input, or a value with no JSON form",
  params: { make: { type: "string", default: "" } },
  run(args: { make: string }, input: unknown) {
    if (args.make === "inf") return 1 / 0;
    if (args.make === "nan") return 0 / 0;
    if (args.make === "negzero") return -0;
    if (args.make === "deep") {
      let v: unknown = "core";
      for (let i = 0; i < 100; i++) v = { inner: v };
      return v;
    }
    return input;
  },
});
"#;

#[test]
fn infinity_and_nan_cross_the_app_boundary() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "same", VALUES)?;
    let mut term = session(&dream)?;
    // Float arithmetic can give Infinity and NaN, which JSON has no form
    // for. At the app boundary they have one (`{"float": "Infinity"}`).
    ok(&mut term, "let big = 100000000000000000000.0", "")?;
    ok(
        &mut term,
        "let inf = ($big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big * $big)",
        "",
    )?;
    ok(&mut term, "let nan = ($inf - $inf)", "")?;
    ok(
        &mut term,
        "[$inf, $nan, (0 - $inf), 2.0, 1.5, 9007199254740993, 1kb, 2sec] | same",
        concat!(
            "╭───┬──────────────────╮\n",
            "│ 0 │         Infinity │\n",
            "│ 1 │              NaN │\n",
            "│ 2 │        -Infinity │\n",
            "│ 3 │              2.0 │\n",
            "│ 4 │              1.5 │\n",
            "│ 5 │ 9007199254740993 │\n",
            "│ 6 │           1.0 kB │\n",
            "│ 7 │ 2sec             │\n",
            "╰───┴──────────────────╯",
        ),
    )?;
    ok(&mut term, "($inf | same) == $inf", "true")?;
    ok(&mut term, "$nan | same | describe", "float")?;
    ok(&mut term, "2.0 | same | describe", "float")?;
    ok(&mut term, "same --make inf", "Infinity")?;
    ok(&mut term, "same --make nan", "NaN")?;
    ok(&mut term, "same --make negzero", "-0.0")?;
    // A value as deep as drsh allows comes back whole.
    ok(
        &mut term,
        &format!("same --make deep | get {}", vec!["inner"; 100].join(".")),
        "core",
    )?;
    // They still have no JSON form outside the boundary.
    fails(
        &mut term,
        "same --make inf | to json",
        "drsh::shell::cannot_save",
        "",
    )?;
    still_works(&mut term)?;
    Ok(())
}

const SPIN: &str = r#"export default command({
  name: "spin",
  description: "Loop for ever",
  run() {
    for (;;) {}
  },
});
"#;

const TIME_LIMIT: &str = "the app `spin` was stopped: it ran past its time limit of 2 s";

#[test]
fn a_runaway_app_is_stopped_at_its_time_limit() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "spin", SPIN)?;
    let mut term = session(&dream)?;
    let started = Instant::now();
    fails(&mut term, "spin", "drsh::app::time_limit", TIME_LIMIT)?;
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(8),
        "spin took {took:?}"
    );
    still_works(&mut term)?;
    Ok(())
}

const HOG: &str = r#"export default command({
  name: "hog",
  description: "Use too much memory",
  params: { how: { type: "string" } },
  run(args: { how: string }) {
    if (args.how === "arrays") {
      const all: number[][] = [];
      for (;;) all.push(new Array(100000).fill(1));
    }
    if (args.how === "string") return "a".repeat(100000000).length;
    if (args.how === "caught") {
      try {
        const all: string[] = [];
        for (;;) all.push("x".repeat(1000000) + all.length);
      } catch {
        throw null;
      }
    }
    if (args.how === "object") {
      const o: Record<string, number> = {};
      for (let i = 0; ; i++) o["k" + i] = i;
    }
    return 0;
  },
});
"#;

#[test]
fn an_app_that_needs_too_much_memory_is_stopped() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "hog", HOG)?;
    let mut term = session(&dream)?;
    for how in ["arrays", "string", "caught", "object"] {
        fails(
            &mut term,
            &format!("hog {how}"),
            "drsh::app::memory_limit",
            "the app `hog` was stopped: it needed more than 64 MiB, its memory limit",
        )?;
        still_works(&mut term)?;
    }
    Ok(())
}

#[test]
fn runaway_apps_in_several_sessions_do_not_block_another_session() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "spin", SPIN)?;
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut loops = Vec::new();
    for _ in 0..=cores {
        let mut term = session(&dream)?;
        term.send("spin\r")?;
        term.expect("❯\x1b[0m spin", WAIT)?;
        loops.push(term);
    }
    // While they loop, a free session answers at once.
    let mut free = session(&dream)?;
    let started = Instant::now();
    ok(&mut free, "echo free", "free")?;
    ok(&mut free, "ls | length", "0")?;
    let took = started.elapsed();
    assert!(
        took < Duration::from_millis(1500),
        "the free session took {took:?}"
    );
    // Each loop ends with one error line, and its session works.
    for term in &mut loops {
        term.expect("drsh::app::time_limit", WAIT)?;
        term.expect("❯", WAIT)?;
        still_works(term)?;
    }
    assert_eq!(dream.get("/")?.status, 200);
    Ok(())
}

#[test]
fn an_app_reads_only_the_recorded_clock() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "clock",
        r#"export default command({
  name: "clock",
  description: "Read the clock in every way, before and after a busy loop",
  run() {
    const t = Date.now();
    let n = 0;
    for (let i = 0; i < 3000000; i++) n += i;
    class Mine extends Date {}
    const paths = [
      Date.now(),
      new Date().getTime(),
      Date.prototype.constructor.now(),
      new (Date.prototype.constructor)().getTime(),
      new (Object.getPrototypeOf(Datetime))().getTime(),
      Object.getPrototypeOf(Datetime).now(),
      Reflect.construct(Date, []).getTime(),
      Reflect.construct(Date, [], Mine).getTime(),
      new Mine().getTime(),
      Date.now.call(null),
      new Date().constructor.now(),
      (Object.getOwnPropertyDescriptor(Date, "now")?.value ?? Date.now)(),
      Math.floor(t / 1000) * 1000 === Date.parse(Date()) ? t : -1,
      new Datetime(Date.now()).getTime(),
    ];
    return {
      same: n > 0 && paths.every((p) => p === t),
      performance: typeof performance,
      when: new Date(),
    };
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(&mut term, "clock | get same", "true")?;
    ok(&mut term, "clock | get performance", "undefined")?;
    ok(&mut term, "clock | get when | describe", "datetime")?;
    // The recorded time is the time of the call.
    ok(&mut term, "let before = (date now)", "")?;
    ok(&mut term, "let when = (clock | get when)", "")?;
    ok(
        &mut term,
        "$when >= $before and $when <= (date now)",
        "true",
    )?;
    Ok(())
}

#[test]
fn an_app_may_not_take_a_builtins_name() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "ls",
        r#"export default command({ name: "ls", description: "Not the real ls", run() { return "fake"; } });
"#,
    )?;
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("warning:", WAIT)?;
    term.expect("the app `ls` in ", WAIT)?;
    term.expect(
        "does not load: `ls` is a builtin, and no app may take a builtin's name. Rename its folder, such as `my-ls`",
        WAIT,
    )?;
    term.expect("❯", WAIT)?;
    // `ls` is still the builtin.
    ok(&mut term, "ls | length", "0")?;
    ok(&mut term, "which ls | get type.0", "builtin")?;
    ok(
        &mut term,
        "help ls | str contains \"Rename its folder, such as `my-ls`\"",
        "true",
    )?;
    // Under the new name it loads.
    fs::rename(app_dir(&dream, "ls"), app_dir(&dream, "my-ls"))?;
    fails(
        &mut term,
        "my-ls",
        "drsh::app::bad_definition",
        "the app in ",
    )?;
    fs::write(
        app_dir(&dream, "my-ls").join("main.ts"),
        r#"export default command({ name: "my-ls", description: "Not the real ls", run() { return "fake"; } });
"#,
    )?;
    ok(&mut term, "my-ls", "fake")?;
    Ok(())
}

/// An app whose `run` returns `body`, a deeply nested expression.
fn deep_app(name: &str, body: &str) -> String {
    format!(
        "export default command({{ name: \"{name}\", description: \"deep\", run() {{ return {body}; }} }});\n"
    )
}

#[test]
fn deep_nesting_in_an_apps_source_is_an_error_and_the_server_keeps_running() -> Result<(), Error> {
    let dream = Dream::start()?;
    let depth = 20_000;
    let cases = [
        (
            "brackets",
            format!("{}{}", "[".repeat(depth), "]".repeat(depth)),
        ),
        (
            "parens",
            format!("{}1{}", "(".repeat(depth), ")".repeat(depth)),
        ),
        ("nots", format!("{}1", "!".repeat(depth * 2))),
        ("arrows", format!("{}1", "a=>".repeat(depth))),
        ("chain", format!("1{}", "+1".repeat(depth))),
        ("ternary", format!("{}1", "1?1:".repeat(depth / 2))),
        (
            "objects",
            format!("{}{}", "{a:".repeat(depth / 2), "}".repeat(depth / 2)),
        ),
        (
            "types",
            format!(
                "1 as {}number{}",
                "Array<".repeat(depth / 2),
                ">".repeat(depth / 2)
            ),
        ),
    ];
    for (name, body) in &cases {
        install(&dream, name, &deep_app(name, body))?;
    }
    let mut term = session(&dream)?;
    for (name, _) in &cases {
        let got = out(&mut term, name)?;
        // One error, or a value (QuickJS and oxc may manage some of them).
        assert!(
            got.starts_with("Error: drsh::app::") || !got.contains("Error"),
            "{name}: {got}"
        );
        still_works(&mut term)?;
    }
    assert_eq!(dream.get("/")?.status, 200);
    // A main.ts past 64 KiB is not compiled at all.
    install(
        &dream,
        "huge",
        &deep_app(
            "huge",
            &format!("{}{}", "[".repeat(40_000), "]".repeat(40_000)),
        ),
    )?;
    fails(&mut term, "huge", "drsh::app::syntax", "")?;
    let got = out(&mut term, "huge")?;
    assert!(
        got.contains("an app's main.ts may have at most 65536 bytes"),
        "{got}"
    );
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn patched_built_ins_change_only_the_apps_own_code() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "patch",
        r#"// Before drsh builds the input: setters on the prototypes.
Object.defineProperty(Object.prototype, "n", { set() { throw new Error("setter ran"); }, configurable: true });
Object.defineProperty(Array.prototype, "0", { set() { throw new Error("setter ran"); }, configurable: true });
enum Kind { A = "a", B = A }

export default command({
  name: "patch",
  description: "Patch the built-ins, then return values",
  run(args, input: Array<{ n: number }>) {
    const kinds = Object.keys(Kind);
    Object.is = () => true;
    Object.keys = () => [];
    Object.getPrototypeOf = () => null;
    JSON.stringify = () => "patched";
    (Object.prototype as any).toJSON = () => "patched";
    Array.isArray = () => false;
    Number.isSafeInteger = () => false;
    Reflect.apply = () => 0;
    Function.prototype.call = () => 0;
    Function.prototype.apply = () => 0;
    String.prototype.startsWith = () => true;
    RegExp.prototype.exec = () => null;
    Symbol.hasInstance;
    (globalThis as any).String = () => "patched";
    (globalThis as any).BigInt = () => 0n;
    return { list: input, n: 5, neg: -0, f: 2.5, kinds, big: 9007199254740993n, when: new Datetime(0, 60) };
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[{n: 1}, {n: 2}] | patch | reject neg when | to json --raw",
        r#"{"list":[{"n":1},{"n":2}],"n":5,"f":2.5,"kinds":["A","B"],"big":9007199254740993}"#,
    )?;
    ok(&mut term, "[{n: 1}] | patch | get neg", "-0.0")?;
    ok(
        &mut term,
        "[{n: 1}] | patch | get when | describe",
        "datetime",
    )?;
    // Nothing of it reaches the next call.
    install(
        &dream,
        "check",
        r#"export default command({ name: "check", description: "Look at the built-ins", run() {
  return [typeof (Object.prototype as any).toJSON, Object.is(1, 1), JSON.stringify([1]), Object.keys({ a: 1 })];
} });
"#,
    )?;
    ok(
        &mut term,
        "check | to json --raw",
        r#"["undefined",true,"[1]",["a"]]"#,
    )?;
    Ok(())
}

#[test]
fn an_error_in_an_app_points_at_its_line_in_main_ts() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "boom",
        r#"// An app that throws.
interface Row { name: string }

export default command({
  name: "boom",
  description: "Throw",
  run(args, input: Row[]) {
    const first: Row = input[0];
    throw new TypeError(`no ${first.name}`);
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    let got = fails(
        &mut term,
        "[{name: ada}] | boom",
        "drsh::app::failed",
        "the app `boom` failed: TypeError: no ada",
    )?;
    let lines: Vec<&str> = got.lines().collect();
    assert!(lines[2].contains("main.ts:9:"), "{got}");
    assert!(lines[2].trim_start().starts_with("╭─["), "{got}");
    assert_eq!(
        lines[3], " 9 │     throw new TypeError(`no ${first.name}`);",
        "{got}"
    );
    assert!(lines[5].ends_with("╰── TypeError: no ada"), "{got}");
    still_works(&mut term)?;

    // A syntax error points at its line too.
    install(
        &dream,
        "typo",
        "export default command({\n  name: \"typo\",\n  description: \"x\",\n  run() { return 1 +; },\n});\n",
    )?;
    let got = fails(
        &mut term,
        "typo",
        "drsh::app::syntax",
        "the app `typo` does not compile: ",
    )?;
    assert!(
        got.lines().nth(2).is_some_and(|l| l.contains("main.ts:4:")),
        "{got}"
    );
    assert!(got.contains(" 4 │   run() { return 1 +; },"), "{got}");
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn an_app_must_be_defined_with_command() -> Result<(), Error> {
    let dream = Dream::start()?;
    let cases = [
        (
            "noexport",
            "const x = 1;\n",
            "main.ts has no `export default command({ … })`",
        ),
        (
            "plain",
            "export default { name: \"plain\" };\n",
            "the default export must be `command({ … })`",
        ),
        (
            "imports",
            "import fs from \"fs\";\nexport default command({ name: \"imports\", description: \"x\", run() {} });\n",
            "an app cannot import modules: main.ts is the whole app",
        ),
        (
            "norun",
            "export default command({ name: \"norun\", description: \"x\" });\n",
            "`run` must be a function: run(args, input) { … }",
        ),
        (
            "badtype",
            "export default command({ name: \"badtype\", description: \"x\", params: { n: { type: \"integer\" } }, run() {} });\n",
            "the param `n` has the type `integer`; a type is one of `any`, `string`",
        ),
        (
            "baddefault",
            "export default command({ name: \"baddefault\", description: \"x\", params: { n: { type: \"int\", default: \"ten\" } }, run() {} });\n",
            "the default of the param `n` is string, not an int",
        ),
        (
            "twice",
            "command({ name: \"twice\", description: \"x\", run() {} });\nexport default command({ name: \"twice\", description: \"x\", run() {} });\n",
            "main.ts calls command() more than once",
        ),
    ];
    for (name, source, _) in &cases {
        install(&dream, name, source)?;
    }
    let mut term = session(&dream)?;
    for (name, _, message) in &cases {
        let got = out(&mut term, name)?;
        assert!(got.starts_with("Error: drsh::app::"), "{name}: {got}");
        assert!(got.contains(message), "{name}: {got}");
        still_works(&mut term)?;
    }
    Ok(())
}

#[test]
fn input_past_the_size_limit_of_a_call_is_an_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "wordcount", WORDCOUNT)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        &format!("let s = \"{}\"", "x".repeat(60_000)),
        "",
    )?;
    let items = vec!["$s"; 75].join(", ");
    ok(&mut term, &format!("let big = [{items}]"), "")?;
    fails(
        &mut term,
        "$big | wordcount",
        "drsh::app::input_too_big",
        "the input of `wordcount` is too big: it is 4.5 MB as JSON, and an app call may get at most 4.2 MB",
    )?;
    still_works(&mut term)?;
    Ok(())
}
