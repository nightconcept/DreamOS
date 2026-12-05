//! Colors for drsh and the `dream up` banner.
//!
//! Generated at build time from `web/theme/tokyo-night.json`. Code names a
//! [`Role`], and never a raw ANSI index or a hex value.

include!(concat!(env!("OUT_DIR"), "/theme.rs"));

/// The SGR sequence that resets all styles.
pub const RESET: &str = "\x1b[0m";

impl Role {
    /// Wrap `text` in this role's color, then reset.
    pub fn paint(self, text: &str) -> String {
        format!("\x1b[{}m{text}{RESET}", self.sgr())
    }
}
