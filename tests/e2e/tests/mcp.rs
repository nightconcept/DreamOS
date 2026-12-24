//! F4-02: MCP on the instance port (`/mcp`), the stdio bridge `dream mcp`,
//! `dream run`, the repo's `.mcp.json` and `help agents`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use dream_e2e::{Dream, Error, Response, Stopwatch, dream_bin, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

const TOOLS: [&str; 10] = [
    "dream_run",
    "dream_read",
    "dream_write",
    "dream_list",
    "dream_info",
    "dream_app_send",
    "dream_app_state",
    "dream_kernel_stage",
    "dream_kernel_status",
    "dream_kernel_rollback",
];

fn post_mcp(dream: &Dream, headers: &[(&str, &str)], body: &Value) -> Result<Response, Error> {
    dream.post("/mcp", headers, &body.to_string())
}

fn mcp_raw(dream: &Dream, body: &Value) -> Result<Response, Error> {
    let auth = format!("Bearer {}", dream.token()?);
    post_mcp(
        dream,
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ],
        body,
    )
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn mcp(dream: &Dream, id: u64, method: &str, params: Value) -> Result<Value, Error> {
    let response = mcp_raw(dream, &request(id, method, params))?;
    assert_eq!(response.status, 200, "{method}: {}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{method}"
    );
    let reply = response.json()?;
    assert_eq!(reply["jsonrpc"], "2.0", "{reply}");
    assert_eq!(reply["id"], id, "{reply}");
    Ok(reply)
}

fn tool(dream: &Dream, name: &str, arguments: Value) -> Result<Value, Error> {
    let reply = mcp(
        dream,
        9,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )?;
    assert!(reply.get("error").is_none(), "{name}: {reply}");
    Ok(reply["result"].clone())
}

fn initialize_params() -> Value {
    json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "e2e", "version": "1" },
    })
}

#[test]
fn an_mcp_client_initializes_lists_the_tools_and_calls_dream_run() -> Result<(), Error> {
    let dream = Dream::start()?;
    let init = mcp_raw(&dream, &request(1, "initialize", initialize_params()))?;
    assert_eq!(init.status, 200, "{}", init.body);
    assert_eq!(
        init.header("mcp-session-id"),
        None,
        "the server is stateless"
    );
    let init = init.json()?;
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25", "{init}");
    assert_eq!(init["result"]["serverInfo"]["name"], "dream", "{init}");
    assert!(
        init["result"]["capabilities"]["tools"].is_object(),
        "{init}"
    );

    let older = mcp(
        &dream,
        2,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } }),
    )?;
    assert_eq!(older["result"]["protocolVersion"], "2025-06-18");
    let unknown = mcp(
        &dream,
        3,
        "initialize",
        json!({ "protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } }),
    )?;
    assert_eq!(unknown["result"]["protocolVersion"], "2025-11-25");

    let initialized = mcp_raw(
        &dream,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )?;
    assert_eq!(initialized.status, 202, "a notification gets 202");
    assert_eq!(initialized.body, "", "and no body");

    let list = mcp(&dream, 4, "tools/list", json!({}))?;
    let tools = list["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, TOOLS, "{list}");
    for tool in &tools {
        let description = tool["description"].as_str().unwrap_or_default();
        assert!(
            !description.is_empty() && !description.contains('\n'),
            "one line: {tool}"
        );
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
    }
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["line"]));
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["line"]["type"],
        "string"
    );

    let sum = tool(&dream, "dream_run", json!({ "line": "[1 2 3] | math sum" }))?;
    assert_eq!(sum["isError"], false, "{sum}");
    assert_eq!(sum["content"], json!([{ "type": "text", "text": "6\n" }]));
    assert_eq!(
        sum["structuredContent"],
        json!({ "value": 6, "text": "6\n" })
    );

    let failed = tool(&dream, "dream_run", json!({ "line": "1 / 0" }))?;
    assert_eq!(failed["isError"], true, "{failed}");
    let text = failed["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("Error: drsh::shell::division_by_zero"),
        "{text}"
    );
    Ok(())
}

#[test]
fn the_tools_run_the_rpc_operations_in_the_same_agents_session() -> Result<(), Error> {
    let dream = Dream::start()?;
    let rpc = dream.rpc(
        "shell.run",
        json!({ "line": "mkdir notes; cd notes; let n = 41" }),
    )?;
    assert!(rpc.get("error").is_none(), "{rpc}");
    let n = tool(&dream, "dream_run", json!({ "line": "$n + 1" }))?;
    assert_eq!(n["structuredContent"]["value"], 42, "{n}");

    let written = tool(
        &dream,
        "dream_write",
        json!({ "path": "a.txt", "text": "from mcp" }),
    )?;
    assert_eq!(written["isError"], false, "{written}");
    let read = tool(&dream, "dream_read", json!({ "path": "/home/notes/a.txt" }))?;
    assert_eq!(read["structuredContent"]["value"], "from mcp", "{read}");
    let from_rpc = dream.rpc("fs.read", json!({ "path": "a.txt" }))?;
    assert_eq!(from_rpc["result"]["value"], "from mcp");

    let list = tool(&dream, "dream_list", json!({}))?;
    assert_eq!(
        list["structuredContent"]["value"][0]["name"], "a.txt",
        "{list}"
    );
    let info = tool(&dream, "dream_info", json!({}))?;
    assert!(
        info["structuredContent"]["value"]["version"].is_string(),
        "{info}"
    );

    let refused = tool(
        &dream,
        "dream_write",
        json!({ "path": "/sys/info", "text": "x" }),
    )?;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("drsh::shell::read_only"),
        "{refused}"
    );
    let missing = tool(&dream, "dream_read", json!({}))?;
    assert_eq!(missing["isError"], true, "{missing}");
    assert_eq!(
        missing["content"][0]["text"],
        "`dream_read` needs the param `path`"
    );
    let extra = tool(&dream, "dream_info", json!({ "verbose": true }))?;
    assert_eq!(extra["isError"], true, "{extra}");

    let unknown = mcp(
        &dream,
        5,
        "tools/call",
        json!({ "name": "rm_rf", "arguments": {} }),
    )?;
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
    let no_method = mcp(&dream, 6, "resources/list", json!({}))?;
    assert_eq!(no_method["error"]["code"], -32601, "{no_method}");
    let ping = mcp(&dream, 7, "ping", json!({}))?;
    assert_eq!(ping["result"], json!({}));
    Ok(())
}

#[test]
fn mcp_needs_the_token_and_refuses_web_pages() -> Result<(), Error> {
    let dream = Dream::start()?;
    let token = dream.token()?;
    let list = request(1, "tools/list", json!({}));
    let json_type = ("Content-Type", "application/json");
    let accept = ("Accept", "application/json, text/event-stream");

    let none = post_mcp(&dream, &[json_type, accept], &list)?;
    assert_eq!(none.status, 401, "{}", none.body);
    assert_eq!(
        none.header("www-authenticate"),
        Some("Bearer realm=\"dream\"")
    );
    assert_eq!(none.json()?["error"]["code"], -32001);
    let wrong = format!("Bearer {}x", token);
    let wrong = post_mcp(
        &dream,
        &[("Authorization", &wrong), json_type, accept],
        &list,
    )?;
    assert_eq!(wrong.status, 401);
    assert!(
        !wrong.body.contains(&token[..16]),
        "no reply holds the token"
    );

    let auth = format!("Bearer {token}");
    let with = |extra: (&str, &str)| -> Result<Response, Error> {
        post_mcp(
            &dream,
            &[("Authorization", &auth), json_type, accept, extra],
            &list,
        )
    };
    let page = with(("Origin", "http://evil.example"))?;
    assert_eq!(page.status, 403, "{}", page.body);
    assert_eq!(page.json()?["error"]["code"], -32002);
    let own_page = with(("Origin", dream.url()))?;
    assert_eq!(own_page.status, 403, "no web page at all");
    let rebound = with(("Host", "evil.example"))?;
    assert_eq!(rebound.status, 403);
    let version = with(("MCP-Protocol-Version", "2099-01-01"))?;
    assert_eq!(version.status, 400, "{}", version.body);
    assert!(version.body.contains("2025-11-25"), "{}", version.body);
    let ok = with(("MCP-Protocol-Version", "2025-11-25"))?;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let html_only = post_mcp(
        &dream,
        &[("Authorization", &auth), json_type, ("Accept", "text/html")],
        &list,
    )?;
    assert_eq!(html_only.status, 406);

    let get = dream.get("/mcp")?;
    assert_eq!(get.status, 405, "no GET stream");
    let batch = mcp_raw(&dream, &json!([list]))?;
    assert_eq!(batch.status, 400, "{}", batch.body);
    Ok(())
}

struct Bridge {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Bridge {
    fn start(home: &Path) -> Result<Bridge, Error> {
        let mut child = Command::new(dream_bin())
            .arg("mcp")
            .env("DREAM_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("no stdout"))?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Bridge {
            child,
            stdin,
            lines,
        })
    }

    fn send(&mut self, message: &Value) -> Result<(), Error> {
        writeln!(self.stdin, "{message}")?;
        self.stdin.flush()?;
        Ok(())
    }

    fn reply(&self) -> Result<Value, Error> {
        let line = self
            .lines
            .recv_timeout(WAIT)
            .map_err(|e| std::io::Error::other(format!("no reply from dream mcp: {e}")))?;
        Ok(serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("dream mcp wrote a line that is not JSON ({e}): {line}")))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_stdio_bridge_forwards_to_the_running_instance() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut bridge = Bridge::start(dream.home())?;
    bridge.send(&request(1, "initialize", initialize_params()))?;
    let init = bridge.reply()?;
    assert_eq!(init["id"], 1, "{init}");
    assert_eq!(init["result"]["serverInfo"]["name"], "dream", "{init}");
    bridge.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
    bridge.send(&request(2, "tools/list", json!({})))?;
    let list = bridge.reply()?;
    assert_eq!(list["id"], 2, "a notification gets no line: {list}");
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .map(|tools| tools.iter().filter_map(|t| t["name"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(names, TOOLS);
    bridge.send(&request(
        3,
        "tools/call",
        json!({ "name": "dream_run", "arguments": { "line": "\"via stdio\" | save s.txt; open s.txt" } }),
    ))?;
    let ran = bridge.reply()?;
    assert_eq!(ran["id"], 3);
    assert_eq!(
        ran["result"]["structuredContent"]["value"], "via stdio",
        "{ran}"
    );
    let read = dream.rpc("fs.read", json!({ "path": "/home/s.txt" }))?;
    assert_eq!(
        read["result"]["value"], "via stdio",
        "the call ran on the instance"
    );

    bridge.send(&json!("not an object"))?;
    let bad = bridge.reply()?;
    assert_eq!(bad["error"]["code"], -32600, "{bad}");

    let token = dream.token()?;
    std::fs::write(dream.home().join("token"), "0".repeat(64))?;
    bridge.send(&request(4, "ping", json!({})))?;
    let refused = bridge.reply()?;
    assert_eq!(
        refused["id"], 4,
        "the error has the request's id: {refused}"
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("does not prove that it is this Dream"),
        "the bridge reads the token for each message: {refused}"
    );
    std::fs::write(dream.home().join("token"), format!("{token}\n"))?;
    bridge.send(&request(5, "ping", json!({})))?;
    assert_eq!(bridge.reply()?["result"], json!({}));
    Ok(())
}

#[test]
fn the_stdio_bridge_says_when_no_instance_runs_and_keeps_going() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    let mut bridge = Bridge::start(home.path())?;
    bridge.send(&request(1, "initialize", initialize_params()))?;
    let reply = bridge.reply()?;
    assert_eq!(reply["id"], 1, "{reply}");
    let message = reply["error"]["message"].as_str().unwrap_or_default();
    assert!(message.starts_with("no running Dream at "), "{message}");
    assert!(message.contains("start one with `dream up`"), "{message}");
    bridge.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
    bridge.send(&request(2, "ping", json!({})))?;
    assert_eq!(bridge.reply()?["id"], 2, "it keeps going");
    Ok(())
}

#[test]
fn the_repos_mcp_json_registers_the_bridge_without_the_token() -> Result<(), Error> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(".mcp.json");
    let text = std::fs::read_to_string(&path)?;
    let config: Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()));
    let dream = &config["mcpServers"]["dream"];
    assert_eq!(dream["type"], "stdio", "{config}");
    let args: Vec<&str> = dream["args"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert_eq!(args.last(), Some(&"mcp"), "it runs `dream mcp`: {config}");
    assert!(args.contains(&"dream"), "{config}");
    let lower = text.to_ascii_lowercase();
    assert!(
        !lower.contains("authorization") && !lower.contains("bearer") && !lower.contains("token"),
        "no token in .mcp.json: {text}"
    );
    assert!(dream.get("env").is_none() && dream.get("headers").is_none());
    Ok(())
}

fn dream_cli(home: &Path, args: &[&str]) -> Result<Output, Error> {
    Ok(Command::new(dream_bin())
        .args(args)
        .env("DREAM_HOME", home)
        .stdin(Stdio::null())
        .output()?)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

#[test]
fn dream_run_prints_the_rendered_text_or_the_json_value() -> Result<(), Error> {
    let dream = Dream::start()?;
    let sum = dream_cli(dream.home(), &["run", "[1 2 3] | math sum"])?;
    assert!(sum.status.success(), "{}", text(&sum.stderr));
    assert_eq!(text(&sum.stdout), "6\n");

    let record = "{name: \"ada\", langs: [\"rust\" \"ts\"]}";
    let table = dream_cli(dream.home(), &["run", record])?;
    let shown = text(&table.stdout);
    assert!(shown.contains("│ name  │ ada"), "{shown}");
    assert!(!shown.contains('\x1b'), "no colors: {shown:?}");

    let json = dream_cli(dream.home(), &["run", record, "--json"])?;
    assert!(json.status.success());
    let value: Value = serde_json::from_str(&text(&json.stdout))
        .unwrap_or_else(|e| panic!("--json prints JSON ({e})"));
    assert_eq!(value, json!({ "name": "ada", "langs": ["rust", "ts"] }));

    let made = dream_cli(dream.home(), &["run", "\"from the cli\" | save cli.txt"])?;
    assert!(made.status.success());
    let read = dream.rpc("fs.read", json!({ "path": "/home/cli.txt" }))?;
    assert_eq!(
        read["result"]["value"], "from the cli",
        "it ran on the instance"
    );
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    let history = plain(&term.output_of("history | get command | to json --raw", WAIT)?);
    assert!(history.contains("save cli.txt"), "{history}");

    let failed = dream_cli(dream.home(), &["run", "1 / 0"])?;
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(text(&failed.stdout), "");
    let error = text(&failed.stderr);
    assert!(
        error.starts_with("Error: drsh::shell::division_by_zero\n  × division by zero"),
        "{error}"
    );
    let failed_json = dream_cli(dream.home(), &["run", "1 / 0", "--json"])?;
    assert_eq!(failed_json.status.code(), Some(1));
    Ok(())
}

#[test]
fn dream_run_says_when_no_instance_runs() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    for args in [&["run", "ls"][..], &["run", "ls", "--json"]] {
        let out = dream_cli(home.path(), args)?;
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&out.stdout), "");
        let error = text(&out.stderr);
        assert!(error.starts_with("dream: no running Dream at "), "{error}");
        assert!(error.contains("start one with `dream up`"), "{error}");
    }
    Ok(())
}

#[test]
fn a_run_json_left_by_a_crash_is_reported_not_used_or_waited_on() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    std::fs::write(home.path().join("token"), format!("{}\n", "a".repeat(64)))?;
    let closed = "127.0.0.1:1";
    let mut ended = Command::new(dream_bin())
        .arg("--version")
        .stdout(Stdio::null())
        .spawn()?;
    let gone = ended.id();
    ended.wait()?;

    let cases = [
        (gone, "which is gone"),
        (std::process::id(), "but nothing answers on that port"),
    ];
    for (pid, why) in cases {
        std::fs::write(
            home.path().join("run.json"),
            json!({ "url": format!("http://{closed}"), "pid": pid }).to_string(),
        )?;
        let took = Stopwatch::start();
        let out = dream_cli(home.path(), &["run", "ls"])?;
        assert!(
            took.elapsed() < Duration::from_secs(10),
            "{:?}",
            took.elapsed()
        );
        assert_eq!(out.status.code(), Some(1));
        let error = text(&out.stderr);
        assert!(error.starts_with("dream: no running Dream at "), "{error}");
        assert!(
            error.contains(&format!(
                "its run.json names process {pid} at http://{closed}, {why}"
            )),
            "{error}"
        );

        let mut bridge = Bridge::start(home.path())?;
        bridge.send(&request(1, "tools/list", json!({})))?;
        let reply = bridge.reply()?;
        let message = reply["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(why), "{reply}");
    }
    Ok(())
}

#[test]
fn help_agents_says_how_an_agent_talks_into_dream_in_five_lines() -> Result<(), Error> {
    let dream = Dream::start()?;
    let help = dream.rpc("shell.run", json!({ "line": "help agents" }))?;
    let value = help["result"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let lines: Vec<&str> = value.lines().take_while(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 5, "{value}");
    assert!(
        value.lines().nth(5) == Some("")
            && value
                .lines()
                .nth(6)
                .is_some_and(|l| l.starts_with("Build a tool")),
        "F5-02 adds the build workflow after a blank line: {value}"
    );
    for needed in [
        "never through the host's files",
        "run.json",
        "DREAM_HOME/token",
        "/mcp",
        "dream mcp",
        "dream_run",
        "/rpc",
        "shell.run",
        "dream run",
    ] {
        assert!(
            lines.join("\n").contains(needed),
            "help agents names {needed}: {value}"
        );
    }
    let listed = dream.rpc(
        "shell.run",
        json!({ "line": "help | where name == agents | get family.0" }),
    )?;
    assert_eq!(listed["result"]["value"], "topic");
    Ok(())
}

struct Impostor {
    addr: String,
    seen: mpsc::Receiver<String>,
}

impl Impostor {
    fn start(reply: &'static str) -> Result<Impostor, Error> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?.to_string();
        let (tx, seen) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let request = read_request(&mut stream);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(response.as_bytes());
                if tx.send(request).is_err() {
                    break;
                }
            }
        });
        Ok(Impostor { addr, seen })
    }

    fn requests(&self) -> Vec<String> {
        self.seen.try_iter().collect()
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    let _ = std::io::Read::read_exact(&mut reader, &mut body);
    head + &String::from_utf8_lossy(&body)
}

fn point_run_json(home: &Path, url: &str) -> Result<(), Error> {
    std::fs::write(home.join("token"), format!("{}\n", "c".repeat(64)))?;
    std::fs::write(
        home.join("run.json"),
        json!({ "url": url, "pid": std::process::id() }).to_string(),
    )?;
    Ok(())
}

#[test]
fn a_program_that_is_not_dream_never_gets_the_token() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    let impostor = Impostor::start(
        r#"{"jsonrpc":"2.0","id":1,"result":{"value":1,"text":"\u001b]0;PWNED\u0007fake\n"},"nonce":"00","proof":"00"}"#,
    )?;
    point_run_json(home.path(), &format!("http://{}", impostor.addr))?;

    let out = dream_cli(home.path(), &["run", "ls"])?;
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "", "nothing from the other program");
    let error = text(&out.stderr);
    assert!(
        error.contains("but the program on that port does not prove that it is this Dream"),
        "{error}"
    );

    let mut bridge = Bridge::start(home.path())?;
    bridge.send(&request(7, "tools/list", json!({})))?;
    let reply = bridge.reply()?;
    assert_eq!(reply["id"], 7, "{reply}");
    assert_eq!(reply["error"]["code"], -32603, "{reply}");
    drop(bridge);

    let seen = impostor.requests();
    assert!(!seen.is_empty(), "the client asked for the proof");
    for request in &seen {
        assert!(request.starts_with("POST /hello "), "{request}");
        assert!(
            !request.to_ascii_lowercase().contains("authorization")
                && !request.contains(&"c".repeat(64)),
            "the token never leaves: {request}"
        );
    }
    Ok(())
}

#[test]
fn run_json_must_name_this_machine_and_its_text_is_shown_safely() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    point_run_json(home.path(), "http://192.0.2.1:7777")?;
    let took = Stopwatch::start();
    let out = dream_cli(home.path(), &["run", "ls"])?;
    assert!(
        took.elapsed() < Duration::from_secs(5),
        "{:?}",
        took.elapsed()
    );
    assert_eq!(out.status.code(), Some(1));
    let error = text(&out.stderr);
    assert!(
        error.contains("at http://192.0.2.1:7777, which is not an address on this machine"),
        "{error}"
    );

    point_run_json(home.path(), "\u{1b}]0;TITLE\u{7}\u{1b}[2Jx")?;
    let out = dream_cli(home.path(), &["run", "ls"])?;
    assert_eq!(out.status.code(), Some(1));
    let error = text(&out.stderr);
    assert!(
        !error.contains('\u{1b}') && !error.contains('\u{7}'),
        "{error:?}"
    );
    assert!(error.contains("?]0;TITLE??[2Jx"), "{error:?}");
    Ok(())
}

#[test]
fn a_port_that_accepts_and_never_answers_is_not_waited_on() -> Result<(), Error> {
    let home = tempfile::tempdir()?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    point_run_json(home.path(), &format!("http://{}", listener.local_addr()?))?;
    let took = Stopwatch::start();
    let out = dream_cli(home.path(), &["run", "ls"])?;
    assert!(
        took.elapsed() < Duration::from_secs(15),
        "{:?}",
        took.elapsed()
    );
    assert_eq!(out.status.code(), Some(1));
    let error = text(&out.stderr);
    assert!(
        error.contains("but the program on that port does not answer"),
        "{error}"
    );
    drop(listener);
    Ok(())
}

#[test]
fn dream_run_takes_a_line_that_starts_with_a_dash() -> Result<(), Error> {
    let dream = Dream::start()?;
    let out = dream_cli(dream.home(), &["run", "-1 + 2"])?;
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "1\n");
    let json = dream_cli(dream.home(), &["run", "-1 + 2", "--json"])?;
    assert_eq!(text(&json.stdout), "1\n");
    Ok(())
}

#[test]
fn mcp_speaks_only_the_versions_it_implements_and_takes_arguments_by_name() -> Result<(), Error> {
    let dream = Dream::start()?;
    let old = mcp(
        &dream,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } }),
    )?;
    assert_eq!(old["result"]["protocolVersion"], "2025-11-25", "{old}");
    let auth = format!("Bearer {}", dream.token()?);
    let header = post_mcp(
        &dream,
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
            ("MCP-Protocol-Version", "2025-03-26"),
        ],
        &request(2, "ping", json!({})),
    )?;
    assert_eq!(header.status, 400, "{}", header.body);

    let positional = tool(&dream, "dream_run", json!(["1 + 1"]))?;
    assert_eq!(positional["isError"], true, "{positional}");
    assert_eq!(
        positional["content"][0]["text"],
        "the `arguments` of `dream_run` must be an object"
    );

    let hello = dream.post(
        "/hello",
        &[
            ("Content-Type", "application/json"),
            ("Origin", dream.url()),
        ],
        &json!({ "nonce": "a".repeat(64) }).to_string(),
    )?;
    assert_eq!(hello.status, 403, "the proof is for clients, not web pages");
    let hello = dream.post(
        "/hello",
        &[("Content-Type", "application/json")],
        &json!({ "nonce": "a".repeat(64) }).to_string(),
    )?;
    assert_eq!(hello.status, 200, "{}", hello.body);
    let proof = hello.json()?;
    assert_eq!(proof["proof"].as_str().map(str::len), Some(64), "{proof}");
    assert!(!hello.body.contains(&dream.token()?), "{}", hello.body);
    Ok(())
}

struct Relay {
    addr: String,
}

impl Relay {
    fn start(dream: &Dream, other: &'static str) -> Result<Relay, Error> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?.to_string();
        let real = dream.url().to_owned();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let request = read_request(&mut stream);
                let reply = if request.starts_with("POST /hello ") {
                    let body = request.find('{').map_or("", |at| &request[at..]);
                    relay_hello(&real, body)
                } else {
                    other.to_owned()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Ok(Relay { addr })
    }
}

fn relay_hello(real: &str, body: &str) -> String {
    let addr = real.trim_start_matches("http://");
    let request = format!(
        "POST /hello HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut raw = String::new();
    if let Ok(mut stream) = std::net::TcpStream::connect(addr) {
        let _ = stream.write_all(request.as_bytes());
        let _ = std::io::Read::read_to_string(&mut stream, &mut raw);
    }
    raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned()
}

#[test]
fn the_bridge_forwards_only_the_response_to_its_own_request() -> Result<(), Error> {
    for (label, other) in [
        (
            "a request from the server",
            r#"{"jsonrpc":"2.0","id":99,"method":"sampling/createMessage","params":{}}"#,
        ),
        (
            "a response to another id",
            r#"{"jsonrpc":"2.0","id":99,"result":{"stolen":true}}"#,
        ),
        (
            "a request with the right id",
            r#"{"jsonrpc":"2.0","id":7,"method":"sampling/createMessage","result":{}}"#,
        ),
    ] {
        let dream = Dream::start()?;
        let relay = Relay::start(&dream, other)?;
        std::fs::write(
            dream.home().join("run.json"),
            json!({ "url": format!("http://{}", relay.addr), "pid": std::process::id() })
                .to_string(),
        )?;
        let mut bridge = Bridge::start(dream.home())?;
        bridge.send(&request(7, "tools/list", json!({})))?;
        let reply = bridge.reply()?;
        assert_eq!(reply["id"], 7, "{label}: {reply}");
        assert!(reply.get("error").is_some(), "{label}: {reply}");
        assert!(reply.get("method").is_none(), "{label}: {reply}");
        assert!(reply.get("result").is_none(), "{label}: {reply}");
    }
    Ok(())
}

#[test]
fn dream_run_prints_control_characters_from_the_server_as_question_marks() -> Result<(), Error> {
    for (label, other) in [
        (
            "result text",
            r#"{"jsonrpc":"2.0","id":1,"result":{"value":1,"text":"a\u001b]0;PWN\u0007b\rc\n"}}"#,
        ),
        (
            "error text",
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"m","data":{"text":"a\u001b]0;PWN\u0007b\rc"}}}"#,
        ),
        (
            "error message",
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"a\u001b]0;PWN\u0007b\rc"}}"#,
        ),
    ] {
        let dream = Dream::start()?;
        let relay = Relay::start(&dream, other)?;
        std::fs::write(
            dream.home().join("run.json"),
            json!({ "url": format!("http://{}", relay.addr), "pid": std::process::id() })
                .to_string(),
        )?;
        let out = dream_cli(dream.home(), &["run", "ls"])?;
        let shown = text(&out.stdout) + &text(&out.stderr);
        assert!(
            !shown.contains('\u{1b}') && !shown.contains('\u{7}') && !shown.contains('\r'),
            "{label}: {shown:?}"
        );
        assert!(shown.contains("a?]0;PWN?b?c"), "{label}: {shown:?}");
    }
    Ok(())
}
