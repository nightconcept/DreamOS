//! The chat box (F4-03): `dream chat` runs a Claude Code program on the
//! host (here the scripted stand-in, `src/bin/claude-stand-in.rs`) and
//! relays it to the page's `/ws/chat` through Dream's port. Claude Code acts
//! on Dream only through the `dream` MCP tools, and has no host tool.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use dream_e2e::{Bridge, Dream, Error, Handshake, Terminal, wait_for};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

const STAND_IN: &str = env!("CARGO_BIN_EXE_claude-stand-in");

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

fn attached(dream: &Dream) -> Result<(Terminal, Bridge), Error> {
    let mut page = dream.socket("/ws/chat")?;
    let bridge = dream.chat_bridge(Path::new(STAND_IN), &[])?;
    wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    Ok((page, bridge))
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

#[test]
fn a_message_asks_for_a_change_and_the_box_shows_dream_run_the_change_and_the_reply()
-> Result<(), Error> {
    let dream = Dream::start()?;
    let (mut page, bridge) = attached(&dream)?;
    bridge.expect_output("Claude Code is attached to Dream at", WAIT)?;

    say(
        &mut page,
        "run \"hi from chat\" | save note.txt; ls | get name",
    )?;
    wait_event(&mut page, "the end of the turn", |e| e["type"] == "done")?;

    let seen = events(&page);
    let user = of_type(&seen, "user");
    assert_eq!(
        user[0]["text"],
        "run \"hi from chat\" | save note.txt; ls | get name"
    );
    let tool = of_type(&seen, "tool");
    assert_eq!(tool.len(), 1, "{seen:?}");
    assert_eq!(tool[0]["name"], "dream_run");
    assert_eq!(
        tool[0]["input"]["line"],
        "\"hi from chat\" | save note.txt; ls | get name"
    );
    let result = of_type(&seen, "result");
    assert_eq!(result[0]["id"], tool[0]["id"]);
    assert_eq!(result[0]["error"], false);
    assert!(
        result[0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("note.txt"),
        "{result:?}"
    );
    let reply = of_type(&seen, "text");
    assert_eq!(
        reply[0]["text"],
        "Done: I ran `\"hi from chat\" | save note.txt; ls | get name` in Dream."
    );
    assert_eq!(of_type(&seen, "done")[0]["error"], false);

    let changed = dream.rpc("fs.read", json!({ "path": "/home/note.txt" }))?;
    assert_eq!(changed["result"]["value"], "hi from chat", "{changed}");

    let mut later = dream.socket("/ws/chat")?;
    wait_event(&mut later, "the replayed reply", |e| {
        e["type"] == "text" && e["text"] == reply[0]["text"]
    })?;
    let status = wait_event(&mut later, "the status", |e| e["type"] == "status")?;
    assert_eq!(status["attached"], true, "{status}");
    assert_eq!(status["busy"], false, "{status}");
    assert_eq!(status["model"], "stand-in", "{status}");
    Ok(())
}

#[test]
fn claude_code_gets_only_dreams_tools_and_no_host_tool_runs() -> Result<(), Error> {
    let dream = Dream::start()?;
    let (mut page, _bridge) = attached(&dream)?;
    let session = wait_event(&mut page, "the session", |e| e["type"] == "session")?;
    let mut tools: Vec<&str> = session["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    tools.sort_unstable();
    assert_eq!(tools, DREAM_TOOLS, "{session}");

    let host = tempfile::tempdir()?;
    for (word, tool) in [("write", "Write"), ("bash", "Bash")] {
        let target = host.path().join(format!("{word}-from-chat.txt"));
        say(&mut page, &format!("{word} {}", target.display()))?;
        let result = wait_event(&mut page, &format!("the {tool} result"), |e| {
            e["type"] == "result" && e["text"].as_str().is_some_and(|t| t.contains(tool))
        })?;
        assert_eq!(result["error"], true, "{result}");
        assert_eq!(
            result["text"],
            format!("<tool_use_error>Error: No such tool available: {tool}</tool_use_error>")
        );
        assert!(
            !target.exists(),
            "{tool} wrote {} on the host",
            target.display()
        );
    }
    Ok(())
}

#[test]
fn neither_the_page_nor_claude_code_ever_gets_the_token() -> Result<(), Error> {
    let dream = Dream::start()?;
    let token = dream.token()?;
    let log = tempfile::tempdir()?;
    let log_file = log.path().join("stand-in.jsonl");
    let mut page = dream.socket("/ws/chat")?;
    let _bridge = dream.chat_bridge(
        Path::new(STAND_IN),
        &[("CLAUDE_STAND_IN_LOG", log_file.as_os_str())],
    )?;
    wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    say(&mut page, "run sys | get version")?;
    wait_event(&mut page, "the end of the turn", |e| e["type"] == "done")?;
    assert!(!page.screen().contains(&token), "the page got the token");
    let started = std::fs::read_to_string(&log_file)?;
    assert!(!started.is_empty(), "the stand-in did not start");
    assert!(
        !started.contains(&token),
        "Claude Code got the token in its arguments or environment"
    );
    Ok(())
}

#[test]
fn with_no_session_attached_the_box_says_how_to_start_one() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut page = dream.socket("/ws/chat")?;
    let status = wait_event(&mut page, "the status", |e| e["type"] == "status")?;
    assert_eq!(status["attached"], false, "{status}");
    say(&mut page, "hello?")?;
    let error = wait_event(&mut page, "the error", |e| e["type"] == "error")?;
    assert_eq!(
        error["text"],
        "No Claude Code session is attached. Run `dream chat` on the host to start one."
    );
    Ok(())
}

#[test]
fn a_page_on_another_site_cannot_open_the_chat() -> Result<(), Error> {
    let dream = Dream::start()?;
    let host = dream.url().trim_start_matches("http://").to_owned();
    for headers in [
        vec![("Origin", "http://evil.example")],
        vec![("Origin", "null")],
        vec![("Sec-Fetch-Site", "cross-site")],
        vec![("Host", "evil.example")],
    ] {
        match dream.socket_with("/ws/chat", &headers)? {
            Handshake::Refused(response) => {
                assert_eq!(response.status, 403, "{headers:?}: {}", response.body);
                assert!(
                    response.body.starts_with("forbidden: "),
                    "{}",
                    response.body
                );
            }
            Handshake::Open(_) => panic!("{headers:?}: the chat opened"),
        }
    }
    let own = format!("http://{host}");
    match dream.socket_with("/ws/chat", &[("Origin", own.as_str())])? {
        Handshake::Open(_) => Ok(()),
        Handshake::Refused(response) => {
            panic!("own page: HTTP {} {}", response.status, response.body)
        }
    }
}

#[test]
fn only_the_token_holder_can_attach_and_only_one_at_a_time() -> Result<(), Error> {
    let dream = Dream::start()?;
    let token = dream.token()?;
    let bearer = format!("Bearer {token}");
    let refused = |headers: &[(&str, &str)], status: u16| -> Result<(), Error> {
        match dream.socket_with("/ws/chat/bridge", headers)? {
            Handshake::Refused(response) => {
                assert_eq!(response.status, status, "{headers:?}: {}", response.body);
                Ok(())
            }
            Handshake::Open(_) => panic!("{headers:?}: a bridge attached"),
        }
    };
    refused(&[], 401)?;
    refused(&[("Authorization", "Bearer 00")], 401)?;
    refused(
        &[
            ("Authorization", bearer.as_str()),
            ("Origin", "http://evil.example"),
        ],
        403,
    )?;
    let own = format!("http://{}", dream.url().trim_start_matches("http://"));
    refused(
        &[("Authorization", bearer.as_str()), ("Origin", own.as_str())],
        403,
    )?;

    let (_page, _bridge) = attached(&dream)?;
    refused(&[("Authorization", bearer.as_str())], 409)?;
    let mut second = dream.chat_bridge(Path::new(STAND_IN), &[])?;
    let status = second.wait_exit(WAIT)?;
    assert_eq!(status.code(), Some(1), "{}", second.output());
    assert!(
        second
            .output()
            .contains("another `dream chat` is already attached to Dream at"),
        "{}",
        second.output()
    );
    Ok(())
}

#[test]
fn when_claude_code_exits_the_box_says_so_and_dream_chat_fails() -> Result<(), Error> {
    let dream = Dream::start()?;
    let (mut page, mut bridge) = attached(&dream)?;
    say(&mut page, "quit")?;
    let error = wait_event(&mut page, "the error", |e| e["type"] == "error")?;
    assert!(
        error["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("Claude Code exited (") && t.contains('3')),
        "{error}"
    );
    wait_event(&mut page, "the bridge leaving", |e| e["type"] == "left")?;
    let status = wait_event(&mut page, "the detached status", |e| {
        e["type"] == "status" && e["attached"] == false
    })?;
    assert_eq!(status["busy"], false, "{status}");
    let exit = bridge.wait_exit(WAIT)?;
    assert_eq!(exit.code(), Some(1), "{}", bridge.output());
    assert!(
        bridge.output().contains("dream: Claude Code exited ("),
        "{}",
        bridge.output()
    );
    Ok(())
}

#[test]
fn when_dream_chat_is_killed_claude_code_and_its_dream_mcp_end_with_it() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut page = dream.socket("/ws/chat")?;
    let linger = std::ffi::OsStr::new("1");
    let mut bridge =
        dream.chat_bridge(Path::new(STAND_IN), &[("CLAUDE_STAND_IN_LINGER", linger)])?;
    wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    bridge.kill();
    let chat = dream.home().join("chat");
    wait_for(
        "nothing to hold DREAM_HOME/chat",
        Duration::from_secs(5),
        || Ok(std::fs::remove_dir(&chat).ok()),
    )?;
    Ok(())
}

#[test]
fn dream_chat_with_no_running_dream_fails_in_one_line() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    let out = Command::new(dream_e2e::dream_bin())
        .args(["chat", "--claude", STAND_IN])
        .env("DREAM_HOME", home.path())
        .output()?;
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("dream: no running Dream at ") && stderr.lines().count() == 1,
        "{stderr}"
    );
    Ok(())
}

#[test]
fn a_claude_program_named_by_a_relative_path_starts() -> Result<(), Error> {
    let dream = Dream::start()?;
    let stand_in = Path::new(STAND_IN);
    let (Some(dir), Some(name)) = (stand_in.parent(), stand_in.file_name()) else {
        return Err(Error::new(format!("{STAND_IN} has no folder")));
    };
    let mut page = dream.socket("/ws/chat")?;
    let _bridge = dream.chat_bridge_in(dir, &Path::new(".").join(name), &[])?;
    let session = wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    assert_eq!(session["model"], "stand-in", "{session}");
    Ok(())
}

#[test]
fn a_relative_dream_home_still_gives_claude_code_dreams_tools() -> Result<(), Error> {
    let dream = Dream::start()?;
    let (Some(parent), Some(name)) = (dream.home().parent(), dream.home().file_name()) else {
        return Err(Error::new("the home has no folder"));
    };
    let mut page = dream.socket("/ws/chat")?;
    let _bridge = dream.chat_bridge_in(parent, Path::new(STAND_IN), &[("DREAM_HOME", name)])?;
    let session = wait_event(&mut page, "the session event", |e| e["type"] == "session")?;
    let mut tools: Vec<&str> = session["tools"]
        .as_array()
        .map(|t| t.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    tools.sort_unstable();
    assert_eq!(tools, DREAM_TOOLS, "{session}");
    Ok(())
}

#[test]
fn a_claude_program_that_cannot_start_is_named_in_the_box_and_by_dream_chat() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut page = dream.socket("/ws/chat")?;
    let missing = dream.home().join("no-such-claude");
    let mut bridge = dream.chat_bridge(&missing, &[])?;
    let error = wait_event(&mut page, "the error", |e| e["type"] == "error")?;
    let text = error["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("cannot start Claude Code (`")
            && text.ends_with("install it, or name it with --claude <program>"),
        "{error}"
    );
    wait_event(&mut page, "the bridge leaving", |e| e["type"] == "left")?;
    assert_eq!(bridge.wait_exit(WAIT)?.code(), Some(1));
    assert!(
        bridge
            .output()
            .contains("dream: cannot start Claude Code (`"),
        "{}",
        bridge.output()
    );
    Ok(())
}
