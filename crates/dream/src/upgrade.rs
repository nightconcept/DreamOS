use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use tokio::sync::watch;

use crate::clock;
use crate::home;
use crate::kernel::Reservation;
use crate::park::Parked;
use crate::session::{self, AgentSlot, Computer};
use crate::swap::{self, Hold, Refused};

const BOUNDARY_WAIT: Duration = Duration::from_secs(10);

const HOW: &str =
    "`just supervisor-release` builds dream, runs the e2e suite on it and writes one next to it";

/// Why the server stops serving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Serving,
    /// Ctrl-C, or the system asked.
    Quit,
    /// A supervisor upgrade parked the sessions: the launcher takes over.
    Upgrade,
}

/// An upgrade the launcher carries out, as the old supervisor asks for it
/// (`supervisor/upgrade.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    /// The kept copy of the new binary.
    pub binary: PathBuf,
    pub sha256: String,
    /// The kept copy of the binary that asked for the upgrade: the one a
    /// failed health check goes back to.
    #[serde(default)]
    pub previous: Option<PathBuf>,
    /// When the sessions were parked (Unix ms): the pause starts then.
    pub parked_at_ms: i64,
}

/// One record of the upgrade log (`supervisor/log.jsonl`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub at_ms: i64,
    /// The upgrade, or empty for a refused one.
    pub id: String,
    /// `admin`, `agent` (the token without the administrator key) or
    /// `launcher`.
    pub by: String,
    pub binary: String,
    pub sha256: String,
    /// `upgrading`, `upgraded`, `rolled back: <why>` or `refused: <why>`.
    pub outcome: String,
    /// For `upgraded`: how long no supervisor served, in ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_ms: Option<u64>,
    /// How many refused calls this record counts: the refusals of a caller
    /// without the administrator key, for the same reason, are one record.
    #[serde(default = "once", skip_serializing_if = "is_once")]
    pub times: u64,
}

fn once() -> u64 {
    1
}

fn is_once(times: &u64) -> bool {
    *times == 1
}

const MAX_SHOWN: usize = 256;

fn shown(text: &str) -> String {
    let mut chars = text.chars().filter(|c| !c.is_control());
    let mut kept: String = chars.by_ref().take(MAX_SHOWN).collect();
    if chars.next().is_some() {
        kept.push('…');
    }
    kept
}

impl Record {
    /// A record of now.
    pub fn now(id: &str, by: &str, binary: &str, sha256: &str, outcome: &str) -> Record {
        Record {
            at_ms: clock::unix_ms(),
            id: id.to_owned(),
            by: by.to_owned(),
            binary: shown(binary),
            sha256: sha256.to_owned(),
            outcome: shown(outcome),
            paused_ms: None,
            times: 1,
        }
    }

    fn merges(&self) -> bool {
        self.by != "admin" && self.by != "launcher" && self.outcome.starts_with("refused: ")
    }

    /// Add it to the computer's upgrade log. A refusal of a caller without
    /// the administrator key replaces the one before it for the same
    /// reason and counts it, so such calls cannot push the administrator's
    /// records out of the log.
    pub fn log(&self, computer: &std::path::Path) {
        let mut record = self.clone();
        home::log_upgrade(computer, |lines| {
            if record.merges() {
                let earlier = lines.iter().rposition(|line| {
                    serde_json::from_str::<Record>(line)
                        .is_ok_and(|r| r.by == record.by && r.outcome == record.outcome)
                });
                if let Some(at) = earlier {
                    let before: Option<Record> = serde_json::from_str(&lines.remove(at)).ok();
                    record.times = before.map_or(1, |r| r.times.saturating_add(1));
                }
            }
            lines.push(serde_json::to_string(&record).unwrap_or_default());
        });
    }
}

/// The supervisor side of upgrades, for one server.
pub struct Upgrades {
    computer: Arc<Computer>,
    stop: watch::Sender<Stop>,
    under_way: tokio::sync::Mutex<()>,
    kept: Mutex<Option<(Reservation, Hold)>>,
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

impl Upgrades {
    /// Upgrades of `computer`'s supervisor, which stop the server through
    /// `stop`.
    pub fn new(computer: Arc<Computer>, stop: watch::Sender<Stop>) -> Upgrades {
        Upgrades {
            computer,
            stop,
            under_way: tokio::sync::Mutex::new(()),
            kept: Mutex::new(None),
        }
    }

    fn refuse(&self, by: &str, binary: &str, sha: &str, why: &str) {
        Record::now("", by, binary, sha, &format!("refused: {why}")).log(self.computer.dir());
    }

    /// `supervisor.upgrade`: upgrade to the dream binary at `binary`, an
    /// absolute path on the host, whose test `receipt` is given. Only for
    /// the administrator. The reply says the upgrade is under way;
    /// `supervisor.status` shows how it ended.
    pub async fn upgrade(
        &self,
        admin: bool,
        binary: &str,
        receipt: Option<Json>,
        agent: &AgentSlot,
    ) -> Result<(String, Json), Refused> {
        if !admin {
            self.refuse("agent", binary, "", swap::NOT_ADMIN);
            return Err(Refused::NotAdmin(swap::NOT_ADMIN.to_owned()));
        }
        let refused = |sha: &str, why: String| {
            self.refuse("admin", binary, sha, &why);
            Refused::Checks(why)
        };
        let Ok(_one) = self.under_way.try_lock() else {
            return Err(refused("", "another upgrade is under way".to_owned()));
        };
        let path = PathBuf::from(binary);
        if !path.is_absolute() {
            return Err(refused(
                "",
                "`binary` must be the absolute path of a dream binary on the host".to_owned(),
            ));
        }
        let dir = self.computer.dir().to_path_buf();
        let staged = session::supervise(move || stage(&dir, &path, receipt.as_ref()))
            .await
            .unwrap_or_else(|| Err((String::new(), "the check stopped".to_owned())));
        let staged = staged.map_err(|(sha, why)| refused(&sha, why))?;
        let parked = self.park(agent, &staged).await;
        parked.map_err(|why| refused(&staged.sha256, why))
    }

    async fn park(&self, agent: &AgentSlot, staged: &Staged) -> Result<(String, Json), String> {
        let (binary, sha) = (staged.binary.as_path(), staged.sha256.as_str());
        let computer = &self.computer;
        let hold = computer.swaps().hold().ok_or_else(|| {
            "a kernel or shell swap is under way; upgrade when it ends".to_owned()
        })?;
        let parking = computer.parking();
        let mut sessions = match parking.collect(BOUNDARY_WAIT).await {
            Ok(sessions) => sessions,
            Err(why) => {
                parking.resume();
                return Err(why);
            }
        };
        let (mut held_agent, agent_parked) = match session::park_agent(agent, BOUNDARY_WAIT).await {
            Ok(held) => held,
            Err(why) => {
                parking.resume();
                return Err(why);
            }
        };
        sessions.extend(agent_parked);
        let Some(reserved) = computer.kernel().reserve() else {
            parking.resume();
            return Err("a kernel swap is under way; upgrade when it ends".to_owned());
        };
        let unclaimed = computer.take_unclaimed();
        sessions.extend(unclaimed.iter().cloned());
        let id = format!("{:x}", clock::unix_ms());
        let request = Request {
            id: id.clone(),
            binary: staged.binary.clone(),
            sha256: sha.to_owned(),
            previous: staged.previous.clone(),
            parked_at_ms: clock::unix_ms(),
        };
        let kernel = computer.kernel().clone();
        let dir = computer.dir().to_path_buf();
        let committed = session::supervise(move || {
            let parked = kernel
                .export(&reserved, BOUNDARY_WAIT)
                .map(|handover| Parked {
                    kernel: handover,
                    monotonic_ms: clock::monotonic_ms(),
                    sessions,
                })
                .and_then(|parked| commit(&dir, &parked, &request));
            (reserved, parked)
        })
        .await;
        let Some((reserved, Ok(()))) = committed else {
            computer.keep_unclaimed(unclaimed);
            parking.resume();
            return Err(match committed {
                Some((_, Err(why))) => why,
                _ => "the drain stopped".to_owned(),
            });
        };
        computer.kernel().fence(&reserved);
        computer.release();
        Record::now(
            &id,
            "admin",
            &binary.display().to_string(),
            sha,
            "upgrading",
        )
        .log(computer.dir());
        parking.gone();
        drop(held_agent.take());
        drop(held_agent);
        *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = Some((reserved, hold));
        self.stop.send_replace(Stop::Upgrade);
        let text = format!(
            "Upgrading the supervisor to {} ({}): the sessions are parked, and Dream comes back in a moment. `supervisor.status` (or `dream upgrade`) shows how it ended.",
            binary.display(),
            short(sha)
        );
        Ok((
            text,
            json!({ "id": id, "binary": binary.display().to_string(), "sha256": sha }),
        ))
    }

    /// `supervisor.status`: this supervisor, and the upgrade log.
    pub fn status(&self) -> (String, Json) {
        status(self.computer.dir())
    }
}

/// How the upgrade `id` of the computer in `dir` ended, once it did:
/// `upgraded` or `rolled back`.
pub fn outcome(dir: &std::path::Path, id: &str) -> Option<Record> {
    home::upgrade_log(dir)
        .iter()
        .rev()
        .filter_map(|line| serde_json::from_str::<Record>(line).ok())
        .find(|record| record.id == id && record.by == "launcher")
}

/// What `supervisor.status` shows for the computer in `dir`.
pub fn status(dir: &std::path::Path) -> (String, Json) {
    let binary = home::current_binary()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let log: Vec<Record> = home::upgrade_log(dir)
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let mut text = format!(
        "supervisor: dream {} (process {}), {binary}",
        env!("DREAM_BUILD_VERSION"),
        std::process::id()
    );
    for record in &log {
        let who = if record.id.is_empty() {
            "upgrade".to_owned()
        } else {
            format!("upgrade {}", record.id)
        };
        let paused = record
            .paused_ms
            .map_or_else(String::new, |ms| format!(" after a pause of {ms} ms"));
        let times = if record.times > 1 {
            format!(" ({} times)", record.times)
        } else {
            String::new()
        };
        text.push_str(&format!(
            "\n{who} by {}: {}{paused}{times} ({})",
            record.by,
            record.outcome,
            if record.sha256.is_empty() {
                record.binary.as_str()
            } else {
                short(&record.sha256)
            }
        ));
    }
    let value = json!({
        "version": env!("DREAM_BUILD_VERSION"),
        "pid": std::process::id(),
        "binary": binary,
        "log": log,
    });
    (text, value)
}

struct Staged {
    binary: PathBuf,
    sha256: String,
    previous: Option<PathBuf>,
}

fn stage(
    dir: &std::path::Path,
    path: &std::path::Path,
    receipt: Option<&Json>,
) -> Result<Staged, (String, String)> {
    let bytes = home::read_binary(path).map_err(|why| (String::new(), why))?;
    let sha = swap::sha256(&bytes);
    swap::check_bound_receipt(receipt, "supervisor", &sha, HOW)
        .map_err(|why| (sha.clone(), why))?;
    let binary = home::stage_binary(dir, &sha, &bytes, path).map_err(|why| (sha.clone(), why))?;
    drop(bytes);
    let previous = keep_running(dir).map_err(|why| {
        (
            sha.clone(),
            format!("cannot keep a copy of the running supervisor to go back to: {why}"),
        )
    })?;
    Ok(Staged {
        binary,
        sha256: sha,
        previous: Some(previous),
    })
}

fn keep_running(dir: &std::path::Path) -> Result<PathBuf, String> {
    if let Some(kept) = home::running_kept_binary(dir) {
        return Ok(kept);
    }
    let running = home::running_binary()?;
    let bytes = home::read_binary(&running)?;
    home::stage_binary(dir, &swap::sha256(&bytes), &bytes, &running)
}

fn commit(dir: &std::path::Path, parked: &Parked, request: &Request) -> Result<(), String> {
    let data = serde_json::to_string(parked)
        .map_err(|e| format!("cannot write the parked sessions: {e}"))?;
    crate::store::journal(dir)?
        .park(&data)
        .map_err(|e| format!("cannot commit the parked sessions: {e}"))?;
    let written = serde_json::to_string(request)
        .map_err(|e| format!("cannot write the upgrade request: {e}"))
        .and_then(|request| home::write_upgrade(dir, &request));
    if written.is_err()
        && let Ok(mut journal) = crate::store::journal(dir)
    {
        let _ = journal.unpark();
    }
    written
}
