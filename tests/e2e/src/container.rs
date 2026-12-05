//! The container side of the harness: run the `dream` image like a user
//! would, with a temp volume and a free host port.
//!
//! Container tests are slow, so they run only when `DREAM_CONTAINER_TESTS=1`
//! (`just docker-test` sets it). They skip, with a printed reason, when that
//! is not set, when `DREAM_SKIP_CONTAINER=1`, or when Docker is not available.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::{Error, Page, Terminal, get, ws_connect};

/// The image under test: `DREAM_IMAGE`, or `dream:dev` (built by `just docker`).
pub fn image() -> String {
    std::env::var("DREAM_IMAGE").unwrap_or_else(|_| "dream:dev".to_owned())
}

/// The port dream listens on inside the container (the image's `EXPOSE`).
const CONTAINER_PORT: u16 = 7777;

/// How long a container may take to report itself healthy.
const HEALTHY_TIMEOUT: Duration = Duration::from_secs(90);

/// How long a container may take to print its ready line and answer.
const READY_TIMEOUT: Duration = Duration::from_secs(60);

/// Why container tests should not run here, or `None` if they should.
pub fn container_skip_reason() -> Option<String> {
    let on = |key: &str| std::env::var(key).is_ok_and(|v| v == "1");
    if on("DREAM_SKIP_CONTAINER") {
        return Some("DREAM_SKIP_CONTAINER=1".to_owned());
    }
    if !on("DREAM_CONTAINER_TESTS") {
        return Some(
            "container tests are slow; run `just docker-test` (DREAM_CONTAINER_TESTS=1)".to_owned(),
        );
    }
    match Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .stdin(Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => None,
        Ok(out) => Some(format!(
            "Docker is not available: `docker version` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Some(format!(
            "Docker is not available: cannot run `docker` ({e})"
        )),
    }
}

/// Print why a container test is skipped, and return true if it should be.
/// Use at the top of each container test:
/// `if dream_e2e::skip_container() { return Ok(()); }`
pub fn skip_container() -> bool {
    match container_skip_reason() {
        Some(why) => {
            eprintln!("skipped container test: {why}");
            true
        }
        None => false,
    }
}

/// Run `docker <args>` and return its stdout. A failure shows stderr.
fn docker<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Result<String, Error> {
    let out = docker_output(args)?;
    if !out.status.success() {
        let shown: Vec<_> = args.iter().map(|a| a.as_ref().to_string_lossy()).collect();
        return Err(Error::new(format!(
            "`docker {}` failed ({}):\n{}{}",
            shown.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn docker_output<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Result<Output, Error> {
    Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::new(format!("cannot run `docker` ({e}); is Docker installed?")))
}

/// A unique name for this test's volume.
fn volume_name() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(
        "dream-e2e-{}-{}-{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The URL in a ready line: the `--ready-json` line, or the banner's
/// `➜  Local:` line (the image's command prints only the banner).
fn ready_url(line: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
        return value.get("url")?.as_str().map(str::to_owned);
    }
    if !line.contains("Local:") {
        return None;
    }
    line.split_whitespace()
        .find(|word| word.starts_with("http://"))
        .map(str::to_owned)
}

/// The port in a URL like `http://localhost:7777/`.
fn url_port(url: &str) -> Option<u16> {
    let rest = url.strip_prefix("http://")?;
    let host_port = rest.split('/').next()?;
    host_port.rsplit(':').next()?.parse().ok()
}

/// A running `dream` container with its own temp volume at `/data`.
///
/// Dropping it removes the container and the volume.
pub struct Container {
    id: String,
    volume: String,
    url: String,
    logs: String,
    follow: Child,
}

impl Container {
    /// Run the image (see [`image`]) with a fresh volume and wait until it
    /// serves on a free host port.
    pub(crate) fn start() -> Result<Container, Error> {
        let image = image();
        if !docker_output(&["image", "inspect", image.as_str()])?
            .status
            .success()
        {
            return Err(Error::new(format!(
                "image {image} not found; build it with `just docker`"
            )));
        }
        let volume = volume_name();
        docker(&["volume", "create", volume.as_str()])?;
        Container::run(image, volume, CONTAINER_PORT)
    }

    /// Run the image on a fresh volume whose `config.toml` is `config`, with
    /// dream listening on `port` (set by that file) in the container.
    pub(crate) fn start_with_config(config: &str, port: u16) -> Result<Container, Error> {
        let image = image();
        let volume = volume_name();
        docker(&["volume", "create", volume.as_str()])?;
        let mount = format!("{volume}:/data");
        let seeded = docker(&[
            "run",
            "--rm",
            "--volume",
            mount.as_str(),
            "--entrypoint",
            "sh",
            image.as_str(),
            "-c",
            &format!("printf '%s\\n' '{config}' > /data/config.toml"),
        ]);
        if let Err(e) = seeded {
            let _ = docker(&["volume", "rm", "--force", volume.as_str()]);
            return Err(e);
        }
        Container::run(image, volume, port)
    }

    /// Start a container on `volume`. On failure the volume is removed.
    fn run(image: String, volume: String, port: u16) -> Result<Container, Error> {
        let mount = format!("{volume}:/data");
        // `127.0.0.1::7777`: Docker picks a free host port on loopback.
        let publish = format!("127.0.0.1::{port}");
        let id = match docker(&[
            "run",
            "--detach",
            "--publish",
            publish.as_str(),
            "--volume",
            mount.as_str(),
            image.as_str(),
        ]) {
            Ok(out) => out.trim().to_owned(),
            Err(e) => {
                let _ = docker(&["volume", "rm", "--force", volume.as_str()]);
                return Err(e);
            }
        };
        let follow = Command::new("docker")
            .args(["logs", "--follow", id.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut container = Container {
            id,
            volume,
            url: String::new(),
            logs: String::new(),
            follow: match follow {
                Ok(child) => child,
                Err(e) => {
                    return Err(Error::new(format!("cannot run `docker logs` ({e})")));
                }
            },
        };
        container.wait_ready(port)?;
        Ok(container)
    }

    fn wait_ready(&mut self, expected: u16) -> Result<(), Error> {
        let (tx, lines) = mpsc::channel();
        for pipe in [
            self.follow
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            self.follow
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            thread::spawn(move || {
                for line in BufReader::new(pipe).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let deadline = Instant::now() + READY_TIMEOUT;
        let inside = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match lines.recv_timeout(left) {
                Ok(line) => {
                    self.logs.push_str(&line);
                    self.logs.push('\n');
                    if let Some(url) = ready_url(&line) {
                        break url;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(self.error(&format!("no ready line within {READY_TIMEOUT:?}")));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(self.error("the container stopped before its ready line"));
                }
            }
        };
        // The ready line is all the harness needs; dropping `lines` lets the
        // readers end, and `docker logs` is killed with the container.
        drop(lines);
        let port = url_port(&inside)
            .ok_or_else(|| self.error(&format!("no port in the ready URL {inside}")))?;
        if port != expected {
            return Err(self.error(&format!(
                "dream listens on {port} in the container, not the exposed {expected}"
            )));
        }
        let mapped = docker(&["port", self.id.as_str(), &format!("{port}/tcp")])?;
        let host = mapped
            .lines()
            .find(|l| l.starts_with("127.0.0.1:"))
            .ok_or_else(|| self.error(&format!("port {port} is not published: {mapped:?}")))?;
        self.url = format!("http://{}", host.trim());
        // The published port can lag the container (colima forwards it from
        // its VM): wait until the page answers.
        loop {
            match get(&format!("{}/", self.url)) {
                Ok(_) => return Ok(()),
                Err(e) if Instant::now() >= deadline => {
                    return Err(self.error(&format!("{} never answered: {e}", self.url)));
                }
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// An error that shows the container's logs and state, after removing
    /// the container and its volume.
    fn error(&mut self, what: &str) -> Error {
        let state = docker(&[
            "inspect",
            "--format",
            "{{.State.Status}} (exit {{.State.ExitCode}})",
            self.id.as_str(),
        ])
        .unwrap_or_default();
        let logs = docker_output(&["logs", self.id.as_str()])
            .map(|o| {
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                )
            })
            .unwrap_or_default();
        self.remove();
        Error::new(format!(
            "container {}: {what}\nstate: {}--- logs ---\n{logs}--- end logs ---",
            self.id, state
        ))
    }

    fn remove_container(&mut self) {
        let _ = self.follow.kill();
        let _ = self.follow.wait();
        if !self.id.is_empty() {
            // Fails only if it is already gone, which is the goal.
            let _ = docker(&["rm", "--force", "--volumes", self.id.as_str()]);
            self.id.clear();
        }
    }

    fn remove(&mut self) {
        self.remove_container();
        if !self.volume.is_empty() {
            let _ = docker(&["volume", "rm", "--force", self.volume.as_str()]);
            self.volume.clear();
        }
    }

    /// Remove this container and run a new one on the same volume: data in
    /// `/data` must survive.
    pub fn restart(mut self) -> Result<Container, Error> {
        self.remove_container();
        let volume = std::mem::take(&mut self.volume);
        Container::run(image(), volume, CONTAINER_PORT)
    }

    /// Wait until Docker's HEALTHCHECK says `healthy`. An error shows the
    /// last status and the container's logs.
    pub fn wait_healthy(&mut self) -> Result<(), Error> {
        let deadline = Instant::now() + HEALTHY_TIMEOUT;
        loop {
            let status = docker(&[
                "inspect",
                "--format",
                "{{.State.Health.Status}}",
                self.id.as_str(),
            ])?;
            if status.trim() == "healthy" {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(self.error(&format!(
                    "not healthy within {HEALTHY_TIMEOUT:?} (status: {})",
                    status.trim()
                )));
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// The base URL on the host, like `http://127.0.0.1:49153`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The container id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The container's log lines (stdout and stderr) up to the ready line.
    pub fn logs(&self) -> &str {
        &self.logs
    }

    /// Run a command in the container (as the image's user) and return its
    /// stdout.
    pub fn exec(&self, command: &[&str]) -> Result<String, Error> {
        let mut args = vec!["exec", self.id.as_str()];
        args.extend_from_slice(command);
        docker(&args)
    }

    /// GET a path, like `/`, from the container.
    pub fn get(&self, path: &str) -> Result<Page, Error> {
        get(&format!("{}{}", self.url, path))
    }

    /// Open the terminal WebSocket.
    pub fn terminal(&self) -> Result<Terminal, Error> {
        self.socket("/ws/terminal")
    }

    /// Open any WebSocket path on the container.
    pub fn socket(&self, path: &str) -> Result<Terminal, Error> {
        let addr = self
            .url
            .strip_prefix("http://")
            .ok_or_else(|| Error::new(format!("url is not http: {}", self.url)))?;
        ws_connect(addr, path)
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        self.remove();
    }
}
