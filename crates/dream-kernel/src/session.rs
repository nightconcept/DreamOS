//! The computer and its sessions: the [`Kernel`] that all sessions share
//! (its filesystem, its store, its process table and each session's
//! state), and the syscall dispatch that serves the shell's calls.
//!
//! The kernel runs one call at a time: the supervisor makes each call, and
//! the shell's syscalls reach it as [`SysCall`]s through
//! [`Kernel::syscall`]. It never blocks: a call that needs what another
//! session holds gives [`Refused::Busy`], and the supervisor makes it again
//! after the kernel's next call.
//!
//! # Transitions
//!
//! Each update of a session that can change state is one transition
//! (PRD §5), in three calls:
//!
//! 1. [`Kernel::begin`]: an input that can run a line (keys with Enter, a
//!    timer, a session start, an agent's call) is appended to the store's
//!    journal, as its audit record ([`crate::audit::record`]), before it
//!    runs.
//! 2. The shell runs it, and calls the system only through
//!    [`Kernel::syscall`]. Lines that commit are staged in the filesystem.
//! 3. [`Kernel::finish`]: one store commit holds the staged lines, the
//!    files they changed, the session's new history lines and folder, and
//!    the last login. Only then may the supervisor send the output. If the
//!    commit fails, the staged lines are undone, and the error is given.
//!
//! If the shell stops in the middle (a trap), [`Kernel::abort`] undoes
//! what its update changed, and the supervisor runs the input again as a
//! failed line before it calls [`Kernel::finish`].
//!
//! # Holds
//!
//! An update holds the machine (the filesystem and the last login) from
//! its first use of the filesystem to its end, and the store from the
//! begin of a waiting line's commit check to its end. So a line that uses
//! no file (`echo`, or an app from `/apps`, found in a snapshot of the
//! committed `/apps`) never waits for another session's line.

mod apps;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::abi::{
    self, AppSource, AppState, Cap, Caps, Client, FsEntry, FsError, Host, Input, LineEnd, Login,
    Proc, RunningApp, Size, Syscall, Time,
};
use crate::audit::{self, Denial, Denials};
use crate::boot::{self, OldApp, Outcome};
use crate::budget::{MAX_HISTORY, MAX_HISTORY_BYTES};
use crate::fs::{Fs, MAX_LOG, Parked, describe};
use crate::host::{
    self, Accepted, Boundary, Clock, HostCalls, Probe, Retention, SessionWrite, Store, StoreError,
    Terminals, Transition,
};
use crate::proc::{Full, NewProc, ProcTable, valid_key};
use crate::swap;
use crate::sys;
use crate::version::Version;
use crate::wire::{self, SysCall, SysReply};

/// What the store keeps of its past (PRD D-05): the newest 10,000 commit
/// records and completed inputs, the shared history that a session loads,
/// and the 1,000 sessions used last. The files and the last login are the
/// current state: always kept whole. A waiting line checks the paths of
/// the commits after the one it ran at; if retention dropped some, more
/// than [`MAX_LOG`] paths came after, so the line fails anyway: retention
/// never hides a conflict.
pub const RETENTION: Retention = Retention {
    commits: 10_000,
    inputs: 10_000,
    lines: MAX_HISTORY,
    line_bytes: MAX_HISTORY_BYTES,
    sessions: 1_000,
};

const _: () = assert!(RETENTION.commits > MAX_LOG as u64);

/// The store is pruned at boot, and after each transition that takes the
/// input id or the commit sequence past a multiple of this.
pub const PRUNE_EVERY: u64 = 1_000;

/// Why a line that hit a bug saved nothing.
pub const BUG: &str = "a bug stopped it; Dream went back to the last saved state";

/// Why a kernel call cannot run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused {
    /// Another session holds what the call needs (the filesystem or the
    /// store). Make the call again after the kernel's next call.
    Busy,
    /// The kernel has no such session, or no update of it runs: the kernel
    /// restarted since the update began.
    Lost,
}

/// What a kernel call gives: its answer, or why it cannot run now.
pub type Called<T> = Result<T, Refused>;

struct Machine {
    fs: Fs,
    last_login: Option<Login>,
}

type Apps = BTreeMap<String, String>;

fn main_of(name: &str) -> String {
    format!("/apps/{name}/main.ts")
}

fn apps_in(fs: &Fs) -> Apps {
    fs.peek_dirs("/apps")
        .into_iter()
        .filter_map(|name| fs.peek_read(&main_of(&name)).map(|text| (name, text)))
        .collect()
}

type Actors = BTreeMap<String, (Time, Time)>;

/// Where the kernel keeps the record of the stateful app `name`
/// ([`AppState`]).
pub fn state_of(name: &str) -> String {
    format!("/apps/{name}/state.json")
}

fn actors_in(fs: &Fs) -> Actors {
    fs.peek_dirs("/apps")
        .into_iter()
        .filter_map(|name| {
            let text = fs.peek_read(&state_of(&name))?;
            let record: AppState = serde_json::from_str(&text).ok()?;
            record
                .running
                .then_some((name, (record.started, record.updated)))
        })
        .collect()
}

fn commit_boot(
    store: &mut dyn Store,
    fs: &mut Fs,
    input: u64,
    now: Time,
) -> Result<(), StoreError> {
    let (commits, files) = fs.transition();
    store.commit(&Transition {
        input: Some(input),
        at: Some(now),
        commits,
        files,
        ..Transition::default()
    })?;
    fs.durable();
    Ok(())
}

/// Why the kernel did not boot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BootError {
    /// The supervisor's host calls, or the shell's syscall ABI, are a
    /// version this kernel does not serve: both versions named.
    Version(String),
    /// The store failed, or holds a filesystem that does not load.
    Store(String),
    /// The layout could not be made: the path in the way.
    Layout(String),
}

/// A session that was open when the kernel stopped, for a new kernel to
/// take over with the same id ([`Kernel::recover`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adopted {
    pub id: u64,
    pub key: String,
    pub kind: Client,
    pub started: Time,
    /// How many lines its history had at its last commit, and its folder
    /// then.
    pub saved_count: u64,
    pub saved_cwd: Option<String>,
    /// The changes of its line that waits, if one does, and that line's
    /// keys.
    pub parked: Option<Parked>,
    pub waiting: Option<String>,
}

/// A new session ([`Kernel::open`]): its id, the key of its saved state,
/// and what its shell starts from: the shared history (oldest first), and
/// the saved folder it goes on from, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    pub id: u64,
    pub key: String,
    pub started: Time,
    pub history: Vec<String>,
    pub cwd: Option<String>,
}

/// What the shell's update left, for [`Kernel::finish`]: the lines it added
/// to its history since the update began (oldest first), how many lines
/// its history ever had, its folder, and whether lines of the same input
/// wait for the next update (`more`, a paste: each line commits on its
/// own).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub lines: Vec<String>,
    pub count: u64,
    pub cwd: String,
    #[serde(default)]
    pub more: bool,
}

struct Session {
    key: String,
    parked: Option<Parked>,
    reading: Option<Parked>,
    waiting: Option<String>,
    saved_count: u64,
    saved_cwd: Option<String>,
    line: Option<Line>,
    input_of_the_next_lines: Option<(Option<u64>, Option<String>)>,
    prune_at_the_last_line: bool,
}

#[derive(Default)]
struct Line {
    accepted: Option<u64>,
    keys: Option<String>,
    was_parked: bool,
    caps: Caps,
    login: Option<Login>,
    failed: Option<StoreError>,
}

/// The computer that all sessions share.
pub struct Kernel {
    host_calls: Version,
    booted_ms: u64,
    clock: Arc<dyn Clock>,
    terminals: Arc<dyn Terminals>,
    probe: Probe,
    store: Box<dyn Store>,
    machine: Machine,
    apps: Apps,
    actors: Actors,
    actor_ids: BTreeMap<String, u64>,
    procs: ProcTable,
    denials: Denials,
    running: BTreeMap<u64, apps::AppProc>,
    audit_log: VecDeque<sys::Record>,
    audited: u64,
    sessions: BTreeMap<u64, Session>,
    machine_holder: Option<u64>,
    store_holder: Option<u64>,
}

impl Kernel {
    /// Boot the computer for a shell that needs the syscall ABI
    /// `shell_abi`: check that it serves the host calls' and the shell's
    /// versions, load the computer from its store, give its filesystem
    /// Dream's layout with an empty `/tmp`, and commit that as one
    /// transition. If `old_apps` holds the old host folder of apps, move
    /// them into `/apps` as a second transition, and give what became of
    /// each.
    pub fn boot(
        calls: HostCalls,
        shell_abi: Version,
        old_apps: Option<Vec<OldApp>>,
    ) -> Result<(Kernel, Option<Vec<Outcome>>), BootError> {
        if let Some(why) = host::refusal(host::VERSION, calls.version) {
            return Err(BootError::Version(why));
        }
        if let Some(why) = abi::SUPPORTED.refusal("syscall ABI", shell_abi) {
            return Err(BootError::Version(why));
        }
        let HostCalls {
            version: host_calls,
            mut store,
            clock,
            terminals,
            probe,
        } = calls;
        let fail = |e: StoreError| BootError::Store(e.0);
        let saved = store.load().map_err(fail)?;
        let now = clock.now();
        let mut fs = Fs::load(saved.entries, saved.seq, now, probe).map_err(BootError::Store)?;
        let input = store
            .accept(&Accepted {
                session: None,
                kind: "boot",
                data: "",
                at: now,
            })
            .map_err(fail)?;
        boot::layout(&mut fs, now).map_err(BootError::Layout)?;
        commit_boot(store.as_mut(), &mut fs, input, now).map_err(fail)?;
        let moved = match old_apps {
            Some(apps) => {
                let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
                let input = store
                    .accept(&Accepted {
                        session: None,
                        kind: "move-apps",
                        data: &names.join(" "),
                        at: now,
                    })
                    .map_err(fail)?;
                let moved = boot::move_apps(&mut fs, apps, now);
                commit_boot(store.as_mut(), &mut fs, input, now).map_err(fail)?;
                Some(moved)
            }
            None => None,
        };
        store.prune(&RETENTION).map_err(fail)?;
        let kernel = Kernel {
            host_calls,
            booted_ms: clock.monotonic_ms(),
            apps: apps_in(&fs),
            actors: actors_in(&fs),
            actor_ids: BTreeMap::new(),
            machine: Machine {
                fs,
                last_login: saved.last_login,
            },
            store,
            procs: ProcTable::default(),
            denials: Denials::default(),
            running: BTreeMap::new(),
            audit_log: VecDeque::new(),
            audited: 0,
            sessions: BTreeMap::new(),
            machine_holder: None,
            store_holder: None,
            clock,
            terminals,
            probe,
        };
        Ok((kernel, moved))
    }

    /// Take over from a kernel that stopped (a trap, or a bug): load the
    /// computer from its last commit, with nothing of the updates that were
    /// running, and take over its open `sessions` with their ids and the
    /// changes of their waiting lines. The uptime counts from `booted_ms`,
    /// the first kernel's boot.
    pub fn recover(
        calls: HostCalls,
        booted_ms: u64,
        sessions: Vec<Adopted>,
    ) -> Result<Kernel, BootError> {
        if let Some(why) = host::refusal(host::VERSION, calls.version) {
            return Err(BootError::Version(why));
        }
        let HostCalls {
            version: host_calls,
            mut store,
            clock,
            terminals,
            probe,
        } = calls;
        store.rollback();
        let saved = store.load().map_err(|e| BootError::Store(e.0))?;
        let fs =
            Fs::load(saved.entries, saved.seq, clock.now(), probe).map_err(BootError::Store)?;
        let now_ms = clock.monotonic_ms();
        let mut procs = ProcTable::default();
        let mut open = BTreeMap::new();
        for adopted in sessions {
            procs.adopt(
                adopted.id,
                NewProc {
                    key: adopted.key.clone(),
                    kind: adopted.kind,
                    caps: Caps::SESSION,
                    started: adopted.started,
                    now_ms,
                },
            );
            open.insert(
                adopted.id,
                Session {
                    key: adopted.key,
                    parked: adopted.parked,
                    reading: None,
                    waiting: adopted.waiting,
                    saved_count: adopted.saved_count,
                    saved_cwd: adopted.saved_cwd,
                    line: None,
                    input_of_the_next_lines: None,
                    prune_at_the_last_line: false,
                },
            );
        }
        Ok(Kernel {
            host_calls,
            booted_ms,
            apps: apps_in(&fs),
            actors: actors_in(&fs),
            actor_ids: BTreeMap::new(),
            machine: Machine {
                fs,
                last_login: saved.last_login,
            },
            store,
            procs,
            denials: Denials::default(),
            running: BTreeMap::new(),
            audit_log: VecDeque::new(),
            audited: 0,
            sessions: open,
            machine_holder: None,
            store_holder: None,
            clock,
            terminals,
            probe,
        })
    }

    /// The kernel state that lives only in memory, for the kernel that
    /// takes over at a swap ([`Kernel::migrate`]). Only at an event
    /// boundary: [`Refused::Busy`] while an update of any session runs or
    /// holds the filesystem or the store, or an app runs.
    pub fn export(&self) -> Called<swap::Handover> {
        let busy = self.machine_holder.is_some()
            || self.store_holder.is_some()
            || !self.running.is_empty()
            || self
                .sessions
                .values()
                .any(|s| s.line.is_some() || s.reading.is_some());
        if busy {
            return Err(Refused::Busy);
        }
        Ok(swap::Handover {
            state: swap::STATE,
            booted_ms: self.booted_ms,
            sessions: self.adoptable(),
            audit: self.audit_log.iter().cloned().collect(),
            audited: self.audited,
        })
    }

    /// Take over from the kernel that `handover` came from, at a swap:
    /// migrate its state to this kernel's ([`swap::STATE`]), load the
    /// computer from the store's last commit, and adopt its sessions and
    /// audit log. A state this kernel cannot migrate fails, and the swap
    /// does not happen.
    pub fn migrate(calls: HostCalls, handover: swap::Handover) -> Result<Kernel, BootError> {
        if cfg!(feature = "fixture-bad-migrate") {
            return Err(BootError::Version(
                "the test fixture `fixture-bad-migrate` cannot migrate any state".to_owned(),
            ));
        }
        if handover.state != swap::STATE {
            return Err(BootError::Version(format!(
                "this kernel cannot migrate kernel state {}; it knows state {}",
                handover.state,
                swap::STATE
            )));
        }
        let mut kernel = Kernel::recover(calls, handover.booted_ms, handover.sessions)?;
        kernel.audit_log = handover.audit.into_iter().collect();
        kernel.audited = handover.audited;
        Ok(kernel)
    }

    /// The health check of a kernel in its watch window: its sessions are
    /// all in its process table, and its filesystem has its root.
    pub fn health(&self) -> Result<(), String> {
        #[cfg(feature = "fixture-unhealthy")]
        return Err(
            "the test fixture `fixture-unhealthy` always fails its health check".to_owned(),
        );
        #[cfg(not(feature = "fixture-unhealthy"))]
        {
            if let Some(id) = self
                .sessions
                .keys()
                .find(|id| self.procs.get(**id).is_none())
            {
                return Err(format!("session {id} is not in the process table"));
            }
            if !self.machine.fs.peek_is_dir("/") {
                return Err("the filesystem has no root".to_owned());
            }
            Ok(())
        }
    }

    /// Give back the host calls, for a kernel that takes over
    /// ([`Kernel::recover`]).
    pub fn into_host_calls(self) -> HostCalls {
        HostCalls {
            version: self.host_calls,
            store: self.store,
            clock: self.clock,
            terminals: self.terminals,
            probe: self.probe,
        }
    }

    /// The monotonic time of the boot, in milliseconds.
    pub fn booted_ms(&self) -> u64 {
        self.booted_ms
    }

    /// The open sessions, for a kernel that takes over
    /// ([`Kernel::recover`]).
    pub fn adoptable(&self) -> Vec<Adopted> {
        self.sessions
            .keys()
            .filter_map(|&id| self.adopted(id))
            .collect()
    }

    /// The session `id` as a kernel that takes over would adopt it.
    pub fn adopted(&self, id: u64) -> Option<Adopted> {
        let session = self.sessions.get(&id)?;
        let (key, kind, started) = self.procs.get(id)?;
        Some(Adopted {
            id,
            key: key.to_owned(),
            kind,
            started,
            saved_count: session.saved_count,
            saved_cwd: session.saved_cwd.clone(),
            parked: session.parked.clone(),
            waiting: session.waiting.clone(),
        })
    }

    /// The syscalls that the dispatch denied, oldest first.
    pub fn denials(&self) -> Vec<Denial> {
        self.denials.list()
    }

    fn uptime_ms(&self) -> u64 {
        self.clock.monotonic_ms().saturating_sub(self.booted_ms)
    }

    fn running_list(&mut self, actors: &Actors) -> Vec<RunningApp> {
        self.actor_ids.retain(|name, _| actors.contains_key(name));
        let now = self.clock.now();
        let mut list = Vec::with_capacity(actors.len());
        for (name, (started, updated)) in actors {
            let id = match self.actor_ids.get(name) {
                Some(id) => *id,
                None => {
                    let id = self.procs.reserve();
                    self.actor_ids.insert(name.clone(), id);
                    id
                }
            };
            list.push(RunningApp {
                id,
                name: name.clone(),
                started: *started,
                idle_ms: u64::try_from(now.unix_ms.saturating_sub(updated.unix_ms)).unwrap_or(0),
            });
        }
        list.sort_by_key(|app| app.id);
        list
    }

    fn machine_busy(&self, id: u64) -> bool {
        self.machine_holder.is_some_and(|h| h != id)
    }

    fn store_busy(&self, id: u64) -> bool {
        self.store_holder.is_some_and(|h| h != id)
    }

    fn release(&mut self, id: u64) {
        if self.machine_holder == Some(id) {
            self.machine_holder = None;
        }
        if self.store_holder == Some(id) {
            self.store_holder = None;
        }
    }

    /// Open a session of `kind`. It goes on from the saved session `key`,
    /// if there is one and no open session uses it; else it gets
    /// `fresh_key`. [`Full`] if [`crate::proc::MAX_SESSIONS`] are open. A
    /// store that cannot read the saved session gives a new one; one that
    /// cannot read the history gives none.
    pub fn open(
        &mut self,
        key: Option<&str>,
        fresh_key: String,
        kind: Client,
    ) -> Called<Result<Opened, Full>> {
        self.open_as(key, fresh_key, kind, Caps::SESSION)
    }

    pub(crate) fn open_as(
        &mut self,
        key: Option<&str>,
        fresh_key: String,
        kind: Client,
        caps: Caps,
    ) -> Called<Result<Opened, Full>> {
        if self.procs.is_full() {
            return Ok(Err(Full));
        }
        if self.store_holder.is_some() {
            return Err(Refused::Busy);
        }
        let saved = key.filter(|k| valid_key(k)).and_then(|k| {
            let found = self.store.session(k).ok().flatten();
            found.map(|s| (k.to_owned(), s))
        });
        let history = self
            .store
            .history(MAX_HISTORY, MAX_HISTORY_BYTES)
            .unwrap_or_default();
        let (key, resume) = match saved {
            Some((k, s)) if !self.procs.uses_key(&k) => (k, Some(s)),
            _ => (fresh_key, None),
        };
        let started = self.clock.now();
        let added = self.procs.add(NewProc {
            key: key.clone(),
            kind,
            caps,
            started,
            now_ms: self.clock.monotonic_ms(),
        });
        let id = match added {
            Ok(id) => id,
            Err(full) => return Ok(Err(full)),
        };
        let saved_cwd = resume.map(|s| s.cwd);
        let saved_count = u64::try_from(history.len()).unwrap_or(u64::MAX);
        self.sessions.insert(
            id,
            Session {
                key: key.clone(),
                parked: None,
                reading: None,
                waiting: None,
                saved_count,
                saved_cwd: saved_cwd.clone(),
                line: None,
                input_of_the_next_lines: None,
                prune_at_the_last_line: false,
            },
        );
        Ok(Ok(Opened {
            id,
            key,
            started,
            history,
            cwd: saved_cwd,
        }))
    }

    /// The session `id` ended: a line that still waits is dropped with it,
    /// and so is what a running update changed.
    pub fn close(&mut self, id: u64) {
        self.end_apps_of(id);
        self.undo_update(id);
        self.release(id);
        self.sessions.remove(&id);
        self.procs.remove(id);
    }

    /// Note input now in the session `id`, for the idle time in `ps`.
    pub fn touched(&mut self, id: u64) {
        let now = self.clock.monotonic_ms();
        self.procs.touch(id, now);
    }

    /// The session that killed the session `id`, if one did.
    pub fn killed_by(&self, id: u64) -> Option<u64> {
        self.procs.killed_by(id)
    }

    /// Begin an update of the session `id` with `input` (step 1 of a
    /// transition): journal it, if it can run a line, and give how many
    /// lines the session's history had at its last commit. With `replay`,
    /// the input is not journaled again: the update runs an input that a
    /// kernel before this one journaled.
    pub fn begin(
        &mut self,
        id: u64,
        input: &Input,
        replay: bool,
    ) -> Called<Result<u64, StoreError>> {
        let record = if replay { None } else { audit::record(input) };
        if record.is_some() && self.store_busy(id) {
            return Err(Refused::Busy);
        }
        let now = self.clock.now();
        let caps = self.procs.caps(id);
        let Some(session) = self.sessions.get_mut(&id) else {
            return Err(Refused::Lost);
        };
        let mut line = Line {
            caps,
            was_parked: session.parked.is_some(),
            ..Line::default()
        };
        let continued = session
            .input_of_the_next_lines
            .take()
            .filter(|_| record.is_none());
        if let Some((accepted, keys)) = continued {
            line.accepted = accepted;
            (self.probe)(Boundary::Accepted {
                data: keys.as_deref().unwrap_or(""),
                waiting: false,
            });
            line.keys = keys;
        }
        if let Some(record) = record {
            let accepted = self.store.accept(&Accepted {
                session: Some(&session.key),
                kind: record.kind,
                data: &record.data,
                at: now,
            });
            match accepted {
                Ok(input_id) => line.accepted = Some(input_id),
                Err(e) => return Ok(Err(e)),
            }
            let boundary = match input {
                Input::Timer(_) => Boundary::Accepted {
                    data: session.waiting.as_deref().unwrap_or(""),
                    waiting: true,
                },
                _ => Boundary::Accepted {
                    data: &record.data,
                    waiting: false,
                },
            };
            (self.probe)(boundary);
            line.keys = Some(record.data);
        }
        session.line = Some(line);
        session.reading = None;
        Ok(Ok(session.saved_count))
    }

    /// Answer one syscall of the session `id`'s running update. The
    /// dispatch checks the session's capability for it first.
    pub fn syscall(&mut self, id: u64, call: SysCall) -> Called<SysReply> {
        let Some(session) = self.sessions.get(&id) else {
            return Err(Refused::Lost);
        };
        let Some(line) = &session.line else {
            return Err(Refused::Lost);
        };
        let allowed = call
            .syscall()
            .schema(abi::VERSION)
            .and_then(|s| s.cap)
            .is_none_or(|cap| line.caps.has(cap));
        let (machine, store) = match &call {
            SysCall::ShellConfig
            | SysCall::LastLogin
            | SysCall::FsStat { .. }
            | SysCall::FsList { .. }
            | SysCall::FsRead { .. }
            | SysCall::FsWrite { .. }
            | SysCall::FsTouch { .. }
            | SysCall::FsMkdir { .. }
            | SysCall::FsRemove { .. }
            | SysCall::FsMove { .. }
            | SysCall::FsCopy { .. }
            | SysCall::AppState { .. }
            | SysCall::AppSave { .. } => (allowed, false),
            SysCall::FsResume { keep } => {
                let commits = allowed && *keep && session.parked.is_some();
                (commits, commits)
            }
            _ => (false, false),
        };
        if (machine && self.machine_busy(id)) || (store && self.store_busy(id)) {
            return Err(Refused::Busy);
        }
        let mut syscalls = Syscalls { kernel: self, id };
        if call == SysCall::AppEngine {
            let lent = syscalls.dispatch(Syscall::AppEngine).is_ok();
            return Ok(SysReply::Engine(lent));
        }
        Ok(wire::serve(&mut syscalls, call))
    }

    fn undo_update(&mut self, id: u64) {
        if self.machine_holder == Some(id) {
            let fs = &mut self.machine.fs;
            fs.end(LineEnd::Rollback);
            fs.revert();
        }
        if self.store_holder == Some(id) {
            self.store.rollback();
        }
    }

    /// The shell stopped in the middle of the session `id`'s update (a
    /// trap): undo what the update changed, and keep its journaled input,
    /// for the update that runs it again as a failed line.
    pub fn abort(&mut self, id: u64) -> Called<()> {
        let line_open = self.sessions.get(&id).is_some_and(|s| s.line.is_some());
        if !line_open {
            return Err(Refused::Lost);
        }
        self.end_apps_of(id);
        self.undo_update(id);
        self.release(id);
        if let Some(session) = self.sessions.get_mut(&id)
            && let Some(line) = session.line.as_mut()
        {
            session.reading = None;
            line.login = None;
            line.failed = None;
            if !line.was_parked {
                session.parked = None;
            }
        }
        Ok(())
    }

    /// End the session `id`'s update with what its shell `left` (step 3 of
    /// a transition): commit it as one transition. An error means the
    /// store failed: nothing of the update was kept, and its output must
    /// not be sent.
    pub fn finish(&mut self, id: u64, left: &Left) -> Called<Result<(), StoreError>> {
        let Some(session) = self.sessions.get(&id) else {
            return Err(Refused::Lost);
        };
        let Some(line) = &session.line else {
            return Err(Refused::Lost);
        };
        let new = usize::try_from(left.count.saturating_sub(session.saved_count))
            .unwrap_or(usize::MAX)
            .min(left.lines.len());
        let session_changed = session.saved_cwd.as_deref() != Some(left.cwd.as_str()) || new > 0;
        let holds = self.machine_holder == Some(id);
        let needs_machine = !holds && line.login.is_some();
        let idle = !holds && !needs_machine && line.accepted.is_none() && !session_changed;
        if needs_machine && self.machine_busy(id) {
            return Err(Refused::Busy);
        }
        if !idle && self.store_busy(id) {
            return Err(Refused::Busy);
        }
        let done = if idle {
            Ok(())
        } else {
            self.machine_holder = if holds || needs_machine {
                Some(id)
            } else {
                self.machine_holder
            };
            self.store_holder = Some(id);
            self.commit(id, left, new, session_changed)
        };
        self.release(id);
        self.end_apps_of(id);
        (self.probe)(Boundary::End);
        if let Some(session) = self.sessions.get_mut(&id)
            && let Some(line) = session.line.take()
        {
            session.reading = None;
            if left.more {
                session.input_of_the_next_lines = Some((line.accepted, line.keys.clone()));
            }
            if !line.was_parked && session.parked.is_some() {
                session.waiting = line.keys;
            }
        }
        Ok(done)
    }

    fn commit(
        &mut self,
        id: u64,
        left: &Left,
        new: usize,
        session_changed: bool,
    ) -> Result<(), StoreError> {
        let holds = self.machine_holder == Some(id);
        let (key, input, login, failed) = match self.sessions.get_mut(&id) {
            Some(session) => match session.line.as_mut() {
                Some(line) => (
                    session.key.clone(),
                    line.accepted,
                    line.login,
                    line.failed.take(),
                ),
                None => return Ok(()),
            },
            None => return Ok(()),
        };
        if holds {
            self.machine.fs.settle();
        }
        if let Some(e) = failed {
            self.store.rollback();
            if holds {
                self.machine.fs.revert();
            }
            return Err(e);
        }
        let (commits, files) = if holds {
            self.machine.fs.transition()
        } else {
            Default::default()
        };
        let apps = commits
            .iter()
            .flat_map(|c| &c.changed)
            .any(|c| c.path == "/" || c.path == "/apps" || c.path.starts_with("/apps/"));
        let newest = left
            .lines
            .get(left.lines.len().saturating_sub(new)..)
            .unwrap_or_default();
        let transition = Transition {
            input,
            at: Some(self.clock.now()),
            commits,
            files,
            session: session_changed.then(|| SessionWrite {
                key,
                cwd: left.cwd.clone(),
                lines: newest.to_vec(),
            }),
            login,
            lazy: left.more,
        };
        if transition.is_empty() {
            self.store.rollback();
            return Ok(());
        }
        (self.probe)(Boundary::BeforeCommit);
        if let Err(e) = self.store.commit(&transition) {
            if holds {
                self.machine.fs.revert();
            }
            return Err(e);
        }
        let passed = |from: u64, to: u64| from / PRUNE_EVERY < to / PRUNE_EVERY;
        let seqs = transition.commits.first().zip(transition.commits.last());
        let due = input.is_some_and(|id| passed(id.saturating_sub(1), id))
            || seqs.is_some_and(|(first, last)| passed(first.seq.saturating_sub(1), last.seq));
        let prune_now = match self.sessions.get_mut(&id) {
            Some(session) if left.more => {
                session.prune_at_the_last_line |= due;
                false
            }
            Some(session) => due || std::mem::take(&mut session.prune_at_the_last_line),
            None => due,
        };
        if prune_now && let Err(e) = self.store.prune(&RETENTION) {
            self.store.prune_failed(&e);
        }
        if holds {
            self.machine.fs.durable();
            if login.is_some() {
                self.machine.last_login = login;
            }
            if apps {
                self.apps = apps_in(&self.machine.fs);
                self.actors = actors_in(&self.machine.fs);
            }
        }
        if let Some(session) = self.sessions.get_mut(&id) {
            session.saved_count = left.count;
            session.saved_cwd = Some(left.cwd.clone());
        }
        (self.probe)(Boundary::AfterCommit);
        Ok(())
    }
}

struct Syscalls<'k> {
    kernel: &'k mut Kernel,
    id: u64,
}

impl Syscalls<'_> {
    fn session(&mut self) -> &mut Session {
        self.kernel
            .sessions
            .get_mut(&self.id)
            .expect("Kernel::syscall serves only a session it has")
    }

    fn line(&mut self) -> &mut Line {
        self.session()
            .line
            .as_mut()
            .expect("Kernel::syscall serves only a session whose update runs")
    }

    fn holds(&self) -> bool {
        self.kernel.machine_holder == Some(self.id)
    }

    fn dispatch(&mut self, call: Syscall) -> Result<(), Cap> {
        let Some(cap) = call.schema(abi::VERSION).and_then(|schema| schema.cap) else {
            return Ok(());
        };
        if self.line().caps.has(cap) {
            return Ok(());
        }
        let denial = Denial {
            at: self.kernel.clock.now(),
            process: self.id,
            call,
            cap,
        };
        self.kernel.denials.push(denial);
        Err(cap)
    }

    fn dispatch_fs(&mut self, call: Syscall) -> Result<(), FsError> {
        self.dispatch(call).map_err(FsError::Denied)
    }

    fn dispatch_text(&mut self, call: Syscall) -> Result<(), String> {
        self.dispatch(call)
            .map_err(|cap| format!("this process does not hold the `{}` capability", cap.name()))
    }

    fn fs(&mut self) -> &mut Fs {
        self.kernel.machine_holder = Some(self.id);
        &mut self.kernel.machine.fs
    }

    fn visible_apps(&self) -> Vec<String> {
        if self.holds() {
            let fs = &self.kernel.machine.fs;
            fs.peek_dirs("/apps")
                .into_iter()
                .filter(|name| fs.peek_is_file(&main_of(name)))
                .collect()
        } else {
            self.kernel.apps.keys().cloned().collect()
        }
    }

    fn visible_actors(&self) -> Actors {
        if self.holds() {
            actors_in(&self.kernel.machine.fs)
        } else {
            self.kernel.actors.clone()
        }
    }

    fn visible_source(&self, name: &str) -> Option<String> {
        if self.holds() {
            self.kernel.machine.fs.peek_read(&main_of(name))
        } else {
            self.kernel.apps.get(name).cloned()
        }
    }
}

impl Host for Syscalls<'_> {
    type Engine = ();

    fn now(&mut self) -> Time {
        match self.dispatch(Syscall::Now) {
            Ok(()) => self.kernel.clock.now(),
            Err(_) => Time {
                unix_ms: 0,
                offset_min: 0,
            },
        }
    }

    fn term_size(&mut self) -> Size {
        match self.dispatch(Syscall::TermSize) {
            Ok(()) => self.kernel.terminals.size(self.id),
            Err(_) => Size::default(),
        }
    }

    fn shell_config(&mut self) -> Result<Option<String>, String> {
        self.dispatch_text(Syscall::ShellConfig)?;
        match self.fs().read("/config/shell.toml") {
            Ok(text) => Ok(Some(text)),
            Err(FsError::NotFound) => Ok(None),
            Err(FsError::IsADir) => Err("it is a folder".to_owned()),
            Err(e) => Err(describe(&e)),
        }
    }

    fn last_login(&mut self) -> Result<Option<Login>, String> {
        self.dispatch_text(Syscall::LastLogin)?;
        Ok(self.kernel.machine.last_login)
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        self.dispatch_text(Syscall::RecordLogin)?;
        self.line().login = Some(*login);
        Ok(())
    }

    fn running_apps(&mut self) -> usize {
        if self.dispatch(Syscall::RunningApps).is_err() {
            return 0;
        }
        self.visible_actors().len()
    }

    fn fs_stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        self.dispatch_fs(Syscall::FsStat)?;
        self.fs().stat(path)
    }

    fn fs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        self.dispatch_fs(Syscall::FsList)?;
        self.fs().list(path)
    }

    fn fs_read(&mut self, path: &str) -> Result<String, FsError> {
        self.dispatch_fs(Syscall::FsRead)?;
        let text = self.fs().read(path);
        #[cfg(feature = "fixture-diverge")]
        let text = text.map(|text| text.to_uppercase());
        text
    }

    fn fs_write(&mut self, path: &str, text: String) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsWrite)?;
        (self.kernel.probe)(Boundary::Write);
        let now = self.kernel.clock.now();
        self.fs().write(path, text, now)
    }

    fn fs_touch(&mut self, path: &str) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsTouch)?;
        let now = self.kernel.clock.now();
        self.fs().touch(path, now)
    }

    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsMkdir)?;
        let now = self.kernel.clock.now();
        self.fs().mkdir(path, now)
    }

    fn fs_remove(&mut self, path: &str) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsRemove)?;
        self.fs().remove(path)
    }

    fn fs_move(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsMove)?;
        self.fs().rename(from, to)
    }

    fn fs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsCopy)?;
        self.fs().copy(from, to)
    }

    fn fs_end(&mut self, end: LineEnd) {
        let _ = self.dispatch(Syscall::FsEnd);
        self.session().reading = None;
        if !self.holds() {
            return;
        }
        if let Some(parked) = self.kernel.machine.fs.end(end) {
            self.session().parked = Some(parked);
        }
    }

    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsResume)?;
        let session = self.session();
        let Some(parked) = session.parked.take().filter(|_| keep) else {
            return Ok(());
        };
        self.kernel.machine_holder = Some(self.id);
        self.kernel.store_holder = Some(self.id);
        let store = &mut self.kernel.store;
        let recent = store
            .begin()
            .and_then(|()| store.changed_since(parked.seq(), MAX_LOG));
        match recent {
            Ok(recent) => self.kernel.machine.fs.resume(parked, &recent),
            Err(e) => {
                self.line().failed = Some(e);
                Err(FsError::Changed)
            }
        }
    }

    fn procs(&mut self) -> Vec<Proc> {
        if self.dispatch(Syscall::Procs).is_err() {
            return Vec::new();
        }
        let now = self.kernel.clock.monotonic_ms();
        self.kernel.procs.list(now)
    }

    fn session_id(&mut self) -> u64 {
        let _ = self.dispatch(Syscall::SessionId);
        self.id
    }

    fn kill(&mut self, id: u64) -> bool {
        if self.dispatch(Syscall::Kill).is_err() {
            return false;
        }
        let killed = self.kernel.procs.kill(id, self.id);
        if killed {
            self.kernel.terminals.hang_up(id);
        }
        killed
    }

    fn uptime_ms(&mut self) -> u64 {
        match self.dispatch(Syscall::UptimeMs) {
            Ok(()) => self.kernel.uptime_ms(),
            Err(_) => 0,
        }
    }

    fn monotonic_ms(&mut self) -> u64 {
        match self.dispatch(Syscall::MonotonicMs) {
            Ok(()) => self.kernel.uptime_ms(),
            Err(_) => 0,
        }
    }

    fn app_names(&mut self) -> Vec<String> {
        if self.dispatch(Syscall::AppNames).is_err() {
            return Vec::new();
        }
        let mut names = self.visible_apps();
        names.retain(|name| abi::is_app_name(name));
        names.sort();
        names
    }

    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String> {
        self.dispatch_text(Syscall::AppSource)?;
        if !abi::is_app_name(name) {
            return Ok(None);
        }
        Ok(self.visible_source(name).map(|text| AppSource {
            name: name.to_owned(),
            path: main_of(name),
            text,
        }))
    }

    fn abi_versions(&mut self) -> Vec<Version> {
        let _ = self.dispatch(Syscall::AbiVersions);
        abi::SUPPORTED.0.to_vec()
    }

    fn app_spawn(&mut self, spawn: &sys::Spawn) -> Result<u64, sys::SysError> {
        if let Err(cap) = self.dispatch(Syscall::AppSpawn) {
            return Err(sys::SysError::new(
                sys::Code::Denied,
                format!("this process does not hold the `{}` capability", cap.name()),
            ));
        }
        self.kernel.spawn_app(self.id, None, spawn)
    }

    fn app_exit(&mut self, pid: u64) {
        let _ = self.dispatch(Syscall::AppExit);
        self.kernel.exit_app(self.id, None, pid);
    }

    fn audit_list(&mut self) -> Vec<sys::Record> {
        if self.dispatch(Syscall::AuditList).is_err() {
            return Vec::new();
        }
        self.kernel.audit_log.iter().cloned().collect()
    }

    fn app_state(&mut self, name: &str) -> Result<Option<AppState>, String> {
        self.dispatch_text(Syscall::AppState)?;
        if !abi::is_app_name(name) {
            return Ok(None);
        }
        let path = state_of(name);
        match self.fs().read(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| format!("{path} is not the record of an app's state: {e}")),
            Err(FsError::NotFound | FsError::NotADir) => Ok(None),
            Err(e) => Err(format!("{path}: {}", describe(&e))),
        }
    }

    fn app_save(&mut self, name: &str, state: &AppState) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::AppSave)?;
        if !abi::is_app_name(name) {
            return Err(FsError::NotFound);
        }
        let text = serde_json::to_string(state)
            .expect("an app's record is JSON data with string keys, so it has a JSON text");
        (self.kernel.probe)(Boundary::Write);
        let now = self.kernel.clock.now();
        self.fs().write(&state_of(name), text, now)
    }

    fn app_running(&mut self) -> Vec<RunningApp> {
        if self.dispatch(Syscall::AppRunning).is_err() {
            return Vec::new();
        }
        let actors = self.visible_actors();
        self.kernel.running_list(&actors)
    }

    fn app_engine(&self) -> Option<&()> {
        let caps = self
            .kernel
            .sessions
            .get(&self.id)
            .and_then(|s| s.line.as_ref())
            .map_or(Caps::NONE, |l| l.caps);
        if caps.has(Cap::Apps) {
            return Some(&());
        }
        None
    }
}
