use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use drsh::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};

/// One session as the old supervisor parked it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ParkedSession {
    /// Its process id, which the new kernel keeps.
    pub id: u64,
    pub key: String,
    pub kind: Client,
    /// Its shell's state: variables, history, folder, the line being
    /// typed, and the line that waits, if one does.
    pub shell: drsh::Handover,
    /// The timer that line waits for, and when it is due (Unix ms).
    pub timer: Option<(u64, i64)>,
    /// Keys that came from its socket and had not run yet.
    pub keys: String,
}

/// What a supervisor upgrade parks in the store, for the new supervisor.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parked {
    /// The kernel's state at the event boundary.
    pub kernel: dream_kernel::swap::Handover,
    /// The old supervisor's monotonic clock then, so uptimes go on.
    pub monotonic_ms: u64,
    pub sessions: Vec<ParkedSession>,
}

/// Where the sessions of a supervisor are in an upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Lines run as usual.
    Serving,
    /// Each session ends its update, reports its state, and waits; it
    /// still takes the keys its socket sends.
    Collecting,
    /// Every session is at its boundary: each one asks its page to hold
    /// its keys, takes the keys sent before the page held, reports its
    /// state again with them, and reads no more.
    Sealing,
    /// The new supervisor takes over: each session closes its socket.
    Gone,
}

#[derive(Default)]
struct Members {
    live: BTreeSet<u64>,
    reports: BTreeMap<u64, Result<ParkedSession, String>>,
}

/// The terminal sessions of one supervisor, as an upgrade parks them.
pub struct Parking {
    phase: watch::Sender<Phase>,
    members: Mutex<Members>,
    changed: Notify,
}

impl Default for Parking {
    fn default() -> Self {
        Parking {
            phase: watch::Sender::new(Phase::Serving),
            members: Mutex::default(),
            changed: Notify::new(),
        }
    }
}

impl Parking {
    fn members(&self) -> std::sync::MutexGuard<'_, Members> {
        self.members.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The phase now.
    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }

    /// The terminal session `id` takes part in upgrades; `None` while an
    /// upgrade is under way, when it must not start.
    pub fn join(self: &Arc<Self>, id: u64) -> Option<Member> {
        let mut members = self.members();
        if self.phase() != Phase::Serving {
            return None;
        }
        members.live.insert(id);
        Some(Member {
            parking: self.clone(),
            id,
            phase: self.phase.subscribe(),
        })
    }

    /// Ask every session to end its update and report its state, then to
    /// seal it with the keys that came meanwhile, and wait at most `within`
    /// for each step, in the order of their ids.
    pub async fn collect(&self, within: Duration) -> Result<Vec<ParkedSession>, String> {
        self.enter(Phase::Collecting);
        self.reported(within).await?;
        self.enter(Phase::Sealing);
        self.reported(within).await
    }

    fn enter(&self, phase: Phase) {
        let mut members = self.members();
        members.reports.clear();
        self.phase.send_replace(phase);
    }

    async fn reported(&self, within: Duration) -> Result<Vec<ParkedSession>, String> {
        let wait = tokio::time::timeout(within, async {
            loop {
                let notified = self.changed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                {
                    let members = self.members();
                    if members
                        .live
                        .iter()
                        .all(|id| members.reports.contains_key(id))
                    {
                        return;
                    }
                }
                notified.await;
            }
        })
        .await;
        let members = self.members();
        if wait.is_err() {
            let late = members
                .live
                .iter()
                .find(|id| !members.reports.contains_key(id))
                .map_or_else(String::new, |id| format!("session {id} "));
            return Err(format!(
                "{late}still ran a line when the wait for an event boundary ended ({} s); nothing changed",
                within.as_secs()
            ));
        }
        members
            .live
            .iter()
            .filter_map(|id| members.reports.get(id).cloned())
            .collect()
    }

    /// The upgrade did not happen: every session goes on.
    pub fn resume(&self) {
        self.members().reports.clear();
        self.phase.send_replace(Phase::Serving);
    }

    /// The new supervisor takes over: every session closes its socket.
    pub fn gone(&self) {
        self.phase.send_replace(Phase::Gone);
    }
}

/// A terminal session's part in upgrades; dropping it leaves.
pub struct Member {
    parking: Arc<Parking>,
    id: u64,
    phase: watch::Receiver<Phase>,
}

impl Member {
    /// The phase now.
    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }

    /// Wait for the phase to change.
    pub async fn changed(&mut self) {
        if self.phase.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    /// Report this session's state, or why it cannot be parked.
    pub fn report(&self, parked: Result<ParkedSession, String>) {
        self.parking.members().reports.insert(self.id, parked);
        self.parking.changed.notify_waiters();
    }
}

impl Drop for Member {
    fn drop(&mut self) {
        {
            let mut members = self.parking.members();
            members.live.remove(&self.id);
            members.reports.remove(&self.id);
        }
        self.parking.changed.notify_waiters();
    }
}
