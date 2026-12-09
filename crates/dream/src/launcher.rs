use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use crate::clock;
use crate::home;
use crate::listen::Kept;
use crate::upgrade::{Record, Request};

/// The environment variable that makes `dream up` a launcher's child: the
/// launcher's process id.
pub const ENV: &str = "DREAM_LAUNCHER";

/// The exit code of a child that parked its sessions for an upgrade.
pub const UPGRADE_EXIT: u8 = 75;

/// What the launcher tells its child on stdin once it passed its check.
pub const HEALTHY: &str = "healthy";

const HEALTH_WAIT: Duration = Duration::from_secs(30);

const PROBE_EVERY: Duration = Duration::from_millis(50);

const TAIL: usize = 5;

/// What the launcher needs to start and check a supervisor.
pub struct Launcher {
    pub kept: Kept,
    /// `DREAM_HOME/computers/default`.
    pub computer: PathBuf,
    /// The URL the supervisors serve on, and the token they prove.
    pub url: String,
    pub token: String,
}

struct Running {
    child: Child,
    _stdin: ChildStdin,
}

/// Carry out the upgrade the supervisor that runs in this process asked
/// for, then run every later supervisor as a child, until one stops for
/// another reason than an upgrade: its exit code is the launcher's.
pub fn run(launcher: &Launcher) -> u8 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("dream: cannot start the launcher: {e}");
            return 1;
        }
    };
    runtime.block_on(launch(launcher))
}

async fn launch(launcher: &Launcher) -> u8 {
    let mut current = match home::current_binary() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("dream: {e}");
            return 1;
        }
    };
    loop {
        let request = home::take_upgrade(&launcher.computer)
            .and_then(|text| serde_json::from_str::<Request>(&text).ok());
        let running = match request {
            Some(request) => match upgrade(launcher, &request, &current).await {
                Ok((running, now)) => {
                    current = now;
                    running
                }
                Err(code) => return code,
            },
            None => {
                eprintln!(
                    "dream: the supervisor stopped for an upgrade but left no upgrade request; the same one starts again"
                );
                match start(launcher, &current).await {
                    Ok(running) => running,
                    Err(why) => {
                        eprintln!("dream: {} does not start: {why}", current.display());
                        return 1;
                    }
                }
            }
        };
        let status = wait(running).await;
        match status.and_then(|s| s.code()) {
            Some(code) if code == i32::from(UPGRADE_EXIT) => {}
            Some(code) => return u8::try_from(code).unwrap_or(1),
            None => return 1,
        }
    }
}

async fn upgrade(
    launcher: &Launcher,
    request: &Request,
    current: &Path,
) -> Result<(Running, PathBuf), u8> {
    let previous = request.previous.as_deref().unwrap_or(current);
    let shown = request.binary.display().to_string();
    match start(launcher, &request.binary).await {
        Ok(running) => {
            let paused =
                u64::try_from(clock::unix_ms().saturating_sub(request.parked_at_ms)).unwrap_or(0);
            let mut record =
                Record::now(&request.id, "launcher", &shown, &request.sha256, "upgraded");
            record.paused_ms = Some(paused);
            record.log(&launcher.computer);
            home::prune_binaries(&launcher.computer, &[&request.binary, previous]);
            eprintln!("dream: the supervisor is now {shown} (it took over in {paused} ms)");
            Ok((running, request.binary.clone()))
        }
        Err(why) => {
            eprintln!(
                "dream: the new supervisor {shown} failed its health check: {why}; going back to {}",
                previous.display()
            );
            Record::now(
                &request.id,
                "launcher",
                &shown,
                &request.sha256,
                &format!("rolled back: it failed its health check: {why}"),
            )
            .log(&launcher.computer);
            let running = start(launcher, previous).await.map_err(|again| {
                eprintln!(
                    "dream: the previous supervisor {} does not start either: {again}",
                    previous.display()
                );
                1
            })?;
            Ok((running, previous.to_path_buf()))
        }
    }
}

async fn start(launcher: &Launcher, binary: &Path) -> Result<Running, String> {
    launcher.kept.inheritable()?;
    let mut child = Command::new(binary)
        .args(std::env::args_os().skip(1))
        .env(ENV, std::process::id().to_string())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("it does not start ({e})"))?;
    let mut tail = relay_stderr(&mut child);
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "it has no stdin".to_owned())?;
    let pid = child.id().unwrap_or(0);
    let handed = launcher.kept.describe(pid)?;
    if let Err(e) = stdin.write_all(format!("{handed}\n").as_bytes()).await {
        let why = match tokio::time::timeout(RELAY_WAIT, child.wait()).await {
            Ok(Ok(status)) => format!("it ended ({status}) before it served"),
            _ => format!("it did not take the sockets ({e})"),
        };
        return Err(failed(&mut child, &mut tail, &why).await);
    }
    let deadline = tokio::time::sleep(HEALTH_WAIT);
    tokio::pin!(deadline);
    loop {
        let url = launcher.url.clone();
        let token = launcher.token.clone();
        #[allow(
            clippy::disallowed_methods,
            reason = "the launcher's health check runs no line: one blocking HTTP call to the port"
        )]
        let probe = tokio::task::spawn_blocking(move || crate::client::proves(&url, &token));
        tokio::select! {
            status = child.wait() => {
                let status = status.map_or_else(|e| e.to_string(), |s| s.to_string());
                return Err(failed(&mut child, &mut tail, &format!("it ended ({status}) before it served")).await);
            }
            proved = probe => {
                if matches!(proved, Ok(true)) {
                    break;
                }
            }
            () = &mut deadline => {
                let why = format!("it did not serve on {} within {} s", launcher.url, HEALTH_WAIT.as_secs());
                return Err(failed(&mut child, &mut tail, &why).await);
            }
        }
        tokio::time::sleep(PROBE_EVERY).await;
    }
    stdin
        .write_all(format!("{HEALTHY}\n").as_bytes())
        .await
        .map_err(|e| format!("it went away after its check ({e})"))?;
    Ok(Running {
        child,
        _stdin: stdin,
    })
}

async fn failed(child: &mut Child, tail: &mut Tail, why: &str) -> String {
    let _ = child.kill().await;
    if let Some(relay) = tail.relay.take() {
        let _ = tokio::time::timeout(RELAY_WAIT, relay).await;
    }
    let said = tail
        .lines
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .join(" / ");
    if said.is_empty() {
        why.to_owned()
    } else {
        format!("{why}; it said: {said}")
    }
}

struct Tail {
    lines: Arc<Mutex<Vec<String>>>,
    relay: Option<tokio::task::JoinHandle<()>>,
}

const RELAY_WAIT: Duration = Duration::from_secs(2);

fn relay_stderr(child: &mut Child) -> Tail {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let mut relay = None;
    if let Some(stderr) = child.stderr.take() {
        let kept = lines.clone();
        #[allow(
            clippy::disallowed_methods,
            reason = "the launcher's stderr relay runs no line"
        )]
        let task = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                eprintln!("{line}");
                let mut tail = kept.lock().unwrap_or_else(PoisonError::into_inner);
                tail.push(line);
                let over = tail.len().saturating_sub(TAIL);
                tail.drain(..over);
            }
        });
        relay = Some(task);
    }
    Tail { lines, relay }
}

async fn wait(mut running: Running) -> Option<std::process::ExitStatus> {
    loop {
        tokio::select! {
            status = running.child.wait() => return status.ok(),
            () = crate::stop_signal() => forward_stop(&running.child),
        }
    }
}

#[cfg(unix)]
fn forward_stop(child: &Child) {
    let Some(pid) = child.id().and_then(|pid| libc::pid_t::try_from(pid).ok()) else {
        return;
    };
    // SAFETY: kill(2) takes plain integers and has no memory effects.
    unsafe { libc::kill(pid, libc::SIGTERM) };
}

#[cfg(windows)]
fn forward_stop(_child: &Child) {}
