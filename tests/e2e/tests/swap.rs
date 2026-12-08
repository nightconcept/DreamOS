//! F9-04: the port stages a kernel (or a signed shell) with its test
//! receipt; the supervisor checks it, replays recent lines on it in a
//! shadow, activates it live at an event boundary, watches it, and rolls
//! it back to the last known good kernel when it fails.

use std::fs;
use std::time::Duration;

use dream_e2e::swap::{
    base64, built_kernel, built_shell, fixture_kernel, receipt, rpc_at, sha256, sign,
};
use dream_e2e::{Dream, Error, Terminal, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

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

fn stage_kernel(dream: &Dream, bytes: &[u8]) -> Result<Value, Error> {
    dream.stage(json!({ "wasm": base64(bytes), "receipt": receipt("kernel", bytes) }))
}

fn refusal(reply: &Value) -> String {
    assert!(reply.get("result").is_none(), "not refused: {reply}");
    reply["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn activated(reply: &Value) -> String {
    assert!(reply.get("error").is_none(), "refused: {reply}");
    reply["result"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn last_event(dream: &Dream) -> Result<Value, Error> {
    let status = dream.kernel_status()?;
    Ok(status["log"]
        .as_array()
        .and_then(|log| log.last())
        .cloned()
        .unwrap_or(Value::Null))
}

#[test]
fn a_good_kernel_swaps_live_and_every_session_and_its_state_survives() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut first = session(&dream)?;
    let mut second = session(&dream)?;
    ok(&mut first, "let x = 41", "")?;
    ok(&mut first, "\"before\" | save before.txt", "")?;
    ok(&mut second, "cd /tmp; let y = [1 2]", "")?;
    first.send("sleep 3sec; \"waited\" | save waited.txt\r")?;
    let bytes = fs::read(built_kernel())?;
    let reply = stage_kernel(&dream, &bytes)?;
    let text = activated(&reply);
    assert!(text.starts_with("activated the kernel "), "{text}");
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "staged", "{status}");
    assert_eq!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    assert!(status["kernel"]["watched_until"].is_object(), "{status}");
    assert!(status["kernel"]["known_good"].is_string(), "{status}");
    first.expect("waited.txt", WAIT)?;
    first.expect("❯", WAIT)?;
    ok(&mut first, "$x + 1", "42")?;
    ok(&mut first, "open waited.txt", "waited")?;
    ok(&mut first, "open before.txt", "before")?;
    ok(&mut second, "pwd", "/tmp")?;
    ok(&mut second, "$y | length", "2")?;
    ok(&mut second, "\"after\" | save /home/after.txt", "")?;
    ok(
        &mut first,
        "[(ls).name] | to text",
        "[\"after.txt\", \"before.txt\", \"waited.txt\"]",
    )?;
    let event = last_event(&dream)?;
    assert_eq!(event["op"], "stage", "{event}");
    assert_eq!(event["by"], "admin", "{event}");
    assert_eq!(event["outcome"], "activated", "{event}");
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "stored")?;
    ok(&mut term, "open /home/after.txt", "after")?;
    Ok(())
}

#[test]
fn input_typed_while_a_kernel_swaps_is_queued_and_none_is_lost() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"a\" | save a.txt", "")?;
    let bytes = fs::read(built_kernel())?;
    let (url, token, key) = (dream.url().to_owned(), dream.token()?, dream.admin_key()?);
    let typed = std::thread::scope(|scope| -> Result<(), Error> {
        let staging = scope.spawn(|| {
            rpc_at(
                &url,
                &token,
                Some(&key),
                "kernel.stage",
                json!({ "wasm": base64(&bytes), "receipt": receipt("kernel", &bytes) }),
            )
        });
        for n in 0..20 {
            term.send(&format!("\"{n}\" | save n{n}.txt\r"))?;
        }
        let reply = staging
            .join()
            .map_err(|_| Error::new("the staging thread panicked"))??;
        activated(&reply);
        Ok(())
    });
    typed?;
    ok(&mut term, "ls | length", "21")?;
    ok(&mut term, "open n19.txt", "19")?;
    Ok(())
}

#[test]
fn a_swap_to_a_kernel_with_a_smaller_file_limit_changes_the_rule_live() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"x\" | save small.txt", "")?;
    let big = "0123456789".repeat(200);
    dream.rpc_result("fs.write", json!({ "path": "/home/old.txt", "text": big }))?;
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &bytes)?);
    let got = out(&mut term, &format!("\"{big}\" | save big.txt"))?;
    assert!(
        got.contains("larger than 1 KiB") || got.contains("1024"),
        "the new kernel's file limit holds: {got}"
    );
    ok(&mut term, "open small.txt", "x")?;
    ok(
        &mut term,
        "\"still fine\" | save fine.txt; open fine.txt",
        "still fine",
    )?;
    Ok(())
}

#[test]
fn a_kernel_without_a_matching_receipt_is_refused_and_every_attempt_is_audited() -> Result<(), Error>
{
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let bytes = fs::read(built_kernel())?;
    let none = refusal(&dream.stage(json!({ "wasm": base64(&bytes) }))?);
    assert!(none.contains("it has no test receipt"), "{none}");
    let other = b"another artifact";
    let wrong = refusal(&dream.stage(json!({
        "wasm": base64(&bytes),
        "receipt": receipt("kernel", other),
    }))?);
    assert!(
        wrong.contains("its test receipt is for the artifact"),
        "{wrong}"
    );
    let mut failing = receipt("kernel", &bytes);
    failing["suite"] = json!({ "result": "fail", "passed": 1, "failed": 3 });
    let failed = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": failing }))?);
    assert!(failed.contains("passing e2e suite"), "{failed}");
    let mut no_golden = receipt("kernel", &bytes);
    no_golden["golden"] = json!({ "1.0": "pass" });
    let golden = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": no_golden }))?);
    assert!(
        golden.contains("no passing ABI golden tests for 1.1"),
        "{golden}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    let log = status["log"].as_array().cloned().unwrap_or_default();
    assert_eq!(log.len(), 4, "{status}");
    for event in &log {
        assert_eq!(event["by"], "admin", "{event}");
        assert!(
            event["outcome"]
                .as_str()
                .is_some_and(|o| o.starts_with("refused: ")),
            "{event}"
        );
    }
    let shown = out(&mut term, "kernel status | get log | length")?;
    assert_eq!(shown, "4");
    Ok(())
}

#[test]
fn staging_needs_the_administrator_capability_not_only_the_agent_token() -> Result<(), Error> {
    let dream = Dream::start()?;
    let bytes = fs::read(built_kernel())?;
    let reply = dream.rpc_as(
        false,
        "kernel.stage",
        json!({ "wasm": base64(&bytes), "receipt": receipt("kernel", &bytes) }),
    )?;
    assert_eq!(reply["error"]["code"], -32004, "{reply}");
    assert!(
        refusal(&reply).contains("administrator capability"),
        "{reply}"
    );
    let event = last_event(&dream)?;
    assert_eq!(event["by"], "agent", "{event}");
    assert_eq!(event["op"], "stage", "{event}");
    let rollback = dream.rpc_as(false, "kernel.rollback", json!({}))?;
    assert_eq!(rollback["error"]["code"], -32004, "{rollback}");
    let ran = dream.rpc_result("shell.run", json!({ "line": "kernel rollback" }));
    let Err(why) = ran else {
        panic!("an agent's session rolled the kernel back");
    };
    assert!(
        why.to_string()
            .contains("an agent's session cannot roll back"),
        "{why}"
    );
    let mcp = dream.post(
        "/mcp",
        &[
            ("Authorization", &format!("Bearer {}", dream.token()?)),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "dream_kernel_stage",
                "arguments": {
                    "wasm": base64(&bytes),
                    "receipt": receipt("kernel", &bytes).to_string(),
                },
            },
        })
        .to_string(),
    )?;
    let mcp = mcp.json()?;
    assert_eq!(mcp["result"]["isError"], true, "{mcp}");
    assert!(
        mcp["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.contains("administrator capability")),
        "{mcp}"
    );
    assert_eq!(dream.kernel_status()?["kernel"]["source"], "built-in");
    Ok(())
}

#[test]
fn the_mcp_tool_stages_a_kernel_with_the_administrator_capability() -> Result<(), Error> {
    let dream = Dream::start()?;
    let bytes = fs::read(built_kernel())?;
    let mcp = dream.post(
        "/mcp",
        &[
            ("Authorization", &format!("Bearer {}", dream.token()?)),
            ("Dream-Admin", &dream.admin_key()?),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "dream_kernel_stage",
                "arguments": {
                    "wasm": base64(&bytes),
                    "receipt": receipt("kernel", &bytes).to_string(),
                },
            },
        })
        .to_string(),
    )?;
    let mcp = mcp.json()?;
    assert_eq!(mcp["result"]["isError"], false, "{mcp}");
    assert_eq!(dream.kernel_status()?["kernel"]["source"], "staged");
    Ok(())
}

#[test]
fn a_kernel_that_does_not_serve_the_shells_abi_is_refused() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let bytes = fs::read(fixture_kernel("old-abi")?)?;
    let mut old = receipt("kernel", &bytes);
    old["golden"] = json!({ "1.0": "pass" });
    let why = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": old }))?);
    assert!(
        why.contains("the shell needs syscall ABI 1.1, and this kernel serves 1.0"),
        "{why}"
    );
    assert_eq!(dream.kernel_status()?["kernel"]["source"], "built-in");
    ok(&mut term, "1 + 1", "2")?;
    Ok(())
}

#[test]
fn a_kernel_whose_shadow_replay_differs_is_refused_with_no_real_effects() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"lower case\" | save note.txt", "")?;
    ok(&mut term, "open note.txt", "lower case")?;
    let bytes = fs::read(fixture_kernel("diverge")?)?;
    let why = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        why.contains("its shadow replay of recent lines differs from the kernel that runs, at `open note.txt`"),
        "{why}"
    );
    assert!(why.contains("LOWER CASE"), "{why}");
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    ok(&mut term, "open note.txt", "lower case")?;
    ok(&mut term, "[(ls).name] | to text", "[\"note.txt\"]")?;
    Ok(())
}

#[test]
fn a_kernel_that_fails_its_health_check_is_rolled_back_and_sessions_survive() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 7", "")?;
    let bytes = fs::read(fixture_kernel("unhealthy")?)?;
    let why = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        why.contains("failed its health check")
            && why.contains("rolled back to the last known good kernel"),
        "{why}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    assert_ne!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    let log = status["log"].as_array().cloned().unwrap_or_default();
    let rollback = log
        .iter()
        .find(|e| e["op"] == "rollback")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(rollback["by"], "supervisor", "{status}");
    ok(&mut term, "$kept", "7")?;
    ok(
        &mut term,
        "\"after\" | save after.txt; open after.txt",
        "after",
    )?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    Ok(())
}

#[test]
fn a_kernel_that_traps_in_its_watch_window_is_rolled_back_automatically() -> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "kernel-trap:boom")
        .start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 3", "")?;
    let bytes = fs::read(built_kernel())?;
    activated(&stage_kernel(&dream, &bytes)?);
    let got = out(&mut term, "\"x\" | save boom.txt")?;
    assert!(got.starts_with("Error: dream::kernel::trap"), "{got}");
    dream.expect_stderr("Dream went back to the last known good kernel", WAIT)?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    let event = last_event(&dream)?;
    assert_eq!(event["op"], "rollback", "{event}");
    assert_eq!(event["by"], "supervisor", "{event}");
    ok(&mut term, "$kept", "3")?;
    ok(&mut term, "\"y\" | save fine.txt; open fine.txt", "y")?;
    Ok(())
}

#[test]
fn kernel_rollback_goes_back_to_the_last_known_good_kernel() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let none = out(&mut term, "kernel rollback")?;
    assert!(
        none.contains("there is no known good kernel to go back to"),
        "{none}"
    );
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &bytes)?);
    ok(&mut term, "let x = 5", "")?;
    let rolled = out(&mut term, "kernel rollback")?;
    assert!(
        rolled.contains("rolls back to the last known good one"),
        "{rolled}"
    );
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    ok(&mut term, "$x", "5")?;
    let big = "0123456789".repeat(200);
    ok(&mut term, &format!("\"{big}\" | save big.txt"), "")?;
    activated(&stage_kernel(&dream, &bytes)?);
    let port = dream.rpc_as(true, "kernel.rollback", json!({}))?;
    assert!(port.get("error").is_none(), "{port}");
    assert_eq!(
        port["result"]["value"]["kernel"]["source"], "built-in",
        "{port}"
    );
    let event = last_event(&dream)?;
    assert_eq!(event["op"], "rollback", "{event}");
    assert_eq!(event["by"], "admin", "{event}");
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    Ok(())
}

#[test]
fn a_signed_shell_swaps_live_and_sessions_keep_their_state() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut first = session(&dream)?;
    let mut second = session(&dream)?;
    ok(&mut first, "let x = 10", "")?;
    ok(&mut second, "cd /tmp; let y = \"kept\"", "")?;
    let bytes = fs::read(built_shell())?;
    let reply = dream.stage(json!({
        "module": "shell",
        "wasm": base64(&bytes),
        "receipt": receipt("shell", &bytes),
        "signature": base64(&sign(&bytes)),
    }))?;
    let text = activated(&reply);
    assert!(text.starts_with("activated the shell "), "{text}");
    ok(&mut first, "$x * 2", "20")?;
    ok(&mut second, "pwd", "/tmp")?;
    ok(&mut second, "$y", "kept")?;
    ok(&mut first, "kernel status | get shell.source", "staged")?;
    let mut third = session(&dream)?;
    ok(&mut third, "1 + 2", "3")?;
    let rolled = out(&mut first, "kernel rollback --shell")?;
    assert!(rolled.contains("rolled the shell back"), "{rolled}");
    ok(&mut first, "$x", "10")?;
    ok(&mut first, "kernel status | get shell.source", "built-in")?;
    Ok(())
}

#[test]
fn a_signed_shell_signed_by_the_release_script_is_accepted() -> Result<(), Error> {
    let dream = Dream::start()?;
    let shell = built_shell();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let seed = dream.home().join("release.seed");
    fs::write(&seed, dream_e2e::swap::TEST_RELEASE_SEED)?;
    let signed = std::process::Command::new("python3")
        .arg(root.join("scripts").join("ed25519.py"))
        .arg("sign")
        .arg(&seed)
        .arg(&shell)
        .output()?;
    assert!(signed.status.success(), "{signed:?}");
    let hex = String::from_utf8_lossy(&signed.stdout).trim().to_owned();
    let signature: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect();
    let bytes = fs::read(&shell)?;
    assert_eq!(
        signature,
        sign(&bytes),
        "the script signs as the release key does"
    );
    activated(&dream.stage(json!({
        "module": "shell",
        "wasm": base64(&bytes),
        "receipt": receipt("shell", &bytes),
        "signature": base64(&signature),
    }))?);
    Ok(())
}

#[test]
fn an_unsigned_shell_is_refused_even_with_the_administrator_capability() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let bytes = fs::read(built_shell())?;
    let unsigned = refusal(&dream.stage(json!({
        "module": "shell",
        "wasm": base64(&bytes),
        "receipt": receipt("shell", &bytes),
    }))?);
    assert!(
        unsigned.contains("the shell is sealed: this shell is not signed for a Dream release"),
        "{unsigned}"
    );
    let mut other = bytes.clone();
    other.push(0);
    let forged = refusal(&dream.stage(json!({
        "module": "shell",
        "wasm": base64(&other),
        "receipt": receipt("shell", &other),
        "signature": base64(&sign(&bytes)),
    }))?);
    assert!(
        forged.contains("not signed for a Dream release"),
        "{forged}"
    );
    ok(&mut term, "kernel status | get shell.source", "built-in")?;
    let event = last_event(&dream)?;
    assert_eq!(event["part"], "shell", "{event}");
    assert!(
        event["outcome"]
            .as_str()
            .is_some_and(|o| o.starts_with("refused: the shell is sealed")),
        "{event}"
    );
    Ok(())
}
