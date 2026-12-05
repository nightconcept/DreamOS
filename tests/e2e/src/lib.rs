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

use std::fmt;
use std::io::{self, BufRead, BufReader, Read};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tungstenite::{Message, WebSocket};

/// How long `Dream::start` waits for the ready line.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// A harness error. Its message says what failed and shows what was seen.
pub struct Error(String);

impl Error {
    fn new(message: impl Into<String>) -> Self {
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

/// A running `dream up` process with its own temp `DREAM_HOME`.
///
/// Dropping it kills the process and removes the temp home.
pub struct Dream {
    child: Child,
    url: String,
    home: PathBuf,
    // Kept so the temp dir lives as long as the process (and across restarts).
    // `None` only while `restart` moves it to the next `Dream`.
    temp: Option<TempDir>,
}

impl Dream {
    /// Start `dream up --port 0 --no-open --ready-json` with a fresh temp
    /// `DREAM_HOME`, and wait for its ready line.
    pub fn start() -> Result<Dream, Error> {
        let temp = tempfile::Builder::new().prefix("dream-e2e-").tempdir()?;
        // A path that does not exist yet: dream creates its home.
        let home = temp.path().join("home");
        Dream::spawn(temp, home)
    }

    /// Stop this process and start a new one on the same `DREAM_HOME`.
    pub fn restart(mut self) -> Result<Dream, Error> {
        self.kill();
        let temp = self
            .temp
            .take()
            .ok_or_else(|| Error::new("restart: temp home already moved"))?;
        let home = self.home.clone();
        Dream::spawn(temp, home)
    }

    fn spawn(temp: TempDir, home: PathBuf) -> Result<Dream, Error> {
        let bin = dream_bin();
        let mut child = Command::new(&bin)
            .args(["up", "--port", "0", "--no-open", "--ready-json"])
            .env("DREAM_HOME", &home)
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
        if let Some(pipe) = child.stderr.take() {
            drain(pipe, Arc::clone(&stderr));
        }
        let (tx, rx) = mpsc::channel();
        if let Some(pipe) = child.stdout.take() {
            thread::spawn(move || {
                let mut reader = BufReader::new(pipe);
                let mut line = String::new();
                let first = reader.read_line(&mut line).map(|_| line);
                let _ = tx.send(first);
                // Keep reading so a full pipe never blocks dream.
                let _ = io::copy(&mut reader, &mut io::sink());
            });
        }

        let mut dream = Dream {
            child,
            url: String::new(),
            home,
            temp: Some(temp),
        };
        let line = match rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => {
                return Err(dream.start_error(&format!("reading stdout failed: {e}"), &stderr));
            }
            Err(_) => {
                return Err(
                    dream.start_error(&format!("no ready line within {START_TIMEOUT:?}"), &stderr)
                );
            }
        };
        let url = serde_json::from_str::<serde_json::Value>(&line)
            .ok()
            .and_then(|v| v.get("url")?.as_str().map(str::to_owned));
        match url {
            Some(url) => {
                dream.url = url;
                Ok(dream)
            }
            None => Err(dream.start_error(&format!("bad ready line {line:?}"), &stderr)),
        }
    }

    fn start_error(&mut self, what: &str, stderr: &Mutex<String>) -> Error {
        self.kill();
        let stderr = stderr.lock().map(|s| s.clone()).unwrap_or_default();
        Error::new(format!(
            "dream up: {what}\n--- stderr ---\n{stderr}--- end stderr ---"
        ))
    }

    fn kill(&mut self) {
        // Both fail only if the process is already gone, which is the goal.
        let _ = self.child.kill();
        let _ = self.child.wait();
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

    /// Open the terminal WebSocket (`/ws/terminal`).
    pub fn terminal(&self) -> Result<Terminal, Error> {
        let addr = self
            .url
            .strip_prefix("http://")
            .ok_or_else(|| Error::new(format!("url is not http: {}", self.url)))?;
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let ws_url = format!("ws://{addr}/ws/terminal");
        let (ws, _) = tungstenite::client(ws_url.as_str(), stream)
            .map_err(|e| Error::new(format!("websocket handshake with {ws_url} failed: {e}")))?;
        Ok(Terminal {
            ws,
            screen: String::new(),
            cursor: 0,
        })
    }
}

impl Drop for Dream {
    fn drop(&mut self) {
        self.kill();
    }
}

fn drain(mut pipe: impl Read + Send + 'static, into: Arc<Mutex<String>>) {
    thread::spawn(move || {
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
}

/// An HTTP response: status and body text.
pub struct Page {
    pub status: u16,
    pub body: String,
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
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::new(format!("GET {url}: reading body failed: {e}")))?;
    Ok(Page { status, body })
}

/// The terminal WebSocket. Output collects into a screen that `expect` reads.
pub struct Terminal {
    ws: WebSocket<TcpStream>,
    screen: String,
    // `expect` matches only output after the previous match.
    cursor: usize,
}

impl Terminal {
    /// Send text, as if typed.
    pub fn send(&mut self, text: &str) -> Result<(), Error> {
        self.ws.send(Message::text(text))?;
        Ok(())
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
            self.ws.get_mut().set_read_timeout(Some(deadline - now))?;
            match self.ws.read() {
                Ok(Message::Text(t)) => self.screen.push_str(t.as_str()),
                Ok(Message::Binary(b)) => self.screen.push_str(&String::from_utf8_lossy(&b)),
                Ok(Message::Close(_)) => {
                    return Err(
                        self.screen_error(&format!("terminal: closed before {text:?} appeared"))
                    );
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    return Err(self.screen_error(&format!(
                        "terminal: read failed while waiting for {text:?}: {e}"
                    )));
                }
            }
        }
    }

    fn screen_error(&self, what: &str) -> Error {
        Error::new(format!(
            "{what}\n--- screen received ---\n{}\n--- end screen ---",
            self.screen
        ))
    }
}
