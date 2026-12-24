//! F4-01: `POST /rpc` speaks JSON-RPC 2.0 with a bearer token, and agent
//! calls run in the same shell, filesystem and journal as the terminal.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

fn terminal(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

fn result(dream: &Dream, method: &str, params: Value) -> Result<Value, Error> {
    let reply = dream.rpc(method, params)?;
    assert_eq!(reply["jsonrpc"], "2.0", "{reply}");
    assert_eq!(reply["id"], 1, "{reply}");
    assert!(reply.get("error").is_none(), "{method} failed: {reply}");
    Ok(reply["result"].clone())
}

fn failure(dream: &Dream, method: &str, params: Value) -> Result<Value, Error> {
    let reply = dream.rpc(method, params)?;
    assert!(
        reply.get("result").is_none(),
        "{method} did not fail: {reply}"
    );
    assert_eq!(reply["id"], 1, "{reply}");
    Ok(reply["error"].clone())
}

#[test]
fn shell_run_returns_the_value_as_json_and_the_rendered_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let sum = result(&dream, "shell.run", json!({ "line": "[1 2 3] | math sum" }))?;
    assert_eq!(sum, json!({ "value": 6, "text": "6\n" }));

    let record = result(
        &dream,
        "shell.run",
        json!({ "line": "{name: \"ada\", langs: [\"rust\" \"ts\"], ok: true}" }),
    )?;
    assert_eq!(
        record["value"],
        json!({ "name": "ada", "langs": ["rust", "ts"], "ok": true })
    );
    let text = record["text"].as_str().unwrap_or_default();
    assert!(text.contains("│ name  │ ada"), "{text}");
    assert!(!text.contains('\x1b'), "the text has no colors: {text:?}");
    assert!(
        !text.contains('\r'),
        "the text has \\n line breaks: {text:?}"
    );
    Ok(())
}

#[test]
fn shell_run_keeps_the_folder_and_variables_between_calls() -> Result<(), Error> {
    let dream = Dream::start()?;
    result(
        &dream,
        "shell.run",
        json!({ "line": "mkdir work; cd work" }),
    )?;
    result(&dream, "shell.run", json!({ "line": "let n = 41" }))?;
    let pwd = result(&dream, "shell.run", json!({ "line": "pwd" }))?;
    assert_eq!(pwd["value"], "/home/work");
    let n = result(&dream, "shell.run", json!({ "line": "$n + 1" }))?;
    assert_eq!(n["value"], 42);
    Ok(())
}

#[test]
fn shell_run_of_a_line_that_waits_replies_when_the_wait_ends() -> Result<(), Error> {
    let dream = Dream::start()?;
    let took = dream_e2e::Stopwatch::start();
    let reply = result(
        &dream,
        "shell.run",
        json!({ "line": "\"late\" | save late.txt; sleep 300ms; 7" }),
    )?;
    assert!(
        took.elapsed() >= Duration::from_millis(300),
        "{:?}",
        took.elapsed()
    );
    assert_eq!(reply["value"], 7);
    let read = result(&dream, "fs.read", json!({ "path": "late.txt" }))?;
    assert_eq!(read["value"], "late");
    Ok(())
}

#[test]
fn a_shell_error_is_a_json_rpc_error_with_its_name_and_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let error = failure(&dream, "shell.run", json!({ "line": "1 / 0" }))?;
    assert_eq!(error["code"], -32000, "{error}");
    assert_eq!(error["message"], "division by zero", "{error}");
    assert_eq!(error["data"]["name"], "drsh::shell::division_by_zero");
    let text = error["data"]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("Error: drsh::shell::division_by_zero\n  × division by zero\n"),
        "{text}"
    );
    assert!(text.contains("1 / 0"), "the text shows the line: {text}");
    Ok(())
}

#[test]
fn a_line_longer_than_the_shell_allows_is_refused_by_the_shell() -> Result<(), Error> {
    let dream = Dream::start()?;
    let line = format!("echo {}", "x".repeat(64 * 1024));
    let error = failure(&dream, "shell.run", json!({ "line": line }))?;
    assert_eq!(
        error["data"]["name"], "drsh::parser::line_too_long",
        "{error}"
    );
    Ok(())
}

fn agent_lines(dream: &Dream) -> Vec<String> {
    let path = dream
        .home()
        .join("computers")
        .join("default")
        .join("dream.db");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    db.prepare("SELECT data FROM inputs WHERE kind = 'rpc' ORDER BY id")
        .and_then(|mut q| {
            q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_else(|e| panic!("read the journal: {e}"))
        .iter()
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .filter_map(|call| call["params"]["line"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_line_the_terminal_could_not_type_is_refused_before_the_history_and_the_journal()
-> Result<(), Error> {
    let dream = Dream::start()?;
    result(&dream, "shell.run", json!({ "line": "echo first" }))?;

    let escapes = "echo hi\u{1b}]0;PWNED\u{7}\u{1b}[2J\u{1b}[31mRED";
    let error = failure(&dream, "shell.run", json!({ "line": escapes }))?;
    assert_eq!(error["code"], -32000, "{error}");
    assert_eq!(
        error["data"]["name"], "drsh::parser::control_character",
        "{error}"
    );
    assert_eq!(
        error["message"],
        "the line has a control character (U+001B) at byte 7; a typed line cannot hold one"
    );
    for line in [
        "echo a\tb",
        "echo a\nb",
        "echo a\rb",
        "echo \u{7f}",
        "echo \u{9b}31m",
    ] {
        let error = failure(&dream, "shell.run", json!({ "line": line }))?;
        assert_eq!(
            error["data"]["name"], "drsh::parser::control_character",
            "{line:?}: {error}"
        );
    }
    let long = format!("echo {}", "x".repeat(64 * 1024));
    let error = failure(&dream, "shell.run", json!({ "line": long }))?;
    assert_eq!(
        error["data"]["name"], "drsh::parser::line_too_long",
        "{error}"
    );

    let history = result(
        &dream,
        "shell.run",
        json!({ "line": "history | get command" }),
    )?;
    assert_eq!(
        history["value"],
        json!(["echo first", "history | get command"]),
        "a refused line is not in the agents' history"
    );
    assert_eq!(
        agent_lines(&dream),
        ["echo first", "history | get command"],
        "a refused line is not journaled"
    );

    let mut term = terminal(&dream)?;
    term.send("\x1b[A")?;
    term.expect("history | get command", WAIT)?;
    term.send("\x1b[A")?;
    term.expect("echo first", WAIT)?;
    assert!(
        !term.screen().contains("PWNED") && !term.screen().contains("\x1b]0;"),
        "no agent's escape reaches the terminal on Up: {:?}",
        term.screen()
    );
    Ok(())
}

#[test]
fn fs_read_gives_back_every_file_fs_write_takes() -> Result<(), Error> {
    let dream = Dream::start()?;
    let limit = 1024 * 1024;
    let files = [
        ("full.txt", "y".repeat(limit)),
        ("breaks.txt", "\n".repeat(limit)),
        ("lines.txt", "x\n".repeat(limit / 2)),
        ("crlf.txt", "a\r\n".repeat(limit / 3)),
    ];
    for (name, text) in &files {
        result(&dream, "fs.write", json!({ "path": name, "text": text }))?;
        let read = result(&dream, "fs.read", json!({ "path": name }))?;
        assert!(
            read["value"].as_str() == Some(text.as_str()),
            "{name}: fs.read gives {} bytes of {}",
            read["value"].as_str().map_or(0, str::len),
            text.len()
        );
    }
    let read = result(&dream, "fs.read", json!({ "path": "full.txt" }))?;
    assert!(
        read["text"].as_str() == Some(format!("{}\n", "y".repeat(limit)).as_str()),
        "the text is the file as the terminal shows it"
    );
    let over = failure(
        &dream,
        "fs.write",
        json!({ "path": "over.txt", "text": "y".repeat(limit + 1) }),
    )?;
    assert_eq!(over["code"], -32000, "a file past the limit is refused");
    Ok(())
}

#[test]
fn fs_write_read_list_and_remove_work_on_dreams_own_files() -> Result<(), Error> {
    let dream = Dream::start()?;
    let written = result(
        &dream,
        "fs.write",
        json!({ "path": "/home/notes.md", "text": "# Notes\nfirst\n" }),
    )?;
    assert_eq!(written, json!({ "value": null, "text": "" }));
    let read = result(&dream, "fs.read", json!({ "path": "/home/notes.md" }))?;
    assert_eq!(read["value"], "# Notes\nfirst\n");

    result(
        &dream,
        "fs.write",
        json!({ "path": "notes.md", "text": "replaced" }),
    )?;
    let read = result(&dream, "fs.read", json!(["notes.md"]))?;
    assert_eq!(read["value"], "replaced", "a relative path starts at /home");

    let listed = result(&dream, "fs.list", json!({ "path": "/home" }))?;
    let entries = listed["value"].as_array().cloned().unwrap_or_default();
    assert_eq!(entries.len(), 1, "{listed}");
    assert_eq!(
        entries[0]["name"], "/home/notes.md",
        "as `ls /home` names it"
    );
    assert_eq!(entries[0]["type"], "file");
    assert_eq!(entries[0]["size"], 8);
    assert!(
        listed["text"]
            .as_str()
            .unwrap_or_default()
            .contains("notes.md"),
        "{listed}"
    );
    let here = result(&dream, "fs.list", json!({}))?;
    assert_eq!(
        here["value"][0]["name"], "notes.md",
        "the default is the session's folder, /home"
    );

    result(&dream, "fs.remove", json!({ "path": "/home/notes.md" }))?;
    let listed = result(&dream, "fs.list", json!({ "path": "/home" }))?;
    assert_eq!(listed["value"], json!([]));
    let gone = failure(&dream, "fs.read", json!({ "path": "/home/notes.md" }))?;
    assert_eq!(gone["data"]["name"], "drsh::shell::not_found", "{gone}");
    Ok(())
}

#[test]
fn fs_remove_of_a_folder_needs_recursive() -> Result<(), Error> {
    let dream = Dream::start()?;
    result(&dream, "shell.run", json!({ "line": "mkdir /tmp/d" }))?;
    result(
        &dream,
        "fs.write",
        json!({ "path": "/tmp/d/a.txt", "text": "a" }),
    )?;
    let refused = failure(&dream, "fs.remove", json!({ "path": "/tmp/d" }))?;
    assert_eq!(
        refused["data"]["name"], "drsh::shell::is_a_folder",
        "{refused}"
    );
    result(
        &dream,
        "fs.remove",
        json!({ "path": "/tmp/d", "recursive": true }),
    )?;
    let listed = result(&dream, "fs.list", json!({ "path": "/tmp" }))?;
    assert_eq!(listed["value"], json!([]));
    Ok(())
}

#[test]
fn fs_calls_keep_dreams_rules_sys_is_read_only_and_limits_hold() -> Result<(), Error> {
    let dream = Dream::start()?;
    let info = result(&dream, "fs.read", json!({ "path": "/sys/info" }))?;
    let info: Value = serde_json::from_str(info["value"].as_str().unwrap_or_default())
        .unwrap_or_else(|e| panic!("/sys/info is not JSON: {e}"));
    assert!(info["version"].is_string(), "{info}");

    let refused = failure(
        &dream,
        "fs.write",
        json!({ "path": "/sys/info", "text": "x" }),
    )?;
    assert_eq!(
        refused["data"]["name"], "drsh::shell::read_only",
        "{refused}"
    );
    let refused = failure(&dream, "fs.remove", json!({ "path": "/sys/procs" }))?;
    assert_eq!(
        refused["data"]["name"], "drsh::shell::read_only",
        "{refused}"
    );

    let outside = failure(
        &dream,
        "fs.write",
        json!({ "path": "/etc/passwd", "text": "x" }),
    )?;
    assert_eq!(outside["code"], -32000, "{outside}");

    let big = "x".repeat(1024 * 1024 + 1);
    let too_big = failure(
        &dream,
        "fs.write",
        json!({ "path": "big.txt", "text": big }),
    )?;
    assert_eq!(
        too_big["data"]["name"], "drsh::shell::filesystem_limit",
        "{too_big}"
    );
    let listed = result(&dream, "fs.list", json!({ "path": "/home" }))?;
    assert_eq!(
        listed["value"],
        json!([]),
        "a refused write changes nothing"
    );
    Ok(())
}

#[test]
fn sys_info_gives_the_sys_record() -> Result<(), Error> {
    let dream = Dream::start()?;
    let info = result(&dream, "sys.info", json!({}))?;
    let value = &info["value"];
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"), "{info}");
    assert!(value["sessions"].as_i64().is_some_and(|n| n >= 1), "{info}");
    for key in ["build", "uptime", "cols", "rows"] {
        assert!(value.get(key).is_some(), "sys.info has {key}: {info}");
    }
    assert!(
        info["text"]
            .as_str()
            .unwrap_or_default()
            .contains("version"),
        "{info}"
    );
    let no_params = result(&dream, "sys.info", Value::Null)?;
    assert_eq!(no_params["value"]["version"], value["version"]);
    Ok(())
}

#[test]
fn a_call_without_the_token_gets_401() -> Result<(), Error> {
    let dream = Dream::start()?;
    let token = dream.token()?;
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "fs.write",
                       "params": { "path": "/home/x.txt", "text": "x" } })
    .to_string();
    let json_type = ("Content-Type", "application/json");

    let none = dream.post("/rpc", &[json_type], &call)?;
    assert_eq!(none.status, 401, "{}", none.body);
    assert_eq!(
        none.header("www-authenticate"),
        Some("Bearer realm=\"dream\"")
    );
    assert_eq!(none.json()?["error"]["code"], -32001, "{}", none.body);

    let mut wrong_token = token.clone();
    wrong_token.replace_range(..1, if token.starts_with('0') { "1" } else { "0" });
    for auth in [
        format!("Bearer {wrong_token}"),
        format!("Bearer {}", &token[..token.len() - 1]),
        format!("Bearer {token}x"),
        format!("Basic {token}"),
        token.clone(),
        "Bearer ".to_owned(),
    ] {
        let refused = dream.post("/rpc", &[("Authorization", &auth), json_type], &call)?;
        assert_eq!(refused.status, 401, "{auth}: {}", refused.body);
        assert!(
            !refused.body.contains(&token[..16]),
            "no reply holds the token"
        );
    }
    assert_eq!(result(&dream, "fs.list", json!({}))?["value"], json!([]));

    let lower = dream.post(
        "/rpc",
        &[("authorization", &format!("bearer {token}")), json_type],
        &call,
    )?;
    assert_eq!(lower.status, 200, "{}", lower.body);
    Ok(())
}

#[test]
fn the_token_is_made_at_first_boot_owner_only_and_kept() -> Result<(), Error> {
    let dream = Dream::start()?;
    let token = dream.token()?;
    assert_eq!(token.len(), 64, "{token}");
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()), "{token}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dream.home().join("token"))?
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "mode {mode:o}");
    }
    let dream = dream.restart()?;
    assert_eq!(dream.token()?, token, "a restart keeps the token");
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_token_file_others_can_read_is_set_back_to_0600() -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    let dream = Dream::start()?;
    let path = dream.home().join("token");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
    let dream = dream.restart()?;
    let mode = std::fs::metadata(&path)?.permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "mode {mode:o}");
    assert_eq!(result(&dream, "fs.list", json!({}))?["value"], json!([]));
    Ok(())
}

#[test]
fn run_json_has_the_url_and_the_process_id() -> Result<(), Error> {
    let dream = Dream::start()?;
    let text = std::fs::read_to_string(dream.home().join("run.json"))?;
    let run: Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("run.json is not JSON ({e}): {text}"));
    assert_eq!(run, json!({ "url": dream.url(), "pid": dream.pid() }));
    Ok(())
}

#[test]
fn a_token_file_cut_short_stops_the_boot() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("home");
    std::fs::create_dir_all(&home)?;
    std::fs::write(home.join("token"), "abc\n")?;
    let Err(error) = launch.start() else {
        panic!("dream started with a 3-character token");
    };
    assert!(
        error
            .to_string()
            .contains("is not a token (it must be one word of plain text, at least 32 characters)"),
        "{error}"
    );
    Ok(())
}

#[test]
fn run_json_is_removed_when_dream_is_asked_to_stop() -> Result<(), Error> {
    let mut dream = Dream::start()?;
    let path = dream.home().join("run.json");
    assert!(path.is_file(), "run.json is written at start");
    result(&dream, "sys.info", json!({}))?;
    dream.terminate()?;
    let status = dream.wait_exit(WAIT)?;
    assert_eq!(status.code(), Some(0), "{status:?}");
    assert!(
        !path.exists(),
        "run.json is removed after SIGTERM (Ctrl-Break on Windows)"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn run_json_is_removed_on_a_clean_exit() -> Result<(), Error> {
    let mut dream = Dream::start()?;
    let path = dream.home().join("run.json");
    assert!(path.is_file(), "run.json is written at start");
    result(&dream, "sys.info", json!({}))?;
    dream.interrupt()?;
    let status = dream.wait_exit(WAIT)?;
    assert_eq!(status.code(), Some(0), "{status:?}");
    assert!(!path.exists(), "run.json is removed on a clean exit");
    Ok(())
}

#[test]
fn requests_from_web_pages_and_other_host_names_are_refused() -> Result<(), Error> {
    let dream = Dream::start()?;
    let auth = format!("Bearer {}", dream.token()?);
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "fs.write",
                       "params": { "path": "/home/pwned.txt", "text": "x" } })
    .to_string();
    let port = dream
        .url()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    let evil = format!("evil.example:{port}");
    let refused: [&[(&str, &str)]; 5] = [
        &[("Origin", "http://evil.example")],
        &[("Origin", "null")],
        &[("Origin", dream.url())],
        &[("Sec-Fetch-Site", "cross-site")],
        &[("Host", &evil)],
    ];
    for extra in refused {
        let mut headers = vec![
            ("Authorization", auth.as_str()),
            ("Content-Type", "application/json"),
        ];
        headers.extend_from_slice(extra);
        let reply = dream.post("/rpc", &headers, &call)?;
        assert_eq!(reply.status, 403, "{extra:?}: {}", reply.body);
        assert_eq!(reply.json()?["error"]["code"], -32002, "{}", reply.body);
    }
    for host in [
        format!("localhost:{port}"),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
    ] {
        let reply = dream.post(
            "/rpc",
            &[
                ("Host", &host),
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "sys.info" }).to_string(),
        )?;
        assert_eq!(reply.status, 200, "{host}: {}", reply.body);
    }
    let listed = result(&dream, "fs.list", json!({ "path": "/home" }))?;
    assert_eq!(listed["value"], json!([]), "no refused call ran");

    let form = dream.post(
        "/rpc",
        &[("Authorization", &auth), ("Content-Type", "text/plain")],
        &call,
    )?;
    assert_eq!(form.status, 415, "{}", form.body);
    Ok(())
}

#[test]
fn a_request_larger_than_the_limit_gets_413() -> Result<(), Error> {
    let dream = Dream::start()?;
    let auth = format!("Bearer {}", dream.token()?);
    let declared = (7 * 1024 * 1024).to_string();
    let reply = dream.post(
        "/rpc",
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
            ("Content-Length", &declared),
        ],
        "",
    )?;
    assert_eq!(reply.status, 413, "{}", reply.body);
    Ok(())
}

#[test]
fn json_rpc_errors_follow_the_spec() -> Result<(), Error> {
    let dream = Dream::start()?;
    let reply = |body: &str| -> Result<Value, Error> {
        let response = dream.rpc_raw(body)?;
        assert_eq!(response.status, 200, "{}", response.body);
        response.json()
    };
    let parse = reply("{not json")?;
    assert_eq!(parse["error"]["code"], -32700, "{parse}");
    assert_eq!(parse["id"], Value::Null);

    let no_version = reply(r#"{"id": 3, "method": "sys.info"}"#)?;
    assert_eq!(no_version["error"]["code"], -32600, "{no_version}");
    assert_eq!(no_version["id"], 3);

    let unknown = reply(r#"{"jsonrpc": "2.0", "id": "a", "method": "fs.chmod"}"#)?;
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");
    assert_eq!(unknown["id"], "a");

    let bad = failure(&dream, "shell.run", json!({ "cmd": "ls" }))?;
    assert_eq!(bad["code"], -32602, "{bad}");
    let missing = failure(&dream, "fs.read", json!({}))?;
    assert_eq!(missing["code"], -32602, "{missing}");
    let wrong_type = failure(&dream, "shell.run", json!({ "line": 5 }))?;
    assert_eq!(wrong_type["code"], -32602, "{wrong_type}");
    Ok(())
}

#[test]
fn a_batch_runs_in_order_and_a_notification_gets_no_reply() -> Result<(), Error> {
    let dream = Dream::start()?;
    let batch = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "fs.write", "params": { "path": "b.txt", "text": "one" } },
        { "jsonrpc": "2.0", "method": "shell.run", "params": { "line": "\"two\" | save --force b.txt" } },
        { "jsonrpc": "2.0", "id": 2, "method": "fs.read", "params": { "path": "b.txt" } }
    ]);
    let response = dream.rpc_raw(&batch.to_string())?;
    let replies = response.json()?;
    let replies = replies.as_array().cloned().unwrap_or_default();
    assert_eq!(replies.len(), 2, "{}", response.body);
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[1]["result"]["value"], "two", "{}", response.body);

    let note = json!({ "jsonrpc": "2.0", "method": "fs.remove", "params": { "path": "b.txt" } });
    let response = dream.rpc_raw(&note.to_string())?;
    assert_eq!(response.status, 204, "{}", response.body);
    assert_eq!(response.body, "");
    assert_eq!(result(&dream, "fs.list", json!({}))?["value"], json!([]));
    Ok(())
}

#[test]
fn a_change_over_rpc_shows_up_in_the_web_terminal() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = terminal(&dream)?;

    result(
        &dream,
        "fs.write",
        json!({ "path": "/home/from-agent.txt", "text": "hello from the agent\n" }),
    )?;
    assert_eq!(
        out(&mut term, "cat from-agent.txt")?,
        "hello from the agent"
    );

    result(
        &dream,
        "shell.run",
        json!({ "line": "mkdir made-by-agent" }),
    )?;
    assert_eq!(
        out(&mut term, "ls | get name | to json --raw")?,
        "[\"from-agent.txt\",\"made-by-agent\"]"
    );

    out(&mut term, "\"typed\" | save typed.txt")?;
    let read = result(&dream, "fs.read", json!({ "path": "typed.txt" }))?;
    assert_eq!(read["value"], "typed");

    let ps = out(&mut term, "ps | get kind | to json --raw")?;
    assert_eq!(
        ps, "[\"browser\",\"agent\"]",
        "the agents' session is in ps"
    );

    let mut next = terminal(&dream)?;
    assert_eq!(
        out(
            &mut next,
            "history | where command == \"mkdir made-by-agent\" | length"
        )?,
        "1",
        "an agent's line is in the shared history"
    );
    Ok(())
}

#[test]
fn agent_calls_are_journaled_and_persist_across_a_crash() -> Result<(), Error> {
    let dream = Dream::start()?;
    result(
        &dream,
        "fs.write",
        json!({ "path": "/home/kept.txt", "text": "kept" }),
    )?;
    let dream = dream.restart()?;
    let read = result(&dream, "fs.read", json!({ "path": "/home/kept.txt" }))?;
    assert_eq!(read["value"], "kept");

    let path = dream
        .home()
        .join("computers")
        .join("default")
        .join("dream.db");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let rows: Vec<(String, String)> = db
        .prepare("SELECT kind, data FROM inputs WHERE kind IN ('start', 'rpc') ORDER BY id")
        .and_then(|mut q| {
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()
        })
        .unwrap_or_else(|e| panic!("read the journal: {e}"));
    let starts: Vec<&str> = rows
        .iter()
        .filter(|(kind, _)| kind == "start")
        .map(|(_, data)| data.as_str())
        .collect();
    assert_eq!(
        starts,
        ["agent", "agent"],
        "one agents' session in each run"
    );
    let calls: Vec<Value> = rows
        .iter()
        .filter(|(kind, _)| kind == "rpc")
        .filter_map(|(_, data)| serde_json::from_str(data).ok())
        .collect();
    assert_eq!(
        calls,
        [
            json!({ "by": "agent", "method": "fs.write",
                    "params": { "path": "/home/kept.txt", "text": "kept" } }),
            json!({ "by": "agent", "method": "fs.read", "params": { "path": "/home/kept.txt" } }),
        ]
    );
    Ok(())
}
