// docs/decisions/0008-claude-code-outside-through-ports.md

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Stdio;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as Json, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, header};
use tokio_tungstenite::tungstenite::{self, Message};

use crate::chat::{self, cut};
use crate::client::Instance;

const SERVER: &str = "dream";

const TOOL_PREFIX: &str = "mcp__dream__";

const HOST_TOOLS: &str = "Bash,BashOutput,KillShell,PowerShell,Edit,MultiEdit,Write,Read,NotebookEdit,Glob,Grep,LS,WebFetch,WebSearch,Task,Agent,Skill,TodoWrite";

const BRIEF: &str = "You are the chat box of Dream, a small AI-native fantasy OS that runs on this computer. You act on Dream only through the dream_* MCP tools: dream_run runs one line of drsh, Dream's Nushell-style shell (run `help` for its commands), and dream_read, dream_write, dream_list and dream_info work on Dream's own files. You have no tools on the host computer. Keep replies short.";

/// The arguments `dream chat` starts Claude Code with: print mode with
/// stream-json in and out, no built-in tool, only the `dream` MCP server
/// from `mcp_config`, and a permission mode that refuses every tool that is
/// not a `dream` tool, without asking anyone.
pub fn arguments(mcp_config: &str) -> Vec<OsString> {
    [
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--tools",
        "",
        "--restricted",
        "--strict-mcp-config",
        "--mcp-config",
        mcp_config,
        "--allowedTools",
        "mcp__dream",
        "--disallowedTools",
        HOST_TOOLS,
        "--permission-mode",
        "dontAsk",
        "--permission-prompts",
        "none",
        "--disable-slash-commands",
        "--append-system-prompt",
        BRIEF,
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// `dream chat [--claude <program>]`: attach one Claude Code session to the
/// running Dream's chat box until Ctrl-C, Dream or Claude Code stops.
/// `Ok(true)` on Ctrl-C.
pub fn chat(home: &Path, program: &OsStr) -> Result<bool, String> {
    let instance = Instance::find(home)?;
    let dir = crate::home::chat_dir(home)?;
    let home =
        std::path::absolute(home).map_err(|e| format!("cannot resolve {}: {e}", home.display()))?;
    let dream = std::env::current_exe()
        .map_err(|e| format!("cannot find the dream program for `dream mcp`: {e}"))?;
    let config = json!({
        "mcpServers": {
            SERVER: {
                "type": "stdio",
                "command": dream.to_string_lossy(),
                "args": ["mcp"],
                "env": { "DREAM_HOME": home.to_string_lossy() },
            }
        }
    })
    .to_string();
    let named_by_path = Path::new(program)
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty());
    let program = if named_by_path {
        std::path::absolute(program)
            .map_err(|e| format!("cannot find {}: {e}", program.to_string_lossy()))?
            .into_os_string()
    } else {
        program.to_owned()
    };
    end_children_with_me();
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(relay(&instance, &program, &arguments(&config), &dir))
}

#[cfg(windows)]
fn end_children_with_me() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: null attributes and a null name are allowed, and give a job handle that children do not inherit; a null handle is checked before use.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return;
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
    // SAFETY: `job` is a valid job handle, and `limits` is the structure of this class, of `size` bytes, and outlives the call.
    let set = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size,
        )
    };
    // SAFETY: `job` is a valid job handle, and GetCurrentProcess gives a pseudo handle that needs no closing.
    let joined = set != 0 && unsafe { AssignProcessToJobObject(job, GetCurrentProcess()) } != 0;
    if !joined {
        // SAFETY: `job` is a valid handle that is closed once, here; a joined job stays open until dream chat ends.
        unsafe { CloseHandle(job) };
    }
}

#[cfg(not(windows))]
fn end_children_with_me() {}

async fn relay(
    instance: &Instance,
    program: &OsStr,
    args: &[OsString],
    dir: &Path,
) -> Result<bool, String> {
    let url = instance.url();
    let addr = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("Dream's URL is not http: {url}"))?;
    let stream = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|e| format!("cannot reach Dream at {url}: {e}"))?;
    let mut request = format!("ws://{addr}{}", chat::BRIDGE_PATH)
        .into_client_request()
        .map_err(|e| format!("cannot open Dream's chat at {url}: {e}"))?;
    let bearer = HeaderValue::from_str(&format!("Bearer {}", instance.token()))
        .map_err(|_| "the token in DREAM_HOME/token is not plain text".to_owned())?;
    request.headers_mut().insert(header::AUTHORIZATION, bearer);
    let mut socket = match tokio_tungstenite::client_async(request, stream).await {
        Ok((socket, _)) => socket,
        Err(tungstenite::Error::Http(response)) => {
            return Err(match response.status().as_u16() {
                409 => format!(
                    "another `dream chat` is already attached to Dream at {url}; stop it first"
                ),
                401 => format!("Dream at {url} refused the token in DREAM_HOME/token"),
                status => format!("Dream at {url} refused the chat (HTTP {status})"),
            });
        }
        Err(e) => return Err(format!("cannot open Dream's chat at {url}: {e}")),
    };
    let shown = program.to_string_lossy();
    let started = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut claude = match started {
        Ok(claude) => claude,
        Err(e) => {
            let why = format!(
                "cannot start Claude Code (`{shown}`): {e}; install it, or name it with --claude <program>"
            );
            let event = json!({ "type": "error", "text": why });
            let _ = socket.send(Message::Text(event.to_string().into())).await;
            let _ = socket.close(None).await;
            return Err(why);
        }
    };
    let (Some(mut input), Some(output), Some(errors)) = (
        claude.stdin.take(),
        claude.stdout.take(),
        claude.stderr.take(),
    ) else {
        return Err("Claude Code's stdin, stdout and stderr are not piped".to_owned());
    };
    let mut output = BufReader::new(output).lines();
    let mut errors = BufReader::new(errors).lines();
    let mut errors_open = true;
    println!(
        "dream chat: Claude Code is attached to Dream at {url}. On the page, Ctrl+` opens the chat box. Ctrl-C here ends the session."
    );
    let stop = crate::stop_signal();
    tokio::pin!(stop);
    let ended = loop {
        tokio::select! {
            () = &mut stop => break Ok(true),
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let Some(line) = user_line(text.as_str()) else { continue };
                    let written = input.write_all(line.as_bytes()).await;
                    if written.is_err() || input.flush().await.is_err() {
                        break Err(exited(&mut claude).await);
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => {
                    break Err(format!("Dream at {url} closed the chat (did it stop?)"));
                }
                Some(Ok(_)) => {}
            },
            line = output.next_line() => match line {
                Ok(Some(line)) => {
                    for event in events(&line) {
                        if socket.send(Message::Text(event.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                }
                Ok(None) | Err(_) => break Err(exited(&mut claude).await),
            },
            line = errors.next_line(), if errors_open => match line {
                Ok(Some(line)) if !line.trim().is_empty() => {
                    let note = json!({ "type": "note", "text": cut(&line) });
                    let _ = socket.send(Message::Text(note.to_string().into())).await;
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => errors_open = false,
            },
        }
    };
    if let Err(why) = &ended {
        let event = json!({ "type": "error", "text": why });
        let _ = socket.send(Message::Text(event.to_string().into())).await;
    }
    let _ = claude.kill().await;
    let _ = socket.close(None).await;
    ended
}

async fn exited(claude: &mut tokio::process::Child) -> String {
    match claude.wait().await {
        Ok(status) => format!("Claude Code exited ({status})"),
        Err(e) => format!("Claude Code stopped: {e}"),
    }
}

fn user_line(message: &str) -> Option<String> {
    let message: Json = serde_json::from_str(message).ok()?;
    if message["type"] != "say" {
        return None;
    }
    let text = message["text"].as_str()?;
    let line = json!({ "type": "user", "message": { "role": "user", "content": text } });
    Some(format!("{line}\n"))
}

fn events(line: &str) -> Vec<Json> {
    let Ok(message) = serde_json::from_str::<Json>(line) else {
        return vec![json!({ "type": "note", "text": cut(line) })];
    };
    let content = || {
        message["message"]["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
    };
    match message["type"].as_str() {
        Some("system") if message["subtype"] == "init" => {
            let tools: Vec<Json> = message["tools"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::as_str)
                .map(|tool| json!(tool_name(tool)))
                .collect();
            let mut events = vec![
                json!({ "type": "session", "model": message["model"].as_str().unwrap_or_default(), "tools": tools }),
            ];
            let connected = message["mcp_servers"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .any(|server| server["name"] == SERVER && server["status"] == "connected");
            if !connected {
                events.push(json!({ "type": "error", "text": "Claude Code could not connect to Dream's MCP server, so it has no Dream tools. Check that DREAM_HOME names a running Dream." }));
            }
            events
        }
        Some("assistant") => content()
            .filter_map(|block| match block["type"].as_str() {
                Some("text") => block["text"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
                    .map(|text| json!({ "type": "text", "text": cut(text) })),
                Some("tool_use") => Some(json!({
                    "type": "tool",
                    "id": block["id"].as_str().unwrap_or_default(),
                    "name": tool_name(block["name"].as_str().unwrap_or_default()),
                    "input": limited(&block["input"]),
                })),
                _ => None,
            })
            .collect(),
        Some("user") => content()
            .filter(|block| block["type"] == "tool_result")
            .map(|block| {
                json!({
                    "type": "result",
                    "id": block["tool_use_id"].as_str().unwrap_or_default(),
                    "text": cut(&result_text(&block["content"])),
                    "error": block["is_error"].as_bool().unwrap_or(false),
                })
            })
            .collect(),
        Some("result") => {
            let failed = message["is_error"].as_bool().unwrap_or(false)
                || message["subtype"].as_str().is_some_and(|s| s != "success");
            if !failed {
                return vec![json!({ "type": "done", "error": false })];
            }
            let errors: Vec<&str> = message["errors"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::as_str)
                .collect();
            let why = message["result"]
                .as_str()
                .map(str::to_owned)
                .filter(|text| !text.is_empty())
                .or_else(|| (!errors.is_empty()).then(|| errors.join("\n")))
                .unwrap_or_else(|| message["subtype"].as_str().unwrap_or("error").to_owned());
            vec![json!({ "type": "done", "error": true, "text": cut(&why) })]
        }
        _ => Vec::new(),
    }
}

fn tool_name(name: &str) -> &str {
    name.strip_prefix(TOOL_PREFIX).unwrap_or(name)
}

fn limited(input: &Json) -> Json {
    let text = input.to_string();
    if text.len() <= chat::MAX_TEXT {
        return input.clone();
    }
    json!(cut(&text))
}

fn result_text(content: &Json) -> String {
    let text = match content {
        Json::String(text) => text.clone(),
        Json::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    match serde_json::from_str::<Json>(&text) {
        Ok(Json::Object(structured)) => match structured.get("text").and_then(Json::as_str) {
            Some(shown) => shown.to_owned(),
            None => text,
        },
        _ => text,
    }
}
