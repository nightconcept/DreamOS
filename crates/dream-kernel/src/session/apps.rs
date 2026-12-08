use crate::abi::{self, Caps, Host, Time};
use crate::path;
use crate::sys::{
    APP_CAPS, Answer, Call, Code, MAX_AUDIT, MAX_CALLS, MAX_DEPTH, MAX_OUTPUT, Me, ProcRow, Record,
    Reply, Spawn, SysError,
};
use crate::version::Version;

use super::{Called, Kernel, Refused, Syscalls};

pub(super) struct AppProc {
    session: u64,
    parent: Option<u64>,
    name: String,
    caps: Caps,
    abi: Version,
    cwd: String,
    depth: usize,
    calls: u32,
    output: usize,
    started: Time,
}

fn ended(pid: u64) -> SysError {
    SysError::new(
        Code::Ended,
        format!(
            "the app's call has ended: its process {pid} is gone, so it can make no more syscalls"
        ),
    )
}

impl Kernel {
    pub(super) fn spawn_app(
        &mut self,
        session: u64,
        parent: Option<u64>,
        spawn: &Spawn,
    ) -> Result<u64, SysError> {
        let held = match parent {
            Some(parent) => self.running.get(&parent).map(|p| (p.caps, p.depth)),
            None => self
                .sessions
                .get(&session)
                .and_then(|s| s.line.as_ref())
                .map(|line| (line.caps, 0)),
        };
        let Some((held, above)) = held else {
            return Err(ended(parent.unwrap_or(session)));
        };
        if let Some(why) = abi::SUPPORTED.refusal("syscall ABI", spawn.abi) {
            return Err(SysError::new(
                Code::Abi,
                format!("the app `{}` cannot run: {why}", path::shown(&spawn.name)),
            ));
        }
        if !abi::is_app_name(&spawn.name) {
            return Err(SysError::new(
                Code::BadArgument,
                format!("`{}` is not an app's name", path::shown(&spawn.name)),
            ));
        }
        let depth = above.saturating_add(1);
        if depth > MAX_DEPTH {
            return Err(SysError::new(
                Code::Limit,
                format!(
                    "the app `{}` cannot run: apps may run apps at most {MAX_DEPTH} deep",
                    spawn.name
                ),
            ));
        }
        let declared: Vec<_> = spawn
            .caps
            .iter()
            .copied()
            .filter(|cap| APP_CAPS.contains(cap))
            .collect();
        let caps = Caps::of(&declared).and(held);
        let pid = self.procs.reserve();
        let cwd = match parent.and_then(|p| self.running.get(&p)) {
            Some(parent) => parent.cwd.clone(),
            None => spawn.cwd.clone(),
        };
        let started = self.clock.now();
        self.running.insert(
            pid,
            AppProc {
                session,
                parent,
                name: spawn.name.clone(),
                caps,
                abi: spawn.abi,
                cwd,
                depth,
                calls: 0,
                output: 0,
                started,
            },
        );
        Ok(pid)
    }

    pub(super) fn exit_app(&mut self, session: u64, parent: Option<u64>, pid: u64) -> bool {
        let owned = self
            .running
            .get(&pid)
            .is_some_and(|p| p.session == session && (parent.is_none() || p.parent == parent));
        if !owned {
            return false;
        }
        let mut gone = vec![pid];
        while let Some(next) = gone.pop() {
            self.running.remove(&next);
            gone.extend(
                self.running
                    .iter()
                    .filter(|(_, p)| p.parent == Some(next))
                    .map(|(id, _)| *id),
            );
        }
        true
    }

    pub(super) fn end_apps_of(&mut self, session: u64) {
        self.running.retain(|_, p| p.session != session);
    }

    fn audit(&mut self, session: u64, pid: u64, call: &Call, answer: &Answer) {
        let app = self
            .running
            .get(&pid)
            .map_or_else(String::new, |p| p.name.clone());
        let result = match answer {
            Ok(_) => "ok".to_owned(),
            Err(e) => e.code.name().to_owned(),
        };
        if self.audit_log.len() >= MAX_AUDIT {
            self.audit_log.pop_front();
        }
        self.audit_log.push_back(Record {
            at: self.clock.now(),
            session,
            pid,
            app,
            call: call.name().to_owned(),
            subject: call.subject(),
            result,
        });
    }

    /// Answer one syscall of the app process `pid`, which runs in the
    /// session `session`'s update: check that the process is still there,
    /// count the call against its limits, check its ABI and its
    /// capability, run it, and audit it.
    pub fn app_syscall(&mut self, session: u64, pid: u64, call: Call) -> Called<Answer> {
        let Some(running) = self.sessions.get(&session) else {
            return Err(Refused::Lost);
        };
        let alive =
            running.line.is_some() && self.running.get(&pid).is_some_and(|p| p.session == session);
        if !alive {
            let answer = Err(ended(pid));
            self.audit(session, pid, &call, &answer);
            return Ok(answer);
        }
        let uses_files = matches!(
            call,
            Call::FsStat { .. }
                | Call::FsList { .. }
                | Call::FsRead { .. }
                | Call::FsWrite { .. }
                | Call::FsMkdir { .. }
                | Call::FsRemove { .. }
                | Call::FsMove { .. }
                | Call::FsCopy { .. }
                | Call::AppRun { .. }
        );
        if uses_files && self.machine_busy(session) {
            return Err(Refused::Busy);
        }
        let answer = self.checked(session, pid, &call);
        self.audit(session, pid, &call, &answer);
        Ok(answer)
    }

    fn checked(&mut self, session: u64, pid: u64, call: &Call) -> Answer {
        let schema = call.schema();
        let Some(process) = self.running.get_mut(&pid) else {
            return Err(ended(pid));
        };
        process.calls = process.calls.saturating_add(1);
        if process.calls > MAX_CALLS {
            return Err(SysError::new(
                Code::Limit,
                format!("it made more than {MAX_CALLS} syscalls, the most one app call may make"),
            ));
        }
        if schema.since.major != process.abi.major || schema.since > process.abi {
            return Err(SysError::new(
                Code::Abi,
                format!(
                    "`{}` is in the syscall ABI {}, and the app declares {}: declare `abi: \"{}\"` in its command({{ … }})",
                    schema.name, schema.since, process.abi, schema.since
                ),
            ));
        }
        if let Some(cap) = schema.cap
            && !process.caps.has(cap)
        {
            return Err(SysError::new(
                Code::Denied,
                format!(
                    "`{}` needs the `{}` capability, which the app does not declare: add \"{}\" to `caps` in its command({{ … }})",
                    schema.name,
                    cap.name(),
                    cap.name()
                ),
            ));
        }
        if let Call::TermWrite { text } = call {
            process.output = process.output.saturating_add(text.len());
            if process.output > MAX_OUTPUT {
                return Err(SysError::new(
                    Code::Limit,
                    format!(
                        "it wrote more than {MAX_OUTPUT} bytes to the terminal, the most one app call may write"
                    ),
                ));
            }
        }
        let cwd = process.cwd.clone();
        self.run(session, pid, &cwd, call)
    }

    fn run(&mut self, session: u64, pid: u64, cwd: &str, call: &Call) -> Answer {
        let resolve = |text: &str| {
            path::resolve(cwd, text).map_err(|message| SysError::new(Code::BadPath, message))
        };
        let fs = |result: Result<(), abi::FsError>, text: &str| {
            result
                .map(|()| Reply::Done)
                .map_err(|e| SysError::fs(e, text))
        };
        match call {
            Call::FsStat { path } => {
                let at = resolve(path)?;
                self.host(session)
                    .fs_stat(&at)
                    .map(Reply::Entry)
                    .map_err(|e| SysError::fs(e, path))
            }
            Call::FsList { path } => {
                let at = resolve(path)?;
                self.host(session)
                    .fs_list(&at)
                    .map(Reply::Entries)
                    .map_err(|e| SysError::fs(e, path))
            }
            Call::FsRead { path } => {
                let at = resolve(path)?;
                self.host(session)
                    .fs_read(&at)
                    .map(Reply::Text)
                    .map_err(|e| SysError::fs(e, path))
            }
            Call::FsWrite { path, text } => {
                let at = resolve(path)?;
                fs(self.host(session).fs_write(&at, text.clone()), path)
            }
            Call::FsMkdir { path } => {
                let at = resolve(path)?;
                fs(self.host(session).fs_mkdir(&at), path)
            }
            Call::FsRemove { path } => {
                let at = resolve(path)?;
                fs(self.host(session).fs_remove(&at), path)
            }
            Call::FsMove { from, to } => {
                let (a, b) = (resolve(from)?, resolve(to)?);
                fs(self.host(session).fs_move(&a, &b), from)
            }
            Call::FsCopy { from, to } => {
                let (a, b) = (resolve(from)?, resolve(to)?);
                fs(self.host(session).fs_copy(&a, &b), from)
            }
            Call::ProcSelf => {
                let process = self.running.get(&pid).ok_or_else(|| ended(pid))?;
                Ok(Reply::Me(Me {
                    pid,
                    session,
                    app: process.name.clone(),
                    caps: process.caps.list(),
                    abi: process.abi,
                }))
            }
            Call::ProcList => Ok(Reply::Procs(self.proc_rows())),
            Call::ProcKill { id } => Ok(Reply::Killed(self.host(session).kill(*id))),
            Call::TermSize => Ok(Reply::Size(self.terminals.size(session))),
            Call::TermWrite { .. } | Call::TermRead => Ok(Reply::Granted),
            Call::AppList => Ok(Reply::Names(self.host(session).app_names())),
            Call::AppRun { name } => match self.host(session).app_source(name) {
                Ok(Some(source)) => Ok(Reply::Source(source)),
                Ok(None) => Err(SysError::new(
                    Code::NotAnApp,
                    format!("there is no app `{}` in /apps", path::shown(name)),
                )),
                Err(e) => Err(SysError::new(Code::NotAnApp, e)),
            },
            Call::AppSpawn { name, caps, abi } => {
                let spawn = Spawn {
                    name: name.clone(),
                    caps: caps.clone(),
                    abi: *abi,
                    cwd: cwd.to_owned(),
                };
                self.spawn_app(session, Some(pid), &spawn)
                    .map(Reply::Spawned)
            }
            Call::AppExit { pid: child } => {
                if self.exit_app(session, Some(pid), *child) {
                    Ok(Reply::Done)
                } else {
                    Err(ended(*child))
                }
            }
            Call::ClockNow => Ok(Reply::Time(self.clock.now())),
            Call::ClockMonotonic => Ok(Reply::Ms(self.uptime_ms())),
            Call::AuditList => Ok(Reply::Audit(self.audit_log.iter().cloned().collect())),
        }
    }

    fn host(&mut self, session: u64) -> Syscalls<'_> {
        Syscalls {
            kernel: self,
            id: session,
        }
    }

    fn proc_rows(&self) -> Vec<ProcRow> {
        let now = self.clock.monotonic_ms();
        let sessions = self.procs.list(now).into_iter().map(|p| ProcRow {
            id: p.id,
            kind: p.kind.name().to_owned(),
            app: String::new(),
            session: p.id,
            started: p.started,
        });
        let apps = self.running.iter().map(|(&id, p)| ProcRow {
            id,
            kind: "app".to_owned(),
            app: p.name.clone(),
            session: p.session,
            started: p.started,
        });
        let mut rows: Vec<ProcRow> = sessions.chain(apps).collect();
        rows.sort_by_key(|r| r.id);
        rows
    }
}
