//! The e2e harness: start the real `dream` binary and drive it like a user.
//!
//! ```no_run
//! # fn main() -> Result<(), dream_e2e::Error> {
//! use std::time::Duration;
//! let dream = dream_e2e::Dream::start()?;
//! let mut term = dream.terminal()?;
//! term.send("hello")?;
//! term.expect("hello", Duration::from_secs(5))?;
//! let dream = dream.restart()?; // same DREAM_HOME
//! # drop(dream);
//! # Ok(())
//! # }
//! ```
#![allow(
    clippy::disallowed_methods,
    reason = "the harness owns test time: tests wait with wait_until, wait_for and Terminal::expect, and measure with Stopwatch"
)]

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tungstenite::{Message, WebSocket};

mod container;
pub mod swap;
pub use container::{Container, container_skip_reason, image, skip_container};

/// How long `Dream::start` waits for the ready line.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a start error waits for the stderr reader to reach EOF.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// A harness error. Its message says what failed and shows what was seen.
pub struct Error(String);

impl Error {
    /// An error with this message, for a test's own helpers.
    pub fn new(message: impl Into<String>) -> Self {
        Error(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// Tests that return `Err` print it with `Debug`: show the readable message.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error(format!("io error: {e}"))
    }
}

impl From<tungstenite::Error> for Error {
    fn from(e: tungstenite::Error) -> Self {
        Error(format!("websocket error: {e}"))
    }
}

/// The build info the binary under test should show, read from git the
/// way a person would: `0.1.0 (YYYY-MM-DD <sha7>)` for a dev build (the
/// commit date in UTC), or `0.1.0` when HEAD is the release tag `v0.1.0`.
/// `None` when git cannot tell (no git, or not a checkout).
pub fn build_info_from_git() -> Option<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&root)
            .env("TZ", "UTC")
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let version = env!("CARGO_PKG_VERSION");
    let tags = git(&["tag", "--points-at", "HEAD"])?;
    if tags.lines().any(|t| t == format!("v{version}")) {
        return Some(version.to_owned());
    }
    let sha = git(&["rev-parse", "--short=7", "HEAD"])?;
    let date = git(&[
        "log",
        "-1",
        "--format=%cd",
        "--date=format-local:%Y-%m-%d",
        "HEAD",
    ])?;
    Some(format!("{version} ({date} {sha})"))
}

/// The path of the `dream` binary under test.
///
/// `DREAM_BIN` wins. Otherwise `<target>/debug/dream[.exe]`, where `<target>`
/// is `CARGO_TARGET_DIR` (relative paths resolve from the workspace root) or
/// the workspace `target/`.
pub fn dream_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("DREAM_BIN") {
        return PathBuf::from(path);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let target = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) => root.join(dir), // `join` keeps an absolute `dir` as is
        None => root.join("target"),
    };
    target
        .join("debug")
        .join(format!("dream{}", std::env::consts::EXE_SUFFIX))
}

/// How to start `dream`: its arguments and environment. Make one with
/// [`Dream::launch`], then call [`Launch::start`].
///
/// `--no-open --ready-json` are always appended. `DREAM_HOME` is a fresh
/// temp dir unless the test overrides or removes it.
pub struct Launch {
    temp: TempDir,
    args: Vec<OsString>,
    env: Vec<(OsString, Option<OsString>)>,
    bin: Option<PathBuf>,
}

impl Launch {
    /// The temp dir this launch owns. It lives as long as the `Dream`. Use it
    /// for fake `HOME` or `APPDATA` dirs.
    pub fn temp_path(&self) -> &Path {
        self.temp.path()
    }

    /// Replace the default arguments (`up --port 0`).
    pub fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.args = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        self
    }

    /// Set an environment variable for the process.
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    /// Start this `dream` binary instead of [`dream_bin`].
    pub fn binary(mut self, path: impl Into<PathBuf>) -> Self {
        self.bin = Some(path.into());
        self
    }

    /// Remove an environment variable (for example `DREAM_HOME`).
    pub fn env_remove(mut self, key: impl AsRef<OsStr>) -> Self {
        self.env.push((key.as_ref().to_owned(), None));
        self
    }

    /// Start the process and wait for its ready line.
    pub fn start(self) -> Result<Dream, Error> {
        Dream::spawn(self)
    }
}

/// A running `dream` process with its own temp `DREAM_HOME`.
///
/// Dropping it kills the process and removes the temp home.
pub struct Dream {
    child: Child,
    url: String,
    home: PathBuf,
    stdout: String,
    /// All stderr received so far, filled by a reader thread.
    stderr: Arc<Mutex<String>>,
    lines: mpsc::Receiver<String>,
    // Kept so the temp dir lives as long as the process (and across restarts).
    // `None` only while `restart` moves it to the next `Dream`.
    launch: Option<Launch>,
}

impl Dream {
    /// Start `dream up --port 0 --no-open --ready-json` with a fresh temp
    /// `DREAM_HOME`, and wait for its ready line.
    pub fn start() -> Result<Dream, Error> {
        Dream::launch()?.start()
    }

    /// Run the `dream` image (`DREAM_IMAGE`, default `dream:dev`) with a
    /// fresh temp volume at `/data` and a free host port, and wait for the
    /// ready line in its logs. Call [`skip_container`] first.
    pub fn container() -> Result<Container, Error> {
        Container::start()
    }

    /// Like [`Dream::container`], on a volume whose `config.toml` is
    /// `config` (one line, no single quotes) and sets the port to `port`.
    pub fn container_with_config(config: &str, port: u16) -> Result<Container, Error> {
        Container::start_with_config(config, port)
    }

    /// Prepare a launch with a fresh temp dir, to change its arguments or
    /// environment before [`Launch::start`].
    pub fn launch() -> Result<Launch, Error> {
        let temp = tempfile::Builder::new().prefix("dream-e2e-").tempdir()?;
        Ok(Launch {
            temp,
            args: ["up", "--port", "0"].map(OsString::from).to_vec(),
            env: Vec::new(),
            bin: None,
        })
    }

    /// Stop this process and start a new one with the same arguments and
    /// the same `DREAM_HOME`.
    pub fn restart(mut self) -> Result<Dream, Error> {
        self.kill();
        let launch = self
            .launch
            .take()
            .ok_or_else(|| Error::new("restart: launch already moved"))?;
        Dream::spawn(launch)
    }

    fn spawn(launch: Launch) -> Result<Dream, Error> {
        let bin = launch.bin.clone().unwrap_or_else(dream_bin);
        // A path that does not exist yet: dream creates its home.
        let mut home = launch.temp.path().join("home");
        let mut command = Command::new(&bin);
        command
            .args(&launch.args)
            .args(["--no-open", "--ready-json"])
            .env("DREAM_HOME", &home);
        for (key, value) in &launch.env {
            match value {
                Some(value) => {
                    command.env(key, value);
                }
                None => {
                    command.env_remove(key);
                }
            }
            if key == "DREAM_HOME" {
                home = value.as_ref().map(PathBuf::from).unwrap_or_default();
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                Error::new(format!(
                    "could not run {} ({e}); build it with `cargo build -p dream` or set DREAM_BIN",
                    bin.display()
                ))
            })?;

        let stderr = Arc::new(Mutex::new(String::new()));
        let stderr_done = match child.stderr.take() {
            Some(pipe) => drain(pipe, Arc::clone(&stderr)),
            None => {
                let (_tx, rx) = mpsc::channel();
                rx
            }
        };
        let (tx, lines) = mpsc::channel();
        if let Some(pipe) = child.stdout.take() {
            // Read every line, so a full pipe never blocks dream.
            thread::spawn(move || {
                for line in BufReader::new(pipe).lines() {
                    match line {
                        Ok(line) => {
                            if tx.send(line).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        let mut dream = Dream {
            child,
            url: String::new(),
            home,
            stdout: String::new(),
            stderr: Arc::clone(&stderr),
            lines,
            launch: Some(launch),
        };
        // The ready line is the first stdout line that is JSON with a `url`.
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match dream.lines.recv_timeout(left) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let what = format!("no ready line within {START_TIMEOUT:?}");
                    return Err(dream.start_error(&what, &stderr, &stderr_done));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(dream.start_error(
                        "stdout closed before the ready line",
                        &stderr,
                        &stderr_done,
                    ));
                }
            };
            dream.stdout.push_str(&line);
            dream.stdout.push('\n');
            let url = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|v| v.get("url")?.as_str().map(str::to_owned));
            if let Some(url) = url {
                dream.url = url;
                return Ok(dream);
            }
        }
    }

    fn start_error(
        &mut self,
        what: &str,
        stderr: &Mutex<String>,
        stderr_done: &mpsc::Receiver<()>,
    ) -> Error {
        self.kill();
        // The process is gone, so its stderr pipe reaches EOF. Wait for the
        // drain thread to copy the last bytes, but never wait forever (a
        // grandchild could hold the pipe open). The sender drops when the
        // thread ends, so a `Disconnected` result also means it finished.
        let note = match stderr_done.recv_timeout(DRAIN_TIMEOUT) {
            Err(mpsc::RecvTimeoutError::Timeout) => format!(
                "(stderr may be incomplete: the stderr reader did not finish within {DRAIN_TIMEOUT:?})\n"
            ),
            _ => String::new(),
        };
        let stderr = stderr.lock().map(|s| s.clone()).unwrap_or_default();
        Error::new(format!(
            "dream up: {what}\n--- stdout ---\n{}--- stderr ---\n{stderr}{note}--- end stderr ---",
            self.stdout
        ))
    }

    fn kill(&mut self) {
        // Both fail only if the process is already gone, which is the goal.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// All stdout lines received so far, each ending in a newline.
    pub fn stdout(&self) -> &str {
        &self.stdout
    }

    /// All stderr received so far.
    pub fn stderr(&self) -> String {
        self.stderr.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Wait until `text` appears in stderr. On timeout, the error shows all
    /// stderr received so far.
    pub fn expect_stderr(&self, text: &str, timeout: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + timeout;
        loop {
            let seen = self.stderr.lock().map(|s| s.clone()).unwrap_or_default();
            if seen.contains(text) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::new(format!(
                    "stderr: did not see {text:?} within {timeout:?}\n--- stderr ---\n{seen}--- end stderr ---"
                )));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait until `text` appears in stdout. On timeout, the error shows all
    /// stdout received so far.
    pub fn expect_stdout(&mut self, text: &str, timeout: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + timeout;
        while !self.stdout.contains(text) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.stdout.push_str(&line);
                    self.stdout.push('\n');
                }
                Err(e) => {
                    let why = match e {
                        mpsc::RecvTimeoutError::Timeout => format!("within {timeout:?}"),
                        mpsc::RecvTimeoutError::Disconnected => "before stdout closed".into(),
                    };
                    return Err(Error::new(format!(
                        "stdout: did not see {text:?} {why}\n--- stdout ---\n{}--- end stdout ---",
                        self.stdout
                    )));
                }
            }
        }
        Ok(())
    }

    /// Send SIGINT, as Ctrl-C in a terminal does.
    #[cfg(unix)]
    pub fn interrupt(&self) -> Result<(), Error> {
        let pid = libc::pid_t::try_from(self.child.id())
            .map_err(|e| Error::new(format!("pid does not fit pid_t: {e}")))?;
        // SAFETY: kill(2) takes plain integers and has no memory effects.
        if unsafe { libc::kill(pid, libc::SIGINT) } != 0 {
            return Err(Error::new(format!(
                "kill -INT {pid} failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    /// Ask dream to stop, as a service manager or the system does: SIGTERM
    /// on Unix (`kill`, `docker stop`), Ctrl-Break on Windows (each `dream`
    /// starts in its own console process group, so only it gets the event).
    pub fn terminate(&self) -> Result<(), Error> {
        #[cfg(unix)]
        {
            let pid = libc::pid_t::try_from(self.child.id())
                .map_err(|e| Error::new(format!("pid does not fit pid_t: {e}")))?;
            // SAFETY: kill(2) takes plain integers and has no memory effects.
            if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                return Err(Error::new(format!(
                    "kill -TERM {pid} failed: {}",
                    io::Error::last_os_error()
                )));
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
            let group = self.child.id();
            // SAFETY: GenerateConsoleCtrlEvent takes plain integers and has no memory effects.
            if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, group) } == 0 {
                return Err(Error::new(format!(
                    "Ctrl-Break to process group {group} failed: {}",
                    io::Error::last_os_error()
                )));
            }
        }
        Ok(())
    }

    /// Wait for the process to exit, and return its status.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<ExitStatus, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(Error::new(format!("dream did not exit within {timeout:?}")));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// The base URL from the ready line, like `http://127.0.0.1:54321`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The `DREAM_HOME` this process runs with.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The OS process id of the running `dream`.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// GET a path (like `/`) from this process. Any HTTP status is `Ok`.
    pub fn get(&self, path: &str) -> Result<Page, Error> {
        get(&format!("{}{path}", self.url))
    }

    /// The RPC bearer token, from `DREAM_HOME/token`.
    pub fn token(&self) -> Result<String, Error> {
        let path = self.home.join("token");
        let text = std::fs::read_to_string(&path)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", path.display())))?;
        Ok(text.trim().to_owned())
    }

    /// POST `body` to `path` over plain HTTP/1.1, with exactly `headers`
    /// and `Content-Length`, plus `Host: <this address>` unless `headers`
    /// has a `Host`. Any HTTP status is `Ok`.
    pub fn post(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<Response, Error> {
        post_to(&self.url, path, headers, body)
    }

    /// Call `method` with `params` on `/rpc`, as an agent does: with the
    /// token and `Content-Type: application/json`. The JSON-RPC response,
    /// or `Err` if the HTTP status is not 200.
    pub fn rpc(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, Error> {
        let call =
            serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let response = self.rpc_raw(&call.to_string())?;
        if response.status != 200 {
            return Err(Error::new(format!(
                "{method}: HTTP {} {}",
                response.status, response.body
            )));
        }
        response.json()
    }

    /// Call `method` with `params` on `/rpc`, and give the call's
    /// `result`. A JSON-RPC error is `Err`, with its message.
    pub fn rpc_result(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, Error> {
        let response = self.rpc(method, params)?;
        match response.get("error") {
            Some(error) => Err(Error::new(format!("{method}: {error}"))),
            None => Ok(response["result"].clone()),
        }
    }

    /// Install the app `name` in Dream's own `/apps` through `/rpc`, as an
    /// agent does: make the folder `/apps/<name>` if it is missing, then
    /// write `source` as its `main.ts`. Writing it again changes the app.
    pub fn install_app(&self, name: &str, source: &str) -> Result<(), Error> {
        let folder = format!("/apps/{name}");
        if self
            .rpc_result("fs.list", serde_json::json!({ "path": folder }))
            .is_err()
        {
            self.rpc_result(
                "shell.run",
                serde_json::json!({ "line": format!("mkdir {folder}") }),
            )?;
        }
        self.rpc_result(
            "fs.write",
            serde_json::json!({ "path": format!("{folder}/main.ts"), "text": source }),
        )?;
        Ok(())
    }

    /// POST `body` to `/rpc` with the token and `Content-Type:
    /// application/json`. Any HTTP status is `Ok`.
    pub fn rpc_raw(&self, body: &str) -> Result<Response, Error> {
        let auth = format!("Bearer {}", self.token()?);
        self.post(
            "/rpc",
            &[
                ("Authorization", &auth),
                ("Content-Type", "application/json"),
            ],
            body,
        )
    }

    /// Open the terminal WebSocket (`/ws/terminal`).
    pub fn terminal(&self) -> Result<Terminal, Error> {
        self.socket("/ws/terminal")
    }

    /// Open the terminal WebSocket for a terminal of `cols` x `rows` cells
    /// (`/ws/terminal?cols=<cols>&rows=<rows>`). `terminal()` is 80 x 24.
    pub fn terminal_sized(&self, cols: u16, rows: u16) -> Result<Terminal, Error> {
        self.socket(&format!("/ws/terminal?cols={cols}&rows={rows}"))
    }

    /// Open the terminal WebSocket on another host name for this process's
    /// port, like `[::1]` (the address a browser uses for `localhost` on
    /// macOS).
    pub fn terminal_at(&self, host: &str) -> Result<Terminal, Error> {
        let port = self
            .url
            .rsplit(':')
            .next()
            .ok_or_else(|| Error::new(format!("no port in {}", self.url)))?;
        ws_connect(&format!("{host}:{port}"), "/ws/terminal")
    }

    /// Open any WebSocket path (like `/__dream/reload`) on this process.
    pub fn socket(&self, path: &str) -> Result<Terminal, Error> {
        let addr = self
            .url
            .strip_prefix("http://")
            .ok_or_else(|| Error::new(format!("url is not http: {}", self.url)))?;
        ws_connect(addr, path)
    }
}

/// The end of a terminal WebSocket handshake: the socket, or the HTTP
/// response that refused it.
pub enum Handshake {
    Open(Box<Terminal>),
    Refused(Response),
}

impl Dream {
    /// Open the WebSocket `path` (like `/ws/terminal?session=<key>`) with
    /// these extra handshake `headers`, as a browser sends them (`Origin`,
    /// `Sec-Fetch-Site`). A `Host` in `headers` replaces the one from the
    /// URL; the socket still connects to this process.
    pub fn socket_with(&self, path: &str, headers: &[(&str, &str)]) -> Result<Handshake, Error> {
        use tungstenite::client::IntoClientRequest;
        use tungstenite::http::{HeaderName, HeaderValue};
        let addr = self
            .url
            .strip_prefix("http://")
            .ok_or_else(|| Error::new(format!("url is not http: {}", self.url)))?;
        let ws_url = format!("ws://{addr}{path}");
        let mut request = ws_url.as_str().into_client_request()?;
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|e| Error::new(format!("bad header name {name:?}: {e}")))?;
            let value = HeaderValue::from_str(value)
                .map_err(|e| Error::new(format!("bad header value {value:?}: {e}")))?;
            request.headers_mut().insert(name, value);
        }
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        match tungstenite::client(request, stream) {
            Ok((ws, _)) => Ok(Handshake::Open(Box::new(Terminal {
                ws,
                screen: String::new(),
                cursor: 0,
                controls: Vec::new(),
                taken: 0,
            }))),
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                let (parts, body) = response.into_parts();
                Ok(Handshake::Refused(Response {
                    status: parts.status.as_u16(),
                    headers: parts
                        .headers
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.as_str().to_owned(),
                                String::from_utf8_lossy(v.as_bytes()).into_owned(),
                            )
                        })
                        .collect(),
                    body: String::from_utf8_lossy(&body.unwrap_or_default()).into_owned(),
                }))
            }
            Err(e) => Err(Error::new(format!(
                "websocket handshake with {ws_url} failed: {e}"
            ))),
        }
    }
}

/// Open a WebSocket to `addr` (`host:port`) at `path`.
fn ws_connect(addr: &str, path: &str) -> Result<Terminal, Error> {
    let stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let ws_url = format!("ws://{addr}{path}");
    let (ws, _) = tungstenite::client(ws_url.as_str(), stream)
        .map_err(|e| Error::new(format!("websocket handshake with {ws_url} failed: {e}")))?;
    Ok(Terminal {
        ws,
        screen: String::new(),
        cursor: 0,
        controls: Vec::new(),
        taken: 0,
    })
}

impl Drop for Dream {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The returned receiver yields `Disconnected` once the thread has read EOF.
fn drain(mut pipe: impl Read + Send + 'static, into: Arc<Mutex<String>>) -> mpsc::Receiver<()> {
    let (done, finished) = mpsc::channel::<()>();
    thread::spawn(move || {
        let _done = done; // dropped when the thread ends
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Ok(mut s) = into.lock() {
                s.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        }
    });
    finished
}

/// `text` without escape sequences: CSI (colors, cursor moves), OSC (the
/// title) and the cursor save and restore (`ESC 7`, `ESC 8`).
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                for c in chars.by_ref() {
                    if c == '\x07' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// POST `body` to `path` of the Dream at `url`, as [`Dream::post`] does.
/// It needs no `Dream`, so another thread can call it.
pub fn post_to(
    url: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<Response, Error> {
    let addr = url.trim_start_matches("http://");
    let mut request = format!("POST {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        request.push_str(&format!("Host: {addr}\r\n"));
    }
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-length"))
    {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(body);
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.write_all(request.as_bytes())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    Response::parse(&raw)
}

/// An HTTP response: status and body text.
pub struct Page {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// An HTTP response with its headers (names in lowercase).
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    fn parse(raw: &[u8]) -> Result<Response, Error> {
        let text = String::from_utf8_lossy(raw);
        let (head, rest) = text
            .split_once("\r\n\r\n")
            .ok_or_else(|| Error::new(format!("no HTTP head in {text:?}")))?;
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or_else(|| Error::new(format!("no HTTP status in {head:?}")))?;
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        let chunked = headers
            .iter()
            .any(|(k, v)| k == "transfer-encoding" && v.contains("chunked"));
        let body = if chunked {
            dechunk(rest)
        } else {
            rest.to_owned()
        };
        Ok(Response {
            status,
            headers,
            body,
        })
    }

    /// The value of the header `name` (any case), if there is one.
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The body as JSON.
    pub fn json(&self) -> Result<serde_json::Value, Error> {
        serde_json::from_str(&self.body)
            .map_err(|e| Error::new(format!("not JSON ({e}): {}", self.body)))
    }
}

fn dechunk(mut rest: &str) -> String {
    let mut out = String::new();
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

/// GET any URL. Any HTTP status is `Ok`; a refused connection is `Err`.
pub fn get(url: &str) -> Result<Page, Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| Error::new(format!("GET {url} failed: {e}")))?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_ascii_lowercase(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::new(format!("GET {url}: reading body failed: {e}")))?;
    Ok(Page {
        status,
        headers,
        body,
    })
}

/// The terminal WebSocket. Output collects into a screen that `expect` reads.
pub struct Terminal {
    ws: WebSocket<TcpStream>,
    screen: String,
    // `expect` matches only output after the previous match.
    cursor: usize,
    // Binary messages from the server (JSON control messages), in order.
    controls: Vec<String>,
    taken: usize,
}

impl Terminal {
    /// Send text, as if typed.
    pub fn send(&mut self, text: &str) -> Result<(), Error> {
        self.ws.send(Message::text(text))?;
        Ok(())
    }

    /// Tell the server the terminal is now `cols` x `rows` cells, as the page
    /// does when its window resizes.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), Error> {
        let json = format!(r#"{{"resize":{{"cols":{cols},"rows":{rows}}}}}"#);
        self.ws.send(Message::binary(json.into_bytes()))?;
        Ok(())
    }

    /// Type `line` and Enter, and return what the line printed, escapes
    /// included: the text after the submitted line, up to the blank line
    /// before the next prompt. Each line break is `\r\n`, and the text has
    /// no final break. Use [`plain`] to drop the escapes.
    pub fn output_of(&mut self, line: &str, timeout: Duration) -> Result<String, Error> {
        self.send(&format!("{line}\r"))?;
        // The submitted line is drawn after its `❯` (green or red).
        self.expect(&format!("❯\x1b[0m {line}"), timeout)?;
        let start = self.cursor;
        self.expect("\r\n\r\n", timeout)?;
        let text = &self.screen[start..self.cursor];
        let text = text.strip_prefix("\r\n").unwrap_or(text);
        Ok(text.strip_suffix("\r\n\r\n").unwrap_or("").to_owned())
    }

    /// The key of this session, from the server's first control message
    /// (`{"session":"<key>"}`). Open `/ws/terminal?session=<key>` to go on
    /// with the session, as the page does when it reconnects.
    pub fn session_key(&mut self, timeout: Duration) -> Result<String, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            let key = self.controls.iter().find_map(|c| {
                let json: serde_json::Value = serde_json::from_str(c).ok()?;
                json.get("session")?.as_str().map(str::to_owned)
            });
            if let Some(key) = key {
                return Ok(key);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.screen_error(&format!(
                    "terminal: no session key within {timeout:?} (controls: {:?})",
                    self.controls
                )));
            }
            self.read_one(deadline - now, "the session key")?;
        }
    }

    /// Wait for the server to close the socket, and give its close code
    /// (`None` for a close with no code). Messages before it are kept.
    pub fn close_code(&mut self, timeout: Duration) -> Result<Option<u16>, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(self.screen_error(&format!("terminal: not closed within {timeout:?}")));
            }
            self.ws.get_mut().set_read_timeout(Some(deadline - now))?;
            match self.ws.read() {
                Ok(Message::Text(t)) => self.screen.push_str(t.as_str()),
                Ok(Message::Binary(b)) => {
                    self.controls.push(String::from_utf8_lossy(&b).into_owned());
                }
                Ok(Message::Close(frame)) => return Ok(frame.map(|f| u16::from(f.code))),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    return Err(
                        self.screen_error(&format!("terminal: read failed before the close: {e}"))
                    );
                }
            }
        }
    }

    /// Send a binary JSON control message, as the page sends a resize or
    /// a UI event on a surface (`{"event":{"app","id","type","value"}}`).
    pub fn send_control(&mut self, json: &serde_json::Value) -> Result<(), Error> {
        self.ws
            .send(Message::binary(json.to_string().into_bytes()))?;
        Ok(())
    }

    /// Wait for a control message, after the one the last call matched,
    /// that `matches` accepts, and give it as JSON. On timeout, the error
    /// names `what` and lists the controls received.
    pub fn expect_control(
        &mut self,
        what: &str,
        timeout: Duration,
        matches: impl Fn(&serde_json::Value) -> bool,
    ) -> Result<serde_json::Value, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            while self.taken < self.controls.len() {
                let control = &self.controls[self.taken];
                self.taken += 1;
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(control)
                    && matches(&json)
                {
                    return Ok(json);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.screen_error(&format!(
                    "terminal: no control message {what} within {timeout:?} (controls: {:?})",
                    self.controls
                )));
            }
            self.read_one(deadline - now, what)?;
        }
    }

    /// The binary control messages received so far, as text.
    pub fn controls(&self) -> &[String] {
        &self.controls
    }

    /// Read one message, waiting at most `left`: text goes to the screen,
    /// binary to the controls. A timeout is not an error.
    fn read_one(&mut self, left: Duration, what: &str) -> Result<(), Error> {
        self.ws.get_mut().set_read_timeout(Some(left))?;
        match self.ws.read() {
            Ok(Message::Text(t)) => self.screen.push_str(t.as_str()),
            Ok(Message::Binary(b)) => self.controls.push(String::from_utf8_lossy(&b).into_owned()),
            Ok(Message::Close(_)) => {
                return Err(self.screen_error(&format!("terminal: closed before {what} appeared")));
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => {
                return Err(self.screen_error(&format!(
                    "terminal: read failed while waiting for {what}: {e}"
                )));
            }
        }
        Ok(())
    }

    /// Everything received so far, escapes included.
    pub fn screen(&self) -> &str {
        &self.screen
    }

    /// Everything received up to the end of the last `expect` match.
    pub fn matched(&self) -> &str {
        &self.screen[..self.cursor]
    }

    /// Everything received after the last `expect` match.
    pub fn unmatched(&self) -> &str {
        &self.screen[self.cursor..]
    }

    /// Wait until `text` appears in output not yet matched. On timeout, the
    /// error shows the whole screen received so far.
    pub fn expect(&mut self, text: &str, timeout: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(pos) = self.screen[self.cursor..].find(text) {
                self.cursor += pos + text.len();
                return Ok(());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.screen_error(&format!(
                    "terminal: did not see {text:?} within {timeout:?}"
                )));
            }
            self.read_one(deadline - now, &format!("{text:?}"))?;
        }
    }

    fn screen_error(&self, what: &str) -> Error {
        Error::new(format!(
            "{what}\n--- screen received ---\n{}\n--- end screen ---",
            self.screen
        ))
    }
}

const POLL_EVERY: Duration = Duration::from_millis(20);

/// Wait until `done` returns true, looking again every 20 ms. The error
/// names `what` and the timeout. Use it, not a fixed sleep, to wait for
/// something a test can observe.
pub fn wait_until(
    what: &str,
    timeout: Duration,
    mut done: impl FnMut() -> bool,
) -> Result<(), Error> {
    wait_for(what, timeout, || Ok(done().then_some(())))
}

/// Wait until `attempt` gives a value, and return it. An error from
/// `attempt` ends the wait at once. The error names `what` and the timeout.
pub fn wait_for<T>(
    what: &str,
    timeout: Duration,
    mut attempt: impl FnMut() -> Result<Option<T>, Error>,
) -> Result<T, Error> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = attempt()? {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err(Error::new(format!("{what}: not within {timeout:?}")));
        }
        thread::sleep(POLL_EVERY);
    }
}

/// Measures how long a step takes, for tests of time limits.
#[derive(Clone, Copy)]
pub struct Stopwatch(Instant);

impl Stopwatch {
    /// Start measuring now.
    pub fn start() -> Stopwatch {
        Stopwatch(Instant::now())
    }

    /// The time since [`Stopwatch::start`].
    pub fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
}

/// A `dream chat` process (F4-03) attached to a [`Dream`]: the host bridge
/// that runs a Claude Code program. Dropping it kills it.
pub struct Bridge {
    child: Child,
    output: Arc<Mutex<String>>,
}

impl Dream {
    /// Start `dream chat --claude <claude>` on this Dream's `DREAM_HOME`,
    /// with these extra environment variables. Its stdout and stderr are
    /// kept in [`Bridge::output`].
    pub fn chat_bridge(&self, claude: &Path, env: &[(&str, &OsStr)]) -> Result<Bridge, Error> {
        self.chat_bridge_in(&std::env::current_dir()?, claude, env)
    }

    /// Like [`Dream::chat_bridge`], with `cwd` as the working directory of
    /// `dream chat`, so `claude` may be a path relative to it.
    pub fn chat_bridge_in(
        &self,
        cwd: &Path,
        claude: &Path,
        env: &[(&str, &OsStr)],
    ) -> Result<Bridge, Error> {
        self.chat_bridge_with(cwd, claude, &[], env)
    }

    /// Like [`Dream::chat_bridge_in`], with more arguments for `dream chat`
    /// after `--claude <claude>` (for example `--repo <path>`).
    pub fn chat_bridge_with(
        &self,
        cwd: &Path,
        claude: &Path,
        args: &[&OsStr],
        env: &[(&str, &OsStr)],
    ) -> Result<Bridge, Error> {
        let mut command = Command::new(std::path::absolute(dream_bin())?);
        command
            .current_dir(cwd)
            .args([
                OsStr::new("chat"),
                OsStr::new("--claude"),
                claude.as_os_str(),
            ])
            .args(args)
            .env("DREAM_HOME", &self.home)
            .env("NO_COLOR", "1");
        for (key, value) in env {
            command.env(key, value);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::new(format!("could not run dream chat: {e}")))?;
        let output = Arc::new(Mutex::new(String::new()));
        if let Some(pipe) = child.stdout.take() {
            drain(pipe, Arc::clone(&output));
        }
        if let Some(pipe) = child.stderr.take() {
            drain(pipe, Arc::clone(&output));
        }
        Ok(Bridge { child, output })
    }
}

impl Bridge {
    /// Everything `dream chat` printed so far, stdout and stderr.
    pub fn output(&self) -> String {
        self.output.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Wait until `text` appears in what `dream chat` printed.
    pub fn expect_output(&self, text: &str, timeout: Duration) -> Result<(), Error> {
        wait_until(&format!("dream chat to print {text:?}"), timeout, || {
            self.output().contains(text)
        })
        .map_err(|e| {
            Error::new(format!(
                "{e}\n--- dream chat printed ---\n{}",
                self.output()
            ))
        })
    }

    /// Wait for `dream chat` to exit, and return its status.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<ExitStatus, Error> {
        let child = &mut self.child;
        wait_for("dream chat to exit", timeout, || Ok(child.try_wait()?))
    }

    /// Kill `dream chat` at once (SIGKILL, TerminateProcess), as a crash.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.kill();
    }
}
