//! One terminal session: the `/ws/terminal` socket driven through drsh.
//!
//! Text messages are keystrokes. A binary message is a JSON control message;
//! the only one is `{"resize":{"cols":120,"rows":40}}`. The first size comes
//! from the query string: `/ws/terminal?cols=120&rows=40` (80x24 if absent).
//!
//! All sessions share one [`Computer`]: its filesystem and its list of
//! processes. A session holds the filesystem lock for each whole update, so
//! a line that does not wait runs and commits with nothing in between. A
//! line that waits commits when its wait ends, and only if no other commit
//! changed a path it used (see "Concurrency" in `fs.rs`).
//!
//! A session takes the filesystem lock only when its update first uses the
//! filesystem, and holds it to the end of the update. So a line that only
//! runs an app (which can take up to its time limit) does not hold up the
//! other sessions. Each update runs on a blocking thread
//! (`spawn_blocking`), so a long one holds up no tokio worker, and the
//! session reads its socket meanwhile: Ctrl-C while a line runs raises the
//! session's [`Interrupt`], which stops the line's app call at once. The
//! other messages wait and are handled in order when the update ends.
//!
//! Apps are the folders of Dream's own `/apps`, each with a `main.ts`
//! (`/apps/<name>/main.ts`), so `/apps` is on the command path. Until F5-01
//! moves them all there, the folders of the interim host folder
//! `DREAM_HOME/computers/default/apps/<name>/` are apps too; an app in
//! `/apps` wins over one of the same name there. Only this crate reads
//! them; drsh runs them on the QuickJS engine (`drsh-quickjs`).

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket};
use drsh::theme::Role;
use drsh::{
    AppSource, Client, Drsh, Effect, Engine, FsEntry, FsError, Host, Input, LineEnd, Login, Proc,
    Size, State, Time,
};
use drsh_quickjs::{Interrupt, QuickJs};
use tokio::sync::Notify;
use tokio::time::Sleep;

use crate::fs::{Fs, Parked};

/// The time now, from the host clock, with the local UTC offset.
fn clock_now() -> Time {
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let offset_secs = chrono::Local::now().offset().local_minus_utc();
    Time {
        unix_ms,
        offset_min: offset_secs / 60,
    }
}

/// Lock a mutex. A panic while it was held (a bug) leaves the data as the
/// last complete change made it, so the lock is still used.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One open session, as `ps` lists it.
struct Open {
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

/// The computer that all sessions share: `DREAM_HOME/computers/default`.
pub struct Computer {
    dir: PathBuf,
    booted: Instant,
    fs: Mutex<Fs>,
    sessions: Mutex<Sessions>,
}

impl Computer {
    /// Boot the computer: its filesystem gets Dream's layout, with an
    /// empty `/tmp` (see `boot.rs`).
    pub fn new(dir: PathBuf) -> Result<Arc<Computer>, String> {
        let now = clock_now();
        let mut fs = Fs::new(now);
        crate::boot::boot(&mut fs, now)?;
        Ok(Arc::new(Computer {
            dir,
            booted: Instant::now(),
            fs: Mutex::new(fs),
            sessions: Mutex::new(Sessions::default()),
        }))
    }
}

/// The `sys` primitives for one session.
pub struct DreamHost {
    computer: Arc<Computer>,
    id: u64,
    kill: Arc<Notify>,
    size: Size,
    /// The filesystem changes of a line that waits.
    parked: Option<Parked>,
    /// Ctrl-C for this session's app calls.
    interrupt: Interrupt,
    /// Runs the apps, and stops them on Ctrl-C.
    engine: QuickJs,
}

impl DreamHost {
    /// Open a session on `computer`, with a terminal of `size`.
    pub fn new(computer: Arc<Computer>, size: Size) -> Self {
        let kill = Arc::new(Notify::new());
        let id = {
            let mut sessions = lock(&computer.sessions);
            sessions.next += 1;
            let id = sessions.next;
            sessions.open.insert(
                id,
                Open {
                    kind: Client::Browser,
                    started: clock_now(),
                    last_input: Instant::now(),
                    kill: kill.clone(),
                    killed_by: None,
                },
            );
            id
        };
        let interrupt = Interrupt::default();
        DreamHost {
            computer,
            id,
            kill,
            size,
            parked: None,
            engine: QuickJs::new(interrupt.clone()),
            interrupt,
        }
    }

    fn last_login_path(&self) -> PathBuf {
        self.computer.dir.join("last-login.json")
    }

    /// Run one drsh update, on this thread. The filesystem is locked from
    /// its first use to the end of the update.
    fn update(&mut self, state: State, input: Input) -> (State, Vec<Effect>) {
        let computer = self.computer.clone();
        let mut line = Line {
            host: self,
            fs: None,
            mutex: &computer.fs,
        };
        let result = Drsh::update(state, input, &mut line);
        if let Some(mut fs) = line.fs.take() {
            fs.settle();
        }
        result
    }

    fn apps_dir(&self) -> PathBuf {
        self.computer.dir.join("apps")
    }

    /// Note input now, for the idle time in `ps`.
    fn touched(&self) {
        if let Some(open) = lock(&self.computer.sessions).open.get_mut(&self.id) {
            open.last_input = Instant::now();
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
        // socket closed) is stopped: its changes are dropped, as Ctrl-C does.
        if let Some(parked) = self.parked.take() {
            lock(&self.computer.fs).drop_parked(parked);
        }
        lock(&self.computer.sessions).open.remove(&self.id);
    }
}

/// The host for one update: the session, and the filesystem, locked once
/// the update uses it.
struct Line<'a> {
    host: &'a mut DreamHost,
    fs: Option<MutexGuard<'a, Fs>>,
    mutex: &'a Mutex<Fs>,
}

impl Line<'_> {
    /// The filesystem, locked until the update ends.
    fn fs(&mut self) -> &mut Fs {
        self.fs.get_or_insert_with(|| lock(self.mutex))
    }

    /// Look at the filesystem outside the line: with the lock the update
    /// holds, or else with the lock for just this look. So a line that only
    /// runs an app holds no lock while the app runs.
    fn peek<T>(&self, look: impl FnOnce(&Fs) -> T) -> T {
        match &self.fs {
            Some(fs) => look(fs),
            None => look(&lock(self.mutex)),
        }
    }

    /// The apps in Dream's own `/apps`: each folder with a `main.ts` file.
    fn logical_apps(&self) -> Vec<String> {
        self.peek(|fs| {
            fs.peek_dirs("/apps")
                .into_iter()
                .filter(|name| fs.peek_read(&logical_main(name)).is_some())
                .collect()
        })
    }
}

/// The `main.ts` of the app `name` in Dream's own `/apps`.
fn logical_main(name: &str) -> String {
    format!("/apps/{name}/main.ts")
}

impl Host for Line<'_> {
    fn now(&mut self) -> Time {
        clock_now()
    }

    fn term_size(&mut self) -> Size {
        self.host.size
    }

    fn shell_config(&mut self) -> Result<Option<String>, String> {
        match self.fs().read("/config/shell.toml") {
            Ok(text) => Ok(Some(text)),
            Err(FsError::NotFound) => Ok(None),
            Err(FsError::IsADir) => Err("it is a folder".to_owned()),
            Err(e) => Err(format!("{e:?}")),
        }
    }

    fn last_login(&mut self) -> Result<Option<Login>, String> {
        let path = self.host.last_login_path();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let bad = || format!("{} is not a login record", path.display());
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| bad())?;
        let unix_ms = json["unix_ms"].as_i64().ok_or_else(bad)?;
        let offset_min = json["offset_min"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(bad)?;
        let client = json["client"]
            .as_str()
            .and_then(Client::from_name)
            .ok_or_else(bad)?;
        Ok(Some(Login {
            at: Time {
                unix_ms,
                offset_min,
            },
            client,
        }))
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        let json = serde_json::json!({
            "unix_ms": login.at.unix_ms,
            "offset_min": login.at.offset_min,
            "client": login.client.name(),
        });
        let path = self.host.last_login_path();
        fs::write(&path, format!("{json}\n")).map_err(|e| e.to_string())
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
        self.fs().write(path, text, clock_now())
    }

    fn fs_touch(&mut self, path: &str) -> Result<(), FsError> {
        self.fs().touch(path, clock_now())
    }

    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError> {
        self.fs().mkdir(path, clock_now())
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
        if let Some(parked) = self.fs().end(end) {
            self.host.parked = Some(parked);
        }
    }

    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError> {
        match self.host.parked.take() {
            Some(parked) if keep => self.fs().resume(parked),
            Some(parked) => {
                self.fs().drop_parked(parked);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn procs(&mut self) -> Vec<Proc> {
        let now = Instant::now();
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

    fn app_names(&mut self) -> Vec<String> {
        let mut names = self.logical_apps();
        let dir = self.host.apps_dir();
        if let Ok(entries) = fs::read_dir(&dir) {
            names.extend(
                entries
                    .filter_map(Result::ok)
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|name| drsh::is_app_name(name))
                    .filter(|name| dir.join(name).join("main.ts").is_file()),
            );
        }
        names.retain(|name| drsh::is_app_name(name));
        names.sort();
        names.dedup();
        names
    }

    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String> {
        if !drsh::is_app_name(name) {
            return Ok(None);
        }
        let main = logical_main(name);
        if let Some(text) = self.peek(|fs| fs.peek_read(&main)) {
            return Ok(Some(AppSource {
                name: name.to_owned(),
                path: main,
                text,
            }));
        }
        let path = self.host.apps_dir().join(name).join("main.ts");
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        // Read at most one byte past the limit: drsh says the file is too
        // big, and a huge file is never read whole.
        let mut bytes = Vec::new();
        let limit = u64::try_from(drsh::MAX_SOURCE).unwrap_or(u64::MAX) + 1;
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let shown = crate::banner::tilde(&path);
        let text = String::from_utf8(bytes).or_else(|e| {
            // A cut in the middle of a character, past the limit, is
            // still too big; anything else is not UTF-8.
            if e.as_bytes().len() > drsh::MAX_SOURCE {
                Ok(String::from_utf8_lossy(e.as_bytes()).into_owned())
            } else {
                Err(format!("{shown} is not UTF-8 text"))
            }
        })?;
        Ok(Some(AppSource {
            name: name.to_owned(),
            path: shown,
            text,
        }))
    }

    fn app_engine(&self) -> Option<&dyn Engine> {
        Some(&self.host.engine)
    }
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

/// Run one session until the socket closes.
pub async fn run(mut socket: WebSocket, host: DreamHost) {
    let mut timer: Option<(u64, Pin<Box<Sleep>>)> = None;
    let stamp = env!("DREAM_BUILD_STAMP");
    let start = Input::Start {
        client: Client::Browser,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        stamp: (!stamp.is_empty()).then(|| stamp.to_owned()),
    };
    // Messages that came while an update ran, in order.
    let mut queue: VecDeque<Received> = VecDeque::new();
    // A Ctrl-C stopped an app call: the Ctrl-C key that did it is dropped,
    // with the keys typed before it, as a running line drops them.
    let mut drop_ctrl_c = false;
    let Some((mut host, mut state, effects)) =
        update(&mut socket, host, Drsh::init(), start, &mut queue).await
    else {
        return;
    };
    if apply(&mut socket, &mut timer, effects).await.is_err() {
        return;
    }
    let kill = host.kill.clone();
    loop {
        let input = if let Some(message) = queue.pop_front() {
            match next(message, &mut host, &mut drop_ctrl_c) {
                Next::Input(input) => input,
                Next::Skip => continue,
                Next::Closed => return,
            }
        } else {
            tokio::select! {
                () = kill.notified() => {
                    let by = host.killed_by().map_or_else(String::new, |id| format!(" by session {id}"));
                    let note = Role::Muted.paint(&format!("Session ended: killed{by}."));
                    let _ = socket.send(Message::Text(format!("\r\n{note}\r\n").into())).await;
                    let _ = socket.send(Message::Close(None)).await;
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
/// panicked (a bug): the session ends.
async fn update(
    socket: &mut WebSocket,
    mut host: DreamHost,
    state: State,
    input: Input,
    queue: &mut VecDeque<Received>,
) -> Option<(DreamHost, State, Vec<Effect>)> {
    let interrupt = host.interrupt.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        let (state, effects) = host.update(state, input);
        (host, state, effects)
    });
    let mut open = true;
    loop {
        tokio::select! {
            done = &mut task => return done.ok(),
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
        }
    }
    Ok(())
}
