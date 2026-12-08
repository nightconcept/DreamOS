use crate::abi::{self, Caps, Client, FsError, Host, Time};
use crate::fs::MAX_LOG;
use crate::host::Recent;
use crate::path;
use crate::sys::{
    APP_CAPS, Answer, Call, Code, MAX_AUDIT, MAX_AUDIT_PER_CALL, MAX_CALLS, MAX_DEPTH, MAX_OUTPUT,
    Me, ProcRow, Record, Reply, Spawn, SysError,
};
use crate::version::Version;

use super::{Called, Kernel, Refused, Syscalls};

pub(super) struct AppProc {
    session: u64,
    parent: Option<u64>,
    root: u64,
    name: String,
    declared: Caps,
    caps: Caps,
    abi: Version,
    cwd: String,
    depth: usize,
    started: Time,
    spent: Spent,
}

#[derive(Default)]
struct Spent {
    calls: u32,
    output: usize,
    audited_ok: usize,
    audited_failed: usize,
    summary: Option<Summary>,
}

struct Summary {
    at: u64,
    calls: u64,
    failed: u64,
    first_failure: Option<String>,
}

fn at_fault<'a>(done: &Result<(), FsError>, from: (&'a str, &str), to: (&'a str, &str)) -> &'a str {
    let in_sys = |path: &str| path == "/sys" || path.starts_with("/sys/");
    match done {
        Err(FsError::ReadOnly) if in_sys(to.1) && !in_sys(from.1) => to.0,
        Err(
            FsError::Exists
            | FsError::NotADir
            | FsError::TooDeep(_)
            | FsError::PathTooLong(_)
            | FsError::NameTooLong(_),
        ) => to.0,
        _ => from.0,
    }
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
            Some(parent) => self.running.get(&parent).map(|p| (p.caps, p.depth, p.root)),
            None => self
                .sessions
                .get(&session)
                .and_then(|s| s.line.as_ref())
                .map(|line| (line.caps, 0, 0)),
        };
        let Some((held, above, root)) = held else {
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
        let declared = Caps::of(&declared);
        let caps = declared.and(held);
        let pid = self.procs.reserve();
        let root = if parent.is_some() { root } else { pid };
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
                root,
                name: spawn.name.clone(),
                declared,
                caps,
                abi: spawn.abi,
                cwd,
                depth,
                started,
                spent: Spent::default(),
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
        let (app, cwd, root) = match self.running.get(&pid) {
            Some(p) => (p.name.clone(), Some(p.cwd.clone()), Some(p.root)),
            None => (String::new(), None, None),
        };
        let result = match answer {
            Ok(_) => "ok".to_owned(),
            Err(e) => e.code.name().to_owned(),
        };
        let record = Record {
            at: self.clock.now(),
            session,
            pid,
            app,
            call: call.name().to_owned(),
            subject: call.subject(cwd.as_deref()),
            result,
        };
        let spent = root.and_then(|root| self.running.get_mut(&root).map(|p| &mut p.spent));
        let Some(spent) = spent else {
            self.push_audit(record);
            return;
        };
        let failed = record.result != "ok";
        let audited = if failed {
            &mut spent.audited_failed
        } else {
            &mut spent.audited_ok
        };
        if *audited < MAX_AUDIT_PER_CALL {
            *audited = audited.saturating_add(1);
            self.push_audit(record);
            return;
        }
        let mut summary = spent.summary.take().unwrap_or(Summary {
            at: 0,
            calls: 0,
            failed: 0,
            first_failure: None,
        });
        summary.calls = summary.calls.saturating_add(1);
        if failed {
            summary.failed = summary.failed.saturating_add(1);
            summary
                .first_failure
                .get_or_insert_with(|| record.result.clone());
        }
        let row = Record {
            call: "more".to_owned(),
            subject: format!(
                "{} more calls of this app call, {} failed",
                summary.calls, summary.failed
            ),
            result: summary
                .first_failure
                .clone()
                .unwrap_or_else(|| "ok".to_owned()),
            ..record
        };
        let first = self.audited.saturating_sub(self.audit_log.len() as u64);
        let place = summary
            .at
            .checked_sub(first)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|_| summary.calls > 1);
        match place.and_then(|i| self.audit_log.get_mut(i)) {
            Some(slot) => *slot = row,
            None => {
                summary.at = self.audited;
                self.push_audit(row);
            }
        }
        if let Some(spent) = root.and_then(|root| self.running.get_mut(&root).map(|p| &mut p.spent))
        {
            spent.summary = Some(summary);
        }
    }

    fn push_audit(&mut self, record: Record) {
        if self.audit_log.len() >= MAX_AUDIT {
            self.audit_log.pop_front();
        }
        self.audit_log.push_back(record);
        self.audited = self.audited.saturating_add(1);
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
        let mut answer = self.checked(session, pid, &call);
        if call == Call::TermRead && answer.is_ok() {
            answer = self.set_aside_for_keys(session).map(|()| Reply::Granted);
        }
        self.audit(session, pid, &call, &answer);
        Ok(answer)
    }

    fn set_aside_for_keys(&mut self, session: u64) -> Result<(), SysError> {
        if self.machine_holder != Some(session) {
            return Ok(());
        }
        if self.store_holder == Some(session) || self.machine.fs.staged() {
            return Err(SysError::new(
                Code::Busy,
                "this line ran right after a line that waited, whose changes are not saved yet, so the app cannot wait for keys now: run it again",
            ));
        }
        let parked = self.machine.fs.set_aside();
        if let Some(running) = self.sessions.get_mut(&session) {
            running.reading = Some(parked);
        }
        self.machine_holder = None;
        Ok(())
    }

    /// The app process `pid` of the session `session` is done waiting for
    /// keys (`term.read`): its line holds the filesystem again, with the
    /// changes that were set aside while it waited, if no other session
    /// changed what the line used meanwhile. Else the read fails with
    /// [`Code::Changed`], and the line keeps none of its changes. If the
    /// read got `keys` and did not fail, a new turn starts: the app call
    /// and the apps it runs get their syscall and output limits in full
    /// again, as the sandbox gives them their time.
    pub fn app_read_done(&mut self, session: u64, pid: u64, keys: bool) -> Called<Answer> {
        let answer = self.read_done(session, pid)?;
        if keys && answer.is_ok() {
            self.new_turn(pid);
        }
        Ok(answer)
    }

    fn new_turn(&mut self, pid: u64) {
        let root = self.running.get(&pid).map(|p| p.root);
        if let Some(spent) = root
            .and_then(|root| self.running.get_mut(&root))
            .map(|p| &mut p.spent)
        {
            spent.calls = 0;
            spent.output = 0;
        }
    }

    fn read_done(&mut self, session: u64, pid: u64) -> Called<Answer> {
        let Some(running) = self.sessions.get(&session) else {
            return Err(Refused::Lost);
        };
        let Some(seq) = running.reading.as_ref().map(crate::fs::Parked::seq) else {
            return Ok(Ok(Reply::Granted));
        };
        if self.machine_busy(session) {
            return Err(Refused::Busy);
        }
        let Some(parked) = self
            .sessions
            .get_mut(&session)
            .and_then(|s| s.reading.take())
        else {
            return Ok(Ok(Reply::Granted));
        };
        let recent = if seq == self.machine.fs.seq() {
            Recent::default()
        } else {
            self.store.changed_since(seq, MAX_LOG).unwrap_or(Recent {
                changed: Vec::new(),
                more: true,
            })
        };
        let had_changes = parked.has_changes();
        self.machine_holder = Some(session);
        let Err(error) = self.machine.fs.take_back(parked, &recent) else {
            return Ok(Ok(Reply::Granted));
        };
        let code = SysError::fs(error, "/").code;
        let message = match error {
            FsError::Changed if had_changes => {
                "another session changed a file this line used while the app waited for keys, so the line's changes are undone, and it can change no more files"
            }
            FsError::Changed => {
                "another session changed a file the app read while it waited for keys: read it again"
            }
            _ => {
                "the line's changes no longer fit after the app waited for keys, so they are undone, and it can change no more files"
            }
        };
        let answer = Err(SysError::new(code, message));
        self.audit(session, pid, &Call::TermRead, &answer);
        Ok(answer)
    }

    fn checked(&mut self, session: u64, pid: u64, call: &Call) -> Answer {
        let schema = call.schema();
        let Some(process) = self.running.get(&pid) else {
            return Err(ended(pid));
        };
        let root = process.root;
        let output = match call {
            Call::TermWrite { text } => text.len(),
            _ => 0,
        };
        let Some(tree) = self.running.get_mut(&root).map(|p| &mut p.spent) else {
            return Err(ended(pid));
        };
        tree.calls = tree.calls.saturating_add(1);
        if tree.calls > MAX_CALLS {
            return Err(SysError::new(
                Code::Limit,
                format!(
                    "it made more than {MAX_CALLS} syscalls, the most one turn may make (between two reads of keys, with the apps it runs)"
                ),
            ));
        }
        let Some(process) = self.running.get(&pid) else {
            return Err(ended(pid));
        };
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
            return Err(self.denied(process, schema.name, cap));
        }
        if matches!(call, Call::TermWrite { .. } | Call::TermRead) && !self.has_terminal(session) {
            return Err(SysError::new(
                Code::NoTerminal,
                "this session has no terminal (an agent's session): `term.read` and `term.write` need one",
            ));
        }
        if let Some(tree) = self.running.get_mut(&root).map(|p| &mut p.spent)
            && output > 0
        {
            tree.output = tree.output.saturating_add(output);
            if tree.output > MAX_OUTPUT {
                return Err(SysError::new(
                    Code::Limit,
                    format!(
                        "it wrote more than {MAX_OUTPUT} bytes to the terminal, the most one turn may write (between two reads of keys, with the apps it runs)"
                    ),
                ));
            }
        }
        let cwd = self
            .running
            .get(&pid)
            .map_or_else(String::new, |p| p.cwd.clone());
        self.run(session, pid, &cwd, call)
    }

    fn has_terminal(&self, session: u64) -> bool {
        self.procs
            .get(session)
            .is_some_and(|(_, kind, _)| kind == Client::Browser)
    }

    fn denied(&self, process: &AppProc, call: &str, cap: abi::Cap) -> SysError {
        let name = cap.name();
        let message = if !process.declared.has(cap) {
            format!(
                "`{call}` needs the `{name}` capability, which the app does not declare: add \"{name}\" to `caps` in its command({{ … }})"
            )
        } else {
            let caller = process
                .parent
                .and_then(|p| self.running.get(&p))
                .map_or_else(
                    || "the session that ran it".to_owned(),
                    |p| format!("the app that ran it (`{}`)", p.name),
                );
            format!(
                "`{call}` needs the `{name}` capability: the app `{}` declares it, but {caller} does not hold it",
                process.name
            )
        };
        SysError::new(Code::Denied, message)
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
                let done = self.host(session).fs_move(&a, &b);
                fs(done, at_fault(&done, (from, &a), (to, &b)))
            }
            Call::FsCopy { from, to } => {
                let (a, b) = (resolve(from)?, resolve(to)?);
                let done = self.host(session).fs_copy(&a, &b);
                fs(done, at_fault(&done, (from, &a), (to, &b)))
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
            Call::ProcKill { id } if *id == session => Err(SysError::new(
                Code::BadArgument,
                format!("session {id} is the app's own session; an app cannot kill it"),
            )),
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
