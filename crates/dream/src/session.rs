//! # Saved sessions
//!
//! Each session has a key, which the server sends as the first message, a
//! binary JSON `{"session":"<key>"}`. The page keeps it for its tab and
//! opens its next socket with `/ws/terminal?session=<key>`, so a tab that
//! reconnects (after a restart, too) gets its history and current folder
//! back. Session variables (`let`) are not saved, as in Nushell. A key that
//! is unknown, or that an open socket already uses (a duplicated tab), gets
//! a new session and a new key.

use std::collections::VecDeque;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use dream_kernel::boot::Outcome;
use dream_kernel::host::{Boundary, Clock, HostCalls, Terminal};
use dream_kernel::{BootError, Kernel, Session, Version};
use drsh::theme::Role;
use drsh::{Client, Drsh, Effect, Input, Reply, Request, Size, State, Time};
use drsh_quickjs::{Interrupt, QuickJs};
use tokio::sync::Notify;
use tokio::time::Sleep;

use crate::clock;
use crate::fault::{self, Point};
use crate::home;
use crate::store::{self, StoreError};

pub use dream_kernel::proc::{Full, MAX_SESSIONS};

/// The version of the host calls that this supervisor implements.
pub const HOST_CALLS: Version = Version::new(1, 0);

/// Why a line that hit a bug saved nothing.
const BUG: &str = dream_kernel::session::BUG;

struct SupervisorClock;

impl Clock for SupervisorClock {
    fn now(&self) -> Time {
        clock::now()
    }

    fn monotonic_ms(&self) -> u64 {
        clock::monotonic_ms()
    }
}

fn fault_at(boundary: Boundary<'_>) {
    match boundary {
        Boundary::Accepted { data, waiting } => {
            fault::arm(data, waiting);
            fault::hit(Point::Accept);
        }
        Boundary::Write => fault::hit(Point::PanicInLine),
        Boundary::Change => fault::hit(Point::PanicInChange),
        Boundary::BeforeCommit => {
            fault::hit(Point::PanicInCommit);
            fault::hit(Point::BeforeCommit);
        }
        Boundary::AfterCommit => fault::hit(Point::AfterCommit),
        Boundary::End => fault::disarm(),
    }
}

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
/// the DreamKernel, which holds its rules and state, and the computer's
/// lock, held while this process runs it (one writer).
pub struct Computer {
    kernel: Arc<Kernel>,
    _lock: home::Lock,
}

impl Computer {
    /// Boot the computer: take its lock, open its store, and boot the
    /// kernel on it with the supervisor's host calls. If the old host
    /// folder of apps is there, the kernel moves its apps into `/apps`,
    /// and then the folder is renamed (see [`AppsMove`]).
    pub fn new(dir: PathBuf) -> Result<(Arc<Computer>, Option<AppsMove>), String> {
        let lock = home::lock_computer(&dir)?;
        let store = store::open(&dir)?;
        let old = dir.join("apps");
        let old_apps = home::old_apps(&old, dream_kernel::fs::MAX_FILE);
        let calls = HostCalls {
            version: HOST_CALLS,
            store,
            clock: Arc::new(SupervisorClock),
            probe: fault_at,
        };
        let (kernel, moved) = Kernel::boot::<Drsh>(calls, old_apps).map_err(|e| match e {
            BootError::Store(e) | BootError::Version(e) => {
                format!("cannot boot the computer in {}: {e}", dir.display())
            }
            BootError::Layout(e) => e,
        })?;
        let moved = moved.map(|moved| AppsMove {
            renamed: home::retire_old_apps(&old),
            old,
            moved,
        });
        Ok((
            Arc::new(Computer {
                kernel,
                _lock: lock,
            }),
            moved,
        ))
    }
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
}

impl Terminal for PageTerminal {
    fn size(&self) -> Size {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hang_up(&self) {
        self.kill.notify_one();
    }
}

impl PageTerminal {
    fn resize(&self, size: Size) {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = size;
    }
}

/// One session for the supervisor: the kernel's [`Session`], its terminal,
/// and the app engine it lends the kernel, which Ctrl-C stops.
pub struct DreamHost {
    session: Session,
    kernel: Arc<Kernel>,
    term: Arc<PageTerminal>,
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
        let term = Arc::new(PageTerminal {
            size: Mutex::new(size),
            kill: Notify::new(),
        });
        let terminal: Arc<dyn Terminal> = term.clone();
        let session = Session::open(&computer.kernel, key, new_key(), kind, terminal)?;
        let interrupt = Interrupt::default();
        Ok(DreamHost {
            session,
            kernel: computer.kernel.clone(),
            term,
            engine: QuickJs::new(interrupt.clone()),
            interrupt,
        })
    }

    fn first_state(&mut self) -> State {
        self.session.first_state::<Drsh>()
    }

    fn update(&mut self, state: State, input: Input) -> Result<(State, Vec<Effect>), StoreError> {
        let engine: &dyn drsh::Engine = &self.engine;
        self.session.update::<Drsh>(state, input, Some(engine))
    }

    fn killed_by(&self) -> Option<u64> {
        self.session.killed_by()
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
    let key = serde_json::json!({ "session": host.session.key() }).to_string();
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
            host.session.touched();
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
                host.term.resize(size);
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
    let kernel = host.kernel.clone();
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
                        let why = after_panic(kernel).await;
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
async fn after_panic(kernel: Arc<Kernel>) -> String {
    let reload = tokio::task::spawn_blocking(move || kernel.recover());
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
    host.session.touched();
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
async fn step(
    mut host: DreamHost,
    state: State,
    input: Input,
) -> Result<(DreamHost, State, Vec<Effect>), AgentError> {
    let kernel = host.kernel.clone();
    let task = tokio::task::spawn_blocking(move || {
        let done = host.update(state, input);
        (host, done)
    });
    match task.await {
        Ok((host, Ok((state, effects)))) => Ok((host, state, effects)),
        Ok((_, Err(e))) => Err(AgentError::store(&e)),
        Err(_) => Err(AgentError::Ended(format!(
            "Dream could not save this call ({}). Nothing of it was saved.",
            after_panic(kernel).await
        ))),
    }
}
