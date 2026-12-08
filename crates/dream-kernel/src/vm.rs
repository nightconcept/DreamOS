//! The kernel as a WASM module, `kernel.wasm`: the calls that the
//! supervisor makes to it ([`KernelCall`]) and the host calls that it makes
//! to the supervisor ([`HostCall`]), as values that cross the WASM boundary
//! as JSON. [`serve`] runs a kernel call on the kernel; [`serve_host`]
//! answers a host call on the supervisor's side; [`RemoteStore`],
//! [`RemoteClock`] and [`RemoteTerminals`] are the host calls on the
//! kernel's side, each made through a [`Sender`].

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::abi::{Client, Input, Size, Time};
use crate::boot::{OldApp, Outcome};
use crate::host::{
    Accepted, Boundary, Clock, HostCalls, Recent, Retention, Saved, SavedSession, Store,
    StoreError, Terminals, Transition,
};
use crate::session::{Adopted, Called, Kernel, Left, Refused};
use crate::swap;
use crate::version::Version;
use crate::wire::SysCall;

/// A call from the supervisor to the kernel. Every call but the boot
/// names the session it is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum KernelCall {
    /// [`Kernel::boot`]; answers `Result<Booted, BootError>`.
    Boot {
        host_calls: Version,
        shell_abi: Version,
        old_apps: Option<Vec<OldApp>>,
    },
    /// [`Kernel::recover`]; answers `Result<(), BootError>`.
    Recover {
        host_calls: Version,
        booted_ms: u64,
        sessions: Vec<Adopted>,
    },
    /// [`Kernel::open`]; answers `Called<Result<Opened, Full>>`.
    Open {
        key: Option<String>,
        fresh_key: String,
        kind: Client,
    },
    /// [`Kernel::close`]; answers `Called<()>`.
    Close { session: u64 },
    /// [`Kernel::touched`]; answers `Called<()>`.
    Touched { session: u64 },
    /// [`Kernel::killed_by`]; answers `Called<Option<u64>>`.
    KilledBy { session: u64 },
    /// [`Kernel::begin`]; answers `Called<Result<u64, StoreError>>`.
    Begin {
        session: u64,
        input: Input,
        replay: bool,
    },
    /// [`Kernel::syscall`]; answers `Called<SysReply>`.
    Syscall { session: u64, call: SysCall },
    /// [`Kernel::app_syscall`]: a syscall of the app process `pid` of
    /// the session; answers `Called<sys::Answer>`.
    AppSyscall {
        session: u64,
        pid: u64,
        call: crate::sys::Call,
    },
    /// [`Kernel::app_read_done`]: the app process `pid` of the session
    /// is done waiting for keys, and `keys` if it got them; answers
    /// `Called<sys::Answer>`.
    AppReadDone { session: u64, pid: u64, keys: bool },
    /// [`Kernel::abort`]; answers `Called<()>`.
    Abort { session: u64 },
    /// [`Kernel::finish`]; answers `Called<Finished>`.
    Finish { session: u64, left: Left },
    /// [`swap::info`]: what this kernel module serves, before any boot;
    /// answers [`swap::Info`].
    Info,
    /// [`Kernel::export`]: the state to hand the next kernel at a swap;
    /// answers `Called<swap::Handover>`.
    Export,
    /// [`Kernel::migrate`]: take over from the kernel that gave
    /// `handover`; answers `Result<(), BootError>`.
    Migrate {
        host_calls: Version,
        handover: swap::Handover,
    },
    /// [`Kernel::health`]: the health check of the watch window; answers
    /// `Called<Result<(), String>>`.
    Health,
}

/// What the boot gives: when it booted (monotonic milliseconds), and what
/// became of the old host folder's apps.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Booted {
    pub booted_ms: u64,
    pub moved: Option<Vec<Outcome>>,
}

/// What a finished update gives: the store's answer, and the session as a
/// kernel that takes over would adopt it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finished {
    pub done: Result<(), StoreError>,
    pub saved: Option<Adopted>,
}

fn json(value: impl Serialize) -> Json {
    serde_json::to_value(value).unwrap_or(Json::Null)
}

fn on<T: Serialize>(slot: &mut Option<Kernel>, f: impl FnOnce(&mut Kernel) -> Called<T>) -> Json {
    json(match slot.as_mut() {
        Some(kernel) => f(kernel),
        None => Err(Refused::Lost),
    })
}

/// Run `call` on the kernel in `slot` (none before the boot), and give its
/// answer as JSON. `calls` gives the host calls of a version, for a boot.
pub fn serve(
    slot: &mut Option<Kernel>,
    call: KernelCall,
    calls: impl FnOnce(Version) -> HostCalls,
) -> Json {
    match call {
        KernelCall::Boot {
            host_calls,
            shell_abi,
            old_apps,
        } => {
            let booted = Kernel::boot(calls(host_calls), shell_abi, old_apps).map(|(k, moved)| {
                let booted_ms = k.booted_ms();
                *slot = Some(k);
                Booted { booted_ms, moved }
            });
            json(booted)
        }
        KernelCall::Recover {
            host_calls,
            booted_ms,
            sessions,
        } => {
            let recovered = Kernel::recover(calls(host_calls), booted_ms, sessions).map(|k| {
                *slot = Some(k);
            });
            json(recovered)
        }
        KernelCall::Open {
            key,
            fresh_key,
            kind,
        } => on(slot, |k| k.open(key.as_deref(), fresh_key, kind)),
        KernelCall::Close { session } => on(slot, |k| {
            k.close(session);
            Ok(())
        }),
        KernelCall::Touched { session } => on(slot, |k| {
            k.touched(session);
            Ok(())
        }),
        KernelCall::KilledBy { session } => on(slot, |k| Ok(k.killed_by(session))),
        KernelCall::Begin {
            session,
            input,
            replay,
        } => on(slot, |k| k.begin(session, &input, replay)),
        KernelCall::Syscall { session, call } => on(slot, |k| k.syscall(session, call)),
        KernelCall::AppSyscall { session, pid, call } => {
            on(slot, |k| k.app_syscall(session, pid, call))
        }
        KernelCall::AppReadDone { session, pid, keys } => {
            on(slot, |k| k.app_read_done(session, pid, keys))
        }
        KernelCall::Abort { session } => on(slot, |k| k.abort(session)),
        KernelCall::Finish { session, left } => on(slot, |k| {
            let done = k.finish(session, &left)?;
            Ok(Finished {
                done,
                saved: k.adopted(session),
            })
        }),
        KernelCall::Info => json(swap::info()),
        KernelCall::Export => on(slot, |k| k.export()),
        KernelCall::Migrate {
            host_calls,
            handover,
        } => {
            let migrated = Kernel::migrate(calls(host_calls), handover).map(|k| {
                *slot = Some(k);
            });
            json(migrated)
        }
        KernelCall::Health => on(slot, |k| Ok(k.health())),
    }
}

/// A [`Boundary`] as a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Probed {
    Accepted { data: String, waiting: bool },
    Write,
    Change,
    BeforeCommit,
    AfterCommit,
    End,
}

impl Probed {
    pub fn of(boundary: Boundary<'_>) -> Probed {
        match boundary {
            Boundary::Accepted { data, waiting } => Probed::Accepted {
                data: data.to_owned(),
                waiting,
            },
            Boundary::Write => Probed::Write,
            Boundary::Change => Probed::Change,
            Boundary::BeforeCommit => Probed::BeforeCommit,
            Boundary::AfterCommit => Probed::AfterCommit,
            Boundary::End => Probed::End,
        }
    }

    pub fn boundary(&self) -> Boundary<'_> {
        match self {
            Probed::Accepted { data, waiting } => Boundary::Accepted {
                data,
                waiting: *waiting,
            },
            Probed::Write => Boundary::Write,
            Probed::Change => Boundary::Change,
            Probed::BeforeCommit => Boundary::BeforeCommit,
            Probed::AfterCommit => Boundary::AfterCommit,
            Probed::End => Boundary::End,
        }
    }
}

/// A host call from the kernel to the supervisor: one method of
/// [`Store`], [`Clock`] or [`Terminals`], or the probe at a [`Boundary`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostCall {
    Load,
    Session {
        key: String,
    },
    History {
        max_lines: usize,
        max_bytes: usize,
    },
    Prune {
        keep: Retention,
    },
    PruneFailed {
        error: StoreError,
    },
    Accept {
        session: Option<String>,
        kind: String,
        data: String,
        at: Time,
    },
    Begin,
    ChangedSince {
        seq: u64,
        max: usize,
    },
    Commit {
        transition: Transition,
    },
    Rollback,
    Now,
    MonotonicMs,
    TermSize {
        session: u64,
    },
    HangUp {
        session: u64,
    },
    Probe {
        boundary: Probed,
    },
}

/// Answer a host call on the supervisor's side, as JSON. `None` for
/// [`HostCall::Probe`], which the supervisor answers itself.
pub fn serve_host(
    call: HostCall,
    store: &mut dyn Store,
    clock: &dyn Clock,
    terminals: &dyn Terminals,
) -> Option<Json> {
    Some(match call {
        HostCall::Load => json(store.load()),
        HostCall::Session { key } => json(store.session(&key)),
        HostCall::History {
            max_lines,
            max_bytes,
        } => json(store.history(max_lines, max_bytes)),
        HostCall::Prune { keep } => json(store.prune(&keep)),
        HostCall::PruneFailed { error } => {
            store.prune_failed(&error);
            Json::Null
        }
        HostCall::Accept {
            session,
            kind,
            data,
            at,
        } => json(store.accept(&Accepted {
            session: session.as_deref(),
            kind: &kind,
            data: &data,
            at,
        })),
        HostCall::Begin => json(store.begin()),
        HostCall::ChangedSince { seq, max } => json(store.changed_since(seq, max)),
        HostCall::Commit { transition } => json(store.commit(&transition)),
        HostCall::Rollback => {
            store.rollback();
            Json::Null
        }
        HostCall::Now => json(clock.now()),
        HostCall::MonotonicMs => json(clock.monotonic_ms()),
        HostCall::TermSize { session } => json(terminals.size(session)),
        HostCall::HangUp { session } => {
            terminals.hang_up(session);
            Json::Null
        }
        HostCall::Probe { .. } => return None,
    })
}

/// How the kernel's side makes a host call: it sends the call, and gives
/// the supervisor's answer.
pub type Sender = fn(&HostCall) -> Json;

fn ask<T: DeserializeOwned>(send: Sender, call: &HostCall) -> T {
    let answer = send(call);
    serde_json::from_value(answer)
        .unwrap_or_else(|e| panic!("the supervisor answered the host call {call:?} wrongly: {e}"))
}

/// The storage host calls, made through `send`.
pub struct RemoteStore(pub Sender);

impl Store for RemoteStore {
    fn load(&mut self) -> Result<Saved, StoreError> {
        ask(self.0, &HostCall::Load)
    }

    fn session(&mut self, key: &str) -> Result<Option<SavedSession>, StoreError> {
        ask(
            self.0,
            &HostCall::Session {
                key: key.to_owned(),
            },
        )
    }

    fn history(&mut self, max_lines: usize, max_bytes: usize) -> Result<Vec<String>, StoreError> {
        ask(
            self.0,
            &HostCall::History {
                max_lines,
                max_bytes,
            },
        )
    }

    fn prune(&mut self, keep: &Retention) -> Result<(), StoreError> {
        ask(self.0, &HostCall::Prune { keep: *keep })
    }

    fn prune_failed(&mut self, error: &StoreError) {
        (self.0)(&HostCall::PruneFailed {
            error: error.clone(),
        });
    }

    fn accept(&mut self, input: &Accepted<'_>) -> Result<u64, StoreError> {
        ask(
            self.0,
            &HostCall::Accept {
                session: input.session.map(str::to_owned),
                kind: input.kind.to_owned(),
                data: input.data.to_owned(),
                at: input.at,
            },
        )
    }

    fn begin(&mut self) -> Result<(), StoreError> {
        ask(self.0, &HostCall::Begin)
    }

    fn changed_since(&mut self, seq: u64, max: usize) -> Result<Recent, StoreError> {
        ask(self.0, &HostCall::ChangedSince { seq, max })
    }

    fn commit(&mut self, transition: &Transition) -> Result<(), StoreError> {
        ask(
            self.0,
            &HostCall::Commit {
                transition: transition.clone(),
            },
        )
    }

    fn rollback(&mut self) {
        (self.0)(&HostCall::Rollback);
    }
}

/// The clock host calls, made through `send`.
pub struct RemoteClock(pub Sender);

impl Clock for RemoteClock {
    fn now(&self) -> Time {
        ask(self.0, &HostCall::Now)
    }

    fn monotonic_ms(&self) -> u64 {
        ask(self.0, &HostCall::MonotonicMs)
    }
}

/// The terminal host calls, made through `send`.
pub struct RemoteTerminals(pub Sender);

impl Terminals for RemoteTerminals {
    fn size(&self, session: u64) -> Size {
        ask(self.0, &HostCall::TermSize { session })
    }

    fn hang_up(&self, session: u64) {
        (self.0)(&HostCall::HangUp { session });
    }
}
