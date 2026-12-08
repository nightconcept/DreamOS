//! `MAJOR.MINOR` versions of the kernel's two interfaces (decision 0011,
//! `docs/decisions/0011-versioned-syscall-abi.md`): the syscall ABI that
//! the shell and apps call, and the host calls that the kernel makes to the
//! supervisor.
//!
//! A minor version only adds (new calls, new optional fields). A major
//! version may remove or change. So a side that serves `1.3` also serves a
//! caller that needs `1.0`, and no caller that needs `2.0`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// One version of an interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

impl Version {
    pub const fn new(major: u16, minor: u16) -> Version {
        Version { major, minor }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The versions one side serves: for each major it serves, the newest
/// minor of it. Decision 0011: the current major and the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Supported(pub &'static [Version]);

impl Supported {
    /// Does it serve a caller that needs `need`? It does if it serves
    /// `need`'s major, at `need`'s minor or a newer one.
    pub fn serves(self, need: Version) -> bool {
        self.0
            .iter()
            .any(|v| v.major == need.major && need.minor <= v.minor)
    }

    /// The oldest and the newest version served, for an error message.
    pub fn bounds(self) -> Option<(Version, Version)> {
        let oldest = self.0.iter().min().copied()?;
        let newest = self.0.iter().max().copied()?;
        Some((Version::new(oldest.major, 0), newest))
    }

    /// Why it does not serve `need`, naming both versions; `None` if it
    /// does.
    pub fn refusal(self, what: &str, need: Version) -> Option<String> {
        if self.serves(need) {
            return None;
        }
        Some(match self.bounds() {
            Some((oldest, newest)) => {
                format!("{what} {need} is needed, but this kernel serves {oldest} to {newest}")
            }
            None => format!("{what} {need} is needed, but this kernel serves none"),
        })
    }
}
