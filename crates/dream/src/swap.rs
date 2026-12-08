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
use crate::store::Journal;
use crate::vm;

/// How long a module just activated is watched: a trap or a failed health
/// check in this time rolls it back.
pub const WATCH: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(1);
const BOUNDARY_WAIT: Duration = Duration::from_secs(10);
/// The most recent lines a shadow replay runs.
pub const MAX_REPLAY: usize = 64;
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
    host_calls: Option<String>,
}

fn check_receipt(receipt: Option<&Json>, part: Part, sha: &str) -> Result<Receipt, String> {
    let Some(receipt) = receipt else {
        return Err(format!(
            "it has no test receipt; `just kernel-release` builds the {} and writes one",
            part.name()
        ));
    };
    let text = |key: &str| receipt.get(key).and_then(Json::as_str);
    if text("format") != Some(RECEIPT_FORMAT) {
        return Err(format!(
            "its test receipt is not a receipt (`format` is not \"{RECEIPT_FORMAT}\")"
        ));
    }
    if text("module") != Some(part.name()) {
        return Err(format!(
            "its test receipt is for a {}, not a {}",
            text("module").unwrap_or("nothing"),
            part.name()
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
    let passed = suite.and_then(|s| s.get("result")).and_then(Json::as_str) == Some("pass")
        && suite.and_then(|s| s.get("failed")).and_then(Json::as_u64) == Some(0);
    if !passed {
        return Err("its test receipt does not show a passing e2e suite".to_owned());
    }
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
        host_calls: text("host_calls").map(str::to_owned),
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
struct Good {
    sha256: String,
    stored: bool,
}

struct Running {
    sha256: String,
    source: &'static str,
    activated: Option<Time>,
}

struct Parts {
    kernel: Running,
    kernel_info: Info,
    kernel_good: Option<Good>,
    kernel_good_info: Option<Info>,
    shell: Running,
    shell_good: Option<Good>,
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

const NOT_ADMIN: &str = "it needs the administrator capability: send the key in DREAM_HOME/admin as the header `Dream-Admin: <key>` (the agent token is not enough)";

/// What the computer's kernel and shell are at boot, for the [`Manager`].
pub struct Boot {
    pub kernel_sha256: String,
    pub kernel_stored: bool,
    pub kernel_good: Option<(String, bool)>,
    pub shell_stored: bool,
    pub shell_good: Option<(String, bool)>,
}

/// The supervisor's side of kernel and shell swaps for one computer.
pub struct Manager {
    dir: PathBuf,
    admin: String,
    engine: Engine,
    kernel: Arc<Shared>,
    shells: Arc<Shells>,
    journal: Mutex<Box<dyn Journal>>,
    parts: Mutex<Parts>,
    busy: Mutex<()>,
    wake: (Mutex<()>, Condvar),
    me: Weak<Manager>,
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
        let kernel_info = kernel::info(&engine, &kernel.active())
            .map_err(|e| format!("the kernel does not say what it serves: {e}"))?;
        let shell_sha = shells.current().1.sha256().to_owned();
        let good = |g: Option<(String, bool)>| g.map(|(sha256, stored)| Good { sha256, stored });
        let parts = Parts {
            kernel: Running {
                sha256: boot.kernel_sha256,
                source: if boot.kernel_stored {
                    "stored"
                } else {
                    "built-in"
                },
                activated: None,
            },
            kernel_info,
            kernel_good: good(boot.kernel_good),
            kernel_good_info: kernel
                .good()
                .and_then(|good| kernel::info(&engine, &good).ok()),
            shell: Running {
                sha256: shell_sha,
                source: if boot.shell_stored {
                    "stored"
                } else {
                    "built-in"
                },
                activated: None,
            },
            shell_good: good(boot.shell_good),
        };
        let manager = Arc::new_cyclic(|me| Manager {
            dir,
            admin,
            engine,
            kernel: kernel.clone(),
            shells,
            journal: Mutex::new(journal),
            parts: Mutex::new(parts),
            busy: Mutex::new(()),
            wake: (Mutex::new(()), Condvar::new()),
            me: me.clone(),
        });
        let me = Arc::downgrade(&manager);
        kernel.on_rollback(Box::new(move |why| {
            if let Some(manager) = me.upgrade() {
                manager.rolled_back(Part::Kernel, "supervisor", &why);
            }
        }));
        Ok(manager)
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
        };
        let data = serde_json::to_string(&event).unwrap_or_default();
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(e) = journal.audit(&data, event.at.unix_ms) {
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
        Status {
            kernel: Shown {
                sha256: parts.kernel.sha256.clone(),
                source: parts.kernel.source.to_owned(),
                abi: parts.kernel_info.abi.clone(),
                host_calls: Some(parts.kernel_info.host_calls),
                activated: parts.kernel.activated,
                watched_until: kernel_until,
                known_good: parts.kernel_good.as_ref().map(|g| g.sha256.clone()),
            },
            shell: Shown {
                sha256: parts.shell.sha256.clone(),
                source: parts.shell.source.to_owned(),
                abi: vec![shell_abi],
                host_calls: None,
                activated: parts.shell.activated,
                watched_until: shell_until,
                known_good: parts.shell_good.as_ref().map(|g| g.sha256.clone()),
            },
            log: log
                .iter()
                .filter_map(|data| serde_json::from_str(data).ok())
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
        let _one_at_a_time = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let done = match part {
            Part::Kernel => self.stage_kernel(&staged, &sha),
            Part::Shell => self.stage_shell(&staged, &sha),
        };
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

    fn snapshot(&self) -> Result<(Saved, Vec<(String, String)>), String> {
        let mut journal = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        let saved = journal
            .snapshot()
            .map_err(|e| format!("cannot read the computer for the checks: {e}"))?;
        let lines = journal
            .recent_lines(MAX_REPLAY)
            .map_err(|e| format!("cannot read the journal for the shadow replay: {e}"))?;
        Ok((saved, lines))
    }

    fn stage_kernel(&self, staged: &Staged, sha: &str) -> Result<(String, String), String> {
        let module = vm::compile(&self.engine, &staged.wasm)?;
        let info = kernel::info(&self.engine, &module)?;
        let receipt = check_receipt(staged.receipt.as_ref(), Part::Kernel, sha)?;
        if let Some(why) = dream_kernel::host::refusal(info.host_calls, HOST_CALLS) {
            return Err(format!(
                "its host calls do not match the supervisor ({why}, decision 0011)"
            ));
        }
        if receipt
            .host_calls
            .as_deref()
            .is_some_and(|tested| tested != info.host_calls.to_string())
        {
            return Err(format!(
                "its test receipt is for host calls {}, and it needs {}",
                receipt.host_calls.unwrap_or_default(),
                info.host_calls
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
        let (saved, lines) = self.snapshot()?;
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
        let before = self.replay(&active, &shell, &saved, &lines)?;
        let after = self.replay(&module, &shell, &saved, &lines)?;
        compare(&before, &after, &lines)?;
        if !self.kernel.reserve() {
            return Err("another swap is under way".to_owned());
        }
        self.kernel
            .swap(&module, BOUNDARY_WAIT, Some(WATCH))
            .map_err(|why| format!("it did not activate: {why}"))?;
        let previous = {
            let mut parts = self.parts();
            let previous = Good {
                sha256: parts.kernel.sha256.clone(),
                stored: parts.kernel.source != "built-in",
            };
            parts.kernel = Running {
                sha256: sha.to_owned(),
                source: "staged",
                activated: Some(now()),
            };
            parts.kernel_good_info = Some(std::mem::replace(&mut parts.kernel_info, info));
            parts.kernel_good = Some(previous.clone());
            previous
        };
        let receipt_text = staged
            .receipt
            .as_ref()
            .map(Json::to_string)
            .unwrap_or_default();
        if let Err(e) = self.keep(
            Part::Kernel,
            &previous,
            &staged.wasm,
            &[("kernel.receipt.json", receipt_text.as_bytes())],
        ) {
            eprintln!("dream: the new kernel runs, but {e}");
        }
        if let Err(why) = self.kernel.health() {
            if self.kernel.watched_until_ms().is_some() {
                self.roll_back_kernel_now(
                    "supervisor",
                    &format!("it failed its health check ({why})"),
                );
            }
            return Err(format!(
                "it was activated, then failed its health check ({why}), so Dream rolled back to the last known good kernel"
            ));
        }
        self.watch(Part::Kernel);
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
        let served = self.parts().kernel_info.abi.clone();
        if !serves(&served, candidate.abi()) {
            return Err(format!(
                "it needs syscall ABI {}, and the kernel serves {}",
                candidate.abi(),
                served_text(&served)
            ));
        }
        let (saved, lines) = self.snapshot()?;
        let kernel = self.kernel.active();
        let shell = self.shells.current().1;
        let before = self.replay(&kernel, &shell, &saved, &lines)?;
        let after = self.replay(&kernel, &candidate, &saved, &lines)?;
        compare(&before, &after, &lines)?;
        self.shells.swap(candidate, Some(WATCH));
        let previous = {
            let mut parts = self.parts();
            let previous = Good {
                sha256: parts.shell.sha256.clone(),
                stored: parts.shell.source != "built-in",
            };
            parts.shell = Running {
                sha256: sha.to_owned(),
                source: "staged",
                activated: Some(now()),
            };
            parts.shell_good = Some(previous.clone());
            previous
        };
        let receipt_text = staged
            .receipt
            .as_ref()
            .map(Json::to_string)
            .unwrap_or_default();
        let signature = staged.signature.clone().unwrap_or_default();
        if let Err(e) = self.keep(
            Part::Shell,
            &previous,
            &staged.wasm,
            &[
                ("shell.wasm.sig", signature.as_slice()),
                ("shell.receipt.json", receipt_text.as_bytes()),
            ],
        ) {
            eprintln!("dream: the new shell runs, but {e}");
        }
        self.watch(Part::Shell);
        Ok((
            format!(
                "activated the shell {}; each session takes it at its next line, and it is watched for {} s",
                short(sha),
                WATCH.as_secs()
            ),
            "activated".to_owned(),
        ))
    }

    fn files_of(part: Part) -> [&'static str; 3] {
        match part {
            Part::Kernel => ["kernel.wasm", "kernel.receipt.json", "kernel.wasm.sig"],
            Part::Shell => ["shell.wasm", "shell.receipt.json", "shell.wasm.sig"],
        }
    }

    fn keep(
        &self,
        part: Part,
        previous: &Good,
        wasm: &[u8],
        extra: &[(&str, &[u8])],
    ) -> Result<(), String> {
        for name in Self::files_of(part) {
            let good = format!("good/{name}");
            match home::read_module(&self.dir, name) {
                Some(Ok(bytes)) if previous.stored => home::write_module(&self.dir, &good, &bytes)?,
                Some(Err(e)) if previous.stored => return Err(e),
                _ => home::remove_module(&self.dir, &good)?,
            }
            home::remove_module(&self.dir, name)?;
        }
        for (name, bytes) in extra {
            home::write_module(&self.dir, name, bytes)?;
        }
        home::write_module(&self.dir, Self::files_of(part)[0], wasm)
    }

    fn keep_rollback(&self, part: Part) -> Result<(), String> {
        for name in Self::files_of(part) {
            let good = format!("good/{name}");
            match home::read_module(&self.dir, &good) {
                Some(Ok(bytes)) => home::write_module(&self.dir, name, &bytes)?,
                Some(Err(e)) => return Err(e),
                None => home::remove_module(&self.dir, name)?,
            }
            home::remove_module(&self.dir, &good)?;
        }
        Ok(())
    }

    fn rolled_back(&self, part: Part, by: &str, why: &str) {
        let (from, to) = {
            let mut guard = self.parts();
            let parts = &mut *guard;
            let (running, good) = match part {
                Part::Kernel => (&mut parts.kernel, parts.kernel_good.take()),
                Part::Shell => (&mut parts.shell, parts.shell_good.take()),
            };
            let from = running.sha256.clone();
            if let Some(good) = &good {
                *running = Running {
                    sha256: good.sha256.clone(),
                    source: if good.stored { "stored" } else { "built-in" },
                    activated: None,
                };
            }
            if part == Part::Kernel
                && let Some(info) = parts.kernel_good_info.take()
            {
                parts.kernel_info = info;
            }
            (from, good)
        };
        if let Err(e) = self.keep_rollback(part) {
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

    fn roll_back_kernel_now(&self, by: &str, why: &str) -> Option<String> {
        let good = self.kernel.good()?;
        if !self.kernel.reserve() {
            return None;
        }
        match self.kernel.swap(&good, BOUNDARY_WAIT, None) {
            Ok(()) => {
                self.rolled_back(Part::Kernel, by, why);
                Some(self.parts().kernel.sha256.clone())
            }
            Err(e) => {
                let sha = self.parts().kernel.sha256.clone();
                self.audit(by, "rollback", Part::Kernel, &sha, &format!("refused: {e}"));
                None
            }
        }
    }

    fn roll_back_shell_now(&self, by: &str, why: &str) -> Option<String> {
        let good = self.shells.good()?;
        let sha = good.sha256().to_owned();
        self.shells.swap(good, None);
        self.rolled_back(Part::Shell, by, why);
        Some(sha)
    }

    /// `kernel.rollback` through the port: go back to the last known good
    /// module of `part` now. Audited.
    pub fn rollback(&self, admin: bool, part: Part) -> Result<String, Refused> {
        let sha = match part {
            Part::Kernel => self.parts().kernel.sha256.clone(),
            Part::Shell => self.parts().shell.sha256.clone(),
        };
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
        let _one_at_a_time = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        self.rollback_by("admin", part, &sha)
            .map_err(Refused::Checks)
    }

    fn rollback_by(&self, by: &str, part: Part, sha: &str) -> Result<String, String> {
        let has_good = match part {
            Part::Kernel => self.kernel.good().is_some(),
            Part::Shell => self.shells.good().is_some(),
        };
        if !has_good {
            let why = format!(
                "there is no known good {} to go back to: the {} that runs is the one this Dream booted with",
                part.name(),
                part.name()
            );
            self.audit(by, "rollback", part, sha, &format!("refused: {why}"));
            return Err(why);
        }
        let to = match part {
            Part::Kernel => self.roll_back_kernel_now(by, "asked for"),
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
        let _one_at_a_time = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if self.shells.current().0 == generation {
            self.roll_back_shell_now(
                "supervisor",
                &format!("it stopped in a line of session {session} in its watch window"),
            );
        }
    }

    fn wait_a_check(&self) {
        let (lock, wake) = &self.wake;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = wake.wait_timeout(guard, CHECK_EVERY);
    }

    fn watch(&self, part: Part) {
        let Some(me) = self.me.upgrade() else {
            return;
        };
        let watcher = std::thread::Builder::new()
            .name(format!("dream-watch-{}", part.name()))
            .stack_size(vm::THREAD_STACK)
            .spawn(move || me.watch_window(part));
        if let Err(e) = watcher {
            eprintln!("dream: cannot watch the new {}: {e}", part.name());
        }
    }

    fn watch_window(&self, part: Part) {
        loop {
            self.wait_a_check();
            let until = match part {
                Part::Kernel => self.kernel.watched_until_ms(),
                Part::Shell => self.shells.watched_until_ms(),
            };
            let Some(until) = until else {
                return;
            };
            let health = match part {
                Part::Kernel => self.kernel.health(),
                Part::Shell => self.shell_health(),
            };
            if let Err(why) = health {
                let _one_at_a_time = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
                let why = format!("it failed its health check ({why})");
                match part {
                    Part::Kernel if self.kernel.watched_until_ms().is_some() => {
                        self.roll_back_kernel_now("supervisor", &why);
                    }
                    Part::Shell if self.shells.watched_until_ms().is_some() => {
                        self.roll_back_shell_now("supervisor", &why);
                    }
                    _ => {}
                }
                return;
            }
            if clock::monotonic_ms() >= until {
                match part {
                    Part::Kernel => self.kernel.end_watch(),
                    Part::Shell => self.shells.end_watch(),
                }
                return;
            }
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
        saved: &Saved,
        lines: &[(String, String)],
    ) -> Result<Transcript, String> {
        let store = MemStore::of(saved);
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
        for (key, line) in lines {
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
                let sha = match part {
                    Part::Kernel => self.parts().kernel.sha256.clone(),
                    Part::Shell => self.parts().shell.sha256.clone(),
                };
                if kind == Client::Agent {
                    let why = "an agent's session cannot roll back a module: an administrator does it through the port (`kernel.rollback`, with the header `Dream-Admin`)";
                    self.audit(&by, "rollback", *part, &sha, &format!("refused: {why}"));
                    return Err(why.to_owned());
                }
                match part {
                    Part::Shell => {
                        let _one_at_a_time =
                            self.busy.lock().unwrap_or_else(PoisonError::into_inner);
                        self.rollback_by(&by, Part::Shell, &sha)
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
        let Some(good) = self.kernel.good() else {
            let why = "there is no known good kernel to go back to: the kernel that runs is the one this Dream booted with";
            self.audit(
                &by,
                "rollback",
                Part::Kernel,
                &sha,
                &format!("refused: {why}"),
            );
            return Err(why.to_owned());
        };
        if !self.kernel.reserve() {
            return Err("another swap is under way".to_owned());
        }
        let Some(me) = self.me.upgrade() else {
            return Err("the supervisor is stopping".to_owned());
        };
        let roller = std::thread::Builder::new()
            .name("dream-rollback".to_owned())
            .stack_size(vm::THREAD_STACK)
            .spawn(move || {
                let _one_at_a_time = me.busy.lock().unwrap_or_else(PoisonError::into_inner);
                match me.kernel.swap(&good, BOUNDARY_WAIT, None) {
                    Ok(()) => me.rolled_back(Part::Kernel, &by, "asked for"),
                    Err(e) => me.audit(
                        &by,
                        "rollback",
                        Part::Kernel,
                        &sha,
                        &format!("refused: {e}"),
                    ),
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
