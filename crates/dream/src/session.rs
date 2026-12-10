//! # Saved sessions
//!
//! Each session has a key, which the server sends as the first message, a
//! binary JSON `{"session":"<key>"}`. The page keeps it for its tab and
//! opens its next socket with `/ws/terminal?session=<key>`, so a tab that
//! reconnects (after a restart, too) gets its history and current folder
//! back. Session variables (`let`) are not saved, as in Nushell. A key that
//! is unknown, or that an open socket already uses (a duplicated tab), gets
//! a new session and a new key.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use dream_kernel::boot::Outcome;
use dream_kernel::host::Terminals;
use drsh::theme::Role;
use drsh::{Client, Effect, Fault, Input, Reply, Request, Size, SurfaceView};
use drsh_quickjs::{Interrupt, QuickJs};
use tokio::sync::Notify;
use tokio::time::Sleep;

use crate::clock;
use crate::console::Console;
use crate::home;
use crate::kernel::{BootFailure, HostSide, Shared, Stop};
use crate::park::{Member, Parked, ParkedSession, Parking, Phase};
use crate::shell::{Reach, ShellModule, ShellVm, Shells, Supervisor};
use crate::store::{self, StoreError};
use crate::surface::{Board, Pane};
use crate::swap::Manager;
use crate::vm;

pub use dream_kernel::proc::{Full, MAX_SESSIONS};

/// Why a line that hit a bug saved nothing.
const BUG: &str = dream_kernel::session::BUG;

/// What the boot did with the old host folder of apps,
/// `DREAM_HOME/computers/default/apps/` (F5-01), for the boot output.
pub struct AppsMove {
    /// The old folder.
    pub old: PathBuf,
    /// Each app of it, sorted by name.
    pub moved: Vec<Outcome>,
    /// Its new name, so nothing reads it again; or why it kept its name.
    pub renamed: Result<PathBuf, String>,
}

impl AppsMove {
    /// The lines of the boot output: what moved, what did not and why, and
    /// the old folder's new name.
    pub fn lines(&self) -> Vec<String> {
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

/// The computer that all sessions share, `DREAM_HOME/computers/default`:
/// the DreamKernel, which holds its rules and state, the shell module that
/// each session runs, and the computer's lock, held while this process
/// runs it (one writer).
pub struct Computer {
    kernel: Arc<Shared>,
    shells: Arc<Shells>,
    swaps: Arc<Manager>,
    terminals: Arc<PageTerminals>,
    lock: Mutex<Option<home::Lock>>,
    dir: PathBuf,
    parking: Arc<Parking>,
    parked: Mutex<BTreeMap<u64, ParkedSession>>,
    surfaces: Board,
}

/// How the computer boots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boot {
    /// With the stored active kernel if there is one, else the built-in
    /// one (`dream up`).
    Active,
    /// With the built-in kernel and shell, whatever is stored
    /// (`dream rescue`).
    Rescue,
}

/// A booted computer, and what the banner says about its boot.
pub struct Booted {
    pub computer: Arc<Computer>,
    /// What became of the old host folder of apps.
    pub apps: Option<AppsMove>,
    /// Which kernel runs, if not the built-in one in a plain boot.
    pub kernel: Option<String>,
}

impl Computer {
    /// Boot the computer: take its lock, open its store, start the kernel
    /// module on Wasmtime, and boot it with the supervisor's host calls.
    /// If the old host folder of apps is there, the kernel moves its apps
    /// into `/apps`, and then the folder is renamed (see [`AppsMove`]).
    ///
    /// If a supervisor upgrade parked the computer's sessions in the store
    /// ([`Parked`]), the kernel resumes them instead of a boot. If it
    /// cannot, a supervisor that a launcher started (`launched`) fails, so
    /// the launcher goes back to the previous one; any other boots afresh,
    /// and says so.
    pub fn boot(dir: PathBuf, boot: Boot, admin: String, launched: bool) -> Result<Booted, String> {
        let lock = home::lock_computer(&dir)?;
        let parked = read_parked(&dir);
        if let Some(parked) = &parked {
            clock::carry_on_from(parked.monotonic_ms);
        }
        let engine = vm::engine()?;
        let built_in_shell = || {
            ShellModule::new(&engine, vm::SHELL)
                .map_err(|e| format!("cannot start the built-in shell: {e}"))
        };
        let shell = match boot {
            Boot::Rescue => Layers::only(built_in_shell()?),
            Boot::Active => shell_layers(&engine, &dir, built_in_shell)?,
        };
        let kernel = match boot {
            Boot::Rescue => KernelLayers::built_in(&engine)?,
            Boot::Active => kernel_layers(&engine, &dir)?,
        };
        let active = kernel.path.clone();
        let fail = |why: String| match &active {
            Some(path) => cannot_start(path, &why),
            None => format!("cannot start the built-in kernel: {why}"),
        };
        let module = kernel.module.clone().map_err(fail)?;
        let store = store::open(&dir)?;
        let old = dir.join("apps");
        let old_apps = home::old_apps(&old, dream_kernel::fs::MAX_FILE);
        let terminals = Arc::new(PageTerminals::default());
        let good = kernel.good.as_ref().map(|(m, _)| m.clone());
        let boot_failure = |e| match e {
            BootFailure::Kernel(why) => fail(why),
            BootFailure::Store(why) => {
                format!("cannot boot the computer in {}: {why}", dir.display())
            }
            BootFailure::Layout(why) => why,
        };
        let resumed = parked.map(|parked| {
            let side = HostSide::new(
                store::open(&dir).map_err(BootFailure::Store)?,
                terminals.clone(),
            );
            Shared::resume(
                &engine,
                module.clone(),
                good.clone(),
                side,
                shell.running.abi(),
                &parked.kernel,
            )
            .map(|shared| (shared, parked.sessions))
        });
        let (shared, moved, parked) = match resumed {
            Some(Ok((shared, sessions))) => (shared, None, sessions),
            Some(Err(e)) if launched => {
                return Err(format!(
                    "cannot resume the sessions that the upgrade parked: {}",
                    boot_failure(e)
                ));
            }
            resumed => {
                if let Some(Err(e)) = resumed {
                    eprintln!(
                        "dream: cannot resume the sessions that an upgrade parked ({}); Dream boots afresh",
                        boot_failure(e)
                    );
                }
                let side = HostSide::new(store, terminals.clone());
                let (shared, moved) =
                    Shared::boot(&engine, module, good, side, shell.running.abi(), old_apps)
                        .map_err(boot_failure)?;
                (shared, moved, Vec::new())
            }
        };
        let apps = moved.map(|moved| AppsMove {
            renamed: home::retire_old_apps(&old),
            old,
            moved,
        });
        let kernel_line = match (boot, &active) {
            (Boot::Rescue, _) => Some(match home::active_kernel(&dir) {
                Some(path) => format!(
                    "built-in (rescue); the active kernel {} is not started",
                    crate::banner::tilde(&path)
                ),
                None => "built-in (rescue)".to_owned(),
            }),
            (Boot::Active, Some(path)) => Some(format!("active, {}", crate::banner::tilde(path))),
            (Boot::Active, None) => None,
        };
        let shared = Arc::new(shared);
        if let Some(fallback) = &kernel.watched {
            shared.resume_watch(
                fallback.as_ref().map(|(m, _)| m.clone()),
                crate::swap::WATCH,
            );
        }
        let shell_boot = shell.boot_part();
        let shells = Arc::new(Shells::new(shell.running, shell.good.map(|(good, _)| good)));
        if let Some(fallback) = shell.watched {
            shells.resume_watch(fallback.map(|(f, _)| f), crate::swap::WATCH);
        }
        let swaps = Manager::new(
            dir.clone(),
            admin,
            engine,
            shared.clone(),
            shells.clone(),
            crate::swap::Boot {
                kernel: kernel.boot_part(),
                shell: shell_boot,
            },
        )?;
        Ok(Booted {
            computer: Arc::new(Computer {
                kernel: shared,
                shells,
                swaps,
                terminals,
                lock: Mutex::new(Some(lock)),
                dir,
                parking: Arc::new(Parking::default()),
                parked: Mutex::new(parked.into_iter().map(|p| (p.id, p)).collect()),
                surfaces: Board::default(),
            }),
            apps,
            kernel: kernel_line,
        })
    }

    /// The supervisor's kernel and shell swaps of this computer.
    pub fn swaps(&self) -> &Arc<Manager> {
        &self.swaps
    }

    /// The computer's kernel.
    pub fn kernel(&self) -> &Arc<Shared> {
        &self.kernel
    }

    /// The computer's folder, `DREAM_HOME/computers/default`.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Its terminal sessions, as a supervisor upgrade parks them.
    pub fn parking(&self) -> &Arc<Parking> {
        &self.parking
    }

    /// Is a supervisor upgrade under way, so no session may start?
    pub fn upgrading(&self) -> bool {
        self.parking.phase() != Phase::Serving
    }

    /// Let go of the computer's lock, for the supervisor that takes over
    /// after an upgrade fenced this one's kernel.
    pub fn release(&self) {
        drop(
            self.lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }

    fn claim(&self, key: Option<&str>, kind: Client) -> Option<ParkedSession> {
        let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        let id = parked
            .values()
            .find(|p| p.kind == kind && (kind == Client::Agent || Some(p.key.as_str()) == key))
            .map(|p| p.id)?;
        parked.remove(&id)
    }

    /// Take the sessions the last upgrade parked that no tab or agent took
    /// back yet, for the next upgrade to park again.
    pub fn take_unclaimed(&self) -> Vec<ParkedSession> {
        let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *parked).into_values().collect()
    }

    /// Give back the sessions [`Computer::take_unclaimed`] took: the upgrade
    /// did not happen.
    pub fn keep_unclaimed(&self, sessions: Vec<ParkedSession>) {
        let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
        parked.extend(sessions.into_iter().map(|p| (p.id, p)));
    }

    /// End every parked session that no tab or agent took back: each one
    /// ends as a closed tab's does.
    pub fn end_unclaimed(&self) {
        let left: Vec<u64> = {
            let mut parked = self.parked.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *parked).into_keys().collect()
        };
        for id in left {
            self.kernel.close(id);
        }
    }

    /// Drop the parked record from the store: this supervisor took it over
    /// for good.
    pub fn settle_parked(&self) -> Result<(), String> {
        store::journal(&self.dir)?
            .unpark()
            .map_err(|e| format!("cannot drop the parked sessions: {e}"))
    }
}

fn read_parked(dir: &std::path::Path) -> Option<Parked> {
    let text = match store::journal(dir).and_then(|mut j| j.parked().map_err(|e| e.0)) {
        Ok(text) => text?,
        Err(why) => {
            eprintln!("dream: cannot read the sessions an upgrade parked: {why}");
            return None;
        }
    };
    match serde_json::from_str(&text) {
        Ok(parked) => Some(parked),
        Err(e) => {
            eprintln!(
                "dream: the sessions an upgrade parked do not load ({e}); Dream boots afresh"
            );
            None
        }
    }
}

fn stored_shell(
    engine: &wasmtime::Engine,
    dir: &std::path::Path,
    at: &str,
) -> Option<Result<ShellModule, PathBuf>> {
    let path = home::module_file(dir, &format!("{at}shell.wasm"));
    let bytes = home::read_module(dir, &format!("{at}shell.wasm"))?;
    let signature = home::read_module(dir, &format!("{at}shell.wasm.sig"));
    let shell = bytes.ok().and_then(|bytes| {
        let signature = signature?.ok()?;
        crate::swap::signed_for_a_release(&bytes, &signature)
            .then(|| ShellModule::new(engine, &bytes).ok())
            .flatten()
    });
    Some(shell.ok_or(path))
}

struct Layers<T> {
    running: T,
    stored: bool,
    good: Option<(T, bool)>,
    watched: Option<Option<(T, bool)>>,
}

impl<T> Layers<T> {
    fn only(running: T) -> Layers<T> {
        Layers {
            running,
            stored: false,
            good: None,
            watched: None,
        }
    }

    fn of(
        staged: Option<T>,
        active: Option<T>,
        good: Option<T>,
        built_in: impl Fn() -> Result<T, String>,
    ) -> Result<Layers<T>, String> {
        let good_of_active = |good: Option<T>| -> Result<(T, bool), String> {
            Ok(match good {
                Some(good) => (good, true),
                None => (built_in()?, false),
            })
        };
        Ok(match (staged, active) {
            (Some(staged), Some(active)) => Layers {
                running: staged,
                stored: true,
                good: Some((active, true)),
                watched: Some(Some(good_of_active(good)?)),
            },
            (Some(staged), None) => Layers {
                running: staged,
                stored: true,
                good: Some((built_in()?, false)),
                watched: Some(None),
            },
            (None, Some(active)) => Layers {
                running: active,
                stored: true,
                good: Some(good_of_active(good)?),
                watched: None,
            },
            (None, None) => Layers::only(built_in()?),
        })
    }
}

impl Layers<ShellModule> {
    fn boot_part(&self) -> crate::swap::BootPart {
        let of = |(m, stored): &(ShellModule, bool)| (m.sha256().to_owned(), *stored);
        crate::swap::BootPart {
            running: (self.running.sha256().to_owned(), self.stored),
            good: self.good.as_ref().map(of),
            watched: self.watched.as_ref().map(|f| f.as_ref().map(of)),
        }
    }
}

fn finish_a_promotion(dir: &std::path::Path, part: dream_kernel::swap::Part, same: bool) -> bool {
    if !same {
        return false;
    }
    if let Err(e) = Manager::drop_staged(dir, part) {
        eprintln!("dream: {e}");
    }
    true
}

fn shell_layers(
    engine: &wasmtime::Engine,
    dir: &std::path::Path,
    built_in: impl Fn() -> Result<ShellModule, String>,
) -> Result<Layers<ShellModule>, String> {
    let sealed = |found: Option<Result<ShellModule, PathBuf>>, instead: &str| match found {
        Some(Ok(shell)) => Some(shell),
        Some(Err(path)) => {
            eprintln!(
                "dream: the shell is sealed: {} is not a shell signed for a Dream release, so {instead}",
                path.display()
            );
            None
        }
        None => None,
    };
    let active = sealed(stored_shell(engine, dir, ""), "the built-in shell runs");
    let staged = sealed(stored_shell(engine, dir, "staged/"), "it does not run").filter(|staged| {
        let same = active
            .as_ref()
            .is_some_and(|active| active.sha256() == staged.sha256());
        !finish_a_promotion(dir, dream_kernel::swap::Part::Shell, same)
    });
    let good = match active {
        Some(_) => sealed(stored_shell(engine, dir, "good/"), "it does not run"),
        None => None,
    };
    Layers::of(staged, active, good, built_in)
}

struct KernelLayers {
    module: Result<wasmtime::Module, String>,
    bytes: Vec<u8>,
    path: Option<PathBuf>,
    good: Option<(wasmtime::Module, (String, bool))>,
    watched: Option<Option<(wasmtime::Module, (String, bool))>>,
}

impl KernelLayers {
    fn built_in(engine: &wasmtime::Engine) -> Result<KernelLayers, String> {
        let bytes = vm::built_in_kernel();
        Ok(KernelLayers {
            module: vm::compile(engine, &bytes),
            bytes,
            path: None,
            good: None,
            watched: None,
        })
    }

    fn boot_part(&self) -> crate::swap::BootPart {
        crate::swap::BootPart {
            running: (crate::swap::sha256(&self.bytes), self.path.is_some()),
            good: self.good.as_ref().map(|(_, g)| g.clone()),
            watched: self
                .watched
                .as_ref()
                .map(|f| f.as_ref().map(|(_, g)| g.clone())),
        }
    }
}

fn kernel_layers(engine: &wasmtime::Engine, dir: &std::path::Path) -> Result<KernelLayers, String> {
    let Some(path) = home::active_kernel(dir) else {
        return staged_kernel(engine, dir, None);
    };
    let bytes = home::read_kernel(&path).map_err(|why| cannot_start(&path, &why))?;
    staged_kernel(engine, dir, Some((path, bytes)))
}

fn staged_kernel(
    engine: &wasmtime::Engine,
    dir: &std::path::Path,
    active: Option<(PathBuf, Vec<u8>)>,
) -> Result<KernelLayers, String> {
    let compiled = |bytes: &[u8]| {
        vm::compile(engine, bytes)
            .ok()
            .map(|m| (m, crate::swap::sha256(bytes)))
    };
    let staged = home::read_module(dir, "staged/kernel.wasm")
        .and_then(Result::ok)
        .filter(|staged| {
            let same = active.as_ref().is_some_and(|(_, bytes)| bytes == staged);
            !finish_a_promotion(dir, dream_kernel::swap::Part::Kernel, same)
        })
        .and_then(|bytes| {
            let (module, sha) = compiled(&bytes)?;
            Some((
                home::module_file(dir, "staged/kernel.wasm"),
                bytes,
                module,
                sha,
            ))
        });
    let built_in = || {
        let bytes = vm::built_in_kernel();
        compiled(&bytes)
            .map(|(m, sha)| (m, (sha, false)))
            .ok_or_else(|| "cannot start the built-in kernel".to_owned())
    };
    let good = || {
        home::read_module(dir, "good/kernel.wasm")
            .and_then(Result::ok)
            .and_then(|bytes| compiled(&bytes))
            .map(|(m, sha)| (m, (sha, true)))
            .map_or_else(built_in, Ok)
    };
    let stored = |(path, bytes): (PathBuf, Vec<u8>)| {
        let module = vm::compile(engine, &bytes);
        let sha = crate::swap::sha256(&bytes);
        (path, bytes, module, sha)
    };
    Ok(match (staged, active.map(stored)) {
        (Some((path, bytes, module, _)), Some((_, _, Ok(active), sha))) => KernelLayers {
            module: Ok(module),
            bytes,
            path: Some(path),
            good: Some((active, (sha, true))),
            watched: Some(Some(good()?)),
        },
        (Some((path, bytes, module, _)), None) => KernelLayers {
            module: Ok(module),
            bytes,
            path: Some(path),
            good: Some(built_in()?),
            watched: Some(None),
        },
        (_, Some((path, bytes, module, _))) => KernelLayers {
            module,
            bytes,
            path: Some(path),
            good: Some(good()?),
            watched: None,
        },
        (None, None) => KernelLayers::built_in(engine)?,
    })
}

fn cannot_start(path: &std::path::Path, why: &str) -> String {
    format!(
        "cannot start the active kernel {}: {why}\n\
         `dream rescue` starts Dream with the kernel built into this dream",
        path.display()
    )
}

/// What a socket gets when [`MAX_SESSIONS`] are open.
fn full_message() -> String {
    format!(
        "Session refused: Dream already has {MAX_SESSIONS} sessions open, the most it allows. \
         Close a tab, or end a session with `kill <id>` (see `ps`), then reload this page."
    )
}

/// The close code of a refused socket: 1013, "try again later".
const CLOSE_FULL: u16 = 1013;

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

#[derive(Default)]
struct PageTerminal {
    size: Mutex<Size>,
    kill: Notify,
    console: Arc<Console>,
}

impl PageTerminal {
    fn size(&self) -> Size {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resize(&self, size: Size) {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = size;
    }
}

#[derive(Default)]
struct PageTerminals {
    open: Mutex<BTreeMap<u64, Arc<PageTerminal>>>,
}

impl PageTerminals {
    fn get(&self, session: u64) -> Option<Arc<PageTerminal>> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.get(&session).cloned()
    }

    fn set(&self, session: u64, terminal: Option<Arc<PageTerminal>>) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        match terminal {
            Some(terminal) => open.insert(session, terminal),
            None => open.remove(&session),
        };
    }
}

impl Terminals for PageTerminals {
    fn size(&self, session: u64) -> Size {
        self.get(session).map_or_else(Size::default, |t| t.size())
    }

    fn hang_up(&self, session: u64) {
        if let Some(terminal) = self.get(session) {
            terminal.kill.notify_one();
            terminal.console.close();
        }
    }
}

/// One session for the supervisor: its process in the kernel, its
/// instance of the shell, its terminal, and the interrupt of the app
/// engine it lends the shell, which Ctrl-C raises.
pub struct DreamHost {
    computer: Arc<Computer>,
    id: u64,
    key: String,
    kind: Client,
    shell: ShellVm,
    shell_generation: u64,
    term: Arc<PageTerminal>,
    /// Ctrl-C for this session's app calls.
    interrupt: Interrupt,
}

enum Ended {
    Store(StoreError),
    Lost,
}

impl Ended {
    fn why(&self) -> String {
        match self {
            Ended::Store(e) => e.to_string(),
            Ended::Lost => BUG.to_owned(),
        }
    }
}

/// Why a session did not open.
pub enum Refusal {
    /// [`MAX_SESSIONS`] are open.
    Full,
    /// Its shell or the kernel did not start: why.
    Failed(String),
    /// A supervisor upgrade is under way: the tab comes back to the new
    /// supervisor.
    Upgrading,
}

impl DreamHost {
    /// Open a session of `kind` on `computer`, with a terminal of `size`.
    /// It goes on from the saved session `key`, if there is one and no open
    /// socket uses it.
    pub fn new(
        computer: Arc<Computer>,
        size: Size,
        key: Option<&str>,
        kind: Client,
    ) -> Result<Self, Refusal> {
        let term = Arc::new(PageTerminal {
            size: Mutex::new(size),
            kill: Notify::new(),
            console: Arc::new(Console::default()),
        });
        let console = (kind == Client::Browser).then(|| term.console.clone());
        let opened = match computer.kernel.open(key, new_key(), kind) {
            Ok(Ok(opened)) => opened,
            Ok(Err(Full)) => return Err(Refusal::Full),
            Err(_) => return Err(Refusal::Failed(BUG.to_owned())),
        };
        let interrupt = Interrupt::default();
        let (shell_generation, module) = computer.shells.current();
        let started = module
            .start(
                Reach {
                    session: opened.id,
                    kind,
                    kernel: Some(computer.kernel.clone()),
                    supervisor: Some(computer.swaps.clone() as Arc<dyn Supervisor>),
                    console,
                    shadow: false,
                },
                QuickJs::new(interrupt.clone()),
            )
            .and_then(|mut shell| {
                shell.start(opened.history, opened.cwd)?;
                Ok(shell)
            });
        let shell = match started {
            Ok(shell) => shell,
            Err(why) => {
                computer.kernel.close(opened.id);
                return Err(Refusal::Failed(why));
            }
        };
        computer.terminals.set(opened.id, Some(term.clone()));
        Ok(DreamHost {
            id: opened.id,
            key: opened.key,
            kind,
            shell,
            shell_generation,
            computer,
            term,
            interrupt,
        })
    }

    fn resume(computer: Arc<Computer>, size: Size, parked: ParkedSession) -> Result<Self, Refusal> {
        let term = Arc::new(PageTerminal {
            size: Mutex::new(size),
            kill: Notify::new(),
            console: Arc::new(Console::default()),
        });
        let console = (parked.kind == Client::Browser).then(|| term.console.clone());
        let interrupt = Interrupt::default();
        let (shell_generation, module) = computer.shells.current();
        let started = module
            .start(
                Reach {
                    session: parked.id,
                    kind: parked.kind,
                    kernel: Some(computer.kernel.clone()),
                    supervisor: Some(computer.swaps.clone() as Arc<dyn Supervisor>),
                    console,
                    shadow: false,
                },
                QuickJs::new(interrupt.clone()),
            )
            .and_then(|mut shell| {
                shell.adopt(parked.shell)?;
                Ok(shell)
            });
        let shell = match started {
            Ok(shell) => shell,
            Err(why) => {
                computer.kernel.close(parked.id);
                return Err(Refusal::Failed(why));
            }
        };
        computer.terminals.set(parked.id, Some(term.clone()));
        Ok(DreamHost {
            id: parked.id,
            key: parked.key,
            kind: parked.kind,
            shell,
            shell_generation,
            computer,
            term,
            interrupt,
        })
    }

    fn park(&mut self, timer: Option<(u64, i64)>, keys: String) -> Result<ParkedSession, String> {
        let shell = self.shell.park().ok_or_else(|| {
            format!(
                "session {} cannot be parked: its shell gives no state to hand over",
                self.id
            )
        })?;
        Ok(ParkedSession {
            id: self.id,
            key: self.key.clone(),
            kind: self.kind,
            shell,
            timer,
            keys,
        })
    }

    fn take_the_new_shell(&mut self) {
        let (generation, module) = self.computer.shells.current();
        if generation == self.shell_generation {
            return;
        }
        let Some(handover) = self.shell.export() else {
            return;
        };
        let console = (self.kind == Client::Browser).then(|| self.term.console.clone());
        let started = module
            .start(
                Reach {
                    session: self.id,
                    kind: self.kind,
                    kernel: Some(self.computer.kernel.clone()),
                    supervisor: Some(self.computer.swaps.clone() as Arc<dyn Supervisor>),
                    console,
                    shadow: false,
                },
                QuickJs::new(self.interrupt.clone()),
            )
            .and_then(|mut shell| {
                shell.adopt(handover)?;
                Ok(shell)
            });
        match started {
            Ok(shell) => {
                self.shell = shell;
                self.shell_generation = generation;
            }
            Err(why) => eprintln!(
                "dream: session {} keeps its shell, as the new one does not take it over: {why}",
                self.id
            ),
        }
    }

    fn update(&mut self, input: Input) -> Result<Vec<Effect>, Ended> {
        self.take_the_new_shell();
        let (mut effects, mut more_lines) = self.update_one_line(input)?;
        while more_lines {
            let next;
            (next, more_lines) = self.update_one_line(Input::Keys(String::new()))?;
            effects.extend(next);
        }
        Ok(effects)
    }

    fn update_one_line(&mut self, input: Input) -> Result<(Vec<Effect>, bool), Ended> {
        let kernel = self.computer.kernel.clone();
        let id = self.id;
        let since = match kernel.begin(id, &input, false) {
            Ok(Ok(since)) => since,
            Ok(Err(e)) => return Err(Ended::Store(e)),
            Err(Stop::Lost) => return Err(Ended::Lost),
            Err(Stop::Fault(fault)) => return self.fail(input, fault, None),
        };
        let fault = match self.shell.update(input.clone(), since, None) {
            Ok(updated) => match kernel.finish(id, &updated.left) {
                Ok(Ok(())) => return Ok((updated.effects, updated.left.more)),
                Ok(Err(e)) => return Err(Ended::Store(e)),
                Err(Stop::Lost) => Fault::Restarted,
                Err(Stop::Fault(fault)) => fault,
            },
            Err(fault) => fault,
        };
        if self.shell.restore().is_err() {
            return Err(Ended::Lost);
        }
        let generation = self.shell_generation;
        let failed = self.fail(input, fault, Some(since));
        if fault == Fault::Shell {
            self.computer.swaps.shell_trapped(generation, self.id);
        }
        failed
    }

    fn fail(
        &mut self,
        input: Input,
        fault: Fault,
        since: Option<u64>,
    ) -> Result<(Vec<Effect>, bool), Ended> {
        let kernel = self.computer.kernel.clone();
        let id = self.id;
        let kept = since.filter(|_| kernel.abort(id).is_ok());
        let since = match kept {
            Some(since) => since,
            None => match kernel.begin(id, &input, true) {
                Ok(Ok(since)) => since,
                Ok(Err(e)) => return Err(Ended::Store(e)),
                Err(_) => return Err(Ended::Lost),
            },
        };
        let updated = self
            .shell
            .update(input, since, Some(fault))
            .map_err(|_| Ended::Lost)?;
        match kernel.finish(id, &updated.left) {
            Ok(Ok(())) => Ok((updated.effects, updated.left.more)),
            Ok(Err(e)) => Err(Ended::Store(e)),
            Err(Stop::Lost) => Err(Ended::Lost),
            Err(Stop::Fault(_)) => Err(Ended::Lost),
        }
    }

    fn touched(&self) {
        self.computer.kernel.touched(self.id);
    }

    fn killed_by(&self) -> Option<u64> {
        self.computer.kernel.killed_by(self.id)
    }
}

impl Drop for DreamHost {
    fn drop(&mut self) {
        self.computer.kernel.close(self.id);
        self.computer.terminals.set(self.id, None);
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

/// Refuse a socket because its session did not start: say why, and close
/// it.
pub async fn refuse_failed(mut socket: WebSocket, why: String) {
    let note = Role::ErrorTitle.paint(&format!("Session refused: it did not start ({why})."));
    let _ = socket
        .send(Message::Text(format!("{note}\r\n").into()))
        .await;
    let _ = socket.send(Message::Close(None)).await;
}

pub(crate) fn start_input(client: Client) -> Input {
    let stamp = env!("DREAM_BUILD_STAMP");
    Input::Start {
        client,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        stamp: (!stamp.is_empty()).then(|| stamp.to_owned()),
    }
}

type Timer = Option<(u64, i64, Pin<Box<Sleep>>)>;

fn timer_in(id: u64, after_ms: u64) -> (u64, i64, Pin<Box<Sleep>>) {
    let due = clock::unix_ms().saturating_add(i64::try_from(after_ms).unwrap_or(i64::MAX));
    (
        id,
        due,
        Box::pin(tokio::time::sleep(Duration::from_millis(after_ms))),
    )
}

/// Where a terminal session that a supervisor upgrade parked goes on: the
/// timer its waiting line waits for, and the keys that had not run.
pub struct Resumed {
    timer: Option<(u64, i64)>,
    keys: String,
}

/// Open the session of a terminal socket of `size`: the session that an
/// upgrade parked with the saved `key`, if there is one; else a session
/// as [`DreamHost::new`] opens it.
pub fn open_terminal(
    computer: Arc<Computer>,
    size: Size,
    key: Option<&str>,
) -> Result<(DreamHost, Option<Resumed>), Refusal> {
    if computer.upgrading() {
        return Err(Refusal::Upgrading);
    }
    if let Some(parked) = computer.claim(key, Client::Browser) {
        let resumed = Resumed {
            timer: parked.timer,
            keys: parked.keys.clone(),
        };
        return DreamHost::resume(computer, size, parked).map(|host| (host, Some(resumed)));
    }
    DreamHost::new(computer, size, key, Client::Browser).map(|host| (host, None))
}

const UPGRADING: &str = "Dream is upgrading its supervisor; this tab reconnects in a moment.";

const CLOSE_UPGRADING: u16 = 1012;

/// Say that Dream is upgrading, and close the socket with code 1012, so
/// the page reconnects to the new supervisor.
pub async fn refuse_upgrading(mut socket: WebSocket) {
    let note = Role::Muted.paint(UPGRADING);
    let _ = socket
        .send(Message::Text(format!("\r\n{note}\r\n").into()))
        .await;
    let close = axum::extract::ws::CloseFrame {
        code: CLOSE_UPGRADING,
        reason: "Dream is upgrading".into(),
    };
    let _ = socket.send(Message::Close(Some(close))).await;
}

/// Run one terminal session until the socket closes.
///
/// Text messages are keystrokes. A binary message is a JSON control message:
/// `{"resize":{"cols":120,"rows":40}}`, or a UI event on a surface,
/// `{"event":{…}}` (`docs/repo/surfaces.md`). The session sends the page
/// the surfaces as `{"surface":{…}}` messages, only what changed. The first size comes
/// from the query string: `/ws/terminal?cols=120&rows=40` (80x24 if absent).
/// A session that an upgrade parked (`resumed`) goes on: its waiting line
/// waits again, or it greets as a reconnected tab does.
pub async fn run(mut socket: WebSocket, host: DreamHost, resumed: Option<Resumed>) {
    let Some(mut member) = host.computer.parking.join(host.id) else {
        refuse_upgrading(socket).await;
        return;
    };
    let mut timer: Timer = None;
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
    let mut pane = Pane::default();
    let computer = host.computer.clone();
    let board = &computer.surfaces;
    let mut board_changes = board.subscribe();
    let mut greet = true;
    if let Some(resumed) = resumed {
        if let Some((id, due)) = resumed.timer {
            let after = u64::try_from(due.saturating_sub(clock::unix_ms())).unwrap_or(0);
            timer = Some(timer_in(id, after));
            greet = false;
        }
        if !resumed.keys.is_empty() {
            queue.push_back(Some(Ok(Message::Text(resumed.keys.into()))));
        }
    }
    let mut host = host;
    if greet {
        let effects;
        (host, effects) = match update(&mut socket, host, start, &mut queue).await {
            Some(done) => done,
            None => return,
        };
        if apply(&mut socket, &mut timer, &mut pane, board, effects)
            .await
            .is_err()
        {
            return;
        }
    } else if sync_pane(&mut socket, &mut pane, board).await.is_err() {
        return;
    }
    let term = host.term.clone();
    loop {
        // A kill ends the session before any queued key runs. The wake-up is
        // kept until read, so one that came during an update is still here.
        if tokio::time::timeout(Duration::ZERO, term.kill.notified())
            .await
            .is_ok()
        {
            end_killed(&mut socket, &host).await;
            return;
        }
        if matches!(member.phase(), Phase::Collecting | Phase::Sealing)
            && !park_here(&mut socket, &mut host, &timer, &mut queue, &mut member).await
        {
            refuse_upgrading(socket).await;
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
                () = term.kill.notified() => {
                    end_killed(&mut socket, &host).await;
                    return;
                }
                () = member.changed() => continue,
                changed = board_changes.changed() => {
                    if changed.is_err() || sync_pane(&mut socket, &mut pane, board).await.is_err() {
                        return;
                    }
                    continue;
                }
                message = socket.recv() => match next(message, &mut host, &mut drop_ctrl_c) {
                    Next::Input(input) => input,
                    Next::Skip => continue,
                    Next::Closed => return,
                },
                id = async {
                    match timer.as_mut() {
                        Some((id, _, sleep)) => {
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
        (host, effects) = match update(&mut socket, host, input, &mut queue).await {
            Some(done) => done,
            None => return,
        };
        if interrupt.reset() && !own_ctrl_c {
            drop_ctrl_c = true;
        }
        if apply(&mut socket, &mut timer, &mut pane, board, effects)
            .await
            .is_err()
        {
            return;
        }
    }
}

async fn park_here(
    socket: &mut WebSocket,
    host: &mut DreamHost,
    timer: &Timer,
    queue: &mut VecDeque<Received>,
    member: &mut Member,
) -> bool {
    let due = timer.as_ref().map(|(id, due, _)| (*id, *due));
    report_parked(member, host, due, queue);
    let mut open = !matches!(queue.back(), Some(Some(Err(_)) | None));
    let mut sealed = false;
    loop {
        match member.phase() {
            Phase::Serving => {
                if sealed && open {
                    let _ = socket.send(Message::Binary(HOLD_OFF.into())).await;
                }
                return true;
            }
            Phase::Gone => return false,
            Phase::Sealing if !sealed => {
                if open {
                    open = hold_keys(socket, queue).await;
                }
                report_parked(member, host, due, queue);
                sealed = true;
                continue;
            }
            Phase::Collecting | Phase::Sealing => {}
        }
        let reading = open && !sealed;
        tokio::select! {
            () = member.changed() => {}
            message = socket.recv(), if reading => {
                open = matches!(message, Some(Ok(_)));
                queue.push_back(message);
            }
        }
    }
}

fn report_parked(
    member: &Member,
    host: &mut DreamHost,
    due: Option<(u64, i64)>,
    queue: &VecDeque<Received>,
) {
    let keys: String = queue
        .iter()
        .filter_map(|message| match message {
            Some(Ok(Message::Text(text))) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    member.report(host.park(due, keys));
}

const HOLD: &[u8] = br#"{"hold":true}"#;

const HOLD_OFF: &[u8] = br#"{"hold":false}"#;

const HELD: &[u8] = br#"{"held":true}"#;

const HOLD_WAIT: Duration = Duration::from_millis(250);

async fn hold_keys(socket: &mut WebSocket, queue: &mut VecDeque<Received>) -> bool {
    if socket.send(Message::Binary(HOLD.into())).await.is_err() {
        return false;
    }
    let deadline = tokio::time::sleep(HOLD_WAIT);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = &mut deadline => return true,
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(bytes))) if bytes.as_ref() == HELD => return true,
                Some(Ok(message)) => queue.push_back(Some(Ok(message))),
                closed => {
                    queue.push_back(closed);
                    return false;
                }
            },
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
                host.term.resize(size);
            }
            match serde_json::from_slice(&bytes)
                .ok()
                .and_then(|json| crate::surface::event(&json))
            {
                Some(event) => Next::Input(Input::Event(event)),
                None => Next::Skip,
            }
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
    input: Input,
    queue: &mut VecDeque<Received>,
) -> Option<(DreamHost, Vec<Effect>)> {
    let interrupt = host.interrupt.clone();
    let computer = host.computer.clone();
    let console = host.term.console.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        let done = host.update(input);
        (host, done)
    });
    let mut open = true;
    loop {
        tokio::select! {
            done = &mut task => {
                if open && send_app_output(socket, &console).await.is_err() {
                    interrupt.raise();
                }
                return match done {
                    Ok((host, Ok(effects))) => Some((host, effects)),
                    Err(_) => {
                        let why = after_panic(computer).await;
                        end_session(socket, &why).await;
                        None
                    }
                    Ok((_, Err(e))) => {
                        end_session(socket, &e.why()).await;
                        None
                    }
                };
            }
            message = socket.recv(), if open => {
                match &message {
                    Some(Ok(Message::Text(text))) if text.as_str().contains('\x03') => interrupt.raise(),
                    Some(Ok(Message::Text(text))) if console.offer(text.as_str()) => continue,
                    Some(Err(_)) | None => {
                        interrupt.raise();
                        console.close();
                        open = false;
                    }
                    _ => {}
                }
                queue.push_back(message);
            }
            () = console.wrote.notified(), if open => {
                if send_app_output(socket, &console).await.is_err() {
                    interrupt.raise();
                    console.close();
                    open = false;
                }
            }
        }
    }
}

async fn send_app_output(socket: &mut WebSocket, console: &Console) -> Result<(), axum::Error> {
    for text in console.take_output() {
        socket.send(Message::Text(text.into())).await?;
    }
    Ok(())
}

#[allow(
    clippy::disallowed_methods,
    reason = "the session's update: the reload after a panic in it"
)]
async fn after_panic(computer: Arc<Computer>) -> String {
    let reload = tokio::task::spawn_blocking(move || computer.kernel.recover());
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
    timer: &mut Timer,
    pane: &mut Pane,
    board: &Board,
    effects: Vec<Effect>,
) -> Result<(), axum::Error> {
    for effect in effects {
        match effect {
            Effect::Output(text) => socket.send(Message::Text(text.into())).await?,
            Effect::Timer { id, after_ms } => {
                *timer = Some(timer_in(id, after_ms));
            }
            Effect::Reply(_) => {}
            Effect::Surface(surface) => {
                let own = match (surface.app, surface.view) {
                    (Some(app), SurfaceView::Tree(tree)) => {
                        board.publish(&app, tree);
                        None
                    }
                    (Some(app), SurfaceView::Closed) => {
                        board.close(&app);
                        None
                    }
                    (Some(app), SurfaceView::Failed { name, message }) => {
                        Some(Pane::failed(&app, &name, &message))
                    }
                    (None, SurfaceView::Tree(tree)) => pane.open_line(&surface.title, &tree),
                    (None, _) => None,
                };
                if let Some(message) = own {
                    socket
                        .send(Message::Binary(message.into_bytes().into()))
                        .await?;
                }
            }
        }
    }
    sync_pane(socket, pane, board).await
}

async fn sync_pane(
    socket: &mut WebSocket,
    pane: &mut Pane,
    board: &Board,
) -> Result<(), axum::Error> {
    for message in pane.sync(board) {
        socket
            .send(Message::Binary(message.into_bytes().into()))
            .await?;
    }
    Ok(())
}

fn publish(board: &Board, effects: &[Effect]) {
    for effect in effects {
        if let Effect::Surface(surface) = effect
            && let Some(app) = &surface.app
        {
            match &surface.view {
                SurfaceView::Tree(tree) => board.publish(app, tree.clone()),
                SurfaceView::Closed => board.close(app),
                SurfaceView::Failed { .. } => {}
            }
        }
    }
}

/// The agents' session: the one session that every RPC call runs in, in
/// order (decision 0008: agents act only through the port). It is a
/// session like a terminal's, of kind `agent` in `ps`, with its own folder
/// and variables, on the same computer, journal and shared history. It
/// starts at the first call, and again after `kill` ends it or a call fails.
pub struct Agent {
    host: DreamHost,
}

/// Why an agent's call has no reply.
pub enum AgentError {
    /// [`MAX_SESSIONS`] are open, so the agents' session cannot start.
    Full,
    /// The session ended, and nothing of the call was saved: why.
    Ended(String),
}

impl AgentError {
    fn ended(e: &Ended) -> AgentError {
        AgentError::Ended(format!(
            "Dream could not save this call ({}). Nothing of it was saved.",
            e.why()
        ))
    }
}

/// The agents' session, if one runs: [`call`] takes it while a call runs.
pub type AgentSlot = tokio::sync::Mutex<Option<Agent>>;

const UPGRADING_CALL: &str =
    "Dream is upgrading its supervisor; nothing of this call ran. Call again in a moment.";

/// The agents' session held for a supervisor upgrade: no call runs while
/// it is held. Dropping it after the new supervisor took over ends the
/// old one's session.
pub type HeldAgent<'a> = tokio::sync::MutexGuard<'a, Option<Agent>>;

/// Park the agents' session for a supervisor upgrade: wait at most
/// `within` for the call that runs to end, and give its state, if it
/// runs, with the slot held.
pub async fn park_agent(
    slot: &AgentSlot,
    within: Duration,
) -> Result<(HeldAgent<'_>, Option<ParkedSession>), String> {
    let mut held = tokio::time::timeout(within, slot.lock())
        .await
        .map_err(|_| {
            format!(
                "the agents' session still ran a call when the wait for an event boundary ended ({} s); nothing changed",
                within.as_secs()
            )
        })?;
    let parked = match held.as_mut() {
        Some(agent) if agent.host.killed_by().is_none() => {
            Some(agent.host.park(None, String::new())?)
        }
        _ => None,
    };
    Ok((held, parked))
}

impl Agent {
    async fn start(computer: Arc<Computer>) -> Result<Agent, AgentError> {
        if let Some(parked) = computer.claim(None, Client::Agent) {
            return DreamHost::resume(computer, Size::default(), parked)
                .map(|host| Agent { host })
                .map_err(|refusal| match refusal {
                    Refusal::Failed(why) => AgentError::Ended(format!(
                        "the agents' session did not go on after the upgrade ({why}). Nothing of this call was saved."
                    )),
                    Refusal::Full | Refusal::Upgrading => AgentError::Full,
                });
        }
        let host =
            DreamHost::new(computer, Size::default(), None, Client::Agent).map_err(|refusal| {
                match refusal {
                    Refusal::Full => AgentError::Full,
                    Refusal::Failed(why) => AgentError::Ended(format!(
                        "the agents' session did not start ({why}). Nothing of this call was saved."
                    )),
                    Refusal::Upgrading => AgentError::Ended(UPGRADING_CALL.to_owned()),
                }
            })?;
        let (host, _) = step(host, start_input(Client::Agent)).await?;
        Ok(Agent { host })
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
    if computer.upgrading() {
        return Err(AgentError::Ended(UPGRADING_CALL.to_owned()));
    }
    let agent = match slot.take() {
        Some(agent) if agent.host.killed_by().is_none() => agent,
        _ => Agent::start(computer.clone()).await?,
    };
    let Agent { mut host } = agent;
    host.touched();
    let mut input = Input::Request(request);
    loop {
        let effects;
        (host, effects) = step(host, input).await?;
        publish(&computer.surfaces, &effects);
        let mut timer = None;
        let mut reply = None;
        for effect in effects {
            match effect {
                Effect::Reply(r) => reply = Some(r),
                Effect::Timer { id, after_ms } => timer = Some((id, after_ms)),
                Effect::Output(_) | Effect::Surface(_) => {}
            }
        }
        if let Some(reply) = reply {
            *slot = Some(Agent { host });
            return Ok(reply);
        }
        let Some((id, after_ms)) = timer else {
            return Err(AgentError::Ended(format!("{BUG}: the shell gave no reply")));
        };
        let term = host.term.clone();
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(after_ms)) => {}
            () = term.kill.notified() => {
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
async fn step(mut host: DreamHost, input: Input) -> Result<(DreamHost, Vec<Effect>), AgentError> {
    let computer = host.computer.clone();
    let task = tokio::task::spawn_blocking(move || {
        let done = host.update(input);
        (host, done)
    });
    match task.await {
        Ok((host, Ok(effects))) => Ok((host, effects)),
        Ok((_, Err(e))) => Err(AgentError::ended(&e)),
        Err(_) => Err(AgentError::Ended(format!(
            "Dream could not save this call ({}). Nothing of it was saved.",
            after_panic(computer).await
        ))),
    }
}

/// Run `work`, a kernel or shell swap of the supervisor, off the tokio
/// workers: its shadow replay runs lines on a shadow kernel, and its
/// activation waits for an event boundary. `None` if it panicked.
#[allow(
    clippy::disallowed_methods,
    reason = "the supervisor's swaps: a shadow replay runs lines on a shadow kernel, off the tokio workers"
)]
pub async fn supervise<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}
