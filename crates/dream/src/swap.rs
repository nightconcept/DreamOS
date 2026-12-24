use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use dream_kernel::host::{
    Accepted, Clock, Entry, FileChange, Recent, Retention, Saved, SavedSession, Store, StoreError,
    Terminals, Transition,
};
use dream_kernel::swap::{self, Event, Info, Module as Shown, Part, Status, Supervise, Supervised};
use dream_kernel::{Opened, Version};
use drsh::{AppSource, Client, Effect, Env, Input, Limits, Size, Time};
use drsh_quickjs::{Interrupt, QuickJs};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::Value as Json;
use sha2::Digest;
use wasmtime::{Engine, Module};

use crate::clock;
use crate::home;
use crate::kernel::{self, HOST_CALLS, HostSide, Shared, Stop};
use crate::shell::{Reach, ShellModule, Shells, Supervisor};
use crate::store::{Journal, Window};
use crate::vm;

/// How long a module just activated is watched: a trap or a failed health
/// check in this time rolls it back.
pub const WATCH: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(1);
const BOUNDARY_WAIT: Duration = Duration::from_secs(10);
const HOLD: Duration = Duration::from_secs(30);
/// The most recent lines a shadow replay runs.
pub const MAX_REPLAY: usize = crate::store::REPLAY_LINES;
const MAX_LOG: usize = 20;
/// The format of a test receipt.
pub const RECEIPT_FORMAT: &str = "dream-receipt/1";

/// The SHA-256 of `bytes`, in lowercase hex.
pub fn sha256(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i.saturating_add(2))?, 16).ok())
        .collect()
}

const TEST_RELEASE_KEY: &str = "67dae053f1113b5e776ca39adad9c547b63e3f8133821fcf69372fc0c58cace9";

fn release_keys() -> Vec<VerifyingKey> {
    let mut keys: Vec<&str> = option_env!("DREAM_RELEASE_PUBLIC_KEY")
        .into_iter()
        .collect();
    if cfg!(debug_assertions) {
        keys.push(TEST_RELEASE_KEY);
    }
    keys.into_iter()
        .filter_map(unhex)
        .filter_map(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .filter_map(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .collect()
}

/// Is `signature` a Dream release's signature of the shell `bytes`?
pub fn signed_for_a_release(bytes: &[u8], signature: &[u8]) -> bool {
    let Ok(signature) = Signature::from_slice(signature) else {
        return false;
    };
    release_keys()
        .iter()
        .any(|key| key.verify(bytes, &signature).is_ok())
}

/// The fixed clock of a shadow replay: the same time in both replays.
pub struct StillClock;

impl Clock for StillClock {
    fn now(&self) -> Time {
        Time {
            unix_ms: 1_767_225_600_000,
            offset_min: 0,
        }
    }

    fn monotonic_ms(&self) -> u64 {
        0
    }
}

/// The terminals of a shadow replay: none, so a `kill` reaches no one.
pub struct NoTerminals;

impl Terminals for NoTerminals {
    fn size(&self, _session: u64) -> Size {
        Size::default()
    }

    fn hang_up(&self, _session: u64) {}
}

#[derive(Default)]
struct Mem {
    files: BTreeMap<String, Entry>,
    seq: u64,
    last_login: Option<drsh::Login>,
    inputs: u64,
}

/// The store of a shadow replay: a copy of the computer's files in
/// memory, which nothing else sees.
#[derive(Clone, Default)]
pub struct MemStore(Arc<Mutex<Mem>>);

impl MemStore {
    fn of(saved: &Saved) -> MemStore {
        let files = saved
            .entries
            .iter()
            .map(|e| (e.path.clone(), e.clone()))
            .collect();
        MemStore(Arc::new(Mutex::new(Mem {
            files,
            seq: saved.seq,
            last_login: saved.last_login,
            inputs: 0,
        })))
    }

    fn mem(&self) -> MutexGuard<'_, Mem> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn files(&self) -> Vec<(String, String)> {
        self.mem()
            .files
            .values()
            .map(|e| (e.path.clone(), e.text.clone()))
            .collect()
    }
}

fn below(path: &str, root: &str) -> bool {
    path == root || root == "/" || path.starts_with(&format!("{root}/"))
}

impl Store for MemStore {
    fn load(&mut self) -> Result<Saved, StoreError> {
        let mem = self.mem();
        Ok(Saved {
            entries: mem.files.values().cloned().collect(),
            seq: mem.seq,
            last_login: mem.last_login,
        })
    }

    fn session(&mut self, _key: &str) -> Result<Option<SavedSession>, StoreError> {
        Ok(None)
    }

    fn history(&mut self, _lines: usize, _bytes: usize) -> Result<Vec<String>, StoreError> {
        Ok(Vec::new())
    }

    fn prune(&mut self, _keep: &Retention) -> Result<(), StoreError> {
        Ok(())
    }

    fn prune_failed(&mut self, _error: &StoreError) {}

    fn accept(&mut self, _input: &Accepted<'_>) -> Result<u64, StoreError> {
        let mut mem = self.mem();
        mem.inputs = mem.inputs.saturating_add(1);
        Ok(mem.inputs)
    }

    fn begin(&mut self) -> Result<(), StoreError> {
        Ok(())
    }

    fn changed_since(&mut self, _seq: u64, _max: usize) -> Result<Recent, StoreError> {
        Ok(Recent::default())
    }

    fn commit(&mut self, transition: &Transition) -> Result<(), StoreError> {
        let mut mem = self.mem();
        for change in &transition.files {
            match change {
                FileChange::Remove(path) => mem.files.retain(|p, _| !below(p, path)),
                FileChange::Put(entry) => {
                    mem.files.insert(entry.path.clone(), entry.clone());
                }
                FileChange::Touch { path, modified } => {
                    if let Some(entry) = mem.files.get_mut(path) {
                        entry.modified = *modified;
                    }
                }
            }
        }
        if let Some(last) = transition.commits.last() {
            mem.seq = last.seq;
        }
        if transition.login.is_some() {
            mem.last_login = transition.login;
        }
        Ok(())
    }

    fn rollback(&mut self) {}
}

#[derive(PartialEq, Eq)]
struct Transcript {
    lines: Vec<String>,
    files: Vec<(String, String)>,
}

struct Receipt {
    golden: BTreeMap<String, String>,
    host_calls: String,
}

/// Check the test receipt of the artifact `module` (`kernel`, `shell` or
/// `supervisor`) whose SHA-256 is `sha`: it is a receipt, for that
/// module, bound to those bytes, and its e2e suite passed (at least one
/// test ran, none failed). `how` says how to get one.
pub fn check_bound_receipt<'a>(
    receipt: Option<&'a Json>,
    module: &str,
    sha: &str,
    how: &str,
) -> Result<&'a Json, String> {
    let Some(receipt) = receipt else {
        return Err(format!("it has no test receipt; {how}"));
    };
    let text = |key: &str| receipt.get(key).and_then(Json::as_str);
    if text("format") != Some(RECEIPT_FORMAT) {
        return Err(format!(
            "its test receipt is not a receipt (`format` is not \"{RECEIPT_FORMAT}\")"
        ));
    }
    if text("module") != Some(module) {
        return Err(format!(
            "its test receipt is for a {}, not a {module}",
            text("module").unwrap_or("nothing"),
        ));
    }
    match text("sha256") {
        Some(bound) if bound == sha => {}
        Some(bound) => {
            return Err(format!(
                "its test receipt is for the artifact {}, not this one ({})",
                short(bound),
                short(sha)
            ));
        }
        None => return Err("its test receipt names no artifact (`sha256`)".to_owned()),
    }
    let suite = receipt.get("suite");
    let count = |key: &str| suite.and_then(|s| s.get(key)).and_then(Json::as_u64);
    let passed = suite.and_then(|s| s.get("result")).and_then(Json::as_str) == Some("pass")
        && count("failed") == Some(0)
        && count("passed").is_some_and(|n| n > 0);
    if !passed {
        return Err("its test receipt does not show a passing e2e suite".to_owned());
    }
    Ok(receipt)
}

fn check_receipt(receipt: Option<&Json>, part: Part, sha: &str) -> Result<Receipt, String> {
    let receipt = check_bound_receipt(
        receipt,
        part.name(),
        sha,
        &format!(
            "`just kernel-release` builds the {} and writes one",
            part.name()
        ),
    )?;
    let text = |key: &str| receipt.get(key).and_then(Json::as_str);
    let Some(host_calls) = text("host_calls") else {
        return Err("its test receipt names no host calls version (`host_calls`)".to_owned());
    };
    let golden = receipt
        .get("golden")
        .and_then(Json::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok(Receipt {
        golden,
        host_calls: host_calls.to_owned(),
    })
}

fn serves(served: &[Version], need: Version) -> bool {
    served
        .iter()
        .any(|v| v.major == need.major && need.minor <= v.minor)
}

fn served_text(served: &[Version]) -> String {
    swap::covered(served)
        .iter()
        .map(Version::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone)]
struct Build {
    sha256: String,
    stored: bool,
    info: Option<Info>,
    module: Option<Module>,
}

impl Build {
    fn is(&self, module: &Module) -> bool {
        self.module
            .as_ref()
            .is_some_and(|m| Module::same(m, module))
    }
}

struct Side {
    running: Build,
    source: &'static str,
    activated: Option<Time>,
    good: Option<Build>,
    watch: Option<Option<Build>>,
}

struct Parts {
    kernel: Side,
    shell: Side,
}

impl Parts {
    fn side(&mut self, part: Part) -> &mut Side {
        match part {
            Part::Kernel => &mut self.kernel,
            Part::Shell => &mut self.shell,
        }
    }
}

/// A module staged through the port.
pub struct Staged {
    pub part: Part,
    pub wasm: Vec<u8>,
    pub receipt: Option<Json>,
    pub signature: Option<Vec<u8>>,
    /// The apps an administrator lets stop working, by name.
    pub override_apps: Option<Vec<String>>,
}

/// Why a stage or a rollback did not happen.
pub enum Refused {
    /// The caller has the agent token, not the administrator capability.
    NotAdmin(String),
    /// A check failed, or the module was rolled back: why.
    Checks(String),
}

pub const NOT_ADMIN: &str = "it needs the administrator capability: send the key in DREAM_HOME/admin as the header `Dream-Admin: <key>` (the agent token is not enough)";

/// What one part, the kernel or the shell, is at boot.
pub struct BootPart {
    /// The SHA-256 of the build that runs, and whether it is stored.
    pub running: (String, bool),
    /// The build a rollback goes back to, if any.
    pub good: Option<(String, bool)>,
    /// `Some` if the build that runs had not finished its watch window
    /// when Dream stopped, so it is watched again: the build that is good
    /// after a rollback in the window.
    pub watched: Option<Option<(String, bool)>>,
}

/// What the computer's kernel and shell are at boot, for the [`Manager`].
pub struct Boot {
    pub kernel: BootPart,
    pub shell: BootPart,
}

enum Watching {
    Kernel(Module),
    Shell(u64),
}

impl Watching {
    fn part(&self) -> Part {
        match self {
            Watching::Kernel(_) => Part::Kernel,
            Watching::Shell(_) => Part::Shell,
        }
    }
}

/// The supervisor's side of kernel and shell swaps for one computer.
///
/// `busy` orders every change of the modules and of their files in
/// `DREAM_HOME`: a stage, a rollback (also an automatic one), and the end
/// of a watch window each hold it.
pub struct Manager {
    dir: PathBuf,
    admin: String,
    engine: Engine,
    kernel: Arc<Shared>,
    shells: Arc<Shells>,
    journal: Mutex<Box<dyn Journal>>,
    parts: Mutex<Parts>,
    busy: Mutex<bool>,
    free: Condvar,
    unsettled: Mutex<Option<String>>,
    wake: (Mutex<()>, Condvar),
    me: Weak<Manager>,
}

fn no_good(part: Part) -> String {
    format!(
        "there is no known good {} to go back to: the {} that runs is the one this Dream booted with",
        part.name(),
        part.name()
    )
}

fn now() -> Time {
    clock::now()
}

fn later(ms: Option<u64>) -> Option<Time> {
    let until = ms?;
    let left = until.saturating_sub(clock::monotonic_ms());
    let now = now();
    Some(Time {
        unix_ms: now
            .unix_ms
            .saturating_add(i64::try_from(left).unwrap_or(i64::MAX)),
        offset_min: now.offset_min,
    })
}

fn source(stored: bool) -> &'static str {
    if stored { "stored" } else { "built-in" }
}

const TRAPPED: &str = "it stopped in its watch window";
const GONE: &str = "the kernel it would roll back from no longer runs: Dream went back already";
const UNDER_WAY: &str = "another swap is under way; roll back when it ends";
const STAGED: &str = "staged/";
const GOOD: &str = "good/";

impl Manager {
    /// The manager of the computer in `dir`, whose kernel and shells run.
    pub fn new(
        dir: PathBuf,
        admin: String,
        engine: Engine,
        kernel: Arc<Shared>,
        shells: Arc<Shells>,
        boot: Boot,
    ) -> Result<Arc<Manager>, String> {
        let journal = crate::store::journal(&dir)?;
        let runs = kernel.what_runs();
        let running_info = kernel::info(&engine, &runs.active)
            .map_err(|e| format!("the kernel does not say what it serves: {e}"))?;
        let kernel_build = |(sha256, stored): (String, bool), module: Option<Module>| Build {
            sha256,
            stored,
            info: module.as_ref().and_then(|m| kernel::info(&engine, m).ok()),
            module,
        };
        let shell_build = |(sha256, stored): (String, bool)| Build {
            sha256,
            stored,
            info: None,
            module: None,
        };
        let kernel_side = Side {
            source: source(boot.kernel.running.1),
            running: Build {
                sha256: boot.kernel.running.0,
                stored: boot.kernel.running.1,
                info: Some(running_info),
                module: Some(runs.active.clone()),
            },
            activated: None,
            good: boot
                .kernel
                .good
                .map(|good| kernel_build(good, runs.good.clone())),
            watch: boot
                .kernel
                .watched
                .map(|fallback| fallback.map(|f| kernel_build(f, runs.fallback.clone()))),
        };
        let shell_side = Side {
            source: source(boot.shell.running.1),
            running: shell_build(boot.shell.running),
            activated: None,
            good: boot.shell.good.map(shell_build),
            watch: boot.shell.watched.map(|fallback| fallback.map(shell_build)),
        };
        let watched = [
            kernel_side
                .watch
                .is_some()
                .then(|| Watching::Kernel(runs.active.clone())),
            shell_side
                .watch
                .is_some()
                .then(|| Watching::Shell(shells.current().0)),
        ];
        let manager = Arc::new_cyclic(|me| Manager {
            dir,
            admin,
            engine,
            kernel: kernel.clone(),
            shells,
            journal: Mutex::new(journal),
            parts: Mutex::new(Parts {
                kernel: kernel_side,
                shell: shell_side,
            }),
            busy: Mutex::new(false),
            free: Condvar::new(),
            unsettled: Mutex::new(None),
            wake: (Mutex::new(()), Condvar::new()),
            me: me.clone(),
        });
        let me = Arc::downgrade(&manager);
        kernel.on_rollback(Box::new(move |why, runs| {
            if let Some(manager) = me.upgrade() {
                manager.settle_the_rollback(why, runs);
            }
        }));
        for watching in watched.into_iter().flatten() {
            eprintln!(
                "dream: the {} that runs had not finished its watch window when Dream stopped; it is watched again for {} s",
                watching.part().name(),
                WATCH.as_secs()
            );
            manager.watch(watching);
        }
        Ok(manager)
    }

    fn settle_the_rollback(&self, why: String, runs: kernel::Runs) {
        *self
            .unsettled
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(why);
        self.wake.1.notify_all();
        {
            let mut busy = self.busy();
            if *busy {
                return;
            }
            *busy = true;
        }
        self.record_the_kernel(runs, "supervisor", TRAPPED);
        *self.busy() = false;
        self.free.notify_all();
    }

    fn settle(&self) {
        self.record_the_kernel(self.kernel.what_runs(), "supervisor", TRAPPED);
    }

    fn record_the_kernel(&self, runs: kernel::Runs, by: &str, why: &str) -> Option<String> {
        let trapped = self
            .unsettled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (by, why) = match &trapped {
            Some(trapped) => ("supervisor", trapped.as_str()),
            None => (by, why),
        };
        let (from, to, in_its_window) = {
            let mut parts = self.parts();
            let side = &mut parts.kernel;
            if side.running.is(&runs.active) {
                return None;
            }
            let known: Vec<Build> = [
                Some(side.running.clone()),
                side.good.clone(),
                side.watch.clone().flatten(),
            ]
            .into_iter()
            .flatten()
            .collect();
            let find = |module: &Module| known.iter().find(|b| b.is(module)).cloned();
            let Some(running) = find(&runs.active) else {
                eprintln!("dream: the kernel that runs is none the supervisor kept a record of");
                return None;
            };
            let in_its_window = side.watch.is_some();
            side.source = source(running.stored);
            side.activated = None;
            let from = std::mem::replace(&mut side.running, running);
            side.good = runs.good.as_ref().and_then(find);
            side.watch = runs.watching.then(|| runs.fallback.as_ref().and_then(find));
            (from.sha256, side.running.sha256.clone(), in_its_window)
        };
        if let Err(e) = self.keep_rollback(Part::Kernel, in_its_window) {
            eprintln!("dream: the kernel rolled back, but {e}");
        }
        self.audit(
            by,
            "rollback",
            Part::Kernel,
            &from,
            &format!("rolled back to {}: {why}", short(&to)),
        );
        Some(to)
    }

    fn has_unsettled(&self) -> bool {
        self.unsettled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn busy(&self) -> MutexGuard<'_, bool> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn one_at_a_time(&self) -> OneAtATime<&Manager> {
        let mut busy = self.busy();
        while *busy {
            busy = self.free.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
        *busy = true;
        drop(busy);
        self.settle();
        OneAtATime { manager: self }
    }

    /// Is `key` the administrator key? Compared in constant time.
    pub fn is_admin(&self, key: Option<&str>) -> bool {
        key.is_some_and(|key| crate::rpc::same_text(key, &self.admin))
    }

    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn audit(&self, by: &str, op: &str, part: Part, sha256: &str, outcome: &str) {
        let event = Event {
            at: now(),
            by: by.to_owned(),
            op: op.to_owned(),
            part,
            sha256: sha256.to_owned(),
            outcome: outcome.to_owned(),
            times: 1,
        };
        let merge =
            (outcome.starts_with("refused: ") && by != "admin" && by != "supervisor").then(|| {
                let who = if by.starts_with("session ") {
                    "session"
                } else {
                    by
                };
                format!("{who}\u{1f}{op}\u{1f}{}\u{1f}{outcome}", part.name())
            });
        let data = serde_json::to_string(&event).unwrap_or_default();
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(e) = journal.audit(&data, event.at.unix_ms, merge.as_deref()) {
            eprintln!("dream: cannot audit a {} {op}: {e}", part.name());
        }
    }

    /// What `kernel status` shows.
    pub fn status(&self) -> Status {
        let kernel_until = later(self.kernel.watched_until_ms());
        let shell_until = later(self.shells.watched_until_ms());
        let shell_abi = self.shells.current().1.abi();
        let log = {
            let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            journal.audits(MAX_LOG).unwrap_or_default()
        };
        let parts = self.parts();
        let shown = |side: &Side, abi: Vec<Version>, host_calls, until| Shown {
            sha256: side.running.sha256.clone(),
            source: side.source.to_owned(),
            abi,
            host_calls,
            activated: side.activated,
            watched_until: until,
            known_good: side.good.as_ref().map(|g| g.sha256.clone()),
        };
        let kernel_info = parts.kernel.running.info.clone();
        Status {
            kernel: shown(
                &parts.kernel,
                kernel_info
                    .as_ref()
                    .map(|i| i.abi.clone())
                    .unwrap_or_default(),
                kernel_info.map(|i| i.host_calls),
                kernel_until,
            ),
            shell: shown(&parts.shell, vec![shell_abi], None, shell_until),
            log: log
                .iter()
                .filter_map(|(data, times)| {
                    let mut event: Event = serde_json::from_str(data).ok()?;
                    event.times = *times;
                    Some(event)
                })
                .collect(),
        }
    }

    /// Stage `staged`, check it, and activate it, for a caller who has the
    /// administrator capability (`admin`) or only the agent token. Every
    /// attempt is audited.
    pub fn stage(&self, admin: bool, staged: Staged) -> Result<String, Refused> {
        let sha = sha256(&staged.wasm);
        let part = staged.part;
        if !admin {
            self.audit(
                "agent",
                "stage",
                part,
                &sha,
                &format!("refused: {NOT_ADMIN}"),
            );
            return Err(Refused::NotAdmin(NOT_ADMIN.to_owned()));
        }
        let held = self.one_at_a_time();
        let done = self.still_watched(part).and_then(|()| match part {
            Part::Kernel => self.stage_kernel(&held, &staged, &sha),
            Part::Shell => self.stage_shell(&staged, &sha),
        });
        match done {
            Ok((text, outcome)) => {
                self.audit("admin", "stage", part, &sha, &outcome);
                Ok(text)
            }
            Err(why) => {
                self.audit("admin", "stage", part, &sha, &format!("refused: {why}"));
                Err(Refused::Checks(why))
            }
        }
    }

    fn still_watched(&self, part: Part) -> Result<(), String> {
        let until = match part {
            Part::Kernel => self.kernel.watched_until_ms(),
            Part::Shell => self.shells.watched_until_ms(),
        };
        let unsettled = self.parts().side(part).watch.is_some();
        let Some(until) = until.or(unsettled.then_some(0)) else {
            return Ok(());
        };
        let left = until.saturating_sub(clock::monotonic_ms()).div_ceil(1000);
        Err(format!(
            "the {} that runs is still in its watch window ({left} s left), so it is not known good yet; stage again when the window ends",
            part.name()
        ))
    }

    fn installed_apps(saved: &Saved) -> Vec<(String, Version)> {
        let engine = QuickJs::new(Interrupt::default());
        let env = Env {
            now: StillClock.now(),
            seed: 0,
            limits: Limits {
                time: dream_kernel::budget::CALL_TIME,
                memory: dream_kernel::budget::MEMORY,
            },
        };
        saved
            .entries
            .iter()
            .filter_map(|e| {
                let name = e.path.strip_prefix("/apps/")?.strip_suffix("/main.ts")?;
                drsh::is_app_name(name).then(|| (name.to_owned(), e))
            })
            .filter_map(|(name, e)| {
                let source = AppSource {
                    name: name.clone(),
                    path: e.path.clone(),
                    text: e.text.clone(),
                };
                let loaded = engine.load(&source, env).ok()?;
                Some((name, loaded.info().abi))
            })
            .collect()
    }

    fn snapshot(&self) -> Result<(Saved, Window), String> {
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        let saved = journal
            .snapshot()
            .map_err(|e| format!("cannot read the computer for the checks: {e}"))?;
        let window = journal
            .replay_window(MAX_REPLAY)
            .map_err(|e| format!("cannot read the journal for the shadow replay: {e}"))?;
        Ok((saved, window))
    }

    fn stage_kernel<M: std::ops::Deref<Target = Manager>>(
        &self,
        held: &OneAtATime<M>,
        staged: &Staged,
        sha: &str,
    ) -> Result<(String, String), String> {
        let module = vm::compile(&self.engine, &staged.wasm)?;
        let info = kernel::info(&self.engine, &module)?;
        let receipt = check_receipt(staged.receipt.as_ref(), Part::Kernel, sha)?;
        if let Some(why) = dream_kernel::host::refusal(info.host_calls, HOST_CALLS) {
            return Err(format!(
                "its host calls do not match the supervisor ({why}, decision 0011)"
            ));
        }
        if receipt.host_calls != info.host_calls.to_string() {
            return Err(format!(
                "its test receipt is for host calls {}, and it needs {}",
                receipt.host_calls, info.host_calls
            ));
        }
        let shell = self.shells.current().1;
        if !serves(&info.abi, shell.abi()) {
            return Err(format!(
                "the shell needs syscall ABI {}, and this kernel serves {}; the sealed shell would stop working",
                shell.abi(),
                served_text(&info.abi)
            ));
        }
        let (saved, window) = self.snapshot()?;
        let stopping: Vec<(String, Version)> = Self::installed_apps(&saved)
            .into_iter()
            .filter(|(_, need)| !serves(&info.abi, *need))
            .collect();
        let mut outcome = "activated".to_owned();
        if !stopping.is_empty() {
            let mut names: Vec<String> = stopping.iter().map(|(n, _)| n.clone()).collect();
            names.sort();
            let named = staged.override_apps.clone().map(|mut apps| {
                apps.sort();
                apps.dedup();
                apps
            });
            let listed = stopping
                .iter()
                .map(|(name, need)| format!("`{name}` (needs {need})"))
                .collect::<Vec<_>>()
                .join(", ");
            if named.as_ref() != Some(&names) {
                return Err(format!(
                    "these installed apps would stop working: {listed}; this kernel serves {}. An administrator may go on anyway by naming each of them, and only them, in `override`",
                    served_text(&info.abi)
                ));
            }
            outcome = format!(
                "activated, with an override for the apps that stop working: {}",
                names.join(", ")
            );
        }
        for version in swap::covered(&info.abi) {
            let key = version.to_string();
            if receipt.golden.get(&key).map(String::as_str) != Some("pass") {
                return Err(format!(
                    "its test receipt has no passing ABI golden tests for {key}, a version it serves"
                ));
            }
        }
        let active = self.kernel.active();
        let before = self.replay(&active, &shell, &window)?;
        let after = self.replay(&module, &shell, &window)?;
        compare(&before, &after, &window.lines)?;
        let Some(reserved) = self.kernel.reserve() else {
            return Err("another swap is under way".to_owned());
        };
        self.kernel
            .swap(&reserved, &module, BOUNDARY_WAIT, Some(WATCH))
            .map_err(|why| format!("it did not activate: {why}"))?;
        self.activated(
            Part::Kernel,
            Build {
                sha256: sha.to_owned(),
                stored: true,
                info: Some(info),
                module: Some(module.clone()),
            },
        );
        drop(reserved);
        let still_runs = || Module::same(&self.kernel.active(), &module);
        if crate::fault::hold_keep() {
            eprintln!("dream: test: the stage holds before it keeps the new kernel's files");
            self.hold_while(still_runs, HOLD);
        }
        let receipt_text = staged
            .receipt
            .as_ref()
            .map(Json::to_string)
            .unwrap_or_default();
        if let Err(e) = Self::keep_staged(
            &self.dir,
            Part::Kernel,
            &staged.wasm,
            &[("kernel.receipt.json", receipt_text.as_bytes())],
        ) {
            eprintln!("dream: the new kernel runs, but {e}");
        }
        if !still_runs() {
            return Err("it was activated, then stopped in its watch window, so Dream went back to the last known good kernel".to_owned());
        }
        if let Err(why) = self.kernel.health() {
            if !still_runs() {
                return Err(format!(
                    "it was activated, then stopped in its health check ({why}), so Dream went back to the last known good kernel"
                ));
            }
            return Err(
                match self.roll_back_kernel_once_from_what_runs(
                    held,
                    None,
                    (&module, sha),
                    "supervisor",
                    &format!("it failed its health check ({why})"),
                ) {
                    Ok(_) => format!(
                        "it was activated, then failed its health check ({why}), so Dream rolled back to the last known good kernel"
                    ),
                    Err(_) if !still_runs() => format!(
                        "it was activated, then stopped in its health check ({why}), so Dream went back to the last known good kernel"
                    ),
                    Err(_) => {
                        self.watch(Watching::Kernel(module));
                        format!(
                            "it was activated, then failed its health check ({why}); the rollback did not happen yet (`kernel status` shows why), and the watch goes on"
                        )
                    }
                },
            );
        }
        self.watch(Watching::Kernel(module));
        Ok((
            format!(
                "activated the kernel {}; it is watched for {} s, and a trap or a failed health check in that time rolls it back",
                short(sha),
                WATCH.as_secs()
            ),
            outcome,
        ))
    }

    fn stage_shell(&self, staged: &Staged, sha: &str) -> Result<(String, String), String> {
        let signed = staged
            .signature
            .as_deref()
            .is_some_and(|signature| signed_for_a_release(&staged.wasm, signature));
        if !signed {
            return Err(
                "the shell is sealed: this shell is not signed for a Dream release (its `signature` must be the Dream release key's), so the shell that runs stays".to_owned(),
            );
        }
        let candidate = Arc::new(ShellModule::new(&self.engine, &staged.wasm)?);
        check_receipt(staged.receipt.as_ref(), Part::Shell, sha)?;
        let served = self
            .parts()
            .kernel
            .running
            .info
            .as_ref()
            .map(|i| i.abi.clone())
            .unwrap_or_default();
        if !serves(&served, candidate.abi()) {
            return Err(format!(
                "it needs syscall ABI {}, and the kernel serves {}",
                candidate.abi(),
                served_text(&served)
            ));
        }
        let (_, window) = self.snapshot()?;
        let kernel = self.kernel.active();
        let shell = self.shells.current().1;
        let before = self.replay(&kernel, &shell, &window)?;
        let after = self.replay(&kernel, &candidate, &window)?;
        compare(&before, &after, &window.lines)?;
        self.shells.swap(candidate, Some(WATCH));
        let generation = self.shells.current().0;
        self.activated(
            Part::Shell,
            Build {
                sha256: sha.to_owned(),
                stored: true,
                info: None,
                module: None,
            },
        );
        let receipt_text = staged
            .receipt
            .as_ref()
            .map(Json::to_string)
            .unwrap_or_default();
        let signature = staged.signature.clone().unwrap_or_default();
        if let Err(e) = Self::keep_staged(
            &self.dir,
            Part::Shell,
            &staged.wasm,
            &[
                ("shell.wasm.sig", signature.as_slice()),
                ("shell.receipt.json", receipt_text.as_bytes()),
            ],
        ) {
            eprintln!("dream: the new shell runs, but {e}");
        }
        self.watch(Watching::Shell(generation));
        Ok((
            format!(
                "activated the shell {}; each session takes it at its next line, and it is watched for {} s",
                short(sha),
                WATCH.as_secs()
            ),
            "activated".to_owned(),
        ))
    }

    fn activated(&self, part: Part, build: Build) {
        let mut parts = self.parts();
        let side = parts.side(part);
        let previous = std::mem::replace(&mut side.running, build);
        side.source = "staged";
        side.activated = Some(now());
        side.watch = Some(side.good.replace(previous));
    }

    fn files_of(part: Part) -> [&'static str; 3] {
        match part {
            Part::Kernel => ["kernel.wasm", "kernel.receipt.json", "kernel.wasm.sig"],
            Part::Shell => ["shell.wasm", "shell.receipt.json", "shell.wasm.sig"],
        }
    }

    fn remove_files(dir: &std::path::Path, part: Part, at: &str) -> Result<(), String> {
        for name in Self::files_of(part) {
            home::remove_module(dir, &format!("{at}{name}"))?;
        }
        Ok(())
    }

    /// Drop the build in `staged/`.
    pub fn drop_staged(dir: &std::path::Path, part: Part) -> Result<(), String> {
        Self::remove_files(dir, part, STAGED)
    }

    fn keep_staged(
        dir: &std::path::Path,
        part: Part,
        wasm: &[u8],
        extra: &[(&str, &[u8])],
    ) -> Result<(), String> {
        Self::remove_files(dir, part, STAGED)?;
        for (name, bytes) in extra {
            home::write_module(dir, &format!("{STAGED}{name}"), bytes)?;
        }
        home::write_module(dir, &format!("{STAGED}{}", Self::files_of(part)[0]), wasm)
    }

    fn promote(dir: &std::path::Path, part: Part, active_stored: bool) -> Result<(), String> {
        let [module, ..] = Self::files_of(part);
        Self::remove_files(dir, part, GOOD)?;
        if active_stored {
            for name in Self::files_of(part) {
                match home::read_module(dir, name) {
                    Some(Ok(bytes)) => home::write_module(dir, &format!("{GOOD}{name}"), &bytes)?,
                    Some(Err(e)) => return Err(e),
                    None => {}
                }
            }
        }
        for name in Self::files_of(part).into_iter().rev() {
            match home::read_module(dir, &format!("{STAGED}{name}")) {
                Some(Ok(bytes)) => home::write_module(dir, name, &bytes)?,
                Some(Err(e)) => return Err(e),
                None if name == module => {
                    return Err(format!("there is no {STAGED}{module} to make active"));
                }
                None => home::remove_module(dir, name)?,
            }
        }
        Self::remove_files(dir, part, STAGED)
    }

    fn keep_rollback(&self, part: Part, in_its_window: bool) -> Result<(), String> {
        if in_its_window {
            return Self::remove_files(&self.dir, part, STAGED);
        }
        for name in Self::files_of(part) {
            match home::read_module(&self.dir, &format!("{GOOD}{name}")) {
                Some(Ok(bytes)) => home::write_module(&self.dir, name, &bytes)?,
                Some(Err(e)) => return Err(e),
                None => home::remove_module(&self.dir, name)?,
            }
        }
        Self::remove_files(&self.dir, part, GOOD)
    }

    fn rolled_back(&self, part: Part, by: &str, why: &str) {
        let (from, to, in_its_window) = {
            let mut parts = self.parts();
            let side = parts.side(part);
            let from = side.running.sha256.clone();
            let watch = side.watch.take();
            let in_its_window = watch.is_some();
            let good = side.good.take();
            if let Some(good) = &good {
                side.running = good.clone();
                side.source = source(good.stored);
                side.activated = None;
            }
            side.good = watch.flatten();
            (from, good, in_its_window)
        };
        if let Err(e) = self.keep_rollback(part, in_its_window) {
            eprintln!("dream: the {} rolled back, but {e}", part.name());
        }
        let to = to.map_or_else(String::new, |g| format!(" to {}", short(&g.sha256)));
        self.audit(
            by,
            "rollback",
            part,
            &from,
            &format!("rolled back{to}: {why}"),
        );
    }

    fn roll_back_kernel_once_from_what_runs<M: std::ops::Deref<Target = Manager>>(
        &self,
        _held: &OneAtATime<M>,
        reserved: Option<kernel::Reservation>,
        (from, sha): (&Module, &str),
        by: &str,
        why: &str,
    ) -> Result<String, String> {
        self.settle();
        let refuse = |why: &str| {
            self.audit(
                by,
                "rollback",
                Part::Kernel,
                sha,
                &format!("refused: {why}"),
            );
            Err(why.to_owned())
        };
        if !Module::same(&self.kernel.active(), from) {
            return refuse(GONE);
        }
        let Some(reserved) = reserved.or_else(|| self.kernel.reserve()) else {
            return refuse(UNDER_WAY);
        };
        let rolled = self.kernel.roll_back(&reserved, from, BOUNDARY_WAIT);
        self.record_the_kernel(self.kernel.what_runs(), by, why);
        drop(reserved);
        match rolled {
            Ok(Some(_)) => Ok(self.running_sha(Part::Kernel)),
            Ok(None) if !Module::same(&self.kernel.active(), from) => refuse(GONE),
            Ok(None) => refuse(&no_good(Part::Kernel)),
            Err(e) => refuse(&e),
        }
    }

    fn roll_back_shell_now(&self, by: &str, why: &str) -> Option<String> {
        let good = self.shells.good()?;
        let sha = good.sha256().to_owned();
        self.shells.swap(good, None);
        self.rolled_back(Part::Shell, by, why);
        Some(sha)
    }

    fn running_sha(&self, part: Part) -> String {
        self.parts().side(part).running.sha256.clone()
    }

    /// `kernel.rollback` through the port: go back to the last known good
    /// module of `part` now. Audited.
    pub fn rollback(&self, admin: bool, part: Part) -> Result<String, Refused> {
        let sha = self.running_sha(part);
        if !admin {
            self.audit(
                "agent",
                "rollback",
                part,
                &sha,
                &format!("refused: {NOT_ADMIN}"),
            );
            return Err(Refused::NotAdmin(NOT_ADMIN.to_owned()));
        }
        let held = self.one_at_a_time();
        self.rollback_by(&held, "admin", part)
            .map_err(Refused::Checks)
    }

    fn rollback_by<M: std::ops::Deref<Target = Manager>>(
        &self,
        held: &OneAtATime<M>,
        by: &str,
        part: Part,
    ) -> Result<String, String> {
        let sha = self.running_sha(part);
        let has_good = match part {
            Part::Kernel => self.kernel.good().is_some(),
            Part::Shell => self.shells.good().is_some(),
        };
        if !has_good {
            let why = no_good(part);
            self.audit(by, "rollback", part, &sha, &format!("refused: {why}"));
            return Err(why);
        }
        let to = match part {
            Part::Kernel => {
                let from = self.kernel.active();
                return self
                    .roll_back_kernel_once_from_what_runs(
                        held,
                        None,
                        (&from, &sha),
                        by,
                        "asked for",
                    )
                    .map(|to| {
                        format!(
                            "rolled the kernel back to the last known good one, {}",
                            short(&to)
                        )
                    });
            }
            Part::Shell => self.roll_back_shell_now(by, "asked for"),
        };
        match to {
            Some(to) => Ok(format!(
                "rolled the {} back to the last known good one, {}",
                part.name(),
                short(&to)
            )),
            None => Err(format!(
                "the {} did not roll back; `kernel status` shows why",
                part.name()
            )),
        }
    }

    /// A line of a session that runs `generation` of the shell trapped:
    /// if that shell is in its watch window, go back to the last known
    /// good one.
    pub fn shell_trapped(&self, generation: u64, session: u64) {
        if self.shells.current().0 != generation || self.shells.watched_until_ms().is_none() {
            return;
        }
        let _one_at_a_time = self.one_at_a_time();
        if self.shells.current().0 == generation && self.shells.watched_until_ms().is_some() {
            self.roll_back_shell_now(
                "supervisor",
                &format!("it stopped in a line of session {session} in its watch window"),
            );
        }
    }

    fn hold_while(&self, holds: impl Fn() -> bool, within: Duration) {
        let end = clock::monotonic_ms()
            .saturating_add(u64::try_from(within.as_millis()).unwrap_or(u64::MAX));
        while holds() && clock::monotonic_ms() < end {
            self.wait_a_check();
        }
    }

    fn wait_a_check(&self) {
        let (lock, wake) = &self.wake;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = wake.wait_timeout(guard, CHECK_EVERY);
    }

    fn watch(&self, watching: Watching) {
        let Some(me) = self.me.upgrade() else {
            return;
        };
        let part = watching.part();
        let watcher = std::thread::Builder::new()
            .name(format!("dream-watch-{}", part.name()))
            .stack_size(vm::THREAD_STACK)
            .spawn(move || me.watch_window(&watching));
        if let Err(e) = watcher {
            eprintln!("dream: cannot watch the new {}: {e}", part.name());
        }
    }

    fn still_runs(&self, watching: &Watching) -> bool {
        match watching {
            Watching::Kernel(module) => Module::same(&self.kernel.active(), module),
            Watching::Shell(generation) => self.shells.current().0 == *generation,
        }
    }

    fn in_its_window(&self, part: Part) -> bool {
        match part {
            Part::Kernel => self.kernel.watched_until_ms().is_some(),
            Part::Shell => self.shells.watched_until_ms().is_some(),
        }
    }

    fn watch_window(&self, watching: &Watching) {
        let part = watching.part();
        loop {
            self.wait_a_check();
            if !self.still_runs(watching) {
                return;
            }
            if !self.in_its_window(part) {
                let _held = self.one_at_a_time();
                self.proven(watching);
                return;
            }
            let health = match part {
                Part::Kernel => self.kernel.health(),
                Part::Shell => self.shell_health(),
            };
            let Err(why) = health else {
                continue;
            };
            let held = self.one_at_a_time();
            if !self.still_runs(watching) || !self.in_its_window(part) {
                continue;
            }
            let why = format!("it failed its health check ({why})");
            let rolled = match watching {
                Watching::Kernel(module) => self
                    .roll_back_kernel_once_from_what_runs(
                        &held,
                        None,
                        (module, &self.running_sha(Part::Kernel)),
                        "supervisor",
                        &why,
                    )
                    .is_ok(),
                Watching::Shell(_) => self.roll_back_shell_now("supervisor", &why).is_some(),
            };
            if rolled {
                return;
            }
        }
    }

    fn proven(&self, watching: &Watching) {
        let part = watching.part();
        match watching {
            Watching::Kernel(module) => {
                if !self.kernel.end_watch_of(module) {
                    return;
                }
            }
            Watching::Shell(_) => {
                if !self.still_runs(watching) {
                    return;
                }
                self.shells.end_watch();
            }
        }
        let active_stored = {
            let mut parts = self.parts();
            let side = parts.side(part);
            side.watch = None;
            side.good.as_ref().is_some_and(|g| g.stored)
        };
        if let Err(e) = Self::promote(&self.dir, part, active_stored) {
            eprintln!(
                "dream: the {} passed its watch window, but {e}",
                part.name()
            );
        }
    }

    fn shell_health(&self) -> Result<(), String> {
        let shell = self.shells.current().1;
        let reach = Reach {
            session: 0,
            kind: Client::Browser,
            kernel: None,
            supervisor: None,
            console: None,
            shadow: true,
        };
        let mut probe = shell.start(reach, QuickJs::new(Interrupt::default()))?;
        probe.start(Vec::new(), None)
    }

    fn replay(
        &self,
        kernel: &Module,
        shell: &ShellModule,
        window: &Window,
    ) -> Result<Transcript, String> {
        let store = MemStore::of(&window.before);
        let side = HostSide::shadow(
            Box::new(store.clone()),
            Arc::new(StillClock),
            Arc::new(NoTerminals),
        );
        let (shadow, _) = Shared::boot(&self.engine, kernel.clone(), None, side, shell.abi(), None)
            .map_err(|e| match e {
                kernel::BootFailure::Kernel(why)
                | kernel::BootFailure::Store(why)
                | kernel::BootFailure::Layout(why) => {
                    format!("it does not boot in the shadow replay: {why}")
                }
            })?;
        let shadow = Arc::new(shadow);
        let mut sessions: BTreeMap<String, (u64, crate::shell::ShellVm)> = BTreeMap::new();
        let mut out = Vec::new();
        for (key, line) in &window.lines {
            if !sessions.contains_key(key) {
                let fresh = format!("{:032x}", sessions.len().saturating_add(1));
                let opened: Opened = match shadow.open(None, fresh, Client::Browser) {
                    Ok(Ok(opened)) => opened,
                    _ => return Err("the shadow replay cannot open a session".to_owned()),
                };
                let reach = Reach {
                    session: opened.id,
                    kind: Client::Browser,
                    kernel: Some(shadow.clone()),
                    supervisor: None,
                    console: None,
                    shadow: true,
                };
                let mut vm = shell.start(reach, QuickJs::new(Interrupt::default()))?;
                vm.start(opened.history, None)?;
                run(
                    &shadow,
                    &mut vm,
                    opened.id,
                    crate::session::start_input(Client::Browser),
                );
                sessions.insert(key.clone(), (opened.id, vm));
            }
            let Some((id, vm)) = sessions.get_mut(key) else {
                continue;
            };
            out.push(run(&shadow, vm, *id, Input::Keys(format!("{line}\r"))));
        }
        for (id, _) in sessions.values() {
            shadow.close(*id);
        }
        Ok(Transcript {
            lines: out,
            files: store.files(),
        })
    }
}

fn run(kernel: &Shared, vm: &mut crate::shell::ShellVm, id: u64, input: Input) -> String {
    let mut out = String::new();
    let mut next = Some(input);
    let mut steps = 0u32;
    while let Some(input) = next.take() {
        steps = steps.saturating_add(1);
        if steps > 64 {
            out.push_str("<the replay stopped: too many steps>");
            break;
        }
        let since = match kernel.begin(id, &input, false) {
            Ok(Ok(since)) => since,
            Ok(Err(e)) => {
                out.push_str(&format!("<store: {e}>"));
                break;
            }
            Err(stop) => {
                out.push_str(&format!("<kernel: {stop:?}>"));
                break;
            }
        };
        match vm.update(input, since, None) {
            Ok(updated) => {
                if let Err(stop) = kernel.finish(id, &updated.left) {
                    out.push_str(&format!("<kernel: {stop:?}>"));
                    break;
                }
                for effect in updated.effects {
                    match effect {
                        Effect::Output(text) => out.push_str(&text),
                        Effect::Reply(reply) => {
                            out.push_str(&serde_json::to_string(&reply).unwrap_or_default());
                        }
                        Effect::Timer { id, .. } => next = Some(Input::Timer(id)),
                        Effect::Surface(_) => {}
                    }
                }
                if next.is_none() && updated.left.more {
                    next = Some(Input::Keys(String::new()));
                }
            }
            Err(fault) => {
                let _: Result<(), Stop> = kernel.abort(id);
                let _ = vm.restore();
                out.push_str(&format!("<fault: {fault:?}>"));
                break;
            }
        }
    }
    out
}

fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            if c != '\r' {
                out.push(c);
            }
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
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn plain_cut(text: &str) -> String {
    let plain = unescaped(text);
    let trimmed = plain.trim();
    let mut cut: String = trimmed.chars().take(160).collect();
    if trimmed.chars().nth(160).is_some() {
        cut.push('…');
    }
    cut
}

fn compare(
    before: &Transcript,
    after: &Transcript,
    lines: &[(String, String)],
) -> Result<(), String> {
    for (i, (a, b)) in before.lines.iter().zip(&after.lines).enumerate() {
        if a != b {
            let line = lines.get(i).map_or("", |(_, line)| line.as_str());
            return Err(format!(
                "its shadow replay of recent lines differs from the kernel that runs, at `{}`: it gives {:?}, where the kernel that runs gives {:?}",
                crate::rpc::shown(line),
                plain_cut(b),
                plain_cut(a)
            ));
        }
    }
    if before.files != after.files {
        let differs = before
            .files
            .iter()
            .zip(&after.files)
            .find(|(a, b)| a != b)
            .map_or_else(|| "a file".to_owned(), |((path, _), _)| format!("`{path}`"));
        return Err(format!(
            "its shadow replay of recent lines leaves different files from the kernel that runs ({differs})"
        ));
    }
    Ok(())
}

impl Supervisor for Manager {
    fn supervise(
        &self,
        session: u64,
        kind: Client,
        call: &Supervise,
    ) -> Result<Supervised, String> {
        match call {
            Supervise::Status => Ok(Supervised::Status(Box::new(self.status()))),
            Supervise::Rollback { part } => {
                let by = format!("session {session}");
                let sha = self.running_sha(*part);
                if kind == Client::Agent {
                    let why = "an agent's session cannot roll back a module: an administrator does it through the port (`kernel.rollback`, with the header `Dream-Admin`)";
                    self.audit(&by, "rollback", *part, &sha, &format!("refused: {why}"));
                    return Err(why.to_owned());
                }
                match part {
                    Part::Shell => {
                        let Some(held) = OneAtATime::try_hold(self) else {
                            self.audit(
                                &by,
                                "rollback",
                                Part::Shell,
                                &sha,
                                &format!("refused: {UNDER_WAY}"),
                            );
                            return Err(UNDER_WAY.to_owned());
                        };
                        self.rollback_by(&held, &by, Part::Shell)
                            .map(Supervised::Done)
                    }
                    Part::Kernel => self.roll_back_kernel_after_the_line(by, sha),
                }
            }
        }
    }
}

impl Manager {
    fn roll_back_kernel_after_the_line(
        &self,
        by: String,
        sha: String,
    ) -> Result<Supervised, String> {
        if self.kernel.good().is_none() {
            let why = "there is no known good kernel to go back to: the kernel that runs is the one this Dream booted with";
            self.audit(
                &by,
                "rollback",
                Part::Kernel,
                &sha,
                &format!("refused: {why}"),
            );
            return Err(why.to_owned());
        }
        let Some(me) = self.me.upgrade() else {
            return Err("the supervisor is stopping".to_owned());
        };
        let refuse = |why: &str| {
            self.audit(
                &by,
                "rollback",
                Part::Kernel,
                &sha,
                &format!("refused: {why}"),
            );
            Err(why.to_owned())
        };
        let Some(held) = OneAtATime::try_hold(me) else {
            return refuse(UNDER_WAY);
        };
        let Some(reserved) = self.kernel.reserve() else {
            return refuse(UNDER_WAY);
        };
        let from = self.kernel.active();
        let roller = std::thread::Builder::new()
            .name("dream-rollback".to_owned())
            .stack_size(vm::THREAD_STACK)
            .spawn(move || {
                let me = &*held.manager;
                if let Err(why) = me.roll_back_kernel_once_from_what_runs(
                    &held,
                    Some(reserved),
                    (&from, &sha),
                    &by,
                    "asked for",
                ) {
                    eprintln!("dream: the kernel did not roll back: {why}");
                }
            });
        match roller {
            Ok(_) => Ok(Supervised::Done(
                "the kernel rolls back to the last known good one when this line ends".to_owned(),
            )),
            Err(e) => Err(format!("cannot start the rollback: {e}")),
        }
    }
}

struct OneAtATime<M: std::ops::Deref<Target = Manager>> {
    manager: M,
}

/// Kernel and shell swaps held off while the supervisor upgrades
/// ([`Manager::hold`]). Dropping it lets them go on.
pub struct Hold {
    _held: OneAtATime<Arc<Manager>>,
}

impl Manager {
    /// Hold every stage, rollback and end of a watch window off, for a
    /// supervisor upgrade (F9-06). `None` if one is under way.
    pub fn hold(self: &Arc<Self>) -> Option<Hold> {
        OneAtATime::try_hold(self.clone()).map(|held| Hold { _held: held })
    }
}

impl<M: std::ops::Deref<Target = Manager>> OneAtATime<M> {
    fn try_hold(manager: M) -> Option<OneAtATime<M>> {
        {
            let mut busy = manager.busy();
            if *busy {
                return None;
            }
            *busy = true;
        }
        manager.settle();
        Some(OneAtATime { manager })
    }
}

impl<M: std::ops::Deref<Target = Manager>> Drop for OneAtATime<M> {
    fn drop(&mut self) {
        let manager = &*self.manager;
        manager.settle();
        *manager.busy() = false;
        manager.free.notify_all();
        if manager.has_unsettled() {
            drop(OneAtATime::try_hold(manager));
        }
    }
}
