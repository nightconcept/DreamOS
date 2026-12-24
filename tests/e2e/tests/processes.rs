//! F6-01: the app contract, PRD §5's Process interface. An app with a
//! state, `export default app({ name, init, update, view })`, starts with
//! `run`, takes messages through `app send` and the port's `app.send`,
//! keeps its state in the journal across restarts, kernel swaps and
//! supervisor upgrades, survives a throwing `update`, and picks up an edit
//! of `main.ts` at its next message.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dream_e2e::swap::{base64, built_kernel, receipt, sha256};
use dream_e2e::{Dream, Error, Terminal, dream_bin, plain, wait_for};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

const COUNTER: &str = r#"type State = { count: number };

export default app({
  name: "counter",
  description: "Count the messages up",
  init() {
    return { state: { count: 0 }, effects: [] };
  },
  update(state: State, msg: any) {
    if (msg === "boom") throw new Error("boom: no such message");
    if (msg === "bare") return state.count + 1;
    return { state: { count: state.count + msg.add }, effects: [] };
  },
  view(state: State) {
    return `count: ${state.count}`;
  },
});
"#;

const COUNTER_BY_TEN: &str = r#"export default app({
  name: "counter",
  description: "Count the messages up, ten at a time",
  init() {
    return { state: { count: 1000 }, effects: [] };
  },
  update(state: { count: number }, msg: { add: number }) {
    return { state: { count: state.count + 10 * msg.add }, effects: [] };
  },
  view(state: { count: number }) {
    return `count: ${state.count} (by ten)`;
  },
});
"#;

const FRESH: &str = r#"let calls = 0;

export default app({
  name: "fresh",
  abi: "1.1",
  init() {
    return { state: [], effects: [] };
  },
  update(state: number[], msg: string) {
    calls += 1;
    if (msg === "spin") for (;;) {}
    if (msg === "peek") return { state: [...state, sys.fs.read("~/note.txt")], effects: [] };
    return { state: [...state, calls], effects: [] };
  },
});
"#;

const READER: &str = r#"export default app({
  name: "reader",
  abi: "1.1",
  caps: ["fs.read"],
  init() {
    return { state: "", effects: [] };
  },
  update(state: string, msg: string) {
    return { state: sys.fs.read(msg), effects: [] };
  },
});
"#;

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(160, 40)?;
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
    assert_eq!(got.matches("Error: drsh::").count(), 1, "one error: {got}");
    Ok(got)
}

fn running_apps(term: &mut Terminal) -> Result<String, Error> {
    out(term, "ps | where kind == app | get name | to json --raw")
}

fn rpc_error(dream: &Dream, method: &str, params: Value) -> Result<Value, Error> {
    let reply = dream.rpc(method, params)?;
    assert!(reply.get("result").is_none(), "{method} failed: {reply}");
    Ok(reply["error"].clone())
}

fn mcp(dream: &Dream, method: &str, params: Value) -> Result<Value, Error> {
    let auth = format!("Bearer {}", dream.token()?);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let response = dream.post(
        "/mcp",
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ],
        &body.to_string(),
    )?;
    assert_eq!(response.status, 200, "{method}: {}", response.body);
    Ok(response.json()?["result"].clone())
}

#[test]
fn an_app_starts_takes_messages_and_stops_with_its_state_kept() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "apps | get name | to json --raw",
        r#"["counter"]"#,
    )?;
    ok(&mut term, running_apps_line(), "[]")?;

    ok(&mut term, "run counter", "count: 0")?;
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    ok(
        &mut term,
        "ps | where kind == app | get 0.idle | describe",
        "duration",
    )?;
    ok(&mut term, "app send counter {add: 2} | get count", "2")?;
    ok(
        &mut term,
        "app send counter {add: 3} | to json --raw",
        r#"{"count":5}"#,
    )?;
    ok(&mut term, "app state counter | get count", "5")?;
    fails(
        &mut term,
        "run counter",
        "drsh::app::running",
        "the app `counter` is running already",
    )?;
    fails(
        &mut term,
        "counter",
        "drsh::app::not_a_command",
        "`counter` is an app({ … }) with a state, not a command: a pipeline cannot call it",
    )?;
    let help = dream.rpc_result("shell.run", json!({ "line": "help counter" }))?;
    let help = help["value"].as_str().unwrap_or_default();
    assert!(
        help.starts_with(
            "counter: Count the messages up\n\nUsage:\n  run counter\n  app send counter <msg>\n"
        ),
        "{help}"
    );

    ok(&mut term, "kill counter", "")?;
    ok(&mut term, running_apps_line(), "[]")?;
    ok(&mut term, "app state counter | get count", "5")?;
    fails(
        &mut term,
        "app send counter {add: 1}",
        "drsh::app::not_running",
        "the app `counter` is not running",
    )?;
    fails(
        &mut term,
        "kill counter",
        "drsh::shell::process_not_found",
        "the app `counter` is not running",
    )?;

    ok(&mut term, "run counter", "count: 5")?;
    let id = out(&mut term, "ps | where kind == app | get 0.id")?;
    ok(&mut term, &format!("kill {id}"), "")?;
    ok(&mut term, running_apps_line(), "[]")?;
    ok(&mut term, "app state counter | get count", "5")?;

    dream.install_app(
        "plain",
        "export default command({ name: \"plain\", description: \"x\", run() { return 1; } });\n",
    )?;
    fails(
        &mut term,
        "run plain",
        "drsh::app::not_a_process",
        "`plain` is a command, not an app({ … }) with a state",
    )?;
    fails(
        &mut term,
        "app state nothing-here",
        "drsh::app::not_running",
        "the app `nothing-here` has no state: it never ran",
    )?;
    Ok(())
}

fn running_apps_line() -> &'static str {
    "ps | where kind == app | get name | to json --raw"
}

#[test]
fn ps_shows_the_name_column_only_while_apps_run() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "ps | columns | to json --raw",
        r#"["id","kind","started","idle"]"#,
    )?;
    ok(&mut term, "run counter", "count: 0")?;
    ok(
        &mut term,
        "ps | columns | to json --raw",
        r#"["id","kind","name","started","idle"]"#,
    )?;
    ok(
        &mut term,
        "ps | get kind | to json --raw",
        r#"["agent","browser","app"]"#,
    )?;
    ok(
        &mut term,
        "open /sys/procs | where kind == app | get name | to json --raw",
        r#"["counter"]"#,
    )?;
    Ok(())
}

#[test]
fn the_state_and_the_running_app_come_back_after_a_restart() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "run counter", "count: 0")?;
    ok(&mut term, "app send counter {add: 7} | get count", "7")?;
    drop(term);
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    ok(&mut term, "app state counter | get count", "7")?;
    ok(&mut term, "app send counter {add: 1} | get count", "8")?;
    ok(&mut term, "kill counter", "")?;
    drop(term);
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, running_apps_line(), "[]")?;
    ok(&mut term, "app state counter | get count", "8")?;
    ok(&mut term, "run counter", "count: 8")?;
    Ok(())
}

#[test]
fn a_throwing_update_keeps_the_old_state_and_the_app_running() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "run counter", "count: 0")?;
    ok(&mut term, "app send counter {add: 4} | get count", "4")?;
    let got = fails(
        &mut term,
        "app send counter boom",
        "drsh::app::failed",
        "the app `counter` failed: Error: boom: no such message",
    )?;
    assert!(
        got.contains("main.ts:10:"),
        "the error points at main.ts: {got}"
    );
    ok(&mut term, "app state counter | get count", "4")?;
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    fails(
        &mut term,
        "app send counter bare",
        "drsh::app::bad_transition",
        "the update() of the app `counter` returned int; it must return a transition, { state, effects: [] }",
    )?;
    ok(&mut term, "app state counter | get count", "4")?;
    ok(&mut term, "app send counter {add: 1} | get count", "5")?;

    let error = rpc_error(
        &dream,
        "app.send",
        json!({ "app": "counter", "msg": "boom" }),
    )?;
    assert_eq!(error["code"], -32000, "{error}");
    assert_eq!(error["data"]["name"], "drsh::app::failed", "{error}");
    assert!(
        error["data"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("boom: no such message")),
        "{error}"
    );
    let state = dream.rpc_result("app.state", json!({ "app": "counter" }))?;
    assert_eq!(state["value"], json!({ "count": 5 }), "{state}");
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    Ok(())
}

#[test]
fn each_update_runs_in_a_fresh_sandbox_with_the_limits_of_an_app_call() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("fresh", FRESH)?;
    dream.install_app("reader", READER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "'a note' | save note.txt", "")?;
    ok(&mut term, "run fresh | to json --raw", "[]")?;
    ok(&mut term, "app send fresh one | to json --raw", "[1]")?;
    ok(&mut term, "app send fresh two | to json --raw", "[1,1]")?;
    fails(
        &mut term,
        "app send fresh spin",
        "drsh::app::time_limit",
        "the app `fresh` was stopped: it ran past its time limit of 2 s",
    )?;
    fails(
        &mut term,
        "app send fresh peek",
        "drsh::sys::denied",
        "the app `fresh` failed: `fs.read` needs the `fs.read` capability",
    )?;
    ok(&mut term, "app state fresh | to json --raw", "[1,1]")?;
    assert_eq!(running_apps(&mut term)?, r#"["fresh"]"#);
    ok(&mut term, "run reader | to json --raw", r#""""#)?;
    ok(&mut term, "app send reader ~/note.txt", "a note")?;
    ok(
        &mut term,
        "open /sys/audit | where app == reader | get call | to json --raw",
        r#"["fs.read"]"#,
    )?;
    Ok(())
}

#[test]
fn an_edit_to_main_ts_takes_effect_at_the_next_message_and_the_state_stays() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "run counter", "count: 0")?;
    ok(&mut term, "app send counter {add: 2} | get count", "2")?;
    dream.install_app("counter", COUNTER_BY_TEN)?;
    ok(&mut term, "app state counter | get count", "2")?;
    ok(&mut term, "app send counter {add: 1} | get count", "12")?;
    ok(&mut term, "kill counter; run counter", "count: 12 (by ten)")?;
    dream.install_app(
        "counter",
        "export default app({ name: \"counter\", init() { return { state: 0, effects: [] }; }, update(s) { return { state: s +; } } });\n",
    )?;
    fails(
        &mut term,
        "app send counter {add: 1}",
        "drsh::app::syntax",
        "the app `counter` does not compile: ",
    )?;
    ok(&mut term, "app state counter | get count", "12")?;
    dream.install_app("counter", COUNTER)?;
    ok(&mut term, "app send counter {add: 1} | get count", "13")?;
    Ok(())
}

#[test]
fn agents_send_messages_and_read_the_state_through_rpc_and_mcp() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let ran = dream.rpc_result("shell.run", json!({ "line": "run counter" }))?;
    assert_eq!(ran["value"], "count: 0", "{ran}");

    let sent = dream.rpc_result("app.send", json!({ "app": "counter", "msg": { "add": 3 } }))?;
    assert_eq!(sent["value"], json!({ "count": 3 }), "{sent}");
    let by_position = dream.rpc_result("app.send", json!(["counter", { "add": 1 }]))?;
    assert_eq!(by_position["value"], json!({ "count": 4 }), "{by_position}");
    let state = dream.rpc_result("app.state", json!({ "app": "counter" }))?;
    assert_eq!(state["value"], json!({ "count": 4 }), "{state}");

    let missing = rpc_error(&dream, "app.send", json!({ "app": "counter" }))?;
    assert_eq!(missing["code"], -32602, "{missing}");
    let unknown = rpc_error(&dream, "app.state", json!({ "app": "nope" }))?;
    assert_eq!(
        unknown["data"]["name"], "drsh::app::not_running",
        "{unknown}"
    );

    let tools = mcp(&dream, "tools/list", json!({}))?;
    let listed = |name: &str| {
        tools["tools"]
            .as_array()
            .and_then(|all| all.iter().find(|t| t["name"] == name))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let send = listed("dream_app_send");
    assert_eq!(
        send["inputSchema"]["required"],
        json!(["app", "msg"]),
        "{send}"
    );
    assert!(
        send["inputSchema"]["properties"]["msg"]["type"].is_null(),
        "{send}"
    );
    assert_eq!(
        listed("dream_app_state")["inputSchema"]["required"],
        json!(["app"])
    );

    let called = mcp(
        &dream,
        "tools/call",
        json!({ "name": "dream_app_send", "arguments": { "app": "counter", "msg": { "add": 6 } } }),
    )?;
    assert_eq!(called["isError"], false, "{called}");
    assert_eq!(
        called["structuredContent"]["value"],
        json!({ "count": 10 }),
        "{called}"
    );
    let read = mcp(
        &dream,
        "tools/call",
        json!({ "name": "dream_app_state", "arguments": { "app": "counter" } }),
    )?;
    assert_eq!(
        read["structuredContent"]["value"],
        json!({ "count": 10 }),
        "{read}"
    );
    let thrown = mcp(
        &dream,
        "tools/call",
        json!({ "name": "dream_app_send", "arguments": { "app": "counter", "msg": "boom" } }),
    )?;
    assert_eq!(thrown["isError"], true, "{thrown}");
    let read = mcp(
        &dream,
        "tools/call",
        json!({ "name": "dream_app_state", "arguments": { "app": "counter" } }),
    )?;
    assert_eq!(
        read["structuredContent"]["value"],
        json!({ "count": 10 }),
        "{read}"
    );

    let mut term = session(&dream)?;
    ok(&mut term, "app state counter | get count", "10")?;
    Ok(())
}

#[test]
fn the_types_of_an_app_with_a_state_are_in_sys_apps_d_ts() -> Result<(), Error> {
    let dream = Dream::start()?;
    let types = dream.rpc_result("fs.read", json!({ "path": "/sys/apps.d.ts" }))?;
    let text = types["value"].as_str().unwrap_or_default();
    for part in [
        "export interface Process<S extends Value = Value, M extends Value = Value> {",
        "init(): Transition<S>;",
        "update(state: Readonly<S>, msg: Readonly<M>): Transition<S>;",
        "view?(state: Readonly<S>): Surface;",
        "export type Transition<S extends Value = Value> = Readonly<{",
        "effects: readonly Effect[];",
        "export function app<S extends Value = Value, M extends Value = Value>(",
        "declare const app: typeof import(\"dream\").app;",
    ] {
        assert!(text.contains(part), "{part} in /sys/apps.d.ts");
    }
    Ok(())
}

#[test]
fn a_running_app_and_its_state_survive_a_kernel_swap() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(&mut term, "run counter", "count: 0")?;
    ok(&mut term, "app send counter {add: 6} | get count", "6")?;
    let bytes = fs::read(built_kernel())?;
    let reply =
        dream.stage(json!({ "wasm": base64(&bytes), "receipt": receipt("kernel", &bytes) }))?;
    assert!(reply.get("error").is_none(), "{reply}");
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    assert_eq!(status["kernel"]["source"], "staged", "{status}");
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    ok(&mut term, "app send counter {add: 1} | get count", "7")?;
    Ok(())
}

fn upgrade_binary(dir: &Path) -> Result<(PathBuf, Value), Error> {
    let path = dir.join(format!("dream-next{}", std::env::consts::EXE_SUFFIX));
    if fs::hard_link(dream_bin(), &path).is_err() {
        fs::copy(dream_bin(), &path)?;
    }
    let receipt = json!({
        "format": "dream-receipt/1",
        "module": "supervisor",
        "sha256": sha256(&fs::read(&path)?),
        "suite": { "result": "pass", "passed": 1, "failed": 0 },
    });
    Ok((path, receipt))
}

#[test]
fn a_running_app_and_its_state_survive_a_supervisor_upgrade() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let ran = dream.rpc_result("shell.run", json!({ "line": "run counter" }))?;
    assert_eq!(ran["value"], "count: 0", "{ran}");
    dream.rpc_result("app.send", json!({ "app": "counter", "msg": { "add": 9 } }))?;
    let temp = tempfile::tempdir_in(dream_bin().parent().unwrap_or(Path::new(".")))?;
    let (binary, receipt) = upgrade_binary(temp.path())?;
    let reply = dream.rpc_as(
        true,
        "supervisor.upgrade",
        json!({ "binary": binary.display().to_string(), "receipt": receipt }),
    )?;
    assert!(reply.get("error").is_none(), "{reply}");
    let id = reply["result"]["value"]["id"].clone();
    let record = wait_for("the launcher's record of the upgrade", WAIT, || {
        let Ok(status) = dream.rpc("supervisor.status", json!({})) else {
            return Ok(None);
        };
        let log = status["result"]["value"]["log"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(log
            .into_iter()
            .rev()
            .find(|r| r["id"] == id && r["by"] == "launcher"))
    })?;
    assert_eq!(record["outcome"], "upgraded", "{record}");
    let state = dream.rpc("app.state", json!({ "app": "counter" }))?;
    assert_eq!(state["result"]["value"], json!({ "count": 9 }), "{state}");
    let mut term = session(&dream)?;
    assert_eq!(running_apps(&mut term)?, r#"["counter"]"#);
    ok(&mut term, "app send counter {add: 1} | get count", "10")?;
    Ok(())
}
