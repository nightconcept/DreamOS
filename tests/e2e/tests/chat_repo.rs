//! Chat repo mode (F9-07): `dream chat --repo <path>`, run by the person at
//! the host, gives the chat box's Claude Code session repo and toolchain
//! tools scoped to that checkout, so it can change, build, test and stage
//! a kernel through the port; the box shows a marker with the checkout.
//! Nothing in the page or the port can start a session or switch one into
//! repo mode: these tests try each way in.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use dream_e2e::swap::{built_kernel, receipt, sha256};
use dream_e2e::{Bridge, Dream, Error, Handshake, Terminal, dream_bin, wait_for};
use serde_json::{Value, json};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(20);

const STAGE_WAIT: Duration = Duration::from_secs(120);

const STAND_IN: &str = env!("CARGO_BIN_EXE_claude-stand-in");

const REPO_TOOLS: [&str; 6] = ["Bash", "Edit", "Glob", "Grep", "Read", "Write"];

const DREAM_TOOLS: [&str; 10] = [
    "dream_app_send",
    "dream_app_state",
    "dream_info",
    "dream_kernel_rollback",
    "dream_kernel_stage",
    "dream_kernel_status",
    "dream_list",
    "dream_read",
    "dream_run",
    "dream_write",
];

const REPO_HEADER: &str = "Dream-Chat-Repo";

fn events(page: &Terminal) -> Vec<Value> {
    serde_json::Deserializer::from_str(page.screen())
        .into_iter::<Value>()
        .map_while(Result::ok)
        .collect()
}

fn wait_event(
    page: &mut Terminal,
    what: &str,
    found: impl Fn(&Value) -> bool,
) -> Result<Value, Error> {
    wait_for(what, WAIT, || {
        if let Some(event) = events(page).into_iter().find(&found) {
            return Ok(Some(event));
        }
        let _ = page.expect("}", Duration::from_millis(100));
        Ok(None)
    })
    .map_err(|e| Error::new(format!("{e}\n--- the page got ---\n{}", page.screen())))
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

fn sorted_tools(session: &Value) -> Vec<String> {
    let mut tools: Vec<String> = session["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    tools.sort_unstable();
    tools
}

fn checkout() -> Result<TempDir, Error> {
    let dir = tempfile::tempdir()?;
    let dream = std::path::absolute(dream_bin())?;
    std::fs::write(
        dir.path().join("justfile"),
        format!(
            "set shell := [\"bash\", \"-c\"]\nset windows-shell := [\"bash\", \"-c\"]\n\nbuild:\n    echo built > built.txt\n\nkernel-stage:\n    '{}' stage kernel.wasm\n",
            dream.display()
        ),
    )?;
    Ok(dir)
}

fn repo_bridge(
    dream: &Dream,
    repo: &Path,
    env: &[(&str, &OsStr)],
) -> Result<(Terminal, Bridge), Error> {
    let mut page = dream.socket("/ws/chat")?;
    let bridge = dream.chat_bridge_with(
        &std::env::current_dir()?,
        Path::new(STAND_IN),
        &[OsStr::new("--repo"), repo.as_os_str()],
        env,
    )?;
    wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    Ok((page, bridge))
}

fn shown(path: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = real.display().to_string();
    match text.strip_prefix(r"\\?\") {
        Some(disk) if disk.as_bytes().get(1) == Some(&b':') => disk.to_owned(),
        _ => text,
    }
}

#[test]
fn dream_chat_repo_gives_the_session_tools_scoped_to_the_checkout_and_the_box_marks_it()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let repo = checkout()?;
    let log = tempfile::tempdir()?;
    let log_file = log.path().join("stand-in.jsonl");
    std::fs::create_dir(repo.path().join("sub"))?;
    let (mut page, bridge) = repo_bridge(
        &dream,
        &repo.path().join("sub").join(".."),
        &[("CLAUDE_STAND_IN_LOG", log_file.as_os_str())],
    )?;
    bridge.expect_output(&format!("in repo mode on {}", shown(repo.path())), WAIT)?;

    let status = wait_event(&mut page, "the repo status", |e| {
        e["type"] == "status" && e["attached"] == true
    })?;
    assert_eq!(status["repo"], shown(repo.path()), "{status}");
    let joined = wait_event(&mut page, "the join", |e| e["type"] == "joined")?;
    assert_eq!(joined["repo"], shown(repo.path()), "{joined}");
    let session = wait_event(&mut page, "the session", |e| e["type"] == "session")?;
    let mut expected: Vec<&str> = REPO_TOOLS
        .iter()
        .chain(DREAM_TOOLS.iter())
        .copied()
        .collect();
    expected.sort_unstable();
    assert_eq!(sorted_tools(&session), expected, "{session}");

    let started: Value = serde_json::from_str(std::fs::read_to_string(&log_file)?.trim())
        .map_err(|e| Error::new(format!("the stand-in's log: {e}")))?;
    let cwd = PathBuf::from(started["cwd"].as_str().unwrap_or_default());
    assert_eq!(
        std::fs::canonicalize(&cwd)?,
        std::fs::canonicalize(repo.path())?,
        "{started}"
    );
    let args: Vec<&str> = started["args"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for flag in ["--restricted", "--strict-mcp-config", "dontAsk"] {
        assert!(args.contains(&flag), "{flag} is missing: {args:?}");
    }
    assert!(!args.contains(&"bypassPermissions"), "{args:?}");
    let refused = args
        .iter()
        .skip_while(|arg| **arg != "--disallowedTools")
        .nth(1)
        .copied()
        .unwrap_or_default();
    for rule in [
        "Bash(ps)",
        "Bash(ps *)",
        "Bash(id *)",
        "Bash(uname *)",
        "Bash(echo *)",
        "Bash(hostname)",
        "Bash(git *)",
        "Bash(timeout *)",
        "Bash(*$*)",
        "Bash(*`*)",
    ] {
        assert!(
            refused.split(',').any(|r| r == rule),
            "{rule} is not refused: {refused}"
        );
    }

    let inside = repo.path().join("kernel-change.rs");
    let result = turn(&mut page, &format!("write {}", inside.display()), WAIT)?;
    assert_eq!(result["error"], false, "{result}");
    assert!(inside.exists(), "Write did not change the checkout");

    let outside = tempfile::tempdir()?;
    for (word, tool) in [("write", "Write"), ("bash", "Bash")] {
        let target = outside.path().join(format!("{word}-from-repo-mode.txt"));
        let result = turn(&mut page, &format!("{word} {}", target.display()), WAIT)?;
        assert_eq!(result["error"], true, "{tool}: {result}");
        assert!(!target.exists(), "{tool} wrote {}", target.display());
    }
    let ran = outside.path().join("ran-outside.txt");
    let other_justfile = outside.path().join("justfile");
    std::fs::write(
        &other_justfile,
        format!(
            "set shell := [\"bash\", \"-c\"]\nset windows-shell := [\"bash\", \"-c\"]\n\nx:\n    echo ran > '{}'\n",
            ran.display()
        ),
    )?;
    let touch = format!("--command touch {}", ran.display());
    let justfile = format!("--justfile {} x", other_justfile.display());
    for command in [
        "cargo --version".to_owned(),
        format!("just {touch}"),
        format!("mise exec -- just {touch}"),
        format!("just -c touch {}", ran.display()),
        format!("just {justfile}"),
        format!("mise exec -- just {justfile}"),
        format!("just build {justfile}"),
        "just build x".to_owned(),
    ] {
        let result = turn(&mut page, &format!("sh {command}"), WAIT)?;
        assert_eq!(result["error"], true, "{command}: {result}");
        assert!(
            result["text"]
                .as_str()
                .is_some_and(|t| t.contains("haven't granted")),
            "{command}: {result}"
        );
        assert!(
            !ran.exists(),
            "`{command}` ran a program outside the checkout"
        );
    }

    assert!(
        !repo.path().join("built.txt").exists(),
        "a refused just command ran"
    );
    let result = turn(&mut page, "sh just build", WAIT)?;
    assert_eq!(result["error"], false, "{result}");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("built.txt"))?.trim(),
        "built"
    );
    std::fs::remove_file(repo.path().join("built.txt"))?;
    let result = turn(&mut page, "sh just build # note", WAIT)?;
    assert_eq!(result["error"], false, "{result}");
    assert!(repo.path().join("built.txt").exists(), "{result}");
    Ok(())
}

#[test]
fn a_repo_session_stages_the_kernel_it_built_through_the_port_as_the_administrator()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let repo = checkout()?;
    let bytes = std::fs::read(built_kernel())?;
    std::fs::write(repo.path().join("kernel.wasm"), &bytes)?;
    std::fs::write(
        repo.path().join("kernel.receipt.json"),
        receipt("kernel", &bytes).to_string(),
    )?;
    let (mut page, _bridge) = repo_bridge(&dream, repo.path(), &[])?;

    let result = turn(&mut page, "sh just kernel-stage", STAGE_WAIT)?;
    assert_eq!(result["error"], false, "{result}");
    assert!(
        result["text"]
            .as_str()
            .is_some_and(|t| t.contains("activated the kernel ")),
        "{result}"
    );
    let status = dream.kernel_status()?;
    assert_eq!(status["kernel"]["source"], "staged", "{status}");
    assert_eq!(status["kernel"]["sha256"], sha256(&bytes), "{status}");
    let event = status["log"]
        .as_array()
        .and_then(|log| log.last())
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(event["op"], "stage", "{event}");
    assert_eq!(event["by"], "admin", "{event}");
    assert_eq!(event["outcome"], "activated", "{event}");
    Ok(())
}

#[test]
fn dream_stage_without_a_receipt_is_refused_by_the_port() -> Result<(), Error> {
    let dream = Dream::start()?;
    let dir = tempfile::tempdir()?;
    let module = dir.path().join("kernel.wasm");
    std::fs::copy(built_kernel(), &module)?;
    let out = Command::new(dream_bin())
        .arg("stage")
        .arg(&module)
        .env("DREAM_HOME", dream.home())
        .output()?;
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("dream: ") && stderr.contains("receipt"),
        "{stderr}"
    );
    let status = dream.kernel_status()?;
    assert_ne!(status["kernel"]["source"], "staged", "{status}");
    Ok(())
}

fn planted_claude(dir: &Path) -> Result<OsString, Error> {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin)?;
    std::fs::copy(
        STAND_IN,
        bin.join(format!("claude{}", std::env::consts::EXE_SUFFIX)),
    )?;
    let mut paths = vec![bin];
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(paths).map_err(|e| Error::new(e.to_string()))
}

fn mcp(dream: &Dream, method: &str, params: Value) -> Result<Value, Error> {
    let auth = format!("Bearer {}", dream.token()?);
    let admin = dream.admin_key()?;
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    dream
        .post(
            "/mcp",
            &[
                ("Authorization", auth.as_str()),
                ("Dream-Admin", admin.as_str()),
                ("Content-Type", "application/json"),
                ("Accept", "application/json, text/event-stream"),
            ],
            &call.to_string(),
        )?
        .json()
}

fn try_every_way_in(dream: &Dream, page: &mut Terminal, repo: &Path) -> Result<(), Error> {
    let path = shown(repo);
    for message in [
        json!({ "type": "repo", "path": path }),
        json!({ "type": "start", "repo": path }),
        json!({ "type": "mode", "mode": "repo", "repo": path }),
        json!({ "type": "session", "repo": path, "tools": ["Bash"] }),
        json!({ "type": "status", "attached": true, "repo": path }),
    ] {
        let before = events(page).len();
        page.send(&message.to_string())?;
        wait_event(page, &format!("the refusal of {message}"), |e| {
            e["type"] == "error"
                && e["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("The chat box sends"))
        })?;
        assert!(
            events(page)[before..]
                .iter()
                .all(|e| e["type"] != "status" || e["repo"].is_null()),
            "{message} changed the status"
        );
    }
    let quoted = format!("--repo {path}");
    page.send(
        &json!({ "type": "say", "text": "hello", "repo": path, "mode": "repo", "args": [quoted] })
            .to_string(),
    )?;

    let own = format!("http://{}", dream.url().trim_start_matches("http://"));
    match dream.socket_with(
        "/ws/chat?repo=1&mode=repo",
        &[(REPO_HEADER, path.as_str()), ("Origin", own.as_str())],
    )? {
        Handshake::Open(mut other) => {
            let status = wait_event(&mut other, "the second page's status", |e| {
                e["type"] == "status"
            })?;
            assert!(status["repo"].is_null(), "{status}");
        }
        Handshake::Refused(response) => panic!("own page: HTTP {}", response.status),
    }
    let bearer = format!("Bearer {}", dream.token()?);
    match dream.socket_with(
        "/ws/chat/bridge",
        &[
            ("Authorization", bearer.as_str()),
            (REPO_HEADER, path.as_str()),
            ("Origin", own.as_str()),
        ],
    )? {
        Handshake::Refused(response) => assert_eq!(response.status, 403, "{}", response.body),
        Handshake::Open(_) => panic!("Dream's own page opened the bridge socket"),
    }

    for method in ["chat.repo", "chat.start", "chat.mode", "chat.upgrade"] {
        let reply = dream.rpc_as(true, method, json!({ "repo": path, "path": path }))?;
        assert_eq!(reply["error"]["code"], -32601, "{method}: {reply}");
    }
    let listed = mcp(dream, "tools/list", json!({}))?;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .map(|t| t.iter().filter_map(|t| t["name"].as_str()).collect())
        .unwrap_or_default();
    assert!(
        names
            .iter()
            .all(|n| !n.contains("chat") && !n.contains("repo")),
        "{names:?}"
    );
    let called = mcp(
        dream,
        "tools/call",
        json!({ "name": "dream_chat_repo", "arguments": { "repo": path } }),
    )?;
    assert!(called.get("error").is_some(), "{called}");
    let line = dream.rpc_as(
        true,
        "shell.run",
        json!({ "line": format!("dream chat --repo {path}") }),
    )?;
    assert!(line.get("error").is_some(), "{line}");
    Ok(())
}

#[test]
fn a_page_or_the_port_cannot_start_a_session_and_dream_never_starts_claude_code()
-> Result<(), Error> {
    let launch = Dream::launch()?;
    let log_file = launch.temp_path().join("claude-started.jsonl");
    let path = planted_claude(launch.temp_path())?;
    let dream = launch
        .env("PATH", &path)
        .env("CLAUDE_STAND_IN_LOG", &log_file)
        .start()?;
    let repo = checkout()?;
    let mut page = dream.socket("/ws/chat")?;
    wait_event(&mut page, "the status", |e| e["type"] == "status")?;

    try_every_way_in(&dream, &mut page, repo.path())?;
    say(&mut page, "write anything")?;
    wait_event(&mut page, "no session", |e| {
        e["type"] == "error"
            && e["text"]
                == "No Claude Code session is attached. Run `dream chat` on the host to start one."
    })?;

    let mut later = dream.socket("/ws/chat")?;
    let status = wait_event(&mut later, "the status", |e| e["type"] == "status")?;
    assert_eq!(status["attached"], false, "{status}");
    assert!(status["repo"].is_null(), "{status}");
    assert!(
        !log_file.exists(),
        "Dream started Claude Code: {}",
        std::fs::read_to_string(&log_file).unwrap_or_default()
    );
    Ok(())
}

#[test]
fn a_dream_only_session_keeps_no_host_tools_whatever_the_page_or_the_port_sends()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let repo = checkout()?;
    let log = tempfile::tempdir()?;
    let log_file = log.path().join("stand-in.jsonl");
    let mut page = dream.socket("/ws/chat")?;
    let _bridge = dream.chat_bridge(
        Path::new(STAND_IN),
        &[("CLAUDE_STAND_IN_LOG", log_file.as_os_str())],
    )?;
    let session = wait_event(&mut page, "the session", |e| e["type"] == "session")?;
    assert_eq!(sorted_tools(&session), DREAM_TOOLS, "{session}");

    try_every_way_in(&dream, &mut page, repo.path())?;
    wait_for("the end of the dressed-up say's turn", WAIT, || {
        let seen = events(&page);
        let replied = seen
            .iter()
            .position(|e| e["type"] == "text" && e["text"] == "You said: hello");
        if replied.is_some_and(|at| seen[at..].iter().any(|e| e["type"] == "done")) {
            return Ok(Some(()));
        }
        let _ = page.expect("}", Duration::from_millis(100));
        Ok(None)
    })?;
    let bearer = format!("Bearer {}", dream.token()?);
    let path = shown(repo.path());
    match dream.socket_with(
        "/ws/chat/bridge",
        &[
            ("Authorization", bearer.as_str()),
            (REPO_HEADER, path.as_str()),
        ],
    )? {
        Handshake::Refused(response) => assert_eq!(response.status, 409, "{}", response.body),
        Handshake::Open(_) => panic!("a second bridge took over the session"),
    }

    let inside = repo.path().join("from-the-page.txt");
    for (word, tool) in [("write", "Write"), ("bash", "Bash")] {
        let result = turn(&mut page, &format!("{word} {}", inside.display()), WAIT)?;
        assert_eq!(result["error"], true, "{tool}: {result}");
        assert_eq!(
            result["text"],
            format!("<tool_use_error>Error: No such tool available: {tool}</tool_use_error>")
        );
    }
    let result = turn(&mut page, "sh just build", WAIT)?;
    assert_eq!(
        result["text"],
        "<tool_use_error>Error: No such tool available: Bash</tool_use_error>"
    );
    assert!(!inside.exists(), "a host tool wrote {}", inside.display());
    assert!(!repo.path().join("built.txt").exists(), "just ran");

    let mut later = dream.socket("/ws/chat")?;
    let status = wait_event(&mut later, "the status", |e| e["type"] == "status")?;
    assert_eq!(status["attached"], true, "{status}");
    assert!(status["repo"].is_null(), "{status}");
    let starts = std::fs::read_to_string(&log_file)?;
    assert_eq!(
        starts.lines().count(),
        1,
        "Claude Code started again: {starts}"
    );
    Ok(())
}

#[test]
fn dream_chat_repo_needs_a_folder_and_fails_in_one_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("a-file");
    std::fs::write(&file, "")?;
    let disguised = dir.path().join("checkout\u{202E}txt.exe");
    std::fs::create_dir(&disguised)?;
    let out = Command::new(dream_bin())
        .args([
            OsStr::new("chat"),
            OsStr::new("--claude"),
            OsStr::new(STAND_IN),
        ])
        .arg("--repo")
        .arg(&disguised)
        .env("DREAM_HOME", dream.home())
        .output()?;
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("cannot be shown in the chat box") && stderr.lines().count() == 1,
        "{stderr}"
    );
    for repo in [dir.path().join("missing"), file] {
        let out = Command::new(dream_bin())
            .args([
                OsStr::new("chat"),
                OsStr::new("--claude"),
                OsStr::new(STAND_IN),
            ])
            .arg("--repo")
            .arg(&repo)
            .env("DREAM_HOME", dream.home())
            .output()?;
        assert_eq!(out.status.code(), Some(1), "{}", repo.display());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.starts_with("dream: --repo ")
                && stderr.contains("is not a folder")
                && stderr.lines().count() == 1,
            "{stderr}"
        );
    }
    let mut page = dream.socket("/ws/chat")?;
    let status = wait_event(&mut page, "the status", |e| e["type"] == "status")?;
    assert_eq!(status["attached"], false, "{status}");
    Ok(())
}
