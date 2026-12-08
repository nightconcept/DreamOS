//! The computer and its sessions: the [`Kernel`] that all sessions share
//! (its filesystem, its store and its process table), each [`Session`],
//! and the syscall dispatch that serves the shell's [`Host`] calls.
//!
//! # Transitions
//!
//! Each update of a session that can change state is one transition
//! (PRD §5):
//!
//! 1. An input that can run a line (keys with Enter, a timer, a session
//!    start, an agent's call) is appended to the store's journal, as its
//!    audit record ([`crate::audit::record`]), before it runs.
//! 2. The shell runs it, and calls the system only through the syscalls.
//!    Lines that commit are staged in the filesystem.
//! 3. One store commit holds the staged lines, the files they changed, the
//!    session's new history lines and folder, and the last login. Only then
//!    may the supervisor send the output. If the commit fails, the staged
//!    lines are undone, and [`Session::update`] gives the error.
//!
//! # Locks
//!
//! The kernel has two locks, always taken in this order: the machine (the
//! filesystem and the last login), then the store. An update takes the
//! machine only when it first uses the filesystem, and holds it to the end
//! of the update. It takes the store only for a moment to journal its
//! input, and then at its end to commit (or from the begin of a waiting
//! line's check to that commit). So a line that uses no file (`echo`, or an
//! app from `/apps`, found in a snapshot of the committed `/apps`) never
//! waits for another session's line.
//!
//! # Panics
//!
//! A panic is a bug. If one happens, the state in memory may hold half of
//! a line, so it is never committed: a torn filesystem ([`Fs::torn`]) is
//! loaded again from the store at the update's end, and the update fails;
//! a panic that nothing catches poisons the machine, and its next lock
//! rolls back the store's transaction and loads the machine again first.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::abi::{
    self, AppSource, Cap, Caps, Client, Effect, FsEntry, FsError, Host, Input, LineEnd, Login,
    Proc, Size, Syscall, Time,
};
use crate::audit::{self, Denial, Denials};
use crate::boot::{self, OldApp, Outcome};
use crate::budget::{MAX_HISTORY, MAX_HISTORY_BYTES};
use crate::fs::{Fs, MAX_LOG, Parked, describe};
use crate::host::{
    self, Accepted, Boundary, Clock, HostCalls, Probe, Retention, SavedSession, SessionWrite,
    Store, StoreError, Terminal, Transition,
};
use crate::proc::{Full, NewProc, ProcTable, valid_key};
use crate::version::Version;

/// A shell that the kernel runs in its sessions: its state, the app
/// engine it runs apps with, and the syscall ABI version it needs.
pub trait Shell {
    /// The state of one session.
    type State;
    /// The app engine.
    type Engine: ?Sized;
    /// The syscall ABI version the shell was built against.
    const ABI: Version;

    /// A session's first state: the shared history (oldest first), in the
    /// saved folder `cwd`, or at home if there is none.
    fn first(history: Vec<String>, cwd: Option<String>) -> Self::State;
    /// Apply one input, through the syscalls of `sys`.
    fn update<H: Host<Engine = Self::Engine>>(
        state: Self::State,
        input: Input,
        sys: &mut H,
    ) -> (Self::State, Vec<Effect>);
    /// The session's history, oldest first.
    fn history(state: &Self::State) -> &[String];
    /// How many lines the history ever had, dropped ones too.
    fn history_count(state: &Self::State) -> u64;
    /// The session's current folder.
    fn cwd(state: &Self::State) -> &str;
}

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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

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

struct Machine {
    fs: Fs,
    last_login: Option<Login>,
    broken: bool,
}

impl Machine {
    fn reload(&mut self, store: &mut dyn Store, now: Time, probe: Probe) -> Result<(), StoreError> {
        store.rollback();
        let saved = store.load()?;
        self.fs = Fs::load(saved.entries, saved.seq, now, probe).map_err(StoreError)?;
        self.last_login = saved.last_login;
        self.broken = false;
        Ok(())
    }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootError {
    /// The supervisor's host calls, or the shell's syscall ABI, are a
    /// version this kernel does not serve: both versions named.
    Version(String),
    /// The store failed, or holds a filesystem that does not load.
    Store(String),
    /// The layout could not be made: the path in the way.
    Layout(String),
}

/// The computer that all sessions share.
pub struct Kernel {
    booted_ms: u64,
    clock: Arc<dyn Clock>,
    probe: Probe,
    machine: Mutex<Machine>,
    store: Mutex<Box<dyn Store>>,
    apps: Mutex<Arc<Apps>>,
    procs: Mutex<ProcTable>,
    denials: Mutex<Denials>,
}

impl Kernel {
    /// Boot the computer for the shell `S`: check that it serves the host
    /// calls' and the shell's versions, load the computer from its store,
    /// give its filesystem Dream's layout with an empty `/tmp`, and commit
    /// that as one transition. If `old_apps` holds the old host folder of
    /// apps, move them into `/apps` as a second transition, and give what
    /// became of each.
    pub fn boot<S: Shell>(
        calls: HostCalls,
        old_apps: Option<Vec<OldApp>>,
    ) -> Result<(Arc<Kernel>, Option<Vec<Outcome>>), BootError> {
        if let Some(why) = host::refusal(host::VERSION, calls.version) {
            return Err(BootError::Version(why));
        }
        if let Some(why) = abi::SUPPORTED.refusal("syscall ABI", S::ABI) {
            return Err(BootError::Version(why));
        }
        let HostCalls {
            mut store,
            clock,
            probe,
            ..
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
        let kernel = Arc::new(Kernel {
            booted_ms: clock.monotonic_ms(),
            apps: Mutex::new(Arc::new(apps_in(&fs))),
            machine: Mutex::new(Machine {
                fs,
                last_login: saved.last_login,
                broken: false,
            }),
            store: Mutex::new(store),
            procs: Mutex::new(ProcTable::default()),
            denials: Mutex::new(Denials::default()),
            clock,
            probe,
        });
        Ok((kernel, moved))
    }

    fn apps_changed(&self, fs: &Fs) {
        *lock(&self.apps) = Arc::new(apps_in(fs));
    }

    fn lock_machine(&self) -> MutexGuard<'_, Machine> {
        let mut machine = match self.machine.lock() {
            Ok(machine) => machine,
            Err(poisoned) => {
                self.machine.clear_poison();
                let mut machine = poisoned.into_inner();
                machine.broken = true;
                machine
            }
        };
        if machine.broken {
            let mut store = lock_store(&self.store);
            if machine
                .reload(store.as_mut(), self.clock.now(), self.probe)
                .is_ok()
            {
                self.apps_changed(&machine.fs);
            }
        }
        machine
    }

    /// After a panic in an update: load the machine again if it must be.
    /// `true` if the computer goes on from its last commit.
    pub fn recover(&self) -> bool {
        !self.lock_machine().broken
    }

    /// The syscalls that the dispatch denied, oldest first.
    pub fn denials(&self) -> Vec<Denial> {
        lock(&self.denials).list()
    }

    fn uptime_ms(&self) -> u64 {
        self.clock.monotonic_ms().saturating_sub(self.booted_ms)
    }
}

/// One session of the computer: a process in its table, with its saved
/// state's key, its terminal and its capabilities. Dropping it ends the
/// process; a line that still waits is dropped with it.
pub struct Session {
    kernel: Arc<Kernel>,
    id: u64,
    key: String,
    terminal: Arc<dyn Terminal>,
    parked: Option<Parked>,
    waiting: Option<String>,
    first: Option<(Vec<String>, Option<String>)>,
    saved_count: u64,
    saved_cwd: Option<String>,
}

impl Session {
    /// Open a session of `kind` on the kernel, with `terminal`. It goes on
    /// from the saved session `key`, if there is one and no open session
    /// uses it; else it gets `fresh_key`. [`Full`] if
    /// [`crate::proc::MAX_SESSIONS`] are open. A store that cannot read the
    /// saved session gives a new one; one that cannot read the history
    /// gives none.
    pub fn open(
        kernel: &Arc<Kernel>,
        key: Option<&str>,
        fresh_key: String,
        kind: Client,
        terminal: Arc<dyn Terminal>,
    ) -> Result<Session, Full> {
        Session::open_as(kernel, key, fresh_key, kind, terminal, Caps::SESSION)
    }

    pub(crate) fn open_as(
        kernel: &Arc<Kernel>,
        key: Option<&str>,
        fresh_key: String,
        kind: Client,
        terminal: Arc<dyn Terminal>,
        caps: Caps,
    ) -> Result<Session, Full> {
        if lock(&kernel.procs).is_full() {
            return Err(Full);
        }
        let (saved, history) = {
            let mut store = lock_store(&kernel.store);
            let saved = key.filter(|k| valid_key(k)).and_then(|k| {
                let found = store.session(k).ok().flatten();
                found.map(|s| (k.to_owned(), s))
            });
            let history = store
                .history(MAX_HISTORY, MAX_HISTORY_BYTES)
                .unwrap_or_default();
            (saved, history)
        };
        let (id, key, resume) = {
            let mut procs = lock(&kernel.procs);
            let (key, resume) = match saved {
                Some((k, s)) if !procs.uses_key(&k) => (k, Some(s)),
                _ => (fresh_key, None),
            };
            let id = procs.add(NewProc {
                key: key.clone(),
                kind,
                caps,
                started: kernel.clock.now(),
                now_ms: kernel.clock.monotonic_ms(),
                terminal: terminal.clone(),
            })?;
            (id, key, resume)
        };
        let saved_cwd = resume.map(|s: SavedSession| s.cwd);
        let saved_count = u64::try_from(history.len()).unwrap_or(u64::MAX);
        Ok(Session {
            kernel: kernel.clone(),
            id,
            key,
            terminal,
            parked: None,
            waiting: None,
            first: Some((history, saved_cwd.clone())),
            saved_count,
            saved_cwd,
        })
    }

    /// The process id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The key of the saved session.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The first state of the session: the shared history, in the saved
    /// folder it goes on from, or at home.
    pub fn first_state<S: Shell>(&mut self) -> S::State {
        let (history, cwd) = self.first.take().unwrap_or_default();
        S::first(history, cwd)
    }

    /// Note input now, for the idle time in `ps`.
    pub fn touched(&self) {
        let now = self.kernel.clock.monotonic_ms();
        lock(&self.kernel.procs).touch(self.id, now);
    }

    /// The session that killed this one, if one did.
    pub fn killed_by(&self) -> Option<u64> {
        lock(&self.kernel.procs).killed_by(self.id)
    }

    /// Run one input of the shell `S` as one transition, on this thread
    /// (see "Transitions" above), with the app engine `engine`. The
    /// filesystem is locked from its first use to the end of the update.
    /// An error means the store failed: nothing of the update was kept,
    /// and its output must not be sent.
    pub fn update<S: Shell>(
        &mut self,
        state: S::State,
        input: Input,
        engine: Option<&S::Engine>,
    ) -> Result<(S::State, Vec<Effect>), StoreError> {
        let kernel = self.kernel.clone();
        let mut keys = None;
        let accepted = match audit::record(&input) {
            Some(record) => {
                let id = lock_store(&kernel.store).accept(&Accepted {
                    session: Some(&self.key),
                    kind: record.kind,
                    data: &record.data,
                    at: kernel.clock.now(),
                })?;
                let boundary = match &input {
                    Input::Timer(_) => Boundary::Accepted {
                        data: self.waiting.as_deref().unwrap_or(""),
                        waiting: true,
                    },
                    _ => Boundary::Accepted {
                        data: &record.data,
                        waiting: false,
                    },
                };
                (kernel.probe)(boundary);
                keys = Some(record.data);
                Some(id)
            }
            None => None,
        };
        let parked = self.parked.is_some();
        let caps = lock(&kernel.procs).caps(self.id);
        let mut line = Line {
            session: self,
            kernel: &kernel,
            engine,
            caps,
            machine: None,
            store: None,
            login: None,
            failed: None,
        };
        let (state, effects) = S::update(state, input, &mut line);
        let done = line.finish(
            S::history(&state),
            S::history_count(&state),
            S::cwd(&state),
            accepted,
        );
        (kernel.probe)(Boundary::End);
        if !parked && self.parked.is_some() {
            self.waiting = keys;
        }
        done.map(|()| (state, effects))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        lock(&self.kernel.procs).remove(self.id);
    }
}

struct Line<'a, E: ?Sized> {
    session: &'a mut Session,
    kernel: &'a Kernel,
    engine: Option<&'a E>,
    caps: Caps,
    machine: Option<MutexGuard<'a, Machine>>,
    store: Option<MutexGuard<'a, Box<dyn Store>>>,
    login: Option<Login>,
    failed: Option<StoreError>,
}

impl<E: ?Sized> Line<'_, E> {
    fn dispatch(&self, call: Syscall) -> Result<(), Cap> {
        let Some(cap) = call.schema(abi::VERSION).and_then(|schema| schema.cap) else {
            return Ok(());
        };
        if self.caps.has(cap) {
            return Ok(());
        }
        let denial = Denial {
            at: self.kernel.clock.now(),
            process: self.session.id,
            call,
            cap,
        };
        lock(&self.kernel.denials).push(denial);
        Err(cap)
    }

    fn dispatch_fs(&self, call: Syscall) -> Result<(), FsError> {
        self.dispatch(call).map_err(FsError::Denied)
    }

    fn dispatch_text(&self, call: Syscall) -> Result<(), String> {
        self.dispatch(call)
            .map_err(|cap| format!("this process does not hold the `{}` capability", cap.name()))
    }

    fn machine(&mut self) -> &mut Machine {
        let kernel = self.kernel;
        self.machine.get_or_insert_with(|| kernel.lock_machine())
    }

    fn fs(&mut self) -> &mut Fs {
        &mut self.machine().fs
    }

    fn peek_login(&self) -> Option<Login> {
        match &self.machine {
            Some(m) => m.last_login,
            None => self.kernel.lock_machine().last_login,
        }
    }

    fn visible_apps(&self) -> Vec<String> {
        match &self.machine {
            Some(m) => {
                m.fs.peek_dirs("/apps")
                    .into_iter()
                    .filter(|name| m.fs.peek_is_file(&main_of(name)))
                    .collect()
            }
            None => lock(&self.kernel.apps).keys().cloned().collect(),
        }
    }

    fn visible_source(&self, name: &str) -> Option<String> {
        match &self.machine {
            Some(m) => m.fs.peek_read(&main_of(name)),
            None => lock(&self.kernel.apps).get(name).cloned(),
        }
    }

    fn finish(
        self,
        history: &[String],
        count: u64,
        cwd: &str,
        input: Option<u64>,
    ) -> Result<(), StoreError> {
        let Line {
            session,
            kernel,
            machine,
            store,
            login,
            failed,
            ..
        } = self;
        let new = usize::try_from(count.saturating_sub(session.saved_count))
            .unwrap_or(usize::MAX)
            .min(history.len());
        let session_changed = session.saved_cwd.as_deref() != Some(cwd) || new > 0;
        let mut m = match machine {
            Some(m) => Some(m),
            None if login.is_some() => Some(kernel.lock_machine()),
            None if input.is_none() && !session_changed => return Ok(()),
            None => None,
        };
        let mut st = store.unwrap_or_else(|| lock_store(&kernel.store));
        if let Some(m) = m.as_mut()
            && (m.fs.torn() || m.broken)
        {
            let reload = m.reload(st.as_mut(), kernel.clock.now(), kernel.probe);
            if reload.is_ok() {
                kernel.apps_changed(&m.fs);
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
        let newest = history
            .get(history.len().saturating_sub(new)..)
            .unwrap_or_default();
        let transition = Transition {
            input,
            at: Some(kernel.clock.now()),
            commits,
            files,
            session: session_changed.then(|| SessionWrite {
                key: session.key.clone(),
                cwd: cwd.to_owned(),
                lines: newest.to_vec(),
            }),
            login,
        };
        if transition.is_empty() {
            st.rollback();
            return Ok(());
        }
        (kernel.probe)(Boundary::BeforeCommit);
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
            st.prune_failed(&e);
        }
        drop(st);
        if let Some(mut m) = m {
            m.fs.durable();
            if login.is_some() {
                m.last_login = login;
            }
            if apps {
                kernel.apps_changed(&m.fs);
            }
        }
        session.saved_count = count;
        session.saved_cwd = Some(cwd.to_owned());
        (kernel.probe)(Boundary::AfterCommit);
        Ok(())
    }
}

impl<E: ?Sized> Host for Line<'_, E> {
    type Engine = E;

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
            Ok(()) => self.session.terminal.size(),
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
        Ok(self.peek_login())
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        self.dispatch_text(Syscall::RecordLogin)?;
        self.login = Some(*login);
        Ok(())
    }

    fn running_apps(&mut self) -> usize {
        let _ = self.dispatch(Syscall::RunningApps);
        0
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
        self.fs().read(path)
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
        if self.machine.is_none() {
            return;
        }
        if let Some(parked) = self.fs().end(end) {
            self.session.parked = Some(parked);
        }
    }

    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError> {
        self.dispatch_fs(Syscall::FsResume)?;
        let Some(parked) = self.session.parked.take().filter(|_| keep) else {
            return Ok(());
        };
        self.machine();
        let kernel = self.kernel;
        let store = self.store.get_or_insert_with(|| lock_store(&kernel.store));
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
        if self.dispatch(Syscall::Procs).is_err() {
            return Vec::new();
        }
        let now = self.kernel.clock.monotonic_ms();
        lock(&self.kernel.procs).list(now)
    }

    fn session_id(&mut self) -> u64 {
        let _ = self.dispatch(Syscall::SessionId);
        self.session.id
    }

    fn kill(&mut self, id: u64) -> bool {
        if self.dispatch(Syscall::Kill).is_err() {
            return false;
        }
        lock(&self.kernel.procs).kill(id, self.session.id)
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

    fn app_engine(&self) -> Option<&E> {
        self.dispatch(Syscall::AppEngine).ok()?;
        self.engine
    }
}
