//! All sessions share one [`Computer`]: its filesystem, its store and its
//! list of processes. Once an update uses the filesystem, its session
//! holds it to the end of the update, so a line that does not wait runs and
//! commits with nothing in between. A line that waits commits when its wait ends, and only if no
//! other commit changed a path it used (see "Concurrency" in `fs.rs`).
//!
//! # Saved sessions
//!
//! Each session has a key, which the server sends as the first message, a
//! binary JSON `{"session":"<key>"}`. The page keeps it for its tab and
//! opens its next socket with `/ws/terminal?session=<key>`, so a tab that
//! reconnects (after a restart, too) gets its history and current folder
//! back. Session variables (`let`) are not saved, as in Nushell. A key that
//! is unknown, or that an open socket already uses (a duplicated tab), gets
//! a new session and a new key.
//!
//! # Locks
//!
//! The computer has two locks, always taken in this order: the machine
//! (the filesystem and the last login), then the store. An update takes
//! the machine only when it first uses the filesystem, and holds it to the
//! end of the update. It takes the store only for a moment to journal its
//! input, and then at its end to commit (or from the begin of a waiting
//! line's check to that commit). So a line that uses no file (`echo`, or
//! an app from `/apps`, found in a snapshot of the committed `/apps`)
//! never waits for another session's line, even one that holds the
//! filesystem through a long app call. Each update runs on a blocking
//! thread (`spawn_blocking`), so a long one holds up no tokio worker, and
//! the session reads its socket meanwhile: Ctrl-C while a line runs raises
//! the session's [`Interrupt`], which stops the line's app call at once.
//! The other messages wait and are handled in order when the update ends.
//!
//! # Panics
//!
//! A panic is a bug, and no input reaches one today. If one happens, the
//! state in memory may hold half of a line, so it is never committed:
//!
//! - A panic inside a line is caught by drsh's per-line guard; the line
//!   fails. If it cut a filesystem change in two (the tree is torn, see
//!   `fs.rs`), the update's end drops the filesystem and loads it again
//!   from the store, and the session ends: nothing of the update is saved
//!   or sent.
//! - A panic that nothing catches ends the session's update thread while it
//!   holds the computer (its mutex is poisoned). The next lock of the
//!   computer, right away, rolls back the store's transaction and loads the
//!   filesystem and the last login again from the store.
//!
//! Either way the computer goes on from its last commit, and the session
//! that hit the bug ends with a message. `DREAM_FAULT=panic-in-change:<text>`
//! and `panic-in-commit:<text>` (debug builds, see `fault.rs`) test both.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use drsh::theme::Role;
use drsh::{
    AppSource, Client, Drsh, Effect, Engine, FsEntry, FsError, Input, LineEnd, Login, Proc, Reply,
    Request, Size, State, Time,
};
use drsh_quickjs::{Interrupt, QuickJs};
use tokio::sync::Notify;
use tokio::time::Sleep;

use crate::clock;
use crate::fault::{self, Point};
use crate::fs::{Fs, MAX_LOG, Parked};
use crate::home;
use crate::store::{
    self, Accepted, Retention, SavedSession, SessionWrite, Store, StoreError, Transition,
};

/// Lock a mutex whose data each change leaves whole (the open sessions):
/// a panic while it was held (a bug) cannot leave half a change, so the
/// lock is still used.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The store, locked. If a panic poisoned it, its open transaction (if
/// any) is rolled back first: it held half of a transition.
fn lock_store(mutex: &Mutex<Box<dyn Store>>) -> MutexGuard<'_, Box<dyn Store>> {
    match mutex.lock() {
        Ok(store) => store,
        Err(poisoned) => {
            mutex.clear_poison();
            let mut store = poisoned.into_inner();
            store.rollback();
            store
        }
    }
}

/// Lock the machine. If a panic poisoned it, or a reload failed before,
/// load it again from the store first (see "Panics" above). It may lock
/// the store too: the machine always comes first, so no two locks wait on
/// each other.
fn lock_machine(computer: &Computer) -> MutexGuard<'_, Machine> {
    let mutex = &computer.machine;
    let mut machine = match mutex.lock() {
        Ok(machine) => machine,
        Err(poisoned) => {
            mutex.clear_poison();
            let mut machine = poisoned.into_inner();
            machine.broken = true;
            machine
        }
    };
    if machine.broken {
        // A failure keeps `broken`: every line fails until a reload works.
        let mut store = lock_store(&computer.store);
        if machine.reload(store.as_mut()).is_ok() {
            computer.apps_changed(&machine.fs);
        }
    }
    machine
}

/// What the store keeps of its past (PRD D-05; "Retention" in
/// `docs/repo/architecture.md`): the newest 10,000 commit records and
/// completed inputs, the shared history that a session loads, and the
/// 1,000 sessions used last. The files and the last login are the current
/// state: always kept whole.
const RETENTION: Retention = Retention {
    commits: 10_000,
    inputs: 10_000,
    lines: drsh::MAX_HISTORY,
    line_bytes: drsh::MAX_HISTORY_BYTES,
    sessions: 1_000,
};

// A waiting line checks the paths of the commits after the one it ran at.
// If retention dropped some of them, more than `MAX_LOG` paths came after
// (each commit logs at least one), so the line fails anyway: retention
// never hides a conflict.
const _: () = assert!(RETENTION.commits > MAX_LOG as u64);

/// The store is pruned at boot, and after each transition that takes the
/// input id or the commit sequence past a multiple of this.
const PRUNE_EVERY: u64 = 1_000;

/// Why a line that hit a bug saved nothing.
const BUG: &str = "a bug stopped it; Dream went back to the last saved state";

/// One open session, as `ps` lists it.
struct Open {
    /// The key of its saved session.
    key: String,
    kind: Client,
    started: Time,
    last_input: Instant,
    /// Wakes the session when another one kills it.
    kill: Arc<Notify>,
    /// The session that killed it.
    killed_by: Option<u64>,
}

#[derive(Default)]
struct Sessions {
    next: u64,
    open: BTreeMap<u64, Open>,
}

/// The filesystem and the last login: the state that lines change.
pub struct Machine {
    fs: Fs,
    /// The last committed session start.
    last_login: Option<Login>,
    /// A panic left the state in memory unknown: load it again before use.
    broken: bool,
}

impl Machine {
    /// Drop the state in memory and load the committed computer again.
    fn reload(&mut self, store: &mut dyn Store) -> Result<(), StoreError> {
        store.rollback();
        let saved = store.load()?;
        self.fs = Fs::load(saved.entries, saved.seq, clock::now()).map_err(StoreError)?;
        self.last_login = saved.last_login;
        self.broken = false;
        Ok(())
    }
}

/// The apps of Dream's own `/apps` as last committed: each name and the
/// text of its `main.ts`.
type Apps = BTreeMap<String, String>;

/// The apps in `fs`'s `/apps`: each folder with a `main.ts` file.
fn apps_in(fs: &Fs) -> Apps {
    fs.peek_dirs("/apps")
        .into_iter()
        .filter_map(|name| fs.peek_read(&logical_main(&name)).map(|text| (name, text)))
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

/// What the boot did with the old host folder of apps,
/// `DREAM_HOME/computers/default/apps/` (F5-01), for the boot output.
pub struct AppsMove {
    /// The old folder.
    pub old: PathBuf,
    /// Each app of it, sorted by name.
    pub moved: Vec<crate::boot::Outcome>,
    /// Its new name, so nothing reads it again; or why it kept its name.
    pub renamed: Result<PathBuf, String>,
}

impl AppsMove {
    /// The lines of the boot output: what moved, what did not and why, and
    /// the old folder's new name.
    pub fn lines(&self) -> Vec<String> {
        use crate::boot::Outcome;
        let names: Vec<String> = self
            .moved
            .iter()
            .filter_map(|m| match m {
                Outcome::Moved(name) | Outcome::Already(name) => Some(name.clone()),
                Outcome::Kept(..) => None,
            })
            .collect();
        let mut lines = vec![match names.len() {
            0 => "moved no apps into Dream's /apps".to_owned(),
            1 => format!("moved 1 app into Dream's /apps: {}", names.join(", ")),
            n => format!("moved {n} apps into Dream's /apps: {}", names.join(", ")),
        }];
        for m in &self.moved {
            if let Outcome::Kept(name, why) = m {
                lines.push(format!("did not move `{name}`: {why}"));
            }
        }
        let old = crate::banner::tilde(&self.old);
        lines.push(match &self.renamed {
            Ok(new) => format!(
                "the old folder {old} is now {}; Dream no longer reads it",
                crate::banner::tilde(new)
            ),
            Err(e) => {
                format!("the old folder {old} keeps its name ({e}); the next boot tries again")
            }
        });
        lines
    }
}

fn move_old_apps(
    dir: &Path,
    store: &mut dyn Store,
    fs: &mut Fs,
    now: Time,
) -> Result<Option<AppsMove>, StoreError> {
    let old = dir.join("apps");
    let max = crate::fs::MAX_FILE;
    let Some(apps) = home::old_apps(&old, max) else {
        return Ok(None);
    };
    let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
    let input = store.accept(&Accepted {
        session: None,
        kind: "move-apps",
        data: &names.join(" "),
        at: now,
    })?;
    let moved = crate::boot::move_apps(fs, apps, now);
    commit_boot(store, fs, input, now)?;
    Ok(Some(AppsMove {
        renamed: home::retire_old_apps(&old),
        old,
        moved,
    }))
}

/// The computer that all sessions share: `DREAM_HOME/computers/default`.
///
/// Its state is behind two locks, always taken in this order: the machine
/// (the filesystem), then the store. A line that uses no file takes only
/// the store, briefly, to journal its input and save its history, so it
/// never waits for another session's line to end (see "Locks" above).
pub struct Computer {
    booted: Instant,
    machine: Mutex<Machine>,
    store: Mutex<Box<dyn Store>>,
    /// The committed apps of `/apps`, for lines that do not hold the
    /// machine.
    apps: Mutex<Arc<Apps>>,
    sessions: Mutex<Sessions>,
    /// Held while this process runs the computer: one writer.
    _lock: home::Lock,
}

impl Computer {
    /// Boot the computer: take its lock, load it from its store, give its
    /// filesystem Dream's layout with an empty `/tmp` (see `boot.rs`), and
    /// commit that as one transition. If the old host folder of apps is
    /// there, move its apps into `/apps` as a second transition, then
    /// rename the folder (see [`AppsMove`]).
    pub fn new(dir: PathBuf) -> Result<(Arc<Computer>, Option<AppsMove>), String> {
        let lock = home::lock_computer(&dir)?;
        let mut store = store::open(&dir)?;
        let fail = |e: StoreError| format!("cannot boot the computer in {}: {e}", dir.display());
        let saved = store.load().map_err(fail)?;
        let now = clock::now();
        let mut fs = Fs::load(saved.entries, saved.seq, now)
            .map_err(|e| format!("cannot boot the computer in {}: {e}", dir.display()))?;
        let input = store
            .accept(&Accepted {
                session: None,
                kind: "boot",
                data: "",
                at: now,
            })
            .map_err(fail)?;
        crate::boot::boot(&mut fs, now)?;
        commit_boot(store.as_mut(), &mut fs, input, now).map_err(fail)?;
        let moved = move_old_apps(&dir, store.as_mut(), &mut fs, now).map_err(fail)?;
        store.prune(&RETENTION).map_err(fail)?;
        let computer = Arc::new(Computer {
            booted: clock::monotonic(),
            apps: Mutex::new(Arc::new(apps_in(&fs))),
            machine: Mutex::new(Machine {
                fs,
                last_login: saved.last_login,
                broken: false,
            }),
            store: Mutex::new(store),
            sessions: Mutex::new(Sessions::default()),
            _lock: lock,
        });
        Ok((computer, moved))
    }

    /// `/apps` may have changed in `fs`: take a new snapshot of it.
    fn apps_changed(&self, fs: &Fs) {
        *lock(&self.apps) = Arc::new(apps_in(fs));
    }
}

/// The most sessions open at once. One more is refused with
/// [`full_message`] (see "Sessions and their cost" in `docs/repo/drsh.md`).
pub const MAX_SESSIONS: usize = 64;

/// What a socket gets when [`MAX_SESSIONS`] are open.
fn full_message() -> String {
    format!(
        "Session refused: Dream already has {MAX_SESSIONS} sessions open, the most it allows. \
         Close a tab, or end a session with `kill <id>` (see `ps`), then reload this page."
    )
}

/// The close code of a refused socket: 1013, "try again later".
const CLOSE_FULL: u16 = 1013;

/// [`MAX_SESSIONS`] are open: a new socket is refused.
pub struct Full;

/// A new session key: 32 hex digits from the process's random hash keys.
fn new_key() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let nanos = clock::unix_nanos();
    let half = |salt: u64| {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u64(salt);
        h.write_u128(nanos);
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// Is this a session key that [`new_key`] could make?
fn valid_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// How an input is journaled, if it can run a line: its kind and data.
fn journal_form(input: &Input) -> Option<(&'static str, String)> {
    match input {
        Input::Start { client, .. } => Some(("start", client.name().to_owned())),
        Input::Keys(keys) if keys.contains(['\r', '\n']) => Some(("keys", keys.clone())),
        Input::Keys(_) => None,
        Input::Timer(id) => Some(("timer", id.to_string())),
        Input::Request(request) => Some(("rpc", request_journal(request))),
    }
}

fn request_journal(request: &Request) -> String {
    let (method, params) = match request {
        Request::Run(line) => ("shell.run", serde_json::json!({ "line": line })),
        Request::Read(path) => ("fs.read", serde_json::json!({ "path": path })),
        Request::Write { path, text } => (
            "fs.write",
            serde_json::json!({ "path": path, "text": text }),
        ),
        Request::List(path) => ("fs.list", serde_json::json!({ "path": path })),
        Request::Remove { path, recursive } => (
            "fs.remove",
            serde_json::json!({ "path": path, "recursive": recursive }),
        ),
        Request::Info => ("sys.info", serde_json::json!({})),
    };
    serde_json::json!({ "by": Client::Agent.name(), "method": method, "params": params })
        .to_string()
}

/// The `sys` primitives for one session: a terminal's (`/ws/terminal`, see
/// [`run`]) or the agents' ([`Agent`], which runs the `/rpc` calls).
///
/// # Transitions
///
/// Each update that can change state is one transition (PRD §5):
///
/// 1. An input that can run a line (keys with Enter, a timer, a session
///    start, an agent's call) is appended to the store's journal before it
///    runs. An agent's call that the shell refuses before it runs
///    ([`drsh::Request::refusal`]) is not.
/// 2. drsh runs it. Lines that commit are staged in the filesystem.
/// 3. One store commit holds the staged lines, the files they changed, the
///    session's new history lines and folder, and the last login. Only
///    then is the output (or the agent's reply) sent. If the commit fails,
///    the staged lines are undone, nothing is sent, and the session ends
///    with the error.
pub struct DreamHost {
    computer: Arc<Computer>,
    id: u64,
    kill: Arc<Notify>,
    size: Size,
    /// The filesystem changes of a line that waits.
    parked: Option<Parked>,
    /// The keys of the line that waits, for `DREAM_FAULT` (see `fault.rs`).
    waiting: Option<String>,
    /// The key of this session's saved state.
    key: String,
    /// The shared history and the saved folder (if the session goes on
    /// from a saved one) to start with, until the session starts.
    first: Option<(Vec<String>, Option<String>)>,
    /// The history count (`State::history_count`) the store has, and the
    /// folder it has (`None` before the session is saved).
    saved_count: u64,
    saved_cwd: Option<String>,
    /// Ctrl-C for this session's app calls.
    interrupt: Interrupt,
    /// Runs the apps, and stops them on Ctrl-C.
    engine: QuickJs,
}

impl DreamHost {
    /// Open a session of `kind` on `computer`, with a terminal of `size`.
    /// It goes on from the saved session `key`, if there is one and no open
    /// socket uses it. [`Full`] if [`MAX_SESSIONS`] are open.
    pub fn new(
        computer: Arc<Computer>,
        size: Size,
        key: Option<&str>,
        kind: Client,
    ) -> Result<Self, Full> {
        if lock(&computer.sessions).open.len() >= MAX_SESSIONS {
            return Err(Full);
        }
        let kill = Arc::new(Notify::new());
        // A store that cannot read the session gives a new one: the saved
        // one stays in the store. One that cannot read the history gives
        // none.
        let (saved, history) = {
            let mut store = lock_store(&computer.store);
            let saved = key.filter(|k| valid_key(k)).and_then(|k| {
                let found = store.session(k).ok().flatten();
                found.map(|s| (k.to_owned(), s))
            });
            let history = store
                .history(drsh::MAX_HISTORY, drsh::MAX_HISTORY_BYTES)
                .unwrap_or_default();
            (saved, history)
        };
        let (id, key, resume) = {
            let mut sessions = lock(&computer.sessions);
            // Checked again: another socket may have opened meanwhile.
            if sessions.open.len() >= MAX_SESSIONS {
                return Err(Full);
            }
            let (key, resume) = match saved {
                Some((k, s)) if !sessions.open.values().any(|o| o.key == k) => (k, Some(s)),
                _ => (new_key(), None),
            };
            sessions.next += 1;
            let id = sessions.next;
            sessions.open.insert(
                id,
                Open {
                    key: key.clone(),
                    kind,
                    started: clock::now(),
                    last_input: clock::monotonic(),
                    kill: kill.clone(),
                    killed_by: None,
                },
            );
            (id, key, resume)
        };
        let interrupt = Interrupt::default();
        let saved_cwd = resume.map(|s: SavedSession| s.cwd);
        let saved_count = history.len() as u64;
        Ok(DreamHost {
            computer,
            id,
            kill,
            size,
            parked: None,
            waiting: None,
            key,
            first: Some((history, saved_cwd.clone())),
            saved_count,
            saved_cwd,
            engine: QuickJs::new(interrupt.clone()),
            interrupt,
        })
    }

    /// The first state of the session: the shared history, in the saved
    /// folder it goes on from, or at home.
    fn first_state(&mut self) -> State {
        match self.first.take() {
            Some((history, Some(cwd))) => Drsh::resume(history, cwd),
            Some((history, None)) => Drsh::with_history(history),
            None => Drsh::init(),
        }
    }

    /// Run one drsh update as one transition, on this thread (see
    /// "Transitions" above). The filesystem is locked from its first use to
    /// the end of the update. An error means the store failed: nothing of
    /// the update was kept, and its output must not be sent.
    fn update(&mut self, state: State, input: Input) -> Result<(State, Vec<Effect>), StoreError> {
        let computer = self.computer.clone();
        let mut keys = None;
        let accepted = match journal_form(&input) {
            Some((kind, data)) => {
                let id = lock_store(&computer.store).accept(&Accepted {
                    session: Some(&self.key),
                    kind,
                    data: &data,
                    at: clock::now(),
                })?;
                match &input {
                    Input::Timer(_) => fault::arm(self.waiting.as_deref().unwrap_or(""), true),
                    _ => fault::arm(&data, false),
                }
                fault::hit(Point::Accept);
                keys = Some(data);
                Some(id)
            }
            None => None,
        };
        let parked = self.parked.is_some();
        let mut line = Line {
            host: self,
            machine: None,
            store: None,
            computer: &computer,
            login: None,
            failed: None,
        };
        let (state, effects) = Drsh::update(state, input, &mut line);
        let done = line.finish(&state, accepted);
        fault::disarm();
        if !parked && self.parked.is_some() {
            self.waiting = keys;
        }
        done.map(|()| (state, effects))
    }

    /// Note input now, for the idle time in `ps`.
    fn touched(&self) {
        if let Some(open) = lock(&self.computer.sessions).open.get_mut(&self.id) {
            open.last_input = clock::monotonic();
        }
    }

    /// The session that killed this one, if one did.
    fn killed_by(&self) -> Option<u64> {
        lock(&self.computer.sessions)
            .open
            .get(&self.id)
            .and_then(|o| o.killed_by)
    }
}

impl Drop for DreamHost {
    fn drop(&mut self) {
        // A line still waiting when the session ends (it was killed, or its
        // socket closed) is stopped: its changes, set aside, are dropped
        // with `parked`, as Ctrl-C does.
        lock(&self.computer.sessions).open.remove(&self.id);
    }
}

/// The host for one update: the session, and the machine and the store,
/// each locked once the update needs it (the machine first).
struct Line<'a> {
    host: &'a mut DreamHost,
    computer: &'a Computer,
    machine: Option<MutexGuard<'a, Machine>>,
    /// Held from the begin of a waiting line's check to the commit.
    store: Option<MutexGuard<'a, Box<dyn Store>>>,
    /// The session start to record, with the transition.
    login: Option<Login>,
    /// The store failed during the update.
    failed: Option<StoreError>,
}

impl Line<'_> {
    /// The machine, locked until the update ends.
    fn machine(&mut self) -> &mut Machine {
        let computer = self.computer;
        self.machine.get_or_insert_with(|| lock_machine(computer))
    }

    /// The filesystem, locked until the update ends.
    fn fs(&mut self) -> &mut Fs {
        &mut self.machine().fs
    }

    /// The last login: with the machine the update holds, or else with
    /// the lock for just this look.
    fn peek_login(&self) -> Option<Login> {
        match &self.machine {
            Some(m) => m.last_login,
            None => lock_machine(self.computer).last_login,
        }
    }

    /// The names of the apps in `/apps`: as this update sees them if it
    /// holds the machine (its own changes too), else as last committed. So
    /// a line that only runs an app takes no lock to find it.
    fn logical_apps(&self) -> Vec<String> {
        match &self.machine {
            Some(m) => {
                m.fs.peek_dirs("/apps")
                    .into_iter()
                    .filter(|name| m.fs.peek_is_file(&logical_main(name)))
                    .collect()
            }
            None => lock(&self.computer.apps).keys().cloned().collect(),
        }
    }

    /// The `main.ts` of the app `name` in `/apps`, seen as in
    /// [`Line::logical_apps`].
    fn logical_source(&self, name: &str) -> Option<String> {
        match &self.machine {
            Some(m) => m.fs.peek_read(&logical_main(name)),
            None => lock(&self.computer.apps).get(name).cloned(),
        }
    }

    /// End the update: commit its transition to the store before its
    /// output is sent. On an error nothing of it is kept.
    fn finish(self, state: &State, input: Option<u64>) -> Result<(), StoreError> {
        let Line {
            host,
            computer,
            machine,
            store,
            login,
            failed,
        } = self;
        let history = state.history();
        let cwd = state.cwd();
        // The newest lines since the last save (at most what is kept).
        let count = state.history_count();
        let new = usize::try_from(count.saturating_sub(host.saved_count))
            .unwrap_or(usize::MAX)
            .min(history.len());
        let session_changed = host.saved_cwd.as_deref() != Some(cwd) || new > 0;
        // A login changes the machine's last login. The store is held only
        // with the machine, so taking the machine here keeps the order.
        let mut m = match machine {
            Some(m) => Some(m),
            None if login.is_some() => Some(lock_machine(computer)),
            None if input.is_none() && !session_changed => return Ok(()),
            None => None,
        };
        let mut st = store.unwrap_or_else(|| lock_store(&computer.store));
        if let Some(m) = m.as_mut()
            && (m.fs.torn() || m.broken)
        {
            let reload = m.reload(st.as_mut());
            if reload.is_ok() {
                computer.apps_changed(&m.fs);
            }
            return Err(StoreError(match reload {
                Ok(()) => BUG.to_owned(),
                Err(e) => {
                    format!("a bug stopped it, and Dream cannot load the last saved state: {e}")
                }
            }));
        }
        if let Some(m) = m.as_mut() {
            m.fs.settle();
        }
        if let Some(e) = failed {
            st.rollback();
            if let Some(m) = m.as_mut() {
                m.fs.revert();
            }
            return Err(e);
        }
        let (commits, files) = m.as_ref().map(|m| m.fs.transition()).unwrap_or_default();
        let apps = commits
            .iter()
            .flat_map(|c| &c.changed)
            .any(|c| c.path == "/" || c.path == "/apps" || c.path.starts_with("/apps/"));
        let transition = Transition {
            input,
            at: Some(clock::now()),
            commits,
            files,
            session: session_changed.then(|| SessionWrite {
                key: host.key.clone(),
                cwd: cwd.to_owned(),
                lines: history[history.len() - new..].to_vec(),
            }),
            login,
        };
        if transition.is_empty() {
            st.rollback();
            return Ok(());
        }
        fault::hit(Point::PanicInCommit);
        fault::hit(Point::BeforeCommit);
        if let Err(e) = st.commit(&transition) {
            if let Some(m) = m.as_mut() {
                m.fs.revert();
            }
            return Err(e);
        }
        let passed = |from: u64, to: u64| from / PRUNE_EVERY < to / PRUNE_EVERY;
        let seqs = transition.commits.first().zip(transition.commits.last());
        let due = input.is_some_and(|id| passed(id.saturating_sub(1), id))
            || seqs.is_some_and(|(first, last)| passed(first.seq.saturating_sub(1), last.seq));
        if due && let Err(e) = st.prune(&RETENTION) {
            // The transition is saved; only old records stay longer.
            eprintln!("dream: cannot prune the store: {e}");
        }
        drop(st);
        if let Some(mut m) = m {
            m.fs.durable();
            if login.is_some() {
                m.last_login = login;
            }
            if apps {
                computer.apps_changed(&m.fs);
            }
        }
        host.saved_count = count;
        host.saved_cwd = Some(cwd.to_owned());
        fault::hit(Point::AfterCommit);
        Ok(())
    }
}

/// The `main.ts` of the app `name` in Dream's own `/apps`.
fn logical_main(name: &str) -> String {
    format!("/apps/{name}/main.ts")
}

impl dream_kernel::Host for Line<'_> {
    type Engine = dyn Engine;

    fn now(&mut self) -> Time {
        clock::now()
    }

    fn term_size(&mut self) -> Size {
        self.host.size
    }

    fn shell_config(&mut self) -> Result<Option<String>, String> {
        match self.fs().read("/config/shell.toml") {
            Ok(text) => Ok(Some(text)),
            Err(FsError::NotFound) => Ok(None),
            Err(FsError::IsADir) => Err("it is a folder".to_owned()),
            Err(e) => Err(crate::fs::describe(&e)),
        }
    }

    fn last_login(&mut self) -> Result<Option<Login>, String> {
        Ok(self.peek_login())
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        // It commits with the rest of the session start's transition.
        self.login = Some(*login);
        Ok(())
    }

    fn running_apps(&mut self) -> usize {
        // Apps arrive with the app runtime (F5, F6). Until then none can run.
        0
    }

    fn fs_stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        self.fs().stat(path)
    }

    fn fs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        self.fs().list(path)
    }

    fn fs_read(&mut self, path: &str) -> Result<String, FsError> {
        self.fs().read(path)
    }

    fn fs_write(&mut self, path: &str, text: String) -> Result<(), FsError> {
        fault::hit(Point::PanicInLine);
        self.fs().write(path, text, clock::now())
    }

    fn fs_touch(&mut self, path: &str) -> Result<(), FsError> {
        self.fs().touch(path, clock::now())
    }

    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError> {
        self.fs().mkdir(path, clock::now())
    }

    fn fs_remove(&mut self, path: &str) -> Result<(), FsError> {
        self.fs().remove(path)
    }

    fn fs_move(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.fs().rename(from, to)
    }

    fn fs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.fs().copy(from, to)
    }

    fn fs_end(&mut self, end: LineEnd) {
        // A line that never took the filesystem changed nothing in it.
        if self.machine.is_none() {
            return;
        }
        if let Some(parked) = self.fs().end(end) {
            self.host.parked = Some(parked);
        }
    }

    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError> {
        // A dropped line's changes were set aside: dropping them is all.
        let Some(parked) = self.host.parked.take().filter(|_| keep) else {
            return Ok(());
        };
        // The check reads the journal inside the store's transaction, which
        // stays open to the end of the update: nothing commits in between.
        self.machine();
        let computer = self.computer;
        let store = self
            .store
            .get_or_insert_with(|| lock_store(&computer.store));
        let recent = store
            .begin()
            .and_then(|()| store.changed_since(parked.seq(), MAX_LOG));
        match recent {
            Ok(recent) => self.fs().resume(parked, &recent),
            Err(e) => {
                self.failed = Some(e);
                Err(FsError::Changed)
            }
        }
    }

    fn procs(&mut self) -> Vec<Proc> {
        let now = clock::monotonic();
        lock(&self.host.computer.sessions)
            .open
            .iter()
            .map(|(&id, open)| Proc {
                id,
                kind: open.kind,
                started: open.started,
                idle_ms: u64::try_from(now.duration_since(open.last_input).as_millis())
                    .unwrap_or(u64::MAX),
            })
            .collect()
    }

    fn session_id(&mut self) -> u64 {
        self.host.id
    }

    fn kill(&mut self, id: u64) -> bool {
        let mut sessions = lock(&self.host.computer.sessions);
        match sessions.open.get_mut(&id) {
            Some(open) => {
                open.killed_by = Some(self.host.id);
                open.kill.notify_one();
                true
            }
            None => false,
        }
    }

    fn uptime_ms(&mut self) -> u64 {
        u64::try_from(self.host.computer.booted.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn monotonic_ms(&mut self) -> u64 {
        // `booted` is an `Instant`: a monotonic clock.
        u64::try_from(self.host.computer.booted.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn app_names(&mut self) -> Vec<String> {
        let mut names = self.logical_apps();
        names.retain(|name| drsh::is_app_name(name));
        names.sort();
        names
    }

    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String> {
        if !drsh::is_app_name(name) {
            return Ok(None);
        }
        Ok(self.logical_source(name).map(|text| AppSource {
            name: name.to_owned(),
            path: logical_main(name),
            text,
        }))
    }

    fn app_engine(&self) -> Option<&Self::Engine> {
        Some(&self.host.engine)
    }
}

/// The saved session key in a query string (`session=<key>`), if any.
pub fn session_from_query(query: Option<&str>) -> Option<String> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("session="))
        .map(str::to_owned)
}

/// Parse `cols` and `rows` from a query string. Missing or bad values keep
/// the default.
pub fn size_from_query(query: Option<&str>) -> Size {
    let mut size = Size::default();
    for pair in query.unwrap_or("").split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let Ok(n) = value.parse::<u16>() else {
            continue;
        };
        match key {
            "cols" if n > 0 => size.cols = n,
            "rows" if n > 0 => size.rows = n,
            _ => {}
        }
    }
    size
}

/// The size in a binary control message, if it is a resize.
fn resize(bytes: &[u8]) -> Option<Size> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let cell = |key: &str| {
        json["resize"][key]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
    };
    Some(Size {
        cols: cell("cols")?,
        rows: cell("rows")?,
    })
}

/// A socket message, as `socket.recv()` gives it.
type Received = Option<Result<Message, axum::Error>>;

/// What a socket message means to the session.
enum Next {
    Input(Input),
    Skip,
    Closed,
}

/// Refuse a socket because [`MAX_SESSIONS`] are open: say so, and close it
/// with code 1013 ("try again later"), so the page does not reconnect.
pub async fn refuse(mut socket: WebSocket) {
    let note = Role::ErrorTitle.paint(&full_message());
    let _ = socket
        .send(Message::Text(format!("{note}\r\n").into()))
        .await;
    let close = axum::extract::ws::CloseFrame {
        code: CLOSE_FULL,
        reason: "Dream is full".into(),
    };
    let _ = socket.send(Message::Close(Some(close))).await;
}

fn start_input(client: Client) -> Input {
    let stamp = env!("DREAM_BUILD_STAMP");
    Input::Start {
        client,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        stamp: (!stamp.is_empty()).then(|| stamp.to_owned()),
    }
}

/// Run one terminal session until the socket closes.
///
/// Text messages are keystrokes. A binary message is a JSON control message;
/// the only one is `{"resize":{"cols":120,"rows":40}}`. The first size comes
/// from the query string: `/ws/terminal?cols=120&rows=40` (80x24 if absent).
pub async fn run(mut socket: WebSocket, host: DreamHost) {
    let mut timer: Option<(u64, Pin<Box<Sleep>>)> = None;
    let start = start_input(Client::Browser);
    // Messages that came while an update ran, in order.
    let mut queue: VecDeque<Received> = VecDeque::new();
    // A Ctrl-C stopped an app call: the Ctrl-C key that did it is dropped,
    // with the keys typed before it, as a running line drops them.
    let mut drop_ctrl_c = false;
    // The page keeps the key, to go on with this session when it reconnects.
    let key = serde_json::json!({ "session": host.key }).to_string();
    if socket
        .send(Message::Binary(key.into_bytes().into()))
        .await
        .is_err()
    {
        return;
    }
    let mut host = host;
    let first = host.first_state();
    let Some((mut host, mut state, effects)) =
        update(&mut socket, host, first, start, &mut queue).await
    else {
        return;
    };
    if apply(&mut socket, &mut timer, effects).await.is_err() {
        return;
    }
    let kill = host.kill.clone();
    loop {
        // A kill ends the session before any queued key runs. The wake-up is
        // kept until read, so one that came during an update is still here.
        if tokio::time::timeout(Duration::ZERO, kill.notified())
            .await
            .is_ok()
        {
            end_killed(&mut socket, &host).await;
            return;
        }
        let input = if let Some(message) = queue.pop_front() {
            match next(message, &mut host, &mut drop_ctrl_c) {
                Next::Input(input) => input,
                Next::Skip => continue,
                Next::Closed => return,
            }
        } else {
            tokio::select! {
                () = kill.notified() => {
                    end_killed(&mut socket, &host).await;
                    return;
                }
                message = socket.recv() => match next(message, &mut host, &mut drop_ctrl_c) {
                    Next::Input(input) => input,
                    Next::Skip => continue,
                    Next::Closed => return,
                },
                id = async {
                    match timer.as_mut() {
                        Some((id, sleep)) => {
                            sleep.as_mut().await;
                            *id
                        }
                        None => std::future::pending().await,
                    }
                } => {
                    timer = None;
                    Input::Timer(id)
                }
            }
        };
        if matches!(input, Input::Keys(_)) {
            host.touched();
        }
        // A Ctrl-C in the update's own keys is the editor's, not a stop.
        let own_ctrl_c = matches!(&input, Input::Keys(keys) if keys.contains('\x03'));
        let interrupt = host.interrupt.clone();
        let effects;
        (host, state, effects) = match update(&mut socket, host, state, input, &mut queue).await {
            Some(done) => done,
            None => return,
        };
        if interrupt.reset() && !own_ctrl_c {
            drop_ctrl_c = true;
        }
        if apply(&mut socket, &mut timer, effects).await.is_err() {
            return;
        }
    }
}

/// Tell the page that another session ended this one, and close the socket.
async fn end_killed(socket: &mut WebSocket, host: &DreamHost) {
    let by = host
        .killed_by()
        .map_or_else(String::new, |id| format!(" by session {id}"));
    let note = Role::Muted.paint(&format!("Session ended: killed{by}."));
    let _ = socket
        .send(Message::Text(format!("\r\n{note}\r\n").into()))
        .await;
    let _ = socket.send(Message::Close(None)).await;
}

/// The meaning of a socket message. After a Ctrl-C that stopped an app
/// call (`drop_ctrl_c`), the keys up to and including the next Ctrl-C are
/// dropped.
fn next(message: Received, host: &mut DreamHost, drop_ctrl_c: &mut bool) -> Next {
    match message {
        Some(Ok(Message::Text(text))) => {
            let mut keys = text.as_str();
            if *drop_ctrl_c {
                match keys.split_once('\x03') {
                    Some((_, rest)) => {
                        *drop_ctrl_c = false;
                        keys = rest;
                    }
                    None => return Next::Skip,
                }
            }
            if keys.is_empty() {
                Next::Skip
            } else {
                Next::Input(Input::Keys(keys.to_owned()))
            }
        }
        Some(Ok(Message::Binary(bytes))) => {
            if let Some(size) = resize(&bytes) {
                host.size = size;
            }
            Next::Skip
        }
        Some(Ok(_)) => Next::Skip,
        Some(Err(_)) | None => Next::Closed,
    }
}

/// Run one update on a blocking thread, and read the socket while it runs:
/// a Ctrl-C (or the socket closing) raises the session's interrupt, and
/// every message is queued for after the update. `None` if the update
/// panicked (a bug), or if the store could not commit it: the session ends
/// (with the store's error), and nothing of the update was kept or sent.
#[allow(
    clippy::disallowed_methods,
    reason = "the session's update: the one place a line runs, off the tokio workers"
)]
async fn update(
    socket: &mut WebSocket,
    mut host: DreamHost,
    state: State,
    input: Input,
    queue: &mut VecDeque<Received>,
) -> Option<(DreamHost, State, Vec<Effect>)> {
    let interrupt = host.interrupt.clone();
    let computer = host.computer.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        let done = host.update(state, input);
        (host, done)
    });
    let mut open = true;
    loop {
        tokio::select! {
            done = &mut task => {
                return match done {
                    Ok((host, Ok((state, effects)))) => Some((host, state, effects)),
                    Err(_) => {
                        let why = after_panic(computer).await;
                        end_session(socket, &why).await;
                        None
                    }
                    Ok((_, Err(e))) => {
                        end_session(socket, &e.to_string()).await;
                        None
                    }
                };
            }
            message = socket.recv(), if open => {
                match &message {
                    Some(Ok(Message::Text(text))) if text.as_str().contains('\x03') => interrupt.raise(),
                    Some(Err(_)) | None => {
                        interrupt.raise();
                        open = false;
                    }
                    _ => {}
                }
                queue.push_back(message);
            }
        }
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the session's update: the reload after a panic in it"
)]
async fn after_panic(computer: Arc<Computer>) -> String {
    let reload = tokio::task::spawn_blocking(move || !lock_machine(&computer).broken);
    if matches!(reload.await, Ok(true)) {
        BUG.to_owned()
    } else {
        "a bug stopped it, and Dream cannot load the last saved state".to_owned()
    }
}

/// End the session because its update saved nothing, and say why.
async fn end_session(socket: &mut WebSocket, why: &str) {
    let note = Role::ErrorTitle.paint(&format!(
        "Session ended: Dream could not save this line ({why}). Nothing of it was saved."
    ));
    let _ = socket
        .send(Message::Text(format!("\r\n{note}\r\n").into()))
        .await;
    let _ = socket.send(Message::Close(None)).await;
}

async fn apply(
    socket: &mut WebSocket,
    timer: &mut Option<(u64, Pin<Box<Sleep>>)>,
    effects: Vec<Effect>,
) -> Result<(), axum::Error> {
    for effect in effects {
        match effect {
            Effect::Output(text) => socket.send(Message::Text(text.into())).await?,
            Effect::Timer { id, after_ms } => {
                *timer = Some((
                    id,
                    Box::pin(tokio::time::sleep(Duration::from_millis(after_ms))),
                ));
            }
            Effect::Reply(_) => {}
        }
    }
    Ok(())
}

/// The agents' session: the one session that every RPC call runs in, in
/// order (decision 0008: agents act only through the port). It is a
/// session like a terminal's, of kind `agent` in `ps`, with its own folder
/// and variables, on the same computer, journal and shared history. It
/// starts at the first call, and again after `kill` ends it or a call fails.
pub struct Agent {
    host: DreamHost,
    state: State,
}

/// Why an agent's call has no reply.
pub enum AgentError {
    /// [`MAX_SESSIONS`] are open, so the agents' session cannot start.
    Full,
    /// The session ended, and nothing of the call was saved: why.
    Ended(String),
}

impl AgentError {
    fn store(e: &StoreError) -> AgentError {
        AgentError::Ended(format!(
            "Dream could not save this call ({e}). Nothing of it was saved."
        ))
    }
}

/// The agents' session, if one runs: [`call`] takes it while a call runs.
pub type AgentSlot = tokio::sync::Mutex<Option<Agent>>;

impl Agent {
    async fn start(computer: Arc<Computer>) -> Result<Agent, AgentError> {
        let mut host = DreamHost::new(computer, Size::default(), None, Client::Agent)
            .map_err(|Full| AgentError::Full)?;
        let first = host.first_state();
        let (host, state, _) = step(host, first, start_input(Client::Agent)).await?;
        Ok(Agent { host, state })
    }
}

/// Run `request` in the agents' session, after the calls before it, and
/// give its reply. A line that waits (`sleep`) replies when its wait
/// ends. If the caller goes away, the session it held ends with it, as a
/// closed tab's does: what committed stays, and a waiting line is dropped.
pub async fn call(
    computer: &Arc<Computer>,
    slot: &AgentSlot,
    request: Request,
) -> Result<Reply, AgentError> {
    if let Some(refused) = drsh::refusal(&request) {
        return Ok(Err(refused));
    }
    let mut slot = slot.lock().await;
    let agent = match slot.take() {
        Some(agent) if agent.host.killed_by().is_none() => agent,
        _ => Agent::start(computer.clone()).await?,
    };
    let Agent {
        mut host,
        mut state,
    } = agent;
    host.touched();
    let mut input = Input::Request(request);
    loop {
        let effects;
        (host, state, effects) = step(host, state, input).await?;
        let mut timer = None;
        let mut reply = None;
        for effect in effects {
            match effect {
                Effect::Reply(r) => reply = Some(r),
                Effect::Timer { id, after_ms } => timer = Some((id, after_ms)),
                Effect::Output(_) => {}
            }
        }
        if let Some(reply) = reply {
            *slot = Some(Agent { host, state });
            return Ok(reply);
        }
        let Some((id, after_ms)) = timer else {
            return Err(AgentError::Ended(format!("{BUG}: the shell gave no reply")));
        };
        let kill = host.kill.clone();
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(after_ms)) => {}
            () = kill.notified() => {
                let by = host.killed_by().map_or_else(String::new, |id| format!(" by session {id}"));
                return Err(AgentError::Ended(format!(
                    "the agents' session was killed{by}; its waiting line saved nothing"
                )));
            }
        }
        input = Input::Timer(id);
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "the session's update: the one place a line runs, off the tokio workers"
)]
async fn step(
    mut host: DreamHost,
    state: State,
    input: Input,
) -> Result<(DreamHost, State, Vec<Effect>), AgentError> {
    let computer = host.computer.clone();
    let task = tokio::task::spawn_blocking(move || {
        let done = host.update(state, input);
        (host, done)
    });
    match task.await {
        Ok((host, Ok((state, effects)))) => Ok((host, state, effects)),
        Ok((_, Err(e))) => Err(AgentError::store(&e)),
        Err(_) => Err(AgentError::Ended(format!(
            "Dream could not save this call ({}). Nothing of it was saved.",
            after_panic(computer).await
        ))),
    }
}
