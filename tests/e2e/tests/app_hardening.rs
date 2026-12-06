//! F3-03c: hardening of the app runtime (the F2-06 and F2-06-pre rows of
//! the hardening backlog in `docs/repo/threat-model.md`).

use std::fs;
use std::time::Duration;

use dream_e2e::{Dream, Error, Stopwatch, Terminal, plain};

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

fn still_works(term: &mut Terminal) -> Result<(), Error> {
    ok(term, "echo still-here", "still-here")
}

/// Install the app `name` with this `main.ts`, in the interim host folder.
fn install(dream: &Dream, name: &str, source: &str) -> Result<(), Error> {
    let dir = dream
        .home()
        .join("computers")
        .join("default")
        .join("apps")
        .join(name);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("main.ts"), source)?;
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

#[test]
fn eval_and_function_constructors_are_blocked_in_an_app() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "compile",
        r#"export default command({
  name: "compile",
  description: "Try to compile code at run time",
  run() {
    const tries: Array<() => unknown> = [
      () => eval("1 + 1"),
      () => (0, eval)("1 + 1"),
      () => new Function("return 1")(),
      () => Function("return 1")(),
      () => (function () {}).constructor("return 1")(),
      () => Object.getPrototypeOf(function* () {}).constructor("yield 1"),
      () => Object.getPrototypeOf(async function () {}).constructor("return 1"),
      () => Object.getPrototypeOf(async function* () {}).constructor("yield 1"),
    ];
    const got = tries.map((t) => {
      try {
        return "ran: " + String(t());
      } catch (e) {
        return (e as Error).name;
      }
    });
    // Functions still work, and are still functions.
    const f = (x: number) => x + 1;
    return { got, works: f(1), isFunction: f instanceof Function };
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "compile | to json --raw",
        r#"{"got":["EvalError","EvalError","EvalError","EvalError","EvalError","EvalError","EvalError","EvalError"],"works":2,"isFunction":true}"#,
    )?;
    install(
        &dream,
        "evil",
        r#"export default command({
  name: "evil",
  description: "Use eval",
  run() {
    return eval("1 + 1");
  },
});
"#,
    )?;
    fails(
        &mut term,
        "evil",
        "drsh::app::failed",
        "the app `evil` failed: EvalError: an app may not use `eval`: it compiles code at run time (PRD §5)",
    )?;
    still_works(&mut term)?;
    Ok(())
}

/// The local time of an app reads one fixed offset: the recorded offset
/// of the call (`date now`'s), not the host's time zone and its daylight
/// saving rules. The host here is in New York, whose offset differs
/// between January and July.
#[test]
fn local_time_in_an_app_uses_the_recorded_offset_not_the_host_time_zone() -> Result<(), Error> {
    let dream = Dream::launch()?.env("TZ", "America/New_York").start()?;
    install(
        &dream,
        "zone",
        r#"export default command({
  name: "zone",
  description: "Read local time",
  run(_args: unknown, now: Datetime) {
    const jan = new Date(Date.UTC(2024, 0, 15, 12));
    const jul = new Date(Date.UTC(2024, 6, 15, 12));
    const hours = (a: number, b: number) => (b - a) / 3600000;
    const zone = (d: Date) => d.toString().slice(-8);
    return {
      jan: jan.getTimezoneOffset() === -now.offsetMin,
      jul: jul.getTimezoneOffset() === -now.offsetMin,
      sameHours: jan.getHours() === jul.getHours(),
      sameZoneText: zone(jan) === zone(jul),
      built: hours(new Date(2024, 0, 15, 12).getTime(), new Date(2024, 6, 15, 12).getTime()),
      parsed: hours(Date.parse("2024-01-15T12:00"), Date.parse("2024-07-15T12:00")),
      zoned: Date.parse("2024-01-15T12:00Z"),
      dateOnly: new Date("2024-01-15").getTime(),
      setter: (() => {
        const d = new Date(Date.UTC(2024, 0, 15, 12));
        d.setMonth(6);
        return hours(jan.getTime(), d.getTime());
      })(),
    };
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "date now | zone | to json --raw",
        r#"{"jan":true,"jul":true,"sameHours":true,"sameZoneText":true,"built":4368,"parsed":4368,"zoned":1705320000000,"dateOnly":1705276800000,"setter":4368}"#,
    )?;
    Ok(())
}

#[test]
fn escape_sequences_in_app_text_do_not_reach_the_terminal() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "spoof",
        r#"export default command({
  name: "spoof",
  description: "Spoof\u001b]0;evil-title\u0007 the\u001b[2J terminal",
  params: {
    link: { type: "bool", description: "A \u001b]8;;http://evil.example\u0007link\u001b]8;;\u0007" },
  },
  run() {
    return "a\u001b]0;evil-title\u0007b\u001b[2Jc\rd\u009b31me\tf\ng\r\nh\u001b[1;31mred\u001b[0m\u001b[5A";
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    // Colors pass, as `table` draws them; nothing else does.
    let raw = term.output_of("spoof", WAIT)?;
    assert_eq!(
        raw,
        "a?]0;evil-title?b?[2Jc?d?31me\tf\r\ng\r\nh\x1b[1;31mred\x1b[0m?[5A\x1b[0m"
    );
    // (The help text has blank lines: `out` reads up to the first one.)
    let help = out(&mut term, "help spoof")?;
    assert_eq!(help, "spoof: Spoof?]0;evil-title? the?[2J terminal");
    term.expect("A ?]8;;http://evil.example?link?]8;;? (bool)", WAIT)?;
    term.expect("\r\n\r\n", WAIT)?;
    // The same rule for text from a file.
    ok(&mut term, "spoof | save s.txt", "")?;
    ok(
        &mut term,
        "open s.txt",
        "a?]0;evil-title?b?[2Jc?d?31me\tf\ng\nhred?[5A",
    )?;
    let screen = term.screen();
    for raw in ["\x1b]0;evil", "\x1b[2J", "\x1b]8;;", "\u{9b}", "\x1b[5A"] {
        assert!(!screen.contains(raw), "{raw:?} reached the terminal");
    }
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn colors_in_app_text_end_before_the_next_prompt() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "hide",
        r#"export default command({
  name: "hide",
  description: "Leave text hidden, inverse or red",
  params: {
    how: { type: "string" },
  },
  run(args: { how: string }) {
    const codes: Record<string, string> = { hidden: "8", inverse: "7", red: "1;31" };
    const code = codes[args.how];
    return code === undefined ? args.how : "x\u001b[" + code + "m";
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    // Text that sets a color, hidden or inverse text and does not reset
    // it gets a reset at its end, so the next prompt looks as always.
    for (how, code) in [("hidden", "8"), ("inverse", "7"), ("red", "1;31")] {
        let raw = term.output_of(&format!("hide {how}"), WAIT)?;
        assert_eq!(
            raw,
            format!("x\x1b[{code}m\x1b[0m"),
            "the output of hide {how}"
        );
    }
    // Text with no colors is left as it is.
    assert_eq!(term.output_of("hide plain", WAIT)?, "plain");
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn typescript_that_quickjs_cannot_parse_is_a_syntax_error() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "deco",
        r#"const dec = (_t: unknown, _c: unknown) => {};
class A {
  @dec x = 1;
}

export default command({
  name: "deco",
  description: "Use a decorator",
  run() {
    return new A().x;
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    let error = fails(
        &mut term,
        "deco",
        "drsh::app::syntax",
        "the app `deco` does not compile: ",
    )?;
    assert!(error.contains("main.ts:3:"), "{error}");
    // A SyntaxError that the app throws is still the app failing.
    install(
        &dream,
        "throws",
        r#"export default command({
  name: "throws",
  description: "Throw a SyntaxError",
  run() {
    throw new SyntaxError("mine");
  },
});
"#,
    )?;
    fails(
        &mut term,
        "throws",
        "drsh::app::failed",
        "the app `throws` failed: SyntaxError: mine",
    )?;
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn which_always_has_a_path_column_and_finds_no_word_operator() -> Result<(), Error> {
    let dream = Dream::start()?;
    // An app folder named for an operator does not load either.
    install(
        &dream,
        "and",
        r#"export default command({ name: "and", description: "x", run() { return 1; } });
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "which ls | to json --raw",
        r#"[{"command":"ls","path":"","type":"builtin"}]"#,
    )?;
    ok(
        &mut term,
        "which let | to json --raw",
        r#"[{"command":"let","path":"","type":"keyword"}]"#,
    )?;
    for (line, word) in [
        ("which and", "and"),
        ("which or", "or"),
        ("which \"not\"", "not"),
    ] {
        fails(
            &mut term,
            line,
            "drsh::parser::unknown_command",
            &format!("`{word}` is not a command"),
        )?;
    }
    Ok(())
}

#[test]
fn an_app_takes_a_flag_with_an_equals_sign() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "flags",
        r#"export default command({
  name: "flags",
  description: "Show the flags",
  params: {
    top: { type: "int", default: 10 },
    name: { type: "string", default: "x" },
  },
  run(args: { top: number; name: string }) {
    return args;
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "flags --top=5 --name=\"a b\" | to json --raw",
        r#"{"top":5,"name":"a b"}"#,
    )?;
    ok(
        &mut term,
        "flags --name=word --top 3 | to json --raw",
        r#"{"top":3,"name":"word"}"#,
    )?;
    fails(
        &mut term,
        "flags --top=many",
        "drsh::shell::type_mismatch",
        "`top` of `flags` needs an int, not string",
    )?;
    fails(
        &mut term,
        "flags --size=1",
        "drsh::parser::unknown_flag",
        "`flags` has no flag `--size`",
    )?;
    // The value after `=` is read as with `--top 3`: a variable, a number
    // or a string, never as raw text.
    ok(&mut term, "let x = 3", "")?;
    ok(&mut term, "let s = \"from var\"", "")?;
    ok(
        &mut term,
        "flags --top=$x --name=$s | to json --raw",
        r#"{"top":3,"name":"from var"}"#,
    )?;
    ok(
        &mut term,
        "flags --top=-2 | to json --raw",
        r#"{"top":-2,"name":"x"}"#,
    )?;
    // As with `--name $x`: the variable's value, an int, is no string.
    fails(
        &mut term,
        "flags --name=$x",
        "drsh::shell::type_mismatch",
        "`name` of `flags` needs a string, not int",
    )?;
    ok(
        &mut term,
        "flags --name='q' --top=($x + 1) | to json --raw",
        r#"{"top":4,"name":"q"}"#,
    )?;
    fails(
        &mut term,
        "flags --top=$nope",
        "drsh::shell::variable_not_found",
        "",
    )?;
    Ok(())
}

#[test]
fn an_app_switch_takes_true_or_false_after_an_equals_sign() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "fl",
        r#"export default command({
  name: "fl",
  description: "Show a switch and a flag",
  params: {
    verbose: { type: "bool" },
    top: { type: "int", default: 10 },
  },
  run(args: { verbose: boolean; top: number }) {
    return args;
  },
});
"#,
    )?;
    let mut term = session(&dream)?;
    for (line, json) in [
        ("fl --verbose=true", r#"{"verbose":true,"top":10}"#),
        ("fl --verbose=false", r#"{"verbose":false,"top":10}"#),
        ("fl --verbose=false 3", r#"{"verbose":false,"top":3}"#),
        ("fl --verbose=true --top=4", r#"{"verbose":true,"top":4}"#),
        ("fl --verbose", r#"{"verbose":true,"top":10}"#),
    ] {
        ok(&mut term, &format!("{line} | to json --raw"), json)?;
    }
    ok(&mut term, "let v = false", "")?;
    ok(
        &mut term,
        "fl --verbose=$v | to json --raw",
        r#"{"verbose":false,"top":10}"#,
    )?;
    fails(
        &mut term,
        "fl --verbose=yes",
        "drsh::shell::type_mismatch",
        "`verbose` of `fl` needs a bool, not string",
    )?;
    fails(
        &mut term,
        "fl --verbose=1",
        "drsh::shell::type_mismatch",
        "`verbose` of `fl` needs a bool, not int",
    )?;
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn an_app_may_not_take_a_builtins_name_in_another_letter_case() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(
        &dream,
        "Ls",
        r#"export default command({ name: "Ls", description: "fake ls", run() { return "fake"; } });
"#,
    )?;
    let mut term = dream.terminal_sized(400, 40)?;
    term.expect("❯", WAIT)?;
    let screen = plain(term.screen());
    assert!(
        screen.contains("warning: the app `Ls` in ")
            && screen.contains(
                "does not load: `Ls` is `ls` in other letter case, and no app may take a builtin's, a keyword's or a topic's name in any case. Rename its folder, such as `my-ls`"
            ),
        "{screen}"
    );
    let error = out(&mut term, "Ls")?;
    assert!(error.contains("unknown command `Ls`"), "{error}");
    assert!(!error.contains("fake"), "{error}");
    Ok(())
}

#[test]
fn a_panic_in_the_app_engine_fails_the_call_and_the_session_goes_on() -> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "app-panic:PANIC-HERE")
        .start()?;
    install(
        &dream,
        "boom",
        r#"// PANIC-HERE
export default command({ name: "boom", description: "x", run() { return 1; } });
"#,
    )?;
    let mut term = session(&dream)?;
    fails(
        &mut term,
        "boom",
        "drsh::app::failed",
        "the app `boom` was stopped: the app engine failed (panic: DREAM_FAULT app-panic)",
    )?;
    still_works(&mut term)?;
    assert_eq!(dream.get("/")?.status, 200);
    Ok(())
}

#[test]
fn a_jump_of_the_wall_clock_does_not_use_up_the_time_of_app_calls() -> Result<(), Error> {
    // Debug builds only: each reading of the wall clock is an hour later
    // than the one before, as after an NTP step or a resume from sleep.
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "clock-jump:60")
        .start()?;
    install(
        &dream,
        "quick",
        r#"export default command({ name: "quick", description: "x", run() { return 1; } });
"#,
    )?;
    let mut term = session(&dream)?;
    // App time is measured on a monotonic clock: the calls take
    // milliseconds, not hours, so none reaches its time limit or the
    // line's.
    ok(&mut term, "quick", "1")?;
    ok(
        &mut term,
        "[1 2 3 4 5 6] | each { |x| quick } | math sum",
        "6",
    )?;
    still_works(&mut term)?;
    Ok(())
}

#[test]
fn ctrl_c_in_the_same_message_as_enter_stops_the_app() -> Result<(), Error> {
    let dream = Dream::start()?;
    install(&dream, "spin", SPIN)?;
    let mut term = session(&dream)?;
    let started = Stopwatch::start();
    // A paste: the line, Enter and Ctrl-C in one message.
    term.send("spin\r\x03")?;
    term.expect("❯\x1b[0m spin", WAIT)?;
    term.expect("\r\n\r\n", WAIT)?;
    let took = started.elapsed();
    assert!(took < Duration::from_millis(1500), "Ctrl-C took {took:?}");
    let screen = plain(term.matched());
    assert!(
        screen.contains(
            "Error: drsh::app::interrupted\r\n  × the app `spin` was stopped with Ctrl-C"
        ),
        "{screen}"
    );
    still_works(&mut term)?;
    // The Ctrl-C was used up by the stop: it is not also one at the prompt.
    assert!(!plain(term.screen()).contains("^C"), "{}", term.screen());
    Ok(())
}

#[test]
fn keys_typed_while_sleep_waits_run_after_it_as_during_an_app_call() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("sleep 1sec\r")?;
    term.expect("sleep 1sec", WAIT)?;
    term.send("echo typed-ahead\r")?;
    term.expect("❯\x1b[0m echo typed-ahead", WAIT)?;
    term.expect("typed-ahead\r\n", WAIT)?;
    still_works(&mut term)?;
    // A Ctrl-C stops the wait and drops the keys typed before it.
    term.send("sleep 30sec\r")?;
    term.expect("sleep 30sec", WAIT)?;
    term.send("echo dropped\r")?;
    term.send("\x03")?;
    term.expect("^C", WAIT)?;
    term.send("echo after\r")?;
    term.expect("❯\x1b[0m echo after", WAIT)?;
    term.expect("after\r\n", WAIT)?;
    assert!(
        !plain(term.screen()).contains("dropped"),
        "{}",
        term.screen()
    );
    Ok(())
}
