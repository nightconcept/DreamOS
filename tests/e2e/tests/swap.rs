//! F9-04: the port stages a kernel (or a signed shell) with its test
//! receipt; the supervisor checks it, replays recent lines on it in a
//! shadow, activates it live at an event boundary, watches it, and rolls
//! it back to the last known good kernel when it fails.

use std::fs;
use std::time::Duration;

use dream_e2e::swap::{
    TEST_RELEASE_SEED, base64, built_kernel, built_shell, fixture_kernel, fixture_shell, receipt,
    rpc_at, sha256, sign,
};
use dream_e2e::{Dream, Error, Terminal, plain, wait_until};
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
        why.contains("the shell needs syscall ABI 1.2, and this kernel serves 1.0"),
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
    let big = "0123456789".repeat(200);
    ok(&mut term, &format!("\"{big}\" | save big.txt"), "")?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    Ok(())
}

#[test]
fn lines_typed_ahead_of_kernel_rollback_run_on_the_good_kernel() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    let big = "0123456789".repeat(200);
    activated(&stage_kernel(&dream, &bytes)?);
    term.send(&format!(
        "kernel rollback\r\"{big}\" | save big.txt\rkernel status | get kernel.source | save source.txt\r"
    ))?;
    ok(&mut term, "open big.txt | str length", "2000")?;
    ok(&mut term, "open source.txt", "built-in")?;
    Ok(())
}

#[test]
fn a_trap_in_the_line_that_runs_kernel_rollback_rolls_back_once() -> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "kernel-trap:boom")
        .start()?;
    let mut term = session(&dream)?;
    let built_in = dream.kernel_status()?["kernel"]["sha256"].clone();
    let small = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &small)?);
    let active = kernel_files(&dream).join("kernel.wasm");
    wait_until(
        "the small-files kernel is proven",
        Duration::from_secs(90),
        || {
            active.exists()
                && dream
                    .kernel_status()
                    .is_ok_and(|s| s["kernel"]["watched_until"].is_null())
        },
    )?;
    let built = fs::read(built_kernel())?;
    activated(&stage_kernel(&dream, &built)?);
    let got = out(&mut term, "kernel rollback; \"x\" | save boom.txt")?;
    assert!(got.contains("dream::kernel::trap"), "{got}");
    wait_until("one rollback is recorded", WAIT, || {
        dream
            .kernel_status()
            .is_ok_and(|s| s["kernel"]["sha256"] == sha256(&small))
    })?;
    ok(&mut term, "\"y\" | save after.txt; open after.txt", "y")?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&small), "{status}");
    assert_eq!(status["kernel"]["source"], "stored", "{status}");
    assert_eq!(status["kernel"]["known_good"], built_in, "{status}");
    let rolled_back = status["log"]
        .as_array()
        .map(|log| {
            log.iter()
                .filter(|e| {
                    e["op"] == "rollback"
                        && e["outcome"]
                            .as_str()
                            .is_some_and(|o| o.starts_with("rolled back"))
                })
                .count()
        })
        .unwrap_or_default();
    assert_eq!(rolled_back, 1, "{status}");
    let got = out(&mut term, &big_line())?;
    assert!(got.contains("filesystem_limit"), "{got}");
    let files = kernel_files(&dream);
    assert_eq!(
        sha256(&fs::read(files.join("kernel.wasm"))?),
        sha256(&small)
    );
    assert!(!files.join("staged").join("kernel.wasm").exists());
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&small), "{status}");
    let got = out(&mut term, &big_line())?;
    assert!(got.contains("filesystem_limit"), "{got}");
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

fn kernel_files(dream: &Dream) -> std::path::PathBuf {
    dream
        .home()
        .join("computers")
        .join("default")
        .join("kernel")
}

fn big_line() -> String {
    format!("\"{}\" | save big.txt", "0123456789".repeat(200))
}

#[test]
fn a_second_stage_in_the_watch_window_is_refused_and_a_trap_goes_back_to_the_proven_kernel()
-> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "kernel-trap:boom")
        .start()?;
    let mut term = session(&dream)?;
    let built_in = dream.kernel_status()?["kernel"]["sha256"].clone();
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &bytes)?);
    let again = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        again.contains("the kernel that runs is still in its watch window"),
        "{again}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    assert_eq!(status["kernel"]["known_good"], built_in, "{status}");
    let got = out(&mut term, "\"x\" | save boom.txt")?;
    assert!(got.starts_with("Error: dream::kernel::trap"), "{got}");
    dream.expect_stderr("Dream went back to the last known good kernel", WAIT)?;
    wait_until("the rollback is recorded", WAIT, || {
        dream
            .kernel_status()
            .is_ok_and(|s| s["kernel"]["source"] == "built-in")
    })?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], built_in, "{status}");
    ok(&mut term, &big_line(), "")?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    Ok(())
}

#[test]
fn a_rollback_while_a_stage_keeps_its_files_leaves_the_good_kernel_on_disk() -> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "kernel-trap:zap")
        .env("DREAM_HOLD", "keep")
        .start()?;
    let mut term = session(&dream)?;
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    let (url, token, key) = (dream.url().to_owned(), dream.token()?, dream.admin_key()?);
    let reply = std::thread::scope(|scope| -> Result<Value, Error> {
        let staging = scope.spawn(|| {
            rpc_at(
                &url,
                &token,
                Some(&key),
                "kernel.stage",
                json!({ "wasm": base64(&bytes), "receipt": receipt("kernel", &bytes) }),
            )
        });
        dream.expect_stderr("the stage holds before it keeps", WAIT)?;
        let got = out(&mut term, "\"z\" | save zap.txt")?;
        assert!(got.starts_with("Error: dream::kernel::trap"), "{got}");
        staging
            .join()
            .map_err(|_| Error::new("the staging thread panicked"))?
    })?;
    let why = refusal(&reply);
    assert!(
        why.contains("it was activated, then stopped in its watch window"),
        "{why}"
    );
    let files = kernel_files(&dream);
    wait_until("the rollback is recorded", WAIT, || {
        dream.kernel_status().is_ok_and(|s| {
            s["kernel"]["source"] == "built-in"
                && s["log"]
                    .as_array()
                    .and_then(|l| l.last())
                    .is_some_and(|e| e["op"] == "rollback")
        })
    })?;
    assert!(
        !files.join("kernel.wasm").exists(),
        "the rolled-back kernel is not active on disk"
    );
    assert!(
        !files.join("staged").join("kernel.wasm").exists(),
        "nor staged"
    );
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "kernel status | get kernel.source", "built-in")?;
    ok(&mut term, &big_line(), "")?;
    Ok(())
}

#[test]
fn a_crash_in_the_watch_window_boots_the_candidate_watched_and_a_trap_still_rolls_it_back()
-> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "kernel-trap:zap")
        .start()?;
    let built_in = dream.kernel_status()?["kernel"]["sha256"].clone();
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &bytes)?);
    let dream = dream.restart()?;
    dream.expect_stderr("it is watched again", WAIT)?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    assert!(status["kernel"]["watched_until"].is_object(), "{status}");
    assert_eq!(status["kernel"]["known_good"], built_in, "{status}");
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 9", "")?;
    let got = out(&mut term, "\"z\" | save zap.txt")?;
    assert!(got.starts_with("Error: dream::kernel::trap"), "{got}");
    dream.expect_stderr("Dream went back to the last known good kernel", WAIT)?;
    wait_until("the rollback is recorded", WAIT, || {
        dream
            .kernel_status()
            .is_ok_and(|s| s["kernel"]["source"] == "built-in")
    })?;
    ok(&mut term, "$kept", "9")?;
    let dream = dream.restart()?;
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    assert!(status["kernel"]["watched_until"].is_null(), "{status}");
    Ok(())
}

#[test]
fn the_shadow_replay_runs_each_recent_line_from_the_files_before_it() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, &big_line(), "")?;
    ok(&mut term, "open big.txt | str length", "2000")?;
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    let why = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        why.contains("its shadow replay of recent lines differs from the kernel that runs"),
        "{why}"
    );
    assert!(
        why.contains("save big.txt") || why.contains("0123456789"),
        "{why}"
    );
    assert_eq!(dream.kernel_status()?["kernel"]["source"], "built-in");
    ok(&mut term, "open big.txt | str length", "2000")?;
    Ok(())
}

#[test]
fn refused_agent_calls_cannot_push_the_administrators_record_out_of_the_audit_log()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let bytes = fs::read(fixture_kernel("small-files")?)?;
    activated(&stage_kernel(&dream, &bytes)?);
    let params = json!({ "wasm": base64(&bytes), "receipt": receipt("kernel", &bytes) });
    for _ in 0..30 {
        let reply = dream.rpc_as(false, "kernel.stage", params.clone())?;
        assert_eq!(reply["error"]["code"], -32004, "{reply}");
        let reply = dream.rpc_as(false, "kernel.rollback", json!({}))?;
        assert_eq!(reply["error"]["code"], -32004, "{reply}");
    }
    let check = |dream: &Dream| -> Result<(), Error> {
        let log = dream.kernel_status()?["log"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let staged = log
            .iter()
            .find(|e| e["by"] == "admin" && e["op"] == "stage")
            .cloned()
            .unwrap_or(Value::Null);
        assert_eq!(staged["outcome"], "activated", "{log:?}");
        assert_eq!(staged["sha256"], sha256(&bytes), "{log:?}");
        let agents: Vec<&Value> = log.iter().filter(|e| e["by"] == "agent").collect();
        assert_eq!(agents.len(), 2, "{log:?}");
        for event in agents {
            assert_eq!(event["times"], 30, "{event}");
        }
        Ok(())
    };
    check(&dream)?;
    let dream = dream.restart()?;
    check(&dream)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        r#"kernel status | get log | where by == "agent" | get times | math sum"#,
        "60",
    )?;
    Ok(())
}

#[test]
fn an_override_must_name_each_app_that_would_stop_working_and_is_audited() -> Result<(), Error> {
    let dream = Dream::start()?;
    let app = |name: &str, abi: &str| {
        format!(
            "export default command({{\n  name: \"{name}\",\n  description: \"an app of ABI {abi}\",\n  abi: \"{abi}\",\n  caps: [],\n  run() {{ return 1; }},\n}});\n"
        )
    };
    dream.install_app("future", &app("future", "1.3"))?;
    dream.install_app("major", &app("major", "2.0"))?;
    let bytes = fs::read(built_kernel())?;
    let wasm = base64(&bytes);
    let none = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        none.contains(
            "these installed apps would stop working: `future` (needs 1.3), `major` (needs 2.0)"
        ),
        "{none}"
    );
    assert!(
        none.contains("naming each of them, and only them, in `override`"),
        "{none}"
    );
    let partial = refusal(&dream.stage(json!({
        "wasm": wasm,
        "receipt": receipt("kernel", &bytes),
        "override": "future",
    }))?);
    assert!(partial.contains("would stop working"), "{partial}");
    let extra = refusal(&dream.stage(json!({
        "wasm": wasm,
        "receipt": receipt("kernel", &bytes),
        "override": ["future", "major", "other"],
    }))?);
    assert!(extra.contains("would stop working"), "{extra}");
    activated(&dream.stage(json!({
        "wasm": wasm,
        "receipt": receipt("kernel", &bytes),
        "override": ["major", "future"],
    }))?);
    let event = last_event(&dream)?;
    assert_eq!(event["by"], "admin", "{event}");
    assert_eq!(
        event["outcome"],
        "activated, with an override for the apps that stop working: future, major",
        "{event}"
    );
    Ok(())
}

#[test]
fn a_kernel_whose_host_calls_do_not_match_is_refused() -> Result<(), Error> {
    let dream = Dream::start()?;
    let other = fs::read(fixture_kernel("host-calls")?)?;
    let mut tested = receipt("kernel", &other);
    tested["host_calls"] = json!("2.0");
    let why = refusal(&dream.stage(json!({ "wasm": base64(&other), "receipt": tested }))?);
    assert!(
        why.contains("its host calls do not match the supervisor (this kernel needs host calls 2.0, the supervisor serves 1.0, decision 0011)"),
        "{why}"
    );
    let bytes = fs::read(built_kernel())?;
    let mut wrong = receipt("kernel", &bytes);
    wrong["host_calls"] = json!("1.1");
    let why = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": wrong }))?);
    assert!(
        why.contains("its test receipt is for host calls 1.1, and it needs 1.0"),
        "{why}"
    );
    let mut missing = receipt("kernel", &bytes);
    missing.as_object_mut().map(|r| r.remove("host_calls"));
    let why = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": missing }))?);
    assert!(why.contains("names no host calls version"), "{why}");
    let mut empty = receipt("kernel", &bytes);
    empty["suite"] = json!({ "result": "pass", "passed": 0, "failed": 0 });
    let why = refusal(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": empty }))?);
    assert!(why.contains("passing e2e suite"), "{why}");
    assert_eq!(dream.kernel_status()?["kernel"]["source"], "built-in");
    Ok(())
}

#[test]
fn a_kernel_whose_migrate_fails_leaves_the_old_kernel_running() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 11", "")?;
    let bytes = fs::read(fixture_kernel("bad-migrate")?)?;
    let why = refusal(&stage_kernel(&dream, &bytes)?);
    assert!(
        why.contains("it did not activate: its migration failed: the test fixture `fixture-bad-migrate` cannot migrate any state"),
        "{why}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "built-in", "{status}");
    assert!(status["kernel"]["known_good"].is_null(), "{status}");
    ok(&mut term, "$kept", "11")?;
    ok(&mut term, "\"ok\" | save after.txt; open after.txt", "ok")?;
    assert!(
        !kernel_files(&dream)
            .join("staged")
            .join("kernel.wasm")
            .exists()
    );
    Ok(())
}

fn stage_shell(dream: &Dream, bytes: &[u8]) -> Result<Value, Error> {
    dream.stage(json!({
        "module": "shell",
        "wasm": base64(bytes),
        "receipt": receipt("shell", bytes),
        "signature": base64(&sign(bytes)),
    }))
}

#[test]
fn a_different_signed_shell_takes_over_live_sessions_and_rolls_back() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut first = session(&dream)?;
    let mut second = session(&dream)?;
    ok(&mut first, "let x = 10", "")?;
    ok(&mut second, "cd /tmp; let y = \"kept\"", "")?;
    let bytes = fs::read(fixture_shell("marked")?)?;
    assert_ne!(sha256(&bytes), sha256(&fs::read(built_shell())?));
    activated(&stage_shell(&dream, &bytes)?);
    assert!(out(&mut first, "version")?.ends_with("(fixture-marked)"));
    assert!(out(&mut second, "version")?.ends_with("(fixture-marked)"));
    ok(&mut first, "$x * 2", "20")?;
    ok(&mut second, "pwd", "/tmp")?;
    ok(&mut second, "$y", "kept")?;
    let mut third = session(&dream)?;
    assert!(out(&mut third, "version")?.ends_with("(fixture-marked)"));
    let rolled = out(&mut first, "kernel rollback --shell")?;
    assert!(rolled.contains("rolled the shell back"), "{rolled}");
    assert!(!out(&mut first, "version")?.contains("fixture"));
    assert!(!out(&mut second, "version")?.contains("fixture"));
    ok(&mut second, "$y", "kept")?;
    ok(&mut first, "kernel status | get shell.source", "built-in")?;
    let event = last_event(&dream)?;
    assert_eq!(event["op"], "rollback", "{event}");
    assert!(
        event["by"]
            .as_str()
            .is_some_and(|by| by.starts_with("session ")),
        "{event}"
    );
    Ok(())
}

#[test]
fn a_shell_that_stops_in_its_watch_window_is_rolled_back_automatically() -> Result<(), Error> {
    let dream = Dream::launch()?
        .env("DREAM_FAULT", "panic-in-line:boom")
        .start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 4", "")?;
    let bytes = fs::read(fixture_shell("marked")?)?;
    activated(&stage_shell(&dream, &bytes)?);
    assert!(out(&mut term, "version")?.ends_with("(fixture-marked)"));
    let got = out(&mut term, "\"x\" | save boom.txt")?;
    assert!(got.starts_with("Error:"), "{got}");
    wait_until("the rollback is recorded", WAIT, || {
        dream
            .kernel_status()
            .is_ok_and(|s| s["shell"]["source"] == "built-in")
    })?;
    let event = last_event(&dream)?;
    assert_eq!(event["op"], "rollback", "{event}");
    assert_eq!(event["part"], "shell", "{event}");
    assert_eq!(event["by"], "supervisor", "{event}");
    assert!(!out(&mut term, "version")?.contains("fixture"));
    ok(&mut term, "$kept", "4")?;
    Ok(())
}

fn release_receipts(
    dream: &Dream,
    suite: &str,
    seed: bool,
) -> Result<(std::process::Output, std::path::PathBuf), Error> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let dir = dream.home().join("release");
    fs::create_dir_all(&dir)?;
    let log = dir.join("suite.log");
    fs::write(&log, suite)?;
    let golden = dir.join("golden.log");
    fs::write(
        &golden,
        "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured\n",
    )?;
    let mut script = std::process::Command::new("python3");
    script
        .arg(root.join("scripts").join("kernel_release.py"))
        .arg("receipts")
        .arg("--kernel")
        .arg(built_kernel())
        .arg("--shell")
        .arg(built_shell())
        .arg("--suite")
        .arg(&log)
        .arg("--golden")
        .arg(format!("1.0={}", golden.display()))
        .arg("--golden")
        .arg(format!("1.1={}", golden.display()))
        .arg("--golden")
        .arg(format!("1.2={}", golden.display()))
        .arg("--out")
        .arg(&dir);
    if seed {
        let file = dir.join("release.seed");
        fs::write(&file, TEST_RELEASE_SEED)?;
        script.env("DREAM_RELEASE_KEY", file);
    } else {
        script.env_remove("DREAM_RELEASE_KEY");
    }
    Ok((script.output()?, dir))
}

#[test]
fn the_release_script_writes_receipts_that_stage_and_refuses_a_failed_suite() -> Result<(), Error> {
    let dream = Dream::start()?;
    let passing = "running 2 tests\ntest result: ok. 2 passed; 0 failed; 0 ignored\n\
                   running 5 tests\ntest result: ok. 5 passed; 0 failed; 0 ignored\n";
    let (ran, dir) = release_receipts(&dream, passing, true)?;
    assert!(ran.status.success(), "{ran:?}");
    let text = fs::read_to_string(dir.join("kernel.receipt.json"))?;
    let kernel: Value = serde_json::from_str(&text).map_err(|e| Error::new(e.to_string()))?;
    assert_eq!(
        kernel["suite"],
        json!({ "result": "pass", "passed": 7, "failed": 0 })
    );
    let bytes = fs::read(built_kernel())?;
    activated(&dream.stage(json!({ "wasm": base64(&bytes), "receipt": kernel }))?);
    let shell = fs::read(built_shell())?;
    let text = fs::read_to_string(dir.join("shell.receipt.json"))?;
    let signature = fs::read(dir.join("shell.wasm.sig"))?;
    assert_eq!(signature, sign(&shell));
    activated(&dream.stage(json!({
        "module": "shell",
        "wasm": base64(&shell),
        "receipt": serde_json::from_str::<Value>(&text).map_err(|e| Error::new(e.to_string()))?,
        "signature": base64(&signature),
    }))?);
    let failing = "test result: FAILED. 4 passed; 1 failed; 0 ignored\n";
    let (ran, dir) = release_receipts(&dream, failing, true)?;
    assert!(!ran.status.success(), "{ran:?}");
    assert!(
        !dir.join("shell.wasm.sig").exists(),
        "a failed suite signs no shell"
    );
    let text = fs::read_to_string(dir.join("kernel.receipt.json"))?;
    let kernel: Value = serde_json::from_str(&text).map_err(|e| Error::new(e.to_string()))?;
    assert_eq!(kernel["suite"]["result"], "fail");
    let (ran, dir) = release_receipts(
        &dream,
        "running 0 tests\ntest result: ok. 0 passed; 0 failed\n",
        true,
    )?;
    assert!(!ran.status.success(), "{ran:?}");
    assert!(
        !dir.join("shell.wasm.sig").exists(),
        "no test ran, so no shell is signed"
    );
    let text = fs::read_to_string(dir.join("kernel.receipt.json"))?;
    let kernel: Value = serde_json::from_str(&text).map_err(|e| Error::new(e.to_string()))?;
    assert_eq!(kernel["suite"]["result"], "fail");
    Ok(())
}
