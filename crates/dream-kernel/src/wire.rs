//! The syscall ABI as values, so that a call can cross a boundary (the
//! WASM boundary between `shell.wasm` and `kernel.wasm`) as JSON: each
//! [`Host`] call is a [`SysCall`], and its answer a [`SysReply`].
//! [`serve`] answers a call on a [`Host`], and [`Remote`] is a [`Host`]
//! that sends each call and reads its answer.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::abi::{
    AppSource, AppState, FsEntry, FsError, Host, LineEnd, Login, Proc, RunningApp, Size, Syscall,
    Time,
};
use crate::sys::{Record, Spawn, SysError};
use crate::version::Version;

/// One syscall with its arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum SysCall {
    Now,
    TermSize,
    ShellConfig,
    LastLogin,
    RecordLogin { login: Login },
    RunningApps,
    FsStat { path: String },
    FsList { path: String },
    FsRead { path: String },
    FsWrite { path: String, text: String },
    FsTouch { path: String },
    FsMkdir { path: String },
    FsRemove { path: String },
    FsMove { from: String, to: String },
    FsCopy { from: String, to: String },
    FsEnd { end: LineEnd },
    FsResume { keep: bool },
    Procs,
    SessionId,
    Kill { id: u64 },
    UptimeMs,
    MonotonicMs,
    AppNames,
    AppSource { name: String },
    AppEngine,
    AbiVersions,
    AppSpawn { spawn: Spawn },
    AppExit { pid: u64 },
    AuditList,
    AppState { name: String },
    AppSave { name: String, state: AppState },
    AppRunning,
}

impl SysCall {
    /// Which syscall it is.
    pub fn syscall(&self) -> Syscall {
        match self {
            SysCall::Now => Syscall::Now,
            SysCall::TermSize => Syscall::TermSize,
            SysCall::ShellConfig => Syscall::ShellConfig,
            SysCall::LastLogin => Syscall::LastLogin,
            SysCall::RecordLogin { .. } => Syscall::RecordLogin,
            SysCall::RunningApps => Syscall::RunningApps,
            SysCall::FsStat { .. } => Syscall::FsStat,
            SysCall::FsList { .. } => Syscall::FsList,
            SysCall::FsRead { .. } => Syscall::FsRead,
            SysCall::FsWrite { .. } => Syscall::FsWrite,
            SysCall::FsTouch { .. } => Syscall::FsTouch,
            SysCall::FsMkdir { .. } => Syscall::FsMkdir,
            SysCall::FsRemove { .. } => Syscall::FsRemove,
            SysCall::FsMove { .. } => Syscall::FsMove,
            SysCall::FsCopy { .. } => Syscall::FsCopy,
            SysCall::FsEnd { .. } => Syscall::FsEnd,
            SysCall::FsResume { .. } => Syscall::FsResume,
            SysCall::Procs => Syscall::Procs,
            SysCall::SessionId => Syscall::SessionId,
            SysCall::Kill { .. } => Syscall::Kill,
            SysCall::UptimeMs => Syscall::UptimeMs,
            SysCall::MonotonicMs => Syscall::MonotonicMs,
            SysCall::AppNames => Syscall::AppNames,
            SysCall::AppSource { .. } => Syscall::AppSource,
            SysCall::AppEngine => Syscall::AppEngine,
            SysCall::AbiVersions => Syscall::AbiVersions,
            SysCall::AppSpawn { .. } => Syscall::AppSpawn,
            SysCall::AppExit { .. } => Syscall::AppExit,
            SysCall::AuditList => Syscall::AuditList,
            SysCall::AppState { .. } => Syscall::AppState,
            SysCall::AppSave { .. } => Syscall::AppSave,
            SysCall::AppRunning => Syscall::AppRunning,
        }
    }
}

/// The answer to a [`SysCall`], of the type its [`Host`] method returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SysReply {
    Time(Time),
    Size(Size),
    Config(Result<Option<String>, String>),
    LastLogin(Result<Option<Login>, String>),
    Recorded(Result<(), String>),
    Count(usize),
    Entry(Result<FsEntry, FsError>),
    Entries(Result<Vec<FsEntry>, FsError>),
    Text(Result<String, FsError>),
    Fs(Result<(), FsError>),
    Ended,
    Procs(Vec<Proc>),
    Id(u64),
    Killed(bool),
    Ms(u64),
    Names(Vec<String>),
    Source(Result<Option<AppSource>, String>),
    /// Whether the supervisor lends this process the app engine.
    Engine(bool),
    Versions(Vec<Version>),
    Spawned(Result<u64, SysError>),
    Audit(Vec<Record>),
    AppState(Result<Option<AppState>, String>),
    Running(Vec<RunningApp>),
}

/// Answer `call` on `host`.
pub fn serve<H: Host + ?Sized>(host: &mut H, call: SysCall) -> SysReply {
    match call {
        SysCall::Now => SysReply::Time(host.now()),
        SysCall::TermSize => SysReply::Size(host.term_size()),
        SysCall::ShellConfig => SysReply::Config(host.shell_config()),
        SysCall::LastLogin => SysReply::LastLogin(host.last_login()),
        SysCall::RecordLogin { login } => SysReply::Recorded(host.record_login(&login)),
        SysCall::RunningApps => SysReply::Count(host.running_apps()),
        SysCall::FsStat { path } => SysReply::Entry(host.fs_stat(&path)),
        SysCall::FsList { path } => SysReply::Entries(host.fs_list(&path)),
        SysCall::FsRead { path } => SysReply::Text(host.fs_read(&path)),
        SysCall::FsWrite { path, text } => SysReply::Fs(host.fs_write(&path, text)),
        SysCall::FsTouch { path } => SysReply::Fs(host.fs_touch(&path)),
        SysCall::FsMkdir { path } => SysReply::Fs(host.fs_mkdir(&path)),
        SysCall::FsRemove { path } => SysReply::Fs(host.fs_remove(&path)),
        SysCall::FsMove { from, to } => SysReply::Fs(host.fs_move(&from, &to)),
        SysCall::FsCopy { from, to } => SysReply::Fs(host.fs_copy(&from, &to)),
        SysCall::FsEnd { end } => {
            host.fs_end(end);
            SysReply::Ended
        }
        SysCall::FsResume { keep } => SysReply::Fs(host.fs_resume(keep)),
        SysCall::Procs => SysReply::Procs(host.procs()),
        SysCall::SessionId => SysReply::Id(host.session_id()),
        SysCall::Kill { id } => SysReply::Killed(host.kill(id)),
        SysCall::UptimeMs => SysReply::Ms(host.uptime_ms()),
        SysCall::MonotonicMs => SysReply::Ms(host.monotonic_ms()),
        SysCall::AppNames => SysReply::Names(host.app_names()),
        SysCall::AppSource { name } => SysReply::Source(host.app_source(&name)),
        SysCall::AppEngine => SysReply::Engine(host.app_engine().is_some()),
        SysCall::AbiVersions => SysReply::Versions(host.abi_versions()),
        SysCall::AppSpawn { spawn } => SysReply::Spawned(host.app_spawn(&spawn)),
        SysCall::AppExit { pid } => {
            host.app_exit(pid);
            SysReply::Ended
        }
        SysCall::AuditList => SysReply::Audit(host.audit_list()),
        SysCall::AppState { name } => SysReply::AppState(host.app_state(&name)),
        SysCall::AppSave { name, state } => SysReply::Fs(host.app_save(&name, &state)),
        SysCall::AppRunning => SysReply::Running(host.app_running()),
    }
}

/// A [`Host`] whose every call goes through `send`, which carries a
/// [`SysCall`] to the kernel and gives its [`SysReply`]. `engine` is the
/// app engine that [`Host::app_engine`] gives when the kernel grants it.
pub struct Remote<'e, F, E: ?Sized> {
    send: F,
    engine: &'e E,
}

impl<'e, F: Fn(SysCall) -> SysReply, E: ?Sized> Remote<'e, F, E> {
    pub fn new(send: F, engine: &'e E) -> Self {
        Remote { send, engine }
    }
}

fn mismatch(call: Syscall, reply: &SysReply) -> ! {
    panic!("the kernel answered the syscall {call:?} with {reply:?}")
}

macro_rules! ask {
    ($self:ident, $call:expr, $variant:ident) => {{
        let call = $call;
        let which = call.syscall();
        match ($self.send)(call) {
            SysReply::$variant(value) => value,
            other => mismatch(which, &other),
        }
    }};
}

impl<F: Fn(SysCall) -> SysReply, E: ?Sized> Host for Remote<'_, F, E> {
    type Engine = E;

    fn now(&mut self) -> Time {
        ask!(self, SysCall::Now, Time)
    }

    fn term_size(&mut self) -> Size {
        ask!(self, SysCall::TermSize, Size)
    }

    fn shell_config(&mut self) -> Result<Option<String>, String> {
        ask!(self, SysCall::ShellConfig, Config)
    }

    fn last_login(&mut self) -> Result<Option<Login>, String> {
        ask!(self, SysCall::LastLogin, LastLogin)
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        ask!(self, SysCall::RecordLogin { login: *login }, Recorded)
    }

    fn running_apps(&mut self) -> usize {
        ask!(self, SysCall::RunningApps, Count)
    }

    fn fs_stat(&mut self, path: &str) -> Result<FsEntry, FsError> {
        ask!(
            self,
            SysCall::FsStat {
                path: path.to_owned()
            },
            Entry
        )
    }

    fn fs_list(&mut self, path: &str) -> Result<Vec<FsEntry>, FsError> {
        ask!(
            self,
            SysCall::FsList {
                path: path.to_owned()
            },
            Entries
        )
    }

    fn fs_read(&mut self, path: &str) -> Result<String, FsError> {
        ask!(
            self,
            SysCall::FsRead {
                path: path.to_owned()
            },
            Text
        )
    }

    fn fs_write(&mut self, path: &str, text: String) -> Result<(), FsError> {
        let path = path.to_owned();
        ask!(self, SysCall::FsWrite { path, text }, Fs)
    }

    fn fs_touch(&mut self, path: &str) -> Result<(), FsError> {
        ask!(
            self,
            SysCall::FsTouch {
                path: path.to_owned()
            },
            Fs
        )
    }

    fn fs_mkdir(&mut self, path: &str) -> Result<(), FsError> {
        ask!(
            self,
            SysCall::FsMkdir {
                path: path.to_owned()
            },
            Fs
        )
    }

    fn fs_remove(&mut self, path: &str) -> Result<(), FsError> {
        ask!(
            self,
            SysCall::FsRemove {
                path: path.to_owned()
            },
            Fs
        )
    }

    fn fs_move(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let (from, to) = (from.to_owned(), to.to_owned());
        ask!(self, SysCall::FsMove { from, to }, Fs)
    }

    fn fs_copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let (from, to) = (from.to_owned(), to.to_owned());
        ask!(self, SysCall::FsCopy { from, to }, Fs)
    }

    fn fs_end(&mut self, end: LineEnd) {
        let call = SysCall::FsEnd { end };
        let which = call.syscall();
        match (self.send)(call) {
            SysReply::Ended => {}
            other => mismatch(which, &other),
        }
    }

    fn fs_resume(&mut self, keep: bool) -> Result<(), FsError> {
        ask!(self, SysCall::FsResume { keep }, Fs)
    }

    fn procs(&mut self) -> Vec<Proc> {
        ask!(self, SysCall::Procs, Procs)
    }

    fn session_id(&mut self) -> u64 {
        ask!(self, SysCall::SessionId, Id)
    }

    fn kill(&mut self, id: u64) -> bool {
        ask!(self, SysCall::Kill { id }, Killed)
    }

    fn uptime_ms(&mut self) -> u64 {
        ask!(self, SysCall::UptimeMs, Ms)
    }

    fn monotonic_ms(&mut self) -> u64 {
        ask!(self, SysCall::MonotonicMs, Ms)
    }

    fn app_names(&mut self) -> Vec<String> {
        ask!(self, SysCall::AppNames, Names)
    }

    fn app_source(&mut self, name: &str) -> Result<Option<AppSource>, String> {
        ask!(
            self,
            SysCall::AppSource {
                name: name.to_owned()
            },
            Source
        )
    }

    fn app_engine(&self) -> Option<&E> {
        ask!(self, SysCall::AppEngine, Engine).then_some(self.engine)
    }

    fn abi_versions(&mut self) -> Vec<Version> {
        ask!(self, SysCall::AbiVersions, Versions)
    }

    fn app_spawn(&mut self, spawn: &Spawn) -> Result<u64, SysError> {
        let spawn = spawn.clone();
        ask!(self, SysCall::AppSpawn { spawn }, Spawned)
    }

    fn app_exit(&mut self, pid: u64) {
        let call = SysCall::AppExit { pid };
        let which = call.syscall();
        match (self.send)(call) {
            SysReply::Ended => {}
            other => mismatch(which, &other),
        }
    }

    fn audit_list(&mut self) -> Vec<Record> {
        ask!(self, SysCall::AuditList, Audit)
    }

    fn app_state(&mut self, name: &str) -> Result<Option<AppState>, String> {
        let name = name.to_owned();
        ask!(self, SysCall::AppState { name }, AppState)
    }

    fn app_save(&mut self, name: &str, state: &AppState) -> Result<(), FsError> {
        let (name, state) = (name.to_owned(), state.clone());
        ask!(self, SysCall::AppSave { name, state }, Fs)
    }

    fn app_running(&mut self) -> Vec<RunningApp> {
        ask!(self, SysCall::AppRunning, Running)
    }
}

/// Read a value that crossed the WASM boundary as JSON. Values nest as
/// deep as drsh lets them, which is deeper than serde_json's default
/// limit, so the reader has none.
pub fn from_slice<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    reader.disable_recursion_limit();
    let value = T::deserialize(&mut reader)?;
    reader.end()?;
    Ok(value)
}
