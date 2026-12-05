//! `DREAM_HOME`: where Dream keeps its settings and computers on the host.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const CONFIG_TOML: &str = "\
# Dream settings. Every setting is commented out and shows its default.
# Remove the leading `# ` from a line to change it.

# The port `dream up` listens on. If it is taken, Dream uses the next free port.
# port = 7777

# Open the default browser when `dream up` starts.
# open_browser = true
";

/// `DREAM_HOME` if it is set, else the platform default.
pub fn resolve() -> Result<PathBuf, String> {
    match std::env::var_os("DREAM_HOME") {
        Some(home) if !home.is_empty() => Ok(PathBuf::from(home)),
        _ => default_home(),
    }
}

/// `%APPDATA%\dream` on Windows.
#[cfg(windows)]
fn default_home() -> Result<PathBuf, String> {
    match std::env::var_os("APPDATA") {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir).join("dream")),
        _ => Err("APPDATA is not set; set DREAM_HOME to choose a data dir".into()),
    }
}

/// `~/.config/dream` on Linux and macOS.
#[cfg(not(windows))]
fn default_home() -> Result<PathBuf, String> {
    match user_home() {
        Some(dir) => Ok(dir.join(".config").join("dream")),
        None => Err("HOME is not set; set DREAM_HOME to choose a data dir".into()),
    }
}

/// The user's home dir, for the `~` in the banner.
pub fn user_home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// Create the home layout: `config.toml` (kept if it exists) and
/// `computers/default/`.
pub fn prepare(home: &Path) -> Result<(), String> {
    let computer = home.join("computers").join("default");
    fs::create_dir_all(&computer)
        .map_err(|e| format!("cannot create {}: {e}", computer.display()))?;
    let config = home.join("config.toml");
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&config)
    {
        Ok(mut file) => file
            .write_all(CONFIG_TOML.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", config.display())),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("cannot create {}: {e}", config.display())),
    }
}
