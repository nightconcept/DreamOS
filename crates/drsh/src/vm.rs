//! drsh as a WASM module, `shell.wasm`: the calls that the supervisor
//! makes to it ([`ShellCall`]) and the app engine calls that it makes to
//! the supervisor ([`AppCall`]), as values that cross the WASM boundary as
//! JSON. The shell reaches the system only through the kernel's syscalls
//! ([`dream_kernel::wire::SysCall`]), which the supervisor carries to
//! `kernel.wasm`.

use dream_kernel::Left;
use serde::{Deserialize, Serialize};

use crate::app::{AppInfo, Env, Handler};
use crate::{AppSource, Effect, Fault, Input, Value};

/// A call from the supervisor to the shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ShellCall {
    /// The syscall ABI the shell needs; answers a `Version`.
    Abi,
    /// Make the session's first state ([`crate::Drsh::first`]); answers
    /// `null`.
    Start {
        history: Vec<String>,
        cwd: Option<String>,
    },
    /// Apply one input ([`crate::Drsh::update`], or
    /// [`crate::Drsh::update_failed`] with a fault); answers [`Updated`].
    /// `since` is how many lines the history had at the last commit.
    Update {
        input: Input,
        since: u64,
        fault: Option<Fault>,
    },
    /// The session's state for another build of the shell, at a shell
    /// swap: answers `Option<`[`crate::Handover`]`>`, `None` while a line
    /// runs or waits.
    Export,
    /// The session's state to park for a supervisor upgrade (F9-06):
    /// answers `Option<`[`crate::Handover`]`>`, with the line that waits,
    /// if one does ([`crate::State::park`]).
    Park,
    /// Go on from the state another build of the shell exported
    /// ([`crate::Drsh::adopt`]); answers `null`.
    Adopt { handover: crate::Handover },
}

/// What an update gives: its effects, and what the kernel commits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Updated {
    pub effects: Vec<Effect>,
    pub left: Left,
}

/// A call from the shell to the app engine that the supervisor lends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AppCall {
    /// [`crate::Engine::load`]; answers `Result<AppLoaded, AppError>`.
    Load { app: AppSource, env: Env },
    /// [`crate::Loaded::call`] of the app that a load in this update gave
    /// as `handle`, as the app process `process`; answers
    /// [`crate::Ran`].
    Call {
        handle: u32,
        #[serde(default)]
        handler: Handler,
        args: Value,
        input: Value,
        env: Env,
        process: Option<u64>,
    },
    /// [`crate::Engine::supervise`]; answers `Result<Supervised, String>`.
    Supervise { call: dream_kernel::swap::Supervise },
}

/// A loaded app: its handle for [`AppCall::Call`], and its definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppLoaded {
    pub handle: u32,
    pub info: AppInfo,
}
