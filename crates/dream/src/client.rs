use std::io::{BufRead, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value as Json, json};

use crate::home;

const CONNECT: Duration = Duration::from_secs(2);

const HELLO_WAIT: Duration = Duration::from_secs(5);

const CALL_WAIT: Duration = Duration::from_secs(600);

const MAX_REPLY: u64 = 2 * crate::rpc::MAX_BODY as u64;

/// A running Dream that has proved it holds the token: its URL, its token,
/// and the HTTP agent that keeps the proved connection.
pub struct Instance {
    url: String,
    token: String,
    agent: ureq::Agent,
}

impl Instance {
    /// The Dream that runs on `home`: `run.json` names a live process at a
    /// loopback address or one of this machine's own addresses, and the
    /// program on that port proves that it holds the token before the token
    /// is sent (`POST /hello`). A file that a crash left is reported, not
    /// used.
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
                run.pid,
                crate::rpc::shown(&run.url)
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
        if !on_this_machine(addr.ip()) {
            return Err(stale("which is not an address on this machine"));
        }
        let token = home::read_token(home)?.ok_or_else(|| {
            format!(
                "Dream at {shown} has no token file ({}); restart it with `dream up`",
                home.join("token").display()
            )
        })?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(CONNECT))
            .timeout_send_request(Some(CALL_WAIT))
            .timeout_send_body(Some(CALL_WAIT))
            .timeout_recv_response(Some(CALL_WAIT))
            .timeout_recv_body(Some(CALL_WAIT))
            .build()
            .into();
        let url = format!("http://{addr}");
        match hello(&agent, &url, &token) {
            Hello::Proved => Ok(Instance { url, token, agent }),
            Hello::Closed => Err(stale("but nothing answers on that port")),
            Hello::Silent => Err(stale("but the program on that port does not answer")),
            Hello::NotDream => Err(stale(
                "but the program on that port does not prove that it is this Dream (it must hold DREAM_HOME/token)",
            )),
        }
    }

    /// The proved URL, `http://<address>:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The token the port proved that it holds.
    pub fn token(&self) -> &str {
        &self.token
    }

    fn post(&self, path: &str, body: &str) -> Result<(u16, String), String> {
        self.post_as(path, body, None)
    }

    fn post_as(
        &self,
        path: &str,
        body: &str,
        admin: Option<&str>,
    ) -> Result<(u16, String), String> {
        let url = format!("{}{path}", self.url);
        let mut request = self.agent.post(&url);
        if let Some(key) = admin {
            request = request.header(crate::rpc::ADMIN_HEADER, key);
        }
        let mut response = request
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .send(body)
            .map_err(|e| format!("cannot reach Dream at {url}: {e}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_REPLY)
            .read_to_string()
            .map_err(|e| format!("cannot read Dream's reply from {url}: {e}"))?;
        Ok((status, text))
    }
}

enum Hello {
    Proved,
    Closed,
    Silent,
    NotDream,
}

fn hello(agent: &ureq::Agent, url: &str, token: &str) -> Hello {
    let Ok(client) = crate::hello::nonce() else {
        return Hello::NotDream;
    };
    let sent = agent
        .post(&format!("{url}{}", crate::hello::PATH))
        .config()
        .timeout_global(Some(HELLO_WAIT))
        .build()
        .header("Content-Type", "application/json")
        .send(json!({ "nonce": client }).to_string());
    let mut response = match sent {
        Ok(response) => response,
        Err(ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect)) => {
            return Hello::Closed;
        }
        Err(ureq::Error::Timeout(_)) => return Hello::Silent,
        Err(ureq::Error::Io(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) =>
        {
            return Hello::Silent;
        }
        Err(ureq::Error::Io(_) | ureq::Error::ConnectionFailed) => return Hello::Closed,
        Err(_) => return Hello::NotDream,
    };
    if response.status().as_u16() != 200 {
        return Hello::NotDream;
    }
    let Some(reply) = response
        .body_mut()
        .with_config()
        .limit(1024)
        .read_to_string()
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
    else {
        return Hello::NotDream;
    };
    match (reply["nonce"].as_str(), reply["proof"].as_str()) {
        (Some(server), Some(proof))
            if crate::hello::is_nonce(server)
                && server != client
                && crate::hello::verify(token, &client, server, proof) =>
        {
            Hello::Proved
        }
        _ => Hello::NotDream,
    }
}

/// Does the port at `url` serve, and prove that it holds `token`? The
/// launcher's health check of a new supervisor (F9-06).
pub fn proves(url: &str, token: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(CONNECT))
        .build()
        .into();
    matches!(hello(&agent, url, token), Hello::Proved)
}

fn on_this_machine(ip: IpAddr) -> bool {
    ip.is_loopback() || (!ip.is_unspecified() && UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok())
}

fn terminal_safe(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                '?'
            } else {
                c
            }
        })
        .collect()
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
    let reply: Json = serde_json::from_str(&body).map_err(|_| {
        format!(
            "Dream answered HTTP {status}, not JSON-RPC: {}",
            crate::rpc::shown(&body)
        )
    })?;
    if let Some(error) = reply.get("error") {
        let message = error["message"].as_str().unwrap_or_default();
        let Some(text) = error["data"]["text"].as_str() else {
            return Err(terminal_safe(message));
        };
        let mut err = std::io::stderr().lock();
        writeln!(err, "{}", terminal_safe(text.trim_end()))
            .and_then(|()| err.flush())
            .map_err(|e| format!("cannot write the error: {e}"))?;
        return Ok(false);
    }
    let result = &reply["result"];
    let mut out = std::io::stdout().lock();
    let written = if as_json {
        writeln!(out, "{}", result["value"])
    } else {
        write!(
            out,
            "{}",
            terminal_safe(result["text"].as_str().unwrap_or_default())
        )
    };
    written
        .and_then(|()| out.flush())
        .map_err(|e| format!("cannot write the output: {e}"))?;
    Ok(true)
}

/// `dream stage <module> [--shell]`: stage a kernel (or a shell) into the
/// running Dream through its port (`kernel.stage`), as the administrator
/// (`DREAM_HOME/admin`), with the test receipt `<name>.receipt.json` and,
/// for a shell, the release signature `<module>.sig` beside it, and print
/// what Dream did. A refusal is an error.
pub fn stage(home: &Path, module: &Path, shell: bool) -> Result<bool, String> {
    let instance = Instance::find(home)?;
    let key = home::read_admin_key(home)?.ok_or_else(|| {
        format!(
            "Dream at {} has no administrator key ({}); restart it with `dream up`",
            crate::banner::tilde(home),
            home.join("admin").display()
        )
    })?;
    let staged = home::read_staged(module)?;
    let encode = |bytes: &[u8]| {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    };
    let part = if shell { "shell" } else { "kernel" };
    let mut params = Map::new();
    params.insert("wasm".to_owned(), json!(encode(&staged.wasm)));
    params.insert("module".to_owned(), json!(part));
    if let Some(receipt) = staged.receipt {
        params.insert("receipt".to_owned(), json!(receipt));
    }
    if let Some(signature) = staged.signature.filter(|_| shell) {
        params.insert("signature".to_owned(), json!(encode(&signature)));
    }
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "kernel.stage", "params": params });
    let (status, body) = instance.post_as("/rpc", &call.to_string(), Some(&key))?;
    let reply: Json = serde_json::from_str(&body).map_err(|_| {
        format!(
            "Dream answered HTTP {status}, not JSON-RPC: {}",
            crate::rpc::shown(&body)
        )
    })?;
    if let Some(error) = reply.get("error") {
        let message = error["message"].as_str().unwrap_or_default();
        return Err(terminal_safe(&format!(
            "Dream refused {}: {message}",
            module.display()
        )));
    }
    let text = reply["result"]["text"].as_str().unwrap_or_default();
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", terminal_safe(text.trim_end()))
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
    let Ok(Json::Object(reply)) = serde_json::from_str::<Json>(&body) else {
        return failed(format!("Dream answered HTTP {status}, not JSON-RPC"));
    };
    let replied_id = reply.get("id").cloned().unwrap_or(Json::Null);
    let answers = replied_id == *id.as_ref().unwrap_or(&Json::Null)
        || (replied_id.is_null() && reply.contains_key("error"));
    let outcome = ["result", "error"]
        .into_iter()
        .find_map(|key| reply.get(key).map(|value| (key, value)));
    match outcome {
        Some((key, value)) if answers && !reply.contains_key("method") => {
            let mut response = Map::new();
            response.insert("jsonrpc".to_owned(), json!("2.0"));
            response.insert("id".to_owned(), id.clone().unwrap_or(replied_id));
            response.insert(key.to_owned(), value.clone());
            Some(Json::Object(response).to_string())
        }
        _ => failed("Dream's reply is not the response to this request".to_owned()),
    }
}

const UPGRADE_WAIT: Duration = Duration::from_secs(120);

const UPGRADE_POLL: Duration = Duration::from_millis(100);

/// `dream upgrade <binary> [--receipt <file>]`: ask the running Dream, as
/// the administrator (the key in `DREAM_HOME/admin`), to upgrade its
/// supervisor to `binary`, with the test receipt in `receipt` (by default
/// `<binary>.receipt.json`, if there is one), and wait for the outcome.
/// `Ok(false)` if it was refused or rolled back: why is on stderr.
pub fn upgrade(home: &Path, binary: &Path, receipt: Option<&Path>) -> Result<bool, String> {
    let binary = std::path::absolute(binary)
        .map_err(|e| format!("cannot find {}: {e}", binary.display()))?;
    let default_receipt = {
        let mut name = binary.clone().into_os_string();
        name.push(".receipt.json");
        std::path::PathBuf::from(name)
    };
    let receipt = match receipt {
        Some(path) => Some(
            home::read_receipt(path)?
                .ok_or_else(|| format!("there is no receipt at {}", path.display()))?,
        ),
        None => home::read_receipt(&default_receipt)?,
    };
    let receipt = receipt
        .map(|text| {
            serde_json::from_str::<Json>(&text)
                .map_err(|e| format!("the test receipt is not JSON: {e}"))
        })
        .transpose()?;
    let admin = home::admin_key(home)?;
    let instance = Instance::find(home)?;
    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "supervisor.upgrade",
        "params": { "binary": binary.display().to_string(), "receipt": receipt },
    });
    let (status, body) = instance.post_as("/rpc", &call.to_string(), Some(&admin))?;
    let reply: Json = serde_json::from_str(&body).map_err(|_| {
        format!(
            "Dream answered HTTP {status}, not JSON-RPC: {}",
            crate::rpc::shown(&body)
        )
    })?;
    if let Some(error) = reply.get("error") {
        eprintln!(
            "dream: the upgrade was refused: {}",
            terminal_safe(error["message"].as_str().unwrap_or_default())
        );
        return Ok(false);
    }
    let id = reply["result"]["value"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    println!(
        "{}",
        terminal_safe(reply["result"]["text"].as_str().unwrap_or_default())
    );
    let started = crate::clock::monotonic();
    let timer = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|e| format!("cannot wait for the upgrade: {e}"))?;
    loop {
        let ended = crate::upgrade::outcome(&crate::home::computer_dir(home), &id);
        if let Some(record) = ended {
            let shown = terminal_safe(&record.outcome);
            return Ok(match record.paused_ms {
                Some(ms) => {
                    println!(
                        "dream: {shown}: the supervisor is now {} (after a pause of {ms} ms)",
                        record.binary
                    );
                    true
                }
                None => {
                    eprintln!("dream: {shown}");
                    false
                }
            });
        }
        if started.elapsed() > UPGRADE_WAIT {
            return Err(format!(
                "the upgrade did not end within {} s; the output of `dream up` says why",
                UPGRADE_WAIT.as_secs()
            ));
        }
        timer.block_on(async { tokio::time::sleep(UPGRADE_POLL).await });
    }
}
