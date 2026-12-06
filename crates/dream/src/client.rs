use std::io::{BufRead, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value as Json, json};

use crate::home;

const CONNECT: Duration = Duration::from_secs(2);

/// A running Dream: its URL and its token.
pub struct Instance {
    url: String,
    token: String,
}

impl Instance {
    /// The Dream that runs on `home`, if `run.json` names a live process
    /// whose port answers. A file that a crash left is reported, not used.
    pub fn find(home: &Path) -> Result<Instance, String> {
        let shown = crate::banner::tilde(home);
        let Some(run) = home::read_run(home)? else {
            return Err(format!(
                "no running Dream at {shown} (it has no run.json); start one with `dream up`"
            ));
        };
        let stale = |why: &str| {
            format!(
                "no running Dream at {shown}: its run.json names process {} at {}, {why} (a crash leaves the file); start Dream with `dream up`",
                run.pid, run.url
            )
        };
        if !alive(run.pid) {
            return Err(stale("which is gone"));
        }
        let Some(addr) = run
            .url
            .strip_prefix("http://")
            .and_then(|a| a.parse::<SocketAddr>().ok())
        else {
            return Err(stale("which is not an address Dream writes"));
        };
        if TcpStream::connect_timeout(&addr, CONNECT).is_err() {
            return Err(stale("but nothing answers on that port"));
        }
        let token = home::read_token(home)?.ok_or_else(|| {
            format!(
                "Dream at {shown} has no token file ({}); restart it with `dream up`",
                home.join("token").display()
            )
        })?;
        Ok(Instance {
            url: run.url,
            token,
        })
    }

    fn post(&self, path: &str, body: &str) -> Result<(u16, String), String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(CONNECT))
            .build()
            .into();
        let url = format!("{}{path}", self.url);
        let mut response = agent
            .post(&url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .send(body)
            .map_err(|e| format!("cannot reach Dream at {url}: {e}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(u64::MAX)
            .read_to_string()
            .map_err(|e| format!("cannot read Dream's reply from {url}: {e}"))?;
        Ok((status, text))
    }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: kill(2) with signal 0 sends nothing; it takes plain integers and only checks the process.
    let sent = unsafe { libc::kill(pid, 0) };
    sent == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: OpenProcess takes plain integers; a null handle is checked before use.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let mut code = 0_u32;
    // SAFETY: `process` is a valid handle from OpenProcess and `code` outlives the call.
    let read = unsafe { GetExitCodeProcess(process, &mut code) };
    // SAFETY: `process` is a valid handle that is closed once, here.
    unsafe { CloseHandle(process) };
    read != 0 && code == STILL_ACTIVE.cast_unsigned()
}

/// `dream run "<line>" [--json]`: run `line` in the agents' session of the
/// running Dream, and print its rendered text, or its value as JSON.
/// `Ok(false)` when the line failed: its error text is on stderr.
pub fn run(home: &Path, line: &str, as_json: bool) -> Result<bool, String> {
    let instance = Instance::find(home)?;
    let call =
        json!({ "jsonrpc": "2.0", "id": 1, "method": "shell.run", "params": { "line": line } });
    let (status, body) = instance.post("/rpc", &call.to_string())?;
    let reply: Json = serde_json::from_str(&body)
        .map_err(|_| format!("Dream answered HTTP {status}, not JSON-RPC: {body}"))?;
    if let Some(error) = reply.get("error") {
        let message = error["message"].as_str().unwrap_or_default();
        let Some(text) = error["data"]["text"].as_str() else {
            return Err(message.to_owned());
        };
        let mut err = std::io::stderr().lock();
        writeln!(err, "{}", text.trim_end())
            .and_then(|()| err.flush())
            .map_err(|e| format!("cannot write the error: {e}"))?;
        return Ok(false);
    }
    let result = &reply["result"];
    let mut out = std::io::stdout().lock();
    let written = if as_json {
        writeln!(out, "{}", result["value"])
    } else {
        write!(out, "{}", result["text"].as_str().unwrap_or_default())
    };
    written
        .and_then(|()| out.flush())
        .map_err(|e| format!("cannot write the output: {e}"))?;
    Ok(true)
}

/// `dream mcp`: a stdio bridge for MCP clients that speak only stdio. Each
/// line on stdin is one JSON-RPC message; it is posted to the running
/// Dream's `/mcp`, found again for each message, and the reply is one
/// line on stdout.
pub fn bridge(home: &Path) -> Result<(), String> {
    let stdin = std::io::stdin().lock();
    for line in stdin.lines() {
        let line = line.map_err(|e| format!("cannot read stdin: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = forward(home, &line) {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{reply}")
                .and_then(|()| out.flush())
                .map_err(|e| format!("cannot write stdout: {e}"))?;
        }
    }
    Ok(())
}

fn forward(home: &Path, line: &str) -> Option<String> {
    let id = serde_json::from_str::<Json>(line)
        .ok()
        .and_then(|message| message.get("method").and(message.get("id")).cloned());
    let failed = |message: String| {
        id.as_ref().map(|id| {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": message } })
                .to_string()
        })
    };
    let instance = match Instance::find(home) {
        Ok(instance) => instance,
        Err(why) => return failed(why),
    };
    let (status, body) = match instance.post(crate::mcp::PATH, line) {
        Ok(reply) => reply,
        Err(why) => return failed(why),
    };
    if status == 202 || body.trim().is_empty() {
        return None;
    }
    match serde_json::from_str::<Json>(&body) {
        Ok(mut reply) => {
            if let Some(id) = &id
                && reply.get("id").is_none_or(Json::is_null)
            {
                reply["id"] = id.clone();
            }
            Some(reply.to_string())
        }
        Err(_) => failed(format!("Dream answered HTTP {status}, not JSON-RPC")),
    }
}
