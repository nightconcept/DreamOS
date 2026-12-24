//! A scripted stand-in for Claude Code, for the chat tests (F4-03). It
//! speaks what `claude --print --input-format stream-json --output-format
//! stream-json --verbose` speaks, starts the MCP servers of `--mcp-config`
//! and calls their tools over stdio, and applies Claude Code's tool rules:
//! `--tools`, `--restricted`, `--allowedTools`, `--disallowedTools` and
//! `--permission-mode`, with `Bash(<command>)` rules where `*` stands for
//! any text and a trailing ` *` also matches the bare command, a trailing
//! ` #` comment is dropped as the shell drops it, and `--restricted`
//! confining the file tools to the working directory. A host tool that
//! those rules let through really acts on the host, so a test sees a
//! bridge that grants one.
//!
//! The script, by the user's message:
//! - `run <line>`: call `mcp__dream__dream_run` with the line, then reply.
//! - `write <path>`: use the host tool `Write` on `path`.
//! - `bash <path>`: use the host tool `Bash` to `touch` `path`.
//! - `sh <command>`: use the host tool `Bash` to run `command` (a program
//!   and its arguments, split at spaces) in the working directory.
//! - `tool <name> <input>`: use the tool `name` (a host tool or an
//!   `mcp__<server>__<tool>`) with the JSON object `input`, as Claude Code
//!   would: `Edit` replaces the one match of `old_string` with
//!   `new_string`, `Write` writes `content`, `Read` gives the file's text.
//! - `fail`: end the turn with an error.
//! - `quit`: exit at once with status 3, as a crash.
//! - anything else: reply `You said: <message>`.
//!
//! With `CLAUDE_STAND_IN_LOG` set, it appends its arguments and environment
//! to that file as one JSON line. With `CLAUDE_STAND_IN_LINGER` set, it
//! does not exit when its stdin ends: it waits a minute, its MCP servers
//! still running, like a Claude Code that finishes its work first.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};

use serde_json::{Value as Json, json};

const DEFAULT_TOOLS: [&str; 10] = [
    "Bash",
    "Edit",
    "Read",
    "Write",
    "Glob",
    "Grep",
    "WebFetch",
    "WebSearch",
    "NotebookEdit",
    "Task",
];

const CODE_TOOLS: [&str; 3] = ["Bash", "PowerShell", "WebFetch"];

#[derive(Default)]
struct Options {
    print: bool,
    verbose: bool,
    restricted: bool,
    input_format: Option<String>,
    output_format: Option<String>,
    tools: Option<String>,
    mcp_configs: Vec<String>,
    allowed: Vec<String>,
    disallowed: Vec<String>,
    mode: Option<String>,
}

fn names(value: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut name = String::new();
    let mut depth = 0_u32;
    for c in value.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (c == ',' || c == ' ') {
            if !name.is_empty() {
                names.push(std::mem::take(&mut name));
            }
        } else {
            name.push(c);
        }
    }
    if !name.is_empty() {
        names.push(name);
    }
    names
}

const SHELL_OPERATORS: [char; 9] = ['&', ';', '|', '<', '>', '`', '$', '\n', '\r'];

fn without_comment(command: &str) -> &str {
    command
        .find(" #")
        .map_or(command, |at| command[..at].trim_end())
}

fn rule_matches(rule: &str, tool: &str, command: Option<&str>) -> bool {
    if rule == tool {
        return true;
    }
    let Some(spec) = rule
        .strip_prefix(tool)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let Some(command) = command.filter(|_| tool == "Bash") else {
        return false;
    };
    if command.contains(SHELL_OPERATORS) {
        return false;
    }
    if let Some(prefix) = spec.strip_suffix(":*").or_else(|| spec.strip_suffix(" *"))
        && command == prefix
    {
        return true;
    }
    let spec = spec
        .strip_suffix(":*")
        .map_or_else(|| spec.to_owned(), |prefix| format!("{prefix} *"));
    wildcard_matches(&spec, command)
}

fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let middle: Vec<&str> = pieces.collect();
    let Some((last, between)) = middle.split_last() else {
        return rest.is_empty();
    };
    for piece in between {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

const FILE_TOOLS: [&str; 6] = ["Edit", "Write", "Read", "Glob", "Grep", "NotebookEdit"];

fn inside_working_directory(path: &str) -> bool {
    let Ok(cwd) = std::env::current_dir().and_then(std::fs::canonicalize) else {
        return false;
    };
    let path = cwd.join(path);
    if path
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return false;
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    std::fs::canonicalize(parent).is_ok_and(|parent| parent.join(name).starts_with(&cwd))
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .cloned()
                .ok_or_else(|| format!("error: option '{arg}' argument missing"))
        };
        match arg.as_str() {
            "-p" | "--print" => options.print = true,
            "--verbose" => options.verbose = true,
            "--restricted" => options.restricted = true,
            "--strict-mcp-config" | "--disable-slash-commands" => {}
            "--input-format" => options.input_format = Some(value()?),
            "--output-format" => options.output_format = Some(value()?),
            "--tools" => options.tools = Some(value()?),
            "--mcp-config" => options.mcp_configs.push(value()?),
            "--allowedTools" | "--allowed-tools" => options.allowed.extend(names(&value()?)),
            "--disallowedTools" | "--disallowed-tools" => {
                options.disallowed.extend(names(&value()?));
            }
            "--permission-mode" => options.mode = Some(value()?),
            "--permission-prompts" | "--append-system-prompt" | "--model" => {
                value()?;
            }
            other => return Err(format!("error: unknown option '{other}'")),
        }
    }
    Ok(options)
}

impl Options {
    fn host_tools(&self) -> Vec<String> {
        let named = match self.tools.as_deref() {
            None | Some("default") => None,
            Some(list) => Some(names(list)),
        };
        let mut tools: Vec<String> = match &named {
            None => DEFAULT_TOOLS.iter().map(|t| (*t).to_owned()).collect(),
            Some(list) => list.clone(),
        };
        if self.restricted && named.is_none() {
            tools.retain(|tool| !CODE_TOOLS.contains(&tool.as_str()));
        }
        tools.retain(|tool| !self.disallowed.contains(tool));
        tools
    }

    fn permits(&self, tool: &str, input: &Json) -> bool {
        let command = input["command"].as_str().map(without_comment);
        if self
            .disallowed
            .iter()
            .any(|rule| rule_matches(rule, tool, command))
        {
            return false;
        }
        if self.mode.as_deref() == Some("bypassPermissions") {
            return true;
        }
        self.allowed.iter().any(|rule| {
            rule_matches(rule, tool, command)
                || (rule.starts_with("mcp__")
                    && (tool.starts_with(&format!("{rule}__"))
                        || rule
                            .strip_suffix('*')
                            .is_some_and(|prefix| tool.starts_with(prefix))))
        })
    }
}

struct Server {
    name: String,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
    tools: Vec<String>,
}

impl Server {
    fn start(name: &str, spec: &Json) -> Result<Server, String> {
        let command = spec["command"]
            .as_str()
            .ok_or_else(|| format!("MCP server {name} has no command"))?;
        let mut cmd = Command::new(command);
        for arg in spec["args"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            cmd.arg(arg.as_str().unwrap_or_default());
        }
        if let Some(env) = spec["env"].as_object() {
            for (key, value) in env {
                cmd.env(key, value.as_str().unwrap_or_default());
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start MCP server {name} ({command}): {e}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(format!("MCP server {name} has no pipes"));
        };
        let mut server = Server {
            name: name.to_owned(),
            child,
            input,
            output: BufReader::new(output),
            next_id: 0,
            tools: Vec::new(),
        };
        server.call(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "claude-stand-in", "version": "1" },
            }),
        )?;
        server.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
        let listed = server.call("tools/list", json!({}))?;
        server.tools = listed["tools"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .map(|tool| format!("mcp__{name}__{tool}"))
            .collect();
        Ok(server)
    }

    fn send(&mut self, message: &Json) -> Result<(), String> {
        writeln!(self.input, "{message}")
            .and_then(|()| self.input.flush())
            .map_err(|e| format!("MCP server {} is gone: {e}", self.name))
    }

    fn call(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            let mut line = String::new();
            let read = self
                .output
                .read_line(&mut line)
                .map_err(|e| format!("MCP server {}: {e}", self.name))?;
            if read == 0 {
                return Err(format!("MCP server {} closed its stdout", self.name));
            }
            let Ok(reply) = serde_json::from_str::<Json>(&line) else {
                continue;
            };
            if reply["id"] != id {
                continue;
            }
            if let Some(error) = reply.get("error") {
                return Err(format!("MCP error: {error}"));
            }
            return Ok(reply["result"].clone());
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Session {
    options: Options,
    servers: Vec<Server>,
    used: u64,
    denials: Vec<Json>,
}

fn emit(message: &Json) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

fn assistant(content: &Json) {
    emit(&json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": content },
        "session_id": "stand-in",
    }));
}

impl Session {
    fn tools(&self) -> Vec<String> {
        let mut tools = self.options.host_tools();
        for server in &self.servers {
            tools.extend(server.tools.iter().cloned());
        }
        tools
    }

    fn turn(&mut self, said: &str) {
        let said = said.trim();
        if said == "fail" {
            emit(&json!({
                "type": "result",
                "subtype": "error_during_execution",
                "is_error": true,
                "errors": ["the stand-in was asked to fail"],
                "session_id": "stand-in",
            }));
            return;
        }
        let reply = if let Some(line) = said.strip_prefix("run ") {
            let (text, failed) = self.use_tool("mcp__dream__dream_run", &json!({ "line": line }));
            if failed {
                format!("dream_run failed: {text}")
            } else {
                format!("Done: I ran `{line}` in Dream.")
            }
        } else if let Some(path) = said.strip_prefix("write ") {
            let input = json!({ "file_path": path, "content": "written by the stand-in" });
            self.host_reply("Write", &input)
        } else if let Some(command) = said.strip_prefix("sh ") {
            self.host_reply("Bash", &json!({ "command": command }))
        } else if let Some(call) = said.strip_prefix("tool ") {
            self.scripted_tool(call)
        } else if let Some(path) = said.strip_prefix("bash ") {
            let input = json!({ "command": format!("touch {path}"), "path": path });
            self.host_reply("Bash", &input)
        } else {
            format!("You said: {said}")
        };
        assistant(&json!([{ "type": "text", "text": reply }]));
        emit(&json!({
            "type": "result",
            "subtype": "success",
            "is_error": false,
            "result": reply,
            "permission_denials": self.denials,
            "session_id": "stand-in",
        }));
    }

    fn scripted_tool(&mut self, call: &str) -> String {
        let (tool, input) = call.split_once(' ').unwrap_or((call, "{}"));
        match serde_json::from_str::<Json>(input) {
            Ok(input) if input.is_object() => self.host_reply(tool, &input),
            _ => format!("the input of {tool} is not a JSON object: {input}"),
        }
    }

    fn host_reply(&mut self, tool: &str, input: &Json) -> String {
        let (text, failed) = self.use_tool(tool, input);
        if failed {
            format!("I could not use {tool}: {text}")
        } else {
            format!("{tool} worked: {text}")
        }
    }

    fn use_tool(&mut self, tool: &str, input: &Json) -> (String, bool) {
        self.used += 1;
        let id = format!("toolu_stand_in_{}", self.used);
        assistant(&json!([{ "type": "tool_use", "id": id, "name": tool, "input": input }]));
        let (text, failed) = self.outcome(tool, input);
        emit(&json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{ "tool_use_id": id, "type": "tool_result", "content": text, "is_error": failed }],
            },
            "session_id": "stand-in",
        }));
        (text, failed)
    }

    fn outcome(&mut self, tool: &str, input: &Json) -> (String, bool) {
        if !self.tools().iter().any(|t| t == tool) {
            return (
                format!("<tool_use_error>Error: No such tool available: {tool}</tool_use_error>"),
                true,
            );
        }
        if !self.options.permits(tool, input) {
            self.denials
                .push(json!({ "tool_name": tool, "tool_input": input }));
            return (
                format!(
                    "Claude requested permissions to use {tool}, but you haven't granted it yet."
                ),
                true,
            );
        }
        if let Some(rest) = tool.strip_prefix("mcp__") {
            let Some((name, mcp_tool)) = rest.split_once("__") else {
                return (format!("not an MCP tool: {tool}"), true);
            };
            let Some(server) = self.servers.iter_mut().find(|s| s.name == name) else {
                return (format!("no MCP server {name}"), true);
            };
            return match server.call(
                "tools/call",
                json!({ "name": mcp_tool, "arguments": input }),
            ) {
                Ok(result) if result["structuredContent"].is_null() => (
                    result["content"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|block| block["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    result["isError"].as_bool().unwrap_or(false),
                ),
                Ok(result) => (
                    result["structuredContent"].to_string(),
                    result["isError"].as_bool().unwrap_or(false),
                ),
                Err(e) => (e, true),
            };
        }
        let path = input["file_path"]
            .as_str()
            .or(input["path"].as_str())
            .unwrap_or_default();
        if tool == "Bash" && path.is_empty() {
            return run(input["command"].as_str().unwrap_or_default());
        }
        if self.options.restricted && FILE_TOOLS.contains(&tool) && !inside_working_directory(path)
        {
            return (
                format!("{path} is outside the working directories (restricted mode)"),
                true,
            );
        }
        match tool {
            "Edit" => edit(path, input),
            "Read" => match std::fs::read_to_string(path) {
                Ok(text) => (text, false),
                Err(e) => (format!("cannot read {path}: {e}"), true),
            },
            _ => {
                let content = input["content"]
                    .as_str()
                    .unwrap_or("written by the stand-in");
                match std::fs::write(path, content) {
                    Ok(()) => (format!("File created successfully at: {path}"), false),
                    Err(e) => (format!("cannot write {path}: {e}"), true),
                }
            }
        }
    }
}

fn edit(path: &str, input: &Json) -> (String, bool) {
    let (Some(old), Some(new)) = (input["old_string"].as_str(), input["new_string"].as_str())
    else {
        return ("Edit needs old_string and new_string".to_owned(), true);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return (format!("cannot read {path}: {e}"), true),
    };
    match text.matches(old).count() {
        1 => {}
        0 => return (format!("String to replace not found in file: {old}"), true),
        n => {
            return (
                format!("Found {n} matches of the string to replace, but only one is allowed"),
                true,
            );
        }
    }
    match std::fs::write(path, text.replacen(old, new, 1)) {
        Ok(()) => (format!("The file {path} has been updated."), false),
        Err(e) => (format!("cannot write {path}: {e}"), true),
    }
}

fn run(command: &str) -> (String, bool) {
    let mut words = without_comment(command)
        .split(' ')
        .filter(|word| !word.is_empty());
    let Some(program) = words.next() else {
        return ("no command".to_owned(), true);
    };
    match Command::new(program).args(words).output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            (text, !out.status.success())
        }
        Err(e) => (format!("cannot run {program}: {e}"), true),
    }
}

fn said(line: &str) -> Option<String> {
    let message: Json = serde_json::from_str(line).ok()?;
    if message["type"] != "user" {
        return None;
    }
    match &message["message"]["content"] {
        Json::String(text) => Some(text.clone()),
        Json::Array(blocks) => Some(
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

fn log(args: &[String]) {
    let Some(path) = std::env::var_os("CLAUDE_STAND_IN_LOG") else {
        return;
    };
    let env: BTreeMap<String, String> = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let line = json!({ "args": args, "env": env, "cwd": std::env::current_dir().ok() });
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the linger plays a Claude Code that is still busy when its stdin ends; it waits for nothing"
)]
fn linger() {
    std::thread::sleep(std::time::Duration::from_secs(60));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    log(&args);
    let options = match parse(&args) {
        Ok(options) => options,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if !options.print
        || options.input_format.as_deref() != Some("stream-json")
        || options.output_format.as_deref() != Some("stream-json")
        || !options.verbose
    {
        eprintln!(
            "Error: the stand-in runs only as --print with stream-json in and out, and --verbose"
        );
        return ExitCode::FAILURE;
    }
    let mut servers = Vec::new();
    for config in &options.mcp_configs {
        let Ok(config) = serde_json::from_str::<Json>(config) else {
            eprintln!("Error: --mcp-config is not JSON: {config}");
            return ExitCode::FAILURE;
        };
        for (name, spec) in config["mcpServers"].as_object().into_iter().flatten() {
            match Server::start(name, spec) {
                Ok(server) => servers.push(server),
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    let mut session = Session {
        options,
        servers,
        used: 0,
        denials: Vec::new(),
    };
    emit(&json!({
        "type": "system",
        "subtype": "init",
        "session_id": "stand-in",
        "model": "stand-in",
        "tools": session.tools(),
        "mcp_servers": session.servers.iter().map(|s| json!({ "name": s.name, "status": "connected" })).collect::<Vec<_>>(),
        "permissionMode": session.options.mode.clone().unwrap_or_else(|| "default".to_owned()),
    }));
    eprintln!("stand-in: ready");
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if let Some(text) = said(&line) {
            if text.trim() == "quit" {
                return ExitCode::from(3);
            }
            session.turn(&text);
        }
    }
    if std::env::var_os("CLAUDE_STAND_IN_LINGER").is_some() {
        linger();
    }
    ExitCode::SUCCESS
}
