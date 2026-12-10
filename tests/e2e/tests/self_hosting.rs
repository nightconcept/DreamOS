//! The self-hosting demo (F9-05), end to end: a scripted Claude Code (the
//! stand-in, following the script the test types into the chat box) in
//! repo mode on a checkout works through the chat box bridge and Dream's
//! port only. It builds and installs an app that uses syscalls, changes a
//! DreamKernel rule, builds and tests that kernel and stages it, sees the
//! rule work in a session that was open all along, and stages a broken
//! kernel that Dream rolls back. Then it proves that no session and no
//! state was lost, that no host file was shared, and that the sealed shell
//! never changed. `docs/repo/self-hosting.md` describes the loop.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use dream_e2e::swap::{built_kernel, built_shell, sha256};
use dream_e2e::{Dream, Error, Terminal, dream_bin, plain, wait_for, wait_until};
use serde_json::{Value, json};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(30);

const RELEASE_WAIT: Duration = Duration::from_secs(900);

const STAGE_WAIT: Duration = Duration::from_secs(300);

const STAND_IN: &str = env!("CARGO_BIN_EXE_claude-stand-in");

const NOTES: &str = r#"export default command({
  name: "notes",
  description: "Keep a note in ~/notes and list the notes",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  params: { text: { type: "string" } },
  run(args: { text: string }) {
    if (sys.fs.list("~").every((e) => e.name !== "notes")) sys.fs.mkdir("~/notes");
    const count = sys.fs.list("~/notes").length;
    sys.fs.write(`~/notes/${count + 1}.txt`, args.text);
    return sys.fs.list("~/notes").map((e) => e.name);
  },
});
"#;

const OLD_RULE: &str = "pub const MAX_FILE: u64 = 1024 * 1024;";

const NEW_RULE: &str = "pub const MAX_FILE: u64 = 64 * 1024;";

const HEALTHY: &str = "if !self.machine.fs.peek_is_dir(\"/\") {";

const BROKEN: &str = "if self.machine.fs.peek_is_dir(\"/\") {";

fn big_line() -> String {
    let doubled = "; let a = $a + $a".repeat(13);
    format!("let a = \"0123456789abcdef\"{doubled}; $a | save big.txt")
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn target() -> PathBuf {
    dream_bin()
        .parent()
        .and_then(Path::parent)
        .expect("dream is in <target>/debug")
        .to_path_buf()
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), Error> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == "target" {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            copy_tree(&path, &to.join(entry.file_name()))?;
        } else {
            fs::copy(&path, to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

fn checkout() -> Result<TempDir, Error> {
    let dir = tempfile::tempdir()?;
    let root = root();
    for file in ["Cargo.toml", "Cargo.lock"] {
        fs::copy(root.join(file), dir.path().join(file))?;
    }
    copy_tree(&root.join("crates"), &dir.path().join("crates"))?;
    copy_tree(
        &root.join("tests").join("e2e"),
        &dir.path().join("tests").join("e2e"),
    )?;
    let builds = target().join("self-hosting");
    let wasm = builds.join("wasm");
    let kernel = dir.path().join("target").join("kernel").join("kernel.wasm");
    let golden = |version: &str| {
        format!(
            "    DREAM_TEST_KERNEL={} cargo test --locked --workspace --manifest-path {} --test abi -- abi_{}_ 2>&1 | tee target/kernel/golden-{version}.log || true\n",
            quoted(&kernel),
            quoted(&root.join("Cargo.toml")),
            version.replace('.', "_"),
        )
    };
    let justfile = format!(
        "set shell := [\"bash\", \"-euo\", \"pipefail\", \"-c\"]\n\
         set windows-shell := [\"bash\", \"-euo\", \"pipefail\", \"-c\"]\n\
         \n\
         kernel-release:\n\
         \x20   mkdir -p target/kernel\n\
         \x20   CARGO_ENCODED_RUSTFLAGS='-Clink-arg=--export=__stack_pointer' cargo rustc --quiet --locked --release --lib --target wasm32-unknown-unknown --crate-type cdylib -p dream-kernel --features module --target-dir {wasm}\n\
         \x20   cp {built} target/kernel/kernel.wasm\n\
         \x20   cargo test --locked -p dream-kernel --target-dir {native} 2>&1 | tee target/kernel/suite.log || true\n\
         {golden_10}\
         {golden_11}\
         {golden_12}\
         \x20   python3 {script} receipts --kernel target/kernel/kernel.wasm --shell {shell} --suite target/kernel/suite.log --golden 1.0=target/kernel/golden-1.0.log --golden 1.1=target/kernel/golden-1.1.log --golden 1.2=target/kernel/golden-1.2.log --out target/kernel\n\
         \n\
         kernel-stage:\n\
         \x20   {dream} stage target/kernel/kernel.wasm\n",
        wasm = quoted(&wasm),
        built = quoted(
            &wasm
                .join("wasm32-unknown-unknown")
                .join("release")
                .join("dream_kernel.wasm")
        ),
        native = quoted(&builds.join("native")),
        golden_10 = golden("1.0"),
        golden_11 = golden("1.1"),
        golden_12 = golden("1.2"),
        script = quoted(&root.join("scripts").join("kernel_release.py")),
        shell = quoted(&built_shell()),
        dream = quoted(&std::path::absolute(dream_bin())?),
    );
    fs::write(dir.path().join("justfile"), justfile)?;
    Ok(dir)
}

fn events(page: &Terminal) -> Vec<Value> {
    serde_json::Deserializer::from_str(page.screen())
        .into_iter::<Value>()
        .map_while(Result::ok)
        .collect()
}

fn say(page: &mut Terminal, text: &str) -> Result<(), Error> {
    page.send(&json!({ "type": "say", "text": text }).to_string())
}

fn turn(page: &mut Terminal, text: &str, timeout: Duration) -> Result<Value, Error> {
    let before = events(page).len();
    say(page, text)?;
    wait_for(&format!("the end of the turn {text:?}"), timeout, || {
        let seen = events(page);
        if seen[before..].iter().any(|e| e["type"] == "done") {
            return Ok(Some(()));
        }
        let _ = page.expect("}", Duration::from_millis(100));
        Ok(None)
    })
    .map_err(|e| Error::new(format!("{e}\n--- the page got ---\n{}", page.screen())))?;
    Ok(events(page)[before..]
        .iter()
        .find(|e| e["type"] == "result")
        .cloned()
        .unwrap_or(Value::Null))
}

fn succeeds(page: &mut Terminal, text: &str, timeout: Duration) -> Result<String, Error> {
    let result = turn(page, text, timeout)?;
    assert_eq!(result["error"], false, "{text}: {result}");
    Ok(result["text"].as_str().unwrap_or_default().to_owned())
}

fn tool(name: &str, input: &Value) -> String {
    format!("tool {name} {input}")
}

fn edit(file: &Path, old: &str, new: &str) -> String {
    tool(
        "Edit",
        &json!({ "file_path": file.display().to_string(), "old_string": old, "new_string": new }),
    )
}

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(200, 40)?;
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

fn agent_run(dream: &Dream, line: &str) -> Result<Value, Error> {
    Ok(dream.rpc_result("shell.run", json!({ "line": line }))?["value"].clone())
}

fn files_below(dir: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, Error> {
    let mut found = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in fs::read_dir(&next)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            assert!(
                !kind.is_symlink(),
                "{} is a link, a way to share a file",
                entry.path().display()
            );
            if kind.is_dir() {
                todo.push(entry.path());
            } else if let Ok(bytes) = fs::read(entry.path()) {
                found.insert(entry.path(), bytes);
            }
        }
    }
    Ok(found)
}

fn source_files(checkout: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, Error> {
    let mut found = files_below(&checkout.join("crates"))?;
    found.extend(files_below(&checkout.join("tests"))?);
    Ok(found)
}

#[test]
fn claude_code_builds_an_app_and_swaps_a_changed_kernel_live_through_the_port_only_and_a_broken_one_rolls_back()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(&mut term, "let kept = 4", "")?;
    ok(&mut term, "\"before\" | save kept.txt", "")?;
    ok(&mut term, "cd /tmp", "")?;
    agent_run(&dream, "let made_by = \"the agent\"")?;
    let sessions = agent_run(&dream, "ps | get id")?;
    assert_eq!(sessions.as_array().map(Vec::len), Some(2), "{sessions}");
    let shell_before = dream.kernel_status()?["shell"].clone();
    assert_eq!(shell_before["source"], "built-in", "{shell_before}");
    assert_eq!(
        shell_before["sha256"],
        sha256(&fs::read(built_shell())?),
        "{shell_before}"
    );
    let ls_source = agent_run(&dream, "help --source ls")?;

    let repo = checkout()?;
    let sources_before = source_files(repo.path())?;
    let mut page = dream.socket("/ws/chat")?;
    let bridge = dream.chat_bridge_with(
        &std::env::current_dir()?,
        Path::new(STAND_IN),
        &[OsStr::new("--repo"), repo.path().as_os_str()],
        &[],
    )?;
    wait_for("the session event", WAIT, || {
        let _ = page.expect("}", Duration::from_millis(100));
        Ok(events(&page).into_iter().find(|e| e["type"] == "session"))
    })?;

    succeeds(&mut page, "run mkdir /apps/notes", WAIT)?;
    succeeds(
        &mut page,
        &tool(
            "mcp__dream__dream_write",
            &json!({ "path": "/apps/notes/main.ts", "text": NOTES }),
        ),
        WAIT,
    )?;
    let ran = succeeds(&mut page, "run notes --text \"kept by an app\"", WAIT)?;
    assert!(ran.contains("1.txt"), "{ran}");
    let listed = succeeds(&mut page, "run help notes", WAIT)?;
    assert!(
        listed.contains("ABI 1.1, capabilities: fs.read, fs.write"),
        "{listed}"
    );
    assert_eq!(agent_run(&dream, "open ~/notes/1.txt")?, "kept by an app");
    let audit = agent_run(
        &dream,
        "open /sys/audit | where app == notes | get call | uniq",
    )?;
    for call in ["fs.list", "fs.mkdir", "fs.write"] {
        assert!(
            audit.as_array().is_some_and(|a| a.contains(&json!(call))),
            "the app's {call} syscall is audited: {audit}"
        );
    }

    let fs_rs = repo
        .path()
        .join("crates")
        .join("dream-kernel")
        .join("src")
        .join("fs.rs");
    let edited = succeeds(&mut page, &edit(&fs_rs, OLD_RULE, NEW_RULE), WAIT)?;
    assert!(edited.contains("has been updated"), "{edited}");
    let released = succeeds(&mut page, "sh just kernel-release", RELEASE_WAIT)?;
    assert!(released.contains("suite: pass"), "{released}");
    let candidate = fs::read(
        repo.path()
            .join("target")
            .join("kernel")
            .join("kernel.wasm"),
    )?;
    let receipt: Value = serde_json::from_str(&fs::read_to_string(
        repo.path()
            .join("target")
            .join("kernel")
            .join("kernel.receipt.json"),
    )?)
    .map_err(|e| Error::new(e.to_string()))?;
    assert_eq!(receipt["sha256"], sha256(&candidate), "{receipt}");
    assert_eq!(
        receipt["golden"],
        json!({ "1.0": "pass", "1.1": "pass", "1.2": "pass" }),
        "{receipt}"
    );
    assert!(
        receipt["suite"]["passed"].as_u64().is_some_and(|n| n >= 10),
        "the kernel's own tests ran: {receipt}"
    );
    assert_ne!(
        sha256(&candidate),
        sha256(&fs::read(built_kernel())?),
        "the session built a changed kernel"
    );
    let staged = succeeds(&mut page, "sh just kernel-stage", STAGE_WAIT)?;
    assert!(staged.contains("activated the kernel "), "{staged}");
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "staged", "{status}");
    assert_eq!(status["kernel"]["sha256"], sha256(&candidate), "{status}");

    let refused = out(&mut term, &big_line())?;
    assert!(
        refused.contains("65536 bytes"),
        "the new rule holds in the session that was open all along: {refused}"
    );
    ok(&mut term, "$kept", "4")?;
    ok(&mut term, "pwd", "/tmp")?;
    ok(
        &mut term,
        "\"small\" | save small.txt; open small.txt",
        "small",
    )?;
    let shown = turn(&mut page, &format!("run {}", big_line()), WAIT)?;
    assert_eq!(shown["error"], true, "{shown}");
    assert!(
        shown["text"]
            .as_str()
            .is_some_and(|t| t.contains("65536 bytes")),
        "the new rule holds in the agent's session: {shown}"
    );

    wait_until(
        "the changed kernel is proven",
        Duration::from_secs(90),
        || {
            dream
                .kernel_status()
                .is_ok_and(|s| s["kernel"]["watched_until"].is_null())
        },
    )?;
    let session_rs = repo
        .path()
        .join("crates")
        .join("dream-kernel")
        .join("src")
        .join("session.rs");
    let broke = succeeds(&mut page, &edit(&session_rs, HEALTHY, BROKEN), WAIT)?;
    assert!(broke.contains("has been updated"), "{broke}");
    let released = succeeds(&mut page, "sh just kernel-release", RELEASE_WAIT)?;
    assert!(released.contains("suite: pass"), "{released}");
    let broken = fs::read(
        repo.path()
            .join("target")
            .join("kernel")
            .join("kernel.wasm"),
    )?;
    let result = turn(&mut page, "sh just kernel-stage", STAGE_WAIT)?;
    assert_eq!(result["error"], true, "{result}");
    assert!(
        result["text"]
            .as_str()
            .is_some_and(|t| t.contains("rolled back to the last known good kernel")),
        "{result}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["sha256"], sha256(&candidate), "{status}");
    let log = status["log"].as_array().cloned().unwrap_or_default();
    let stages: Vec<&Value> = log.iter().filter(|e| e["op"] == "stage").collect();
    assert_eq!(stages.len(), 2, "{status}");
    assert!(stages.iter().all(|e| e["by"] == "admin"), "{status}");
    assert_eq!(stages[0]["sha256"], sha256(&candidate), "{status}");
    assert_eq!(stages[1]["sha256"], sha256(&broken), "{status}");
    assert!(
        log.iter().all(|e| e["part"] == "kernel"),
        "nothing staged or rolled back the shell: {status}"
    );

    let refused = out(&mut term, &big_line())?;
    assert!(refused.contains("65536 bytes"), "{refused}");
    ok(&mut term, "$kept", "4")?;
    ok(&mut term, "open ~/kept.txt", "before")?;
    ok(&mut term, "open small.txt", "small")?;
    assert_eq!(agent_run(&dream, "$made_by")?, "the agent");
    assert_eq!(agent_run(&dream, "ps | get id")?, sessions);
    assert_eq!(agent_run(&dream, "open ~/notes/1.txt")?, "kept by an app");
    let again = succeeds(&mut page, "run notes --text \"after the swaps\"", WAIT)?;
    assert!(again.contains("2.txt"), "{again}");
    assert_eq!(agent_run(&dream, "ls ~/notes | length")?, 2);
    assert_eq!(agent_run(&dream, "open ~/notes/2.txt")?, "after the swaps");
    assert!(
        bridge.output().contains("in repo mode"),
        "{}",
        bridge.output()
    );

    let shell_after = dream.kernel_status()?["shell"].clone();
    assert_eq!(shell_after, shell_before, "the sealed shell never changed");
    assert_eq!(agent_run(&dream, "help --source ls")?, ls_source);

    let tools: Vec<Value> = events(&page)
        .into_iter()
        .filter(|e| e["type"] == "tool")
        .collect();
    let checkout_text = fs::canonicalize(repo.path())?.display().to_string();
    let mut port_calls = 0;
    for event in &tools {
        let name = event["name"].as_str().unwrap_or_default();
        let input = &event["input"];
        match name {
            "dream_write" | "dream_run" => {
                port_calls += 1;
                let text = input.to_string();
                assert!(
                    !text.contains(&checkout_text) && !text.contains("Cargo"),
                    "a port call names a host file: {event}"
                );
            }
            "Edit" => {
                let path = PathBuf::from(input["file_path"].as_str().unwrap_or_default());
                assert!(
                    fs::canonicalize(&path)?.starts_with(fs::canonicalize(repo.path())?),
                    "an edit outside the checkout: {event}"
                );
            }
            "Bash" => {
                let command = input["command"].as_str().unwrap_or_default();
                assert!(
                    ["just kernel-release", "just kernel-stage"].contains(&command),
                    "a command other than the self-hosting recipes: {event}"
                );
            }
            _ => panic!("a tool other than the port's and the checkout's: {event}"),
        }
    }
    assert_eq!(port_calls, 6, "{tools:?}");

    let sources_after = source_files(repo.path())?;
    let changed: Vec<&PathBuf> = sources_after
        .iter()
        .filter(|(path, bytes)| sources_before.get(*path) != Some(*bytes))
        .map(|(path, _)| path)
        .collect();
    assert_eq!(
        changed,
        vec![&fs_rs, &session_rs],
        "only the kernel changed"
    );
    assert_eq!(
        sources_after.len(),
        sources_before.len(),
        "Dream wrote no file into the checkout"
    );
    let found = agent_run(&dream, "cd /; find | get name")?;
    let names: Vec<&str> = found
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(names.contains(&"apps/notes/main.ts"), "{found}");
    for name in &names {
        assert!(
            !name.contains("dream-kernel") && !name.contains("justfile"),
            "a host file is in Dream: {name}"
        );
        if name.starts_with("sys") {
            continue;
        }
        assert!(
            ["apps", "config", "home", "tmp"]
                .iter()
                .any(|top| name.starts_with(top)),
            "{name} is not in Dream's own layout"
        );
        assert!(
            !name.ends_with(".rs") && !name.contains("Cargo"),
            "a host file is in Dream: {name}"
        );
    }
    let home = files_below(dream.home())?;
    let shared: Vec<&PathBuf> = home
        .iter()
        .filter(|(_, bytes)| {
            !bytes.is_empty() && sources_after.values().any(|source| source == *bytes)
        })
        .map(|(path, _)| path)
        .collect();
    assert!(
        shared.is_empty(),
        "DREAM_HOME holds a copy of a checkout file: {shared:?}"
    );
    let kernels: Vec<&PathBuf> = home
        .iter()
        .filter(|(_, bytes)| **bytes == candidate || **bytes == broken)
        .map(|(path, _)| path)
        .collect();
    assert!(
        kernels
            .iter()
            .all(|path| path.extension().is_some_and(|ext| ext == "wasm")),
        "only the staged kernels, sent through the port, came from the host: {kernels:?}"
    );
    Ok(())
}

fn python() -> &'static str {
    for name in ["python3", "python", "py"] {
        if Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return name;
        }
    }
    panic!("no python on PATH (scripts are Python 3 stdlib only)");
}

fn release(out: &Path, args: &[&str]) -> Result<(i32, String), Error> {
    let ran = Command::new(python())
        .arg(root().join("scripts").join("kernel_release.py"))
        .args(args)
        .arg("--out")
        .arg(out)
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok((ran.status.code().unwrap_or(-1), text))
}

fn started(out: &Path, run: &str, pid: u32) -> Result<(), Error> {
    fs::write(
        out.join("release.started.json"),
        json!({ "run": run, "pid": pid, "at": "now", "since": 0 }).to_string(),
    )?;
    Ok(())
}

fn finished(out: &Path, run: &str, result: &str) -> Result<(), Error> {
    fs::write(
        out.join("release.finished.json"),
        json!({ "run": run, "result": result, "code": i32::from(result != "pass") }).to_string(),
    )?;
    Ok(())
}

#[test]
fn the_kernel_release_runs_in_the_background_and_its_wait_fits_in_one_tool_call()
-> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let out = dir.path();
    let (code, text) = release(out, &["wait"])?;
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("no kernel release was started"), "{text}");

    started(out, "one", std::process::id())?;
    let (code, text) = release(out, &["wait", "--for", "0"])?;
    assert_eq!(code, 2, "{text}");
    assert!(
        text.contains("still running") && text.contains("run `just kernel-release-wait` again"),
        "{text}"
    );
    let (code, text) = release(out, &["start"])?;
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("already running"), "{text}");
    assert!(
        !out.join("release.log").exists(),
        "no second release started"
    );

    finished(out, "other", "pass")?;
    let (code, text) = release(out, &["wait", "--for", "0"])?;
    assert_eq!(
        code, 2,
        "an older release's result is not this one's: {text}"
    );
    finished(out, "one", "pass")?;
    let (code, text) = release(out, &["wait"])?;
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("passed") && text.contains("`just kernel-stage` stages it"),
        "{text}"
    );
    finished(out, "one", "fail")?;
    let (code, text) = release(out, &["wait"])?;
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("the kernel release failed"), "{text}");

    let mut gone = Command::new(python()).arg("--version").spawn()?;
    let pid = gone.id();
    gone.wait()?;
    fs::remove_file(out.join("release.finished.json"))?;
    started(out, "two", pid)?;
    let (code, text) = release(out, &["wait"])?;
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("stopped without a result") && text.contains("kernel-release-start"),
        "{text}"
    );
    Ok(())
}
