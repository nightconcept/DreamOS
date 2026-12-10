//! F9-06: the supervisor upgrades itself by re-exec. `supervisor.upgrade`
//! on the port (and `dream upgrade <binary>` on the host) checks the new
//! binary's test receipt, parks every session, commits them to the store,
//! and hands the listening sockets to the new binary, which resumes every
//! session; a launcher goes back to the old binary if the new one fails
//! its health check.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use dream_e2e::swap::{rpc_at, sha256};
use dream_e2e::{Dream, Error, Stopwatch, Terminal, dream_bin, plain, wait_for};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

const PAUSE: Duration = Duration::from_secs(2);

const STAGE_WAIT: Duration = Duration::from_secs(180);

const BROKEN: &str = env!("CARGO_BIN_EXE_broken-dream");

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

fn temp_dir() -> Result<tempfile::TempDir, Error> {
    let built = dream_bin();
    Ok(tempfile::tempdir_in(
        built.parent().unwrap_or(Path::new(".")),
    )?)
}

fn new_binary(dir: &Path, binary: &Path) -> Result<PathBuf, Error> {
    let path = dir.join(format!("dream-next{}", std::env::consts::EXE_SUFFIX));
    if fs::hard_link(binary, &path).is_err() {
        fs::copy(binary, &path)?;
    }
    Ok(path)
}

fn receipt(path: &Path) -> Result<Value, Error> {
    Ok(json!({
        "format": "dream-receipt/1",
        "module": "supervisor",
        "sha256": sha256(&fs::read(path)?),
        "suite": { "result": "pass", "passed": 1, "failed": 0 },
    }))
}

fn upgrade(dream: &Dream, binary: &Path, receipt: Option<Value>) -> Result<Value, Error> {
    let mut params = json!({ "binary": binary.display().to_string() });
    if let Some(receipt) = receipt {
        params["receipt"] = receipt;
    }
    dream.rpc_as(true, "supervisor.upgrade", params)
}

const GATE: &str = r#"export default command({
  name: "gate",
  description: "Wait for one key",
  abi: "1.1",
  caps: ["term"],
  run() {
    sys.term.write("gate> ");
    sys.term.read();
    return "";
  },
});
"#;

fn upgrade_while(
    dream: &Dream,
    binary: &Path,
    receipt: Value,
    meanwhile: impl FnOnce() -> Result<(), Error>,
) -> Result<Value, Error> {
    let (url, token, key) = (dream.url().to_owned(), dream.token()?, dream.admin_key()?);
    let params = json!({ "binary": binary.display().to_string(), "receipt": receipt });
    std::thread::scope(|scope| {
        let upgrading =
            scope.spawn(|| rpc_at(&url, &token, Some(&key), "supervisor.upgrade", params));
        wait_for("the supervisor to park its sessions", STAGE_WAIT, || {
            let reply = dream.rpc("shell.run", json!({ "line": "1" }))?;
            Ok(reply
                .to_string()
                .contains("upgrading its supervisor")
                .then_some(()))
        })?;
        meanwhile()?;
        upgrading
            .join()
            .map_err(|_| Error::new("the upgrade thread panicked"))?
    })
}

fn kept_copy_of(binary: &Path) -> Result<PathBuf, Error> {
    Ok(Path::new("supervisor").join(&sha256(&fs::read(binary)?)[..12]))
}

fn runs_kept_copy(status: &Value, kept: &Path) -> bool {
    status["binary"]
        .as_str()
        .map(PathBuf::from)
        .and_then(|runs| runs.parent().map(|dir| dir.ends_with(kept)))
        .unwrap_or(false)
}

fn status(dream: &Dream) -> Result<Value, Error> {
    let reply = dream.rpc("supervisor.status", json!({}))?;
    Ok(reply["result"]["value"].clone())
}

fn outcome(dream: &Dream, id: &str) -> Result<Value, Error> {
    wait_for("the launcher's record of the upgrade", WAIT, || {
        let log = status(dream)
            .ok()
            .and_then(|status| status["log"].as_array().cloned())
            .unwrap_or_default();
        Ok(log
            .into_iter()
            .rev()
            .find(|r| r["id"] == id && r["by"] == "launcher"))
    })
}

fn reconnect(dream: &Dream, key: &str, greeting: &str) -> Result<Terminal, Error> {
    wait_for("the session to come back", WAIT, || {
        let Ok(mut term) = dream.socket(&format!("/ws/terminal?session={key}&cols=160&rows=40"))
        else {
            return Ok(None);
        };
        if term.session_key(Duration::from_secs(5)).ok().as_deref() != Some(key) {
            return Ok(None);
        }
        Ok(term
            .expect(greeting, Duration::from_secs(5))
            .is_ok()
            .then_some(term))
    })
}

#[test]
fn an_upgrade_keeps_every_live_session_its_variables_files_and_history() -> Result<(), Error> {
    let dream = Dream::start()?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;
    let receipt = receipt(&binary)?;
    let before = status(&dream)?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let greeting = 'kept across the upgrade'", "")?;
    ok(&mut term, "mkdir notes; cd notes", "")?;
    ok(&mut term, "'a file' | save a.txt", "")?;
    let id_before = out(&mut term, "ps | where kind == browser | get id | to text")?;
    dream.install_app("gate", GATE)?;
    let mut waiting = session(&dream)?;
    let waiting_key = waiting.session_key(WAIT)?;
    let line = "gate; 'parked' | save parked.txt; sleep 20sec";
    waiting.send(&format!("{line}\r"))?;
    waiting.expect("gate> ", WAIT)?;
    let agent = dream.rpc("shell.run", json!({ "line": "let answer = 42" }))?;
    assert!(agent.get("error").is_none(), "{agent}");

    let reply = upgrade_while(&dream, &binary, receipt, || waiting.send("k"))?;
    let paused = Stopwatch::start();
    assert!(reply.get("error").is_none(), "{reply}");
    let text = reply["result"]["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("Upgrading the supervisor to "), "{text}");
    let id = reply["result"]["value"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    assert_eq!(term.close_code(WAIT)?, Some(1012), "{}", term.screen());
    assert!(
        plain(term.screen()).contains("Dream is upgrading its supervisor"),
        "{}",
        term.screen()
    );
    let mut term = reconnect(&dream, &key, "❯")?;
    assert_eq!(out(&mut term, "$greeting")?, "kept across the upgrade");
    let pause = paused.elapsed();
    assert!(
        pause < PAUSE,
        "the upgrade paused the session for {pause:?}"
    );
    assert!(out(&mut term, "pwd")?.ends_with("/notes"));
    ok(&mut term, "open a.txt", "a file")?;
    assert!(
        out(&mut term, "history | get command | to text")?.contains("let greeting"),
        "the history is kept"
    );
    let ids = out(&mut term, "ps | where kind == browser | get id | to text")?;
    assert!(
        ids.contains(id_before.lines().next().unwrap_or("?")),
        "the session keeps its id: {ids} (was {id_before})"
    );

    assert_eq!(waiting.close_code(WAIT)?, Some(1012));
    let early = out(&mut term, "open ../parked.txt")?;
    assert!(
        early.starts_with("Error"),
        "the waiting line was parked, its change set aside: {early}"
    );
    let mut waiting = reconnect(&dream, &waiting_key, "")?;
    waiting.expect("\x1b8", WAIT)?;
    let mut term_b = session(&dream)?;
    ok(&mut term_b, "open parked.txt", "parked")?;
    drop(waiting);

    let agent = dream.rpc("shell.run", json!({ "line": "$answer" }))?;
    assert_eq!(agent["result"]["value"], 42, "{agent}");

    let record = outcome(&dream, &id)?;
    assert_eq!(record["outcome"], "upgraded", "{record}");
    let after = status(&dream)?;
    assert_ne!(after["pid"], before["pid"], "a new supervisor runs");
    assert!(
        runs_kept_copy(&after, &kept_copy_of(&binary)?),
        "the kept copy of the new binary runs: {after}"
    );
    assert!(dream.get("/")?.status == 200, "the same URL serves");
    Ok(())
}

#[test]
fn a_broken_new_binary_rolls_back_to_the_old_one_and_says_why() -> Result<(), Error> {
    let dream = Dream::start()?;
    let before = status(&dream)?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let kept = 'still here'", "")?;
    let temp = temp_dir()?;
    let broken = new_binary(temp.path(), Path::new(BROKEN))?;
    let reply = upgrade(&dream, &broken, Some(receipt(&broken)?))?;
    assert!(reply.get("error").is_none(), "{reply}");
    let id = reply["result"]["value"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    let record = outcome(&dream, &id)?;
    let why = record["outcome"].as_str().unwrap_or_default();
    assert!(
        why.starts_with("rolled back: it failed its health check: it ended"),
        "{record}"
    );
    assert!(
        why.contains("broken-dream: this build cannot start"),
        "{record}"
    );
    dream.expect_stderr("failed its health check", WAIT)?;
    dream.expect_stderr("going back to", WAIT)?;

    let mut term = reconnect(&dream, &key, "❯")?;
    ok(&mut term, "$kept", "still here")?;
    let after = status(&dream)?;
    assert!(
        runs_kept_copy(&after, &kept_copy_of(&dream_bin())?),
        "the kept copy of the old binary runs again: {after} (was {before})"
    );
    assert_ne!(after["pid"], before["pid"]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_rollback_runs_the_old_binary_after_its_file_was_replaced_by_a_rebuild() -> Result<(), Error> {
    let temp = temp_dir()?;
    let start = temp.path().join("dream");
    fs::hard_link(dream_bin(), &start)?;
    let dream = Dream::launch()?.binary(&start).start()?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let kept = 'still here'", "")?;
    fs::remove_file(&start)?;
    fs::copy(BROKEN, &start)?;
    let broken = new_binary(temp.path(), Path::new(BROKEN))?;
    let reply = upgrade(&dream, &broken, Some(receipt(&broken)?))?;
    assert!(reply.get("error").is_none(), "{reply}");
    let id = reply["result"]["value"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    let record = outcome(&dream, &id)?;
    assert!(
        record["outcome"]
            .as_str()
            .is_some_and(|o| o.starts_with("rolled back: ")),
        "{record}"
    );
    let mut term = reconnect(&dream, &key, "❯")?;
    ok(&mut term, "$kept", "still here")?;
    assert!(
        runs_kept_copy(&status(&dream)?, &kept_copy_of(&dream_bin())?),
        "the kept copy of the binary Dream started from runs again"
    );
    Ok(())
}

#[test]
fn keys_typed_while_the_sessions_park_run_after_the_upgrade() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("gate", GATE)?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let x = 'before'", "")?;
    let mut busy = session(&dream)?;
    busy.send("gate\r")?;
    busy.expect("gate> ", WAIT)?;

    let reply = upgrade_while(&dream, &binary, receipt(&binary)?, || {
        term.send("let typed = 'during the drain'\r")?;
        busy.send("k")
    })?;
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(term.close_code(WAIT)?, Some(1012), "{}", term.screen());

    let mut term = reconnect(&dream, &key, "❯")?;
    ok(&mut term, "$x", "before")?;
    ok(&mut term, "$typed", "during the drain")?;
    assert!(
        out(&mut term, "history | get command | to text")?.contains("let typed"),
        "the typed line is in the history"
    );
    Ok(())
}

#[test]
fn a_second_upgrade_carries_the_sessions_no_tab_took_back_yet() -> Result<(), Error> {
    let dream = Dream::start()?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let v = 'one'", "")?;
    for round in 0..2 {
        let reply = upgrade(&dream, &binary, Some(receipt(&binary)?))?;
        assert!(reply.get("error").is_none(), "round {round}: {reply}");
        let id = reply["result"]["value"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let record = outcome(&dream, &id)?;
        assert_eq!(record["outcome"], "upgraded", "round {round}: {record}");
    }
    let mut term = reconnect(&dream, &key, "❯")?;
    ok(&mut term, "$v", "one")?;
    Ok(())
}

#[test]
fn an_upgrade_without_a_receipt_is_refused_and_nothing_stops() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let x = 1", "")?;
    let before = status(&dream)?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;

    let reply = upgrade(&dream, &binary, None)?;
    assert_eq!(reply["error"]["code"], -32005, "{reply}");
    let why = reply["error"]["message"].as_str().unwrap_or_default();
    assert!(why.starts_with("it has no test receipt"), "{why}");

    let other = temp_dir()?;
    let other_binary = new_binary(other.path(), Path::new(BROKEN))?;
    let reply = upgrade(&dream, &binary, Some(receipt(&other_binary)?))?;
    let why = reply["error"]["message"].as_str().unwrap_or_default();
    assert!(
        why.starts_with("its test receipt is for the artifact"),
        "{why}"
    );

    let reply = dream.rpc_as(
        false,
        "supervisor.upgrade",
        json!({ "binary": binary.display().to_string(), "receipt": receipt(&binary)? }),
    )?;
    assert_eq!(reply["error"]["code"], -32004, "{reply}");

    let cli = Command::new(dream_bin())
        .args(["upgrade"])
        .arg(&binary)
        .env("DREAM_HOME", dream.home())
        .output()?;
    assert!(!cli.status.success());
    let stderr = String::from_utf8_lossy(&cli.stderr);
    assert!(
        stderr.contains("the upgrade was refused: it has no test receipt"),
        "{stderr}"
    );

    let long = format!("/{}", "x".repeat(100_000));
    for _ in 0..25 {
        let reply = dream.rpc_as(
            false,
            "supervisor.upgrade",
            json!({ "binary": long, "receipt": receipt(&binary)? }),
        )?;
        assert_eq!(reply["error"]["code"], -32004, "{reply}");
    }

    ok(&mut term, "$x", "1")?;
    let after = status(&dream)?;
    assert_eq!(after["pid"], before["pid"], "the same supervisor runs");
    let log = after["log"].as_array().cloned().unwrap_or_default();
    assert!(
        log.iter().any(|r| r["by"] == "admin"
            && r["outcome"]
                .as_str()
                .is_some_and(|o| o.starts_with("refused: it has no test receipt"))),
        "the administrator's records stay: {log:?}"
    );
    let agent: Vec<&Value> = log.iter().filter(|r| r["by"] == "agent").collect();
    assert_eq!(
        agent.len(),
        1,
        "one record counts the agent's refusals: {log:?}"
    );
    assert_eq!(agent[0]["times"], 26, "{log:?}");
    let shown = agent[0]["binary"].as_str().unwrap_or_default();
    assert!(
        shown.chars().count() <= 257,
        "the binary is cut: {}",
        shown.len()
    );
    let log = after["log"].as_array().cloned().unwrap_or_default();
    assert!(
        log.iter().all(|r| r["outcome"]
            .as_str()
            .is_some_and(|o| o.starts_with("refused: "))),
        "{log:?}"
    );
    Ok(())
}

#[test]
fn dream_upgrade_on_the_host_upgrades_with_the_release_receipt_next_to_the_binary()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let key = term.session_key(WAIT)?;
    ok(&mut term, "let y = 'from before'", "")?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;
    let suite = temp.path().join("suite.log");
    fs::write(&suite, "test result: ok. 9 passed; 0 failed; 0 ignored\n")?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let script = Command::new("python3")
        .arg(root.join("scripts").join("kernel_release.py"))
        .arg("supervisor-receipt")
        .arg("--binary")
        .arg(&binary)
        .arg("--suite")
        .arg(&suite)
        .output()?;
    assert!(script.status.success(), "{script:?}");
    let cli = Command::new(dream_bin())
        .args(["upgrade"])
        .arg(&binary)
        .env("DREAM_HOME", dream.home())
        .output()?;
    let stdout = String::from_utf8_lossy(&cli.stdout);
    assert!(
        cli.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert!(stdout.contains("Upgrading the supervisor to"), "{stdout}");
    assert!(
        stdout.contains("upgraded: the supervisor is now"),
        "{stdout}"
    );
    let mut term = reconnect(&dream, &key, "❯")?;
    ok(&mut term, "$y", "from before")?;
    Ok(())
}

#[test]
fn refused_calls_during_an_upgrade_never_erase_the_launchers_record() -> Result<(), Error> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let dream = Dream::start()?;
    let temp = temp_dir()?;
    let binary = new_binary(temp.path(), &dream_bin())?;
    let (url, token) = (dream.url().to_owned(), dream.token()?);
    let params = json!({ "binary": "/x", "receipt": receipt(&binary)? });
    for round in 0..3 {
        let stop = AtomicBool::new(false);
        let id = std::thread::scope(|scope| -> Result<String, Error> {
            let floods: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        while !stop.load(Ordering::Relaxed) {
                            let _ =
                                rpc_at(&url, &token, None, "supervisor.upgrade", params.clone());
                        }
                    })
                })
                .collect();
            let found = upgrade(&dream, &binary, Some(receipt(&binary)?)).and_then(|reply| {
                assert!(reply.get("error").is_none(), "round {round}: {reply}");
                let id = reply["result"]["value"]["id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let record = outcome(&dream, &id)?;
                assert_eq!(record["outcome"], "upgraded", "round {round}: {record}");
                std::thread::sleep(Duration::from_secs(1));
                Ok(id)
            });
            stop.store(true, Ordering::Relaxed);
            for flood in floods {
                let _ = flood.join();
            }
            found
        })?;
        let record = outcome(&dream, &id)?;
        assert_eq!(record["outcome"], "upgraded", "round {round}: {record}");
    }
    Ok(())
}
