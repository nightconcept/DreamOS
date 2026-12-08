//! The DreamKernel: the system's rules, with no host I/O (decision 0007,
//! `docs/decisions/0007-mvp-is-self-hosting.md`).
//!
//! - [`abi`]: the versioned syscall ABI, the [`abi::Host`] trait that the
//!   shell and its builtins call, with a schema for each call.
//! - [`path`]: how Dream paths resolve, and their limits.
//! - [`budget`]: the work and time budgets of lines, app calls and
//!   sessions.
//! - [`version`]: `MAJOR.MINOR` versions (decision 0011,
//!   `docs/decisions/0011-versioned-syscall-abi.md`).
//!
//! It builds for `wasm32-unknown-unknown` (`just wasm-check`).

pub mod abi;
pub mod budget;
pub mod path;
pub mod version;

pub use abi::Host;
pub use version::{Supported, Version};
