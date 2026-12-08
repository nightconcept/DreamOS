//! The DreamKernel: the system's rules, with no host I/O (decision 0007,
//! `docs/decisions/0007-mvp-is-self-hosting.md`).
//!
//! - [`abi`]: the versioned syscall ABI, the [`abi::Host`] trait that the
//!   shell and its builtins call, with a schema for each call, and the
//!   capability each one needs.
//! - [`session`]: the [`Kernel`] that all sessions share, with each
//!   session's state, the transitions, and the syscall dispatch, which
//!   checks the caller's capability on every call.
//! - [`wire`]: the syscalls as values, to cross the WASM boundary;
//!   [`vm`]: the kernel's calls and host calls as values, for `kernel.wasm`.
//! - [`proc`]: the process and session table.
//! - [`fs`]: Dream's own filesystem: its limits and the F2-04 optimistic
//!   concurrency, over the storage host calls; [`path`]: how Dream paths
//!   resolve; [`boot`]: the layout.
//! - [`budget`]: the work and time budgets of lines, app calls and
//!   sessions.
//! - [`audit`]: who asked the system to do what.
//! - [`sys`]: the apps' syscalls, behind the `sys` API of TypeScript apps.
//! - [`host`]: the versioned host calls, the only way the kernel reaches
//!   the supervisor: storage, the clock, terminal I/O and the app engine.
//! - [`swap`]: what a kernel tells the supervisor before a swap, and the
//!   state it hands the next kernel.
//! - [`version`]: `MAJOR.MINOR` versions (decision 0011,
//!   `docs/decisions/0011-versioned-syscall-abi.md`).
//!
//! It builds for `wasm32-unknown-unknown` (`just wasm-check`).

pub mod abi;
pub mod audit;
pub mod boot;
pub mod budget;
pub mod fs;
pub mod host;
pub mod path;
pub mod proc;
pub mod session;
pub mod swap;
pub mod sys;
pub mod version;
pub mod vm;
#[cfg(all(target_arch = "wasm32", feature = "module"))]
mod wasm;
pub mod wire;

pub use abi::Host;
pub use session::{Adopted, BootError, Called, Kernel, Left, Opened, Refused};
pub use version::{Supported, Version};

#[cfg(test)]
mod tests;
