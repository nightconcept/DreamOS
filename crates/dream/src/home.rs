//! `DREAM_HOME`: where Dream keeps its settings and computers on the host.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const CONFIG_TOML: &str = "\
# Dream settings. Every setting is commented out and shows its default.
# Remove the leading `# ` from a line to change it. Command line flags
# (`--port`, `--no-open`) win over this file.

# The port `dream up` listens on. If it is taken, Dream uses the next free port.
# port = 7777

# Open the default browser when `dream up` starts.
# open_browser = true

# Terminal colors: \"auto\" follows the OS light or dark setting.
# The others are \"tokyo-night-dark\" and \"tokyo-night-light\".
# theme = \"auto\"

# Screen reader mode: the terminal exposes its rows to assistive technology.
# screen_reader = false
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

/// Create the home layout: `config.toml` and `computers/default/`. Files
/// that exist are kept. The shell config is Dream's own
/// `/config/shell.toml`, made at boot (`boot.rs`).
pub fn prepare(home: &Path) -> Result<(), String> {
    let computer = home.join("computers").join("default");
    fs::create_dir_all(&computer)
        .map_err(|e| format!("cannot create {}: {e}", computer.display()))?;
    create_new(&home.join("config.toml"), CONFIG_TOML)
}

/// Write `text` to a new file at `path`. An existing file is kept.
fn create_new(path: &Path, text: &str) -> Result<(), String> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file
            .write_all(text.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", path.display())),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("cannot create {}: {e}", path.display())),
    }
}

/// Settings read from `config.toml`. A missing key means "use the default".
#[derive(Debug, Default)]
pub struct Config {
    pub port: Option<u16>,
    pub open_browser: Option<bool>,
    pub theme: Option<Theme>,
    pub screen_reader: Option<bool>,
}

/// The page colors (`theme` in `config.toml`). See docs/repo/design.md.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follow the OS (`prefers-color-scheme`).
    #[default]
    Auto,
    TokyoNightDark,
    TokyoNightLight,
}

impl Theme {
    const ALL: [Theme; 3] = [Theme::Auto, Theme::TokyoNightDark, Theme::TokyoNightLight];
    const EXPECTED: &str =
        "`theme` must be \"auto\", \"tokyo-night-dark\" or \"tokyo-night-light\"";

    /// The name in `config.toml`, which is also the name the page uses.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Auto => "auto",
            Theme::TokyoNightDark => "tokyo-night-dark",
            Theme::TokyoNightLight => "tokyo-night-light",
        }
    }

    fn parse(value: &toml::Value) -> Result<Theme, String> {
        match value {
            toml::Value::String(name) => Theme::ALL
                .into_iter()
                .find(|theme| theme.name() == name)
                .ok_or_else(|| format!("{}, not {value}", Theme::EXPECTED)),
            other => Err(format!("{}, not {}", Theme::EXPECTED, other.type_str())),
        }
    }
}

impl Config {
    /// Read `<home>/config.toml`. A bad file gives a one-line error that names it.
    pub fn load(home: &Path) -> Result<Config, String> {
        let path = home.join("config.toml");
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Config::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn parse(text: &str) -> Result<Config, String> {
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
            let line = e
                .span()
                .map(|span| format!("line {}: ", text[..span.start].matches('\n').count() + 1))
                .unwrap_or_default();
            one_line(&format!("{line}{}", e.message()))
        })?;
        let port = match table.get("port") {
            None => None,
            Some(toml::Value::Integer(n)) => {
                Some(u16::try_from(*n).map_err(|_| format!("`port` must be 0 to 65535, not {n}"))?)
            }
            Some(other) => {
                return Err(format!("`port` must be a number, not {}", other.type_str()));
            }
        };
        let open_browser = match table.get("open_browser") {
            None => None,
            Some(toml::Value::Boolean(b)) => Some(*b),
            Some(other) => {
                return Err(format!(
                    "`open_browser` must be true or false, not {}",
                    other.type_str()
                ));
            }
        };
        let theme = table.get("theme").map(Theme::parse).transpose()?;
        let screen_reader = match table.get("screen_reader") {
            None => None,
            Some(toml::Value::Boolean(b)) => Some(*b),
            Some(other) => {
                return Err(format!(
                    "`screen_reader` must be true or false, not {}",
                    other.type_str()
                ));
            }
        };
        Ok(Config {
            port,
            open_browser,
            theme,
            screen_reader,
        })
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The held lock of a computer; dropping it frees the lock.
pub struct Lock {
    _file: File,
}

/// Take the lock of the computer in `dir` (`dream.lock`), so a second
/// `dream` on the same `DREAM_HOME` stops with a clear error. The OS drops
/// the lock when the process ends, however it ends.
pub fn lock_computer(dir: &Path) -> Result<Lock, String> {
    let path = dir.join("dream.lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock { _file: file }),
        Err(TryLockError::WouldBlock) => Err(format!(
            "another dream is already running on {} (its lock {} is held); stop it first",
            crate::banner::tilde(dir.parent().and_then(Path::parent).unwrap_or(dir)),
            path.display()
        )),
        Err(TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", path.display())),
    }
}

/// Write `port` to `<home>/port` in one step: write a temp file in the same
/// folder, then rename it over the old file. A reader sees the old port or
/// the new one, never an empty file. The rename replaces the file on Windows
/// too.
pub fn write_port(home: &Path, port: u16) -> std::io::Result<()> {
    let temp = home.join(format!("port.{}.tmp", std::process::id()));
    let result =
        fs::write(&temp, port.to_string()).and_then(|()| fs::rename(&temp, home.join("port")));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// The names of the folders in `dir` that hold a `main.ts` file.
pub fn app_folders(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| dir.join(name).join("main.ts").is_file())
        .collect()
}

pub fn open(path: &Path) -> std::io::Result<impl std::io::Read> {
    File::open(path)
}
