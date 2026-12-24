//! `DREAM_HOME`: where Dream keeps its settings and computers on the host.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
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

pub use dream_kernel::boot::OldApp;

fn modules_dir(computer: &Path) -> PathBuf {
    computer.join("kernel")
}

/// The most bytes a stored kernel may have.
pub const MAX_KERNEL: u64 = 32 << 20;

/// The path of the computer's stored active kernel, `kernel/kernel.wasm`,
/// if there is anything there. Nothing is opened or read.
pub fn active_kernel(computer: &Path) -> Option<PathBuf> {
    let path = modules_dir(computer).join("kernel.wasm");
    fs::symlink_metadata(&path).is_ok().then_some(path)
}

/// The bytes of the stored kernel at `path`, or why they cannot be read:
/// only a regular file (not a link, a pipe or a device) of at most
/// [`MAX_KERNEL`] bytes is read.
pub fn read_kernel(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("cannot read it: {e}"))?;
    if !meta.file_type().is_file() {
        return Err("it is not a regular file".to_owned());
    }
    let too_big = || {
        format!(
            "it is larger than {} MiB, the most a kernel may be",
            MAX_KERNEL >> 20
        )
    };
    if meta.len() > MAX_KERNEL {
        return Err(too_big());
    }
    let file = File::open(path).map_err(|e| format!("cannot read it: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_KERNEL.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read it: {e}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_KERNEL {
        return Err(too_big());
    }
    Ok(bytes)
}

/// The kernel at `DREAM_TEST_KERNEL`, in a debug build when it is set
/// (see `vm::built_in_kernel`). A release build never reads it.
pub fn test_kernel() -> Option<Vec<u8>> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let path = PathBuf::from(std::env::var_os("DREAM_TEST_KERNEL")?);
    match read_kernel(&path) {
        Ok(bytes) => Some(bytes),
        Err(why) => {
            eprintln!("dream: DREAM_TEST_KERNEL {}: {why}", path.display());
            None
        }
    }
}

/// The file of a module part in the computer's `kernel/` folder: `name`
/// is `kernel.wasm`, `kernel.receipt.json`, `shell.wasm`, `shell.wasm.sig`,
/// or one of these in `good/` (the last known good build).
pub fn module_file(computer: &Path, name: &str) -> PathBuf {
    modules_dir(computer).join(name)
}

/// The bytes of the module file `name`, if there is one: only a regular
/// file of at most [`MAX_KERNEL`] bytes, as [`read_kernel`] reads it.
pub fn read_module(computer: &Path, name: &str) -> Option<Result<Vec<u8>, String>> {
    let path = module_file(computer, name);
    fs::symlink_metadata(&path).ok()?;
    Some(read_kernel(&path))
}

/// Write the module file `name` whole, durably: a temp file, then a
/// rename over the old one.
pub fn write_module(computer: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = module_file(computer, name);
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let dir = path.parent().unwrap_or(computer).to_path_buf();
    fs::create_dir_all(&dir).map_err(fail)?;
    let file_name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let temp = dir.join(format!("{file_name}.{}.tmp", std::process::id()));
    let written = File::create(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(fail(e));
    }
    Ok(())
}

/// Remove the module file `name`, if it is there.
pub fn remove_module(computer: &Path, name: &str) -> Result<(), String> {
    let path = module_file(computer, name);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

/// The apps of the old host folder `dir`, sorted by name: each folder whose
/// name can be an app's and that holds a `main.ts` file. `None` if `dir`
/// is not a folder. A `main.ts` is read up to one byte past `max` bytes, so
/// a huge file is never read whole.
pub fn old_apps(dir: &Path, max: u64) -> Option<Vec<OldApp>> {
    let entries = fs::read_dir(dir).ok()?;
    let mut apps: Vec<OldApp> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| drsh::is_app_name(name))
        .filter_map(|name| {
            let folder = dir.join(&name);
            if fs::symlink_metadata(&folder).ok()?.is_symlink() {
                return Some(OldApp {
                    main: Err(LINK_REASON.to_owned()),
                    name,
                });
            }
            let path = folder.join("main.ts");
            let kind = fs::symlink_metadata(&path).ok()?;
            if kind.is_symlink() {
                return Some(OldApp {
                    main: Err(LINK_REASON.to_owned()),
                    name,
                });
            }
            kind.is_file().then(|| OldApp {
                main: read_text(&path, max),
                name,
            })
        })
        .collect();
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    Some(apps)
}

const LINK_REASON: &str = "it is a symbolic link, and Dream does not follow links out of its home";

fn read_text(path: &Path, max: u64) -> Result<String, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(max.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read it: {e}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        return Err(format!("its main.ts is bigger than {max} bytes"));
    }
    String::from_utf8(bytes).map_err(|_| "its main.ts is not UTF-8 text".to_owned())
}

/// Rename the old host folder of apps `dir` to the first free name of
/// `apps.moved`, `apps.moved-2`, …, so nothing reads it again. Gives the
/// new path.
pub fn retire_old_apps(dir: &Path) -> Result<PathBuf, String> {
    let parent = dir.parent().unwrap_or(dir);
    let free = (1..=1000u32)
        .map(|n| match n {
            1 => parent.join("apps.moved"),
            n => parent.join(format!("apps.moved-{n}")),
        })
        .find(|path| fs::symlink_metadata(path).is_err())
        .ok_or_else(|| format!("{} has no free name of apps.moved", parent.display()))?;
    fs::rename(dir, &free)
        .map(|()| free)
        .map_err(|e| format!("cannot rename {}: {e}", dir.display()))
}

const TOKEN: &str = "token";

const TOKEN_BYTES: usize = 32;

const MIN_TOKEN_CHARS: usize = 32;

/// The RPC bearer token: `<home>/token`. The first boot makes it, from the
/// OS's random source, and later boots read it. On Unix the file is made
/// with mode 0600, and a file that others can read is set back to 0600. On
/// Windows it keeps the access rules of `DREAM_HOME` (`%APPDATA%` is the
/// user's own). An empty file gets a new token. A token shorter than
/// [`MIN_TOKEN_CHARS`] (a cut-off file) stops the boot.
pub fn token(home: &Path) -> Result<String, String> {
    let path = home.join(TOKEN);
    match fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let token = text.trim();
            if token.len() < MIN_TOKEN_CHARS || !token.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(format!(
                    "{} is not a token (it must be one word of plain text, at least {MIN_TOKEN_CHARS} characters); delete it, and Dream makes a new one",
                    path.display()
                ));
            }
            owner_only(&path)?;
            Ok(token.to_owned())
        }
        Ok(_) => new_token(home, &path),
        Err(e) if e.kind() == ErrorKind::NotFound => new_token(home, &path),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

const ADMIN: &str = "admin";

/// The administrator key: the capability to stage, activate and roll back
/// a kernel or shell through the port (PRD S-05), separate from the agent
/// token. It is `DREAM_HOME/admin`, made like the token at the first boot,
/// and a request shows it as the header `Dream-Admin: <key>`.
pub fn admin_key(home: &Path) -> Result<String, String> {
    let path = home.join(ADMIN);
    match fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let key = text.trim();
            if key.len() < MIN_TOKEN_CHARS || !key.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(format!(
                    "{} is not an administrator key (it must be one word of plain text, at least {MIN_TOKEN_CHARS} characters); delete it, and Dream makes a new one",
                    path.display()
                ));
            }
            owner_only(&path)?;
            Ok(key.to_owned())
        }
        Ok(_) => new_token(home, &path),
        Err(e) if e.kind() == ErrorKind::NotFound => new_token(home, &path),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn new_token(home: &Path, path: &Path) -> Result<String, String> {
    let mut bytes = [0_u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot make a token: {e}"))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let name = path
        .file_name()
        .map_or_else(|| TOKEN.to_owned(), |n| n.to_string_lossy().into_owned());
    let temp = home.join(format!("{name}.{}.tmp", std::process::id()));
    let written = private_file(&temp)
        .and_then(|mut file| {
            file.write_all(format!("{token}\n").as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(format!("cannot write {}: {e}", path.display()));
    }
    Ok(token)
}

fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(unix)]
fn owner_only(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let fail = |e: std::io::Error| format!("cannot protect {}: {e}", path.display());
    let mode = fs::metadata(path).map_err(fail)?.permissions().mode();
    if mode & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(fail)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn owner_only(_path: &Path) -> Result<(), String> {
    Ok(())
}

const RUN: &str = "run.json";

/// Write `<home>/run.json`: `{"url": ..., "pid": ...}`, in one step (a temp
/// file, then a rename), so a reader never sees half of it. `pid` is the
/// process the user started: this one, or the launcher that runs this
/// supervisor after an upgrade.
pub fn write_run(home: &Path, url: &str, pid: u32) -> std::io::Result<()> {
    let text = serde_json::json!({ "url": url, "pid": pid }).to_string();
    let temp = home.join(format!("{RUN}.{}.tmp", std::process::id()));
    let result =
        fs::write(&temp, format!("{text}\n")).and_then(|()| fs::rename(&temp, home.join(RUN)));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// What `<home>/run.json` says: the URL and the process id of the
/// `dream` that wrote it.
pub struct RunFile {
    pub url: String,
    pub pid: u32,
}

/// Read `<home>/run.json`. `Ok(None)` when there is no such file.
pub fn read_run(home: &Path) -> Result<Option<RunFile>, String> {
    let path = home.join(RUN);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let bad = || {
        format!(
            "{} is not a run file (it must be {{\"url\": ..., \"pid\": ...}}); delete it",
            path.display()
        )
    };
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| bad())?;
    let url = json["url"].as_str().ok_or_else(bad)?.to_owned();
    let pid = json["pid"]
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())
        .ok_or_else(bad)?;
    Ok(Some(RunFile { url, pid }))
}

/// Read the RPC token of a running `dream`, `<home>/token`, without making
/// one. `Ok(None)` when there is no such file.
pub fn read_token(home: &Path) -> Result<Option<String>, String> {
    let path = home.join(TOKEN);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text.trim().to_owned()).filter(|t| !t.is_empty())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Remove `<home>/run.json`, on a clean exit.
pub fn remove_run(home: &Path) -> std::io::Result<()> {
    match fs::remove_file(home.join(RUN)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The empty folder `dream chat` starts Claude Code in, `<home>/chat`,
/// made if it is missing. It holds nothing of Dream's, so Claude Code
/// finds no project files, settings or instructions there.
pub fn chat_dir(home: &Path) -> Result<PathBuf, String> {
    let dir = home.join("chat");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// `path` resolved to its real absolute path, with no `..` and no
/// symbolic link, or why it is not a folder: `dream chat --repo` runs
/// Claude Code in it and names it in the chat box.
pub fn folder(path: &Path) -> Result<PathBuf, String> {
    let path = fs::canonicalize(path).map_err(|e| format!("is not a folder ({e})"))?;
    match fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Ok(without_verbatim_prefix(path)),
        Ok(_) => Err("is not a folder".to_owned()),
        Err(e) => Err(format!("is not a folder ({e})")),
    }
}

fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    if let Some(disk_path) = path
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
    {
        return PathBuf::from(disk_path);
    }
    path
}

/// Read the administrator key of a running `dream`, `<home>/admin`,
/// without making one. `Ok(None)` when there is no such file.
pub fn read_admin_key(home: &Path) -> Result<Option<String>, String> {
    let path = home.join(ADMIN);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text.trim().to_owned()).filter(|k| !k.is_empty())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// The most bytes a supervisor binary may have (F9-06).
pub const MAX_BINARY: u64 = 1 << 30;

fn supervisor_dir(computer: &Path) -> PathBuf {
    computer.join("supervisor")
}

/// The bytes of the supervisor binary at `path`: a regular file of at most
/// [`MAX_BINARY`] bytes.
pub fn read_binary(path: &Path) -> Result<Vec<u8>, String> {
    let fail = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    let meta = fs::metadata(path).map_err(fail)?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_BINARY {
        return Err(format!(
            "{} has more than {} MiB, the most a dream binary may have",
            path.display(),
            MAX_BINARY >> 20
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BINARY).read_to_end(&mut bytes))
        .map_err(fail)?;
    Ok(bytes)
}

/// Keep the supervisor binary `bytes`, whose SHA-256 is `sha256`, where
/// an upgrade starts it: `supervisor/<first 12 hex digits>/dream[.exe]`,
/// written whole (a temp file, then a rename) and executable. The file is
/// copied from `source` (a clone where the file system can) if the copy
/// has the same bytes, else written from `bytes`. A binary already kept
/// there with the same bytes stays as it is.
pub fn stage_binary(
    computer: &Path,
    sha256: &str,
    bytes: &[u8],
    source: &Path,
) -> Result<PathBuf, String> {
    let dir = supervisor_dir(computer).join(sha256.get(..12).unwrap_or(sha256));
    let path = dir.join(format!("dream{}", std::env::consts::EXE_SUFFIX));
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    if fs::read(&path).is_ok_and(|kept| kept == bytes) {
        return Ok(path);
    }
    fs::create_dir_all(&dir).map_err(fail)?;
    let temp = dir.join(format!("dream.{}.tmp", std::process::id()));
    let cloned =
        fs::copy(source, &temp).is_ok() && fs::read(&temp).is_ok_and(|copied| copied == bytes);
    let file = if cloned {
        fs::OpenOptions::new().write(true).open(&temp)
    } else {
        File::create(&temp).and_then(|mut file| file.write_all(bytes).map(|()| file))
    };
    let written = file
        .and_then(|file| {
            file.sync_all()?;
            executable(&file)
        })
        .and_then(|()| fs::rename(&temp, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(fail(e));
    }
    Ok(path)
}

#[cfg(unix)]
fn executable(file: &File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the same signature as on Unix, where it sets the mode"
)]
fn executable(_file: &File) -> std::io::Result<()> {
    Ok(())
}

/// Drop the staged supervisor binaries but those in `keep` (the one that
/// runs and the one before it). One that cannot go (Windows keeps a
/// running binary) stays until a later upgrade.
pub fn prune_binaries(computer: &Path, keep: &[&Path]) {
    let Ok(entries) = fs::read_dir(supervisor_dir(computer)) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) && !keep.iter().any(|k| k.starts_with(&dir))
        {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

const UPGRADE_REQUEST: &str = "upgrade.json";

/// Write the upgrade request `text` for the launcher, whole.
pub fn write_upgrade(computer: &Path, text: &str) -> Result<(), String> {
    write_whole(&supervisor_dir(computer).join(UPGRADE_REQUEST), text)
}

/// Take the upgrade request: read it and remove it. `None` if there is
/// none.
pub fn take_upgrade(computer: &Path) -> Option<String> {
    let path = supervisor_dir(computer).join(UPGRADE_REQUEST);
    let text = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    Some(text)
}

const UPGRADE_LOG: &str = "log.jsonl";

/// The most records the upgrade log keeps.
pub const MAX_UPGRADE_LOG: usize = 20;

/// The record of supervisor upgrades, oldest first: one JSON object a
/// line.
pub fn upgrade_log(computer: &Path) -> Vec<String> {
    fs::read_to_string(supervisor_dir(computer).join(UPGRADE_LOG))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

static UPGRADE_LOG_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Change the upgrade log's lines with `edit` (one JSON object a line),
/// and keep the newest [`MAX_UPGRADE_LOG`].
pub fn log_upgrade(computer: &Path, edit: impl FnOnce(&mut Vec<String>)) {
    let _one = UPGRADE_LOG_WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _file = lock_upgrade_log(computer);
    let mut lines = upgrade_log(computer);
    edit(&mut lines);
    let start = lines.len().saturating_sub(MAX_UPGRADE_LOG);
    let text: String = lines
        .get(start..)
        .unwrap_or_default()
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    if let Err(e) = write_whole(&supervisor_dir(computer).join(UPGRADE_LOG), &text) {
        eprintln!("dream: cannot record the upgrade: {e}");
    }
}

fn lock_upgrade_log(computer: &Path) -> Option<File> {
    let dir = supervisor_dir(computer);
    fs::create_dir_all(&dir).ok()?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("log.lock"))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let dir = path.parent().unwrap_or(path);
    fs::create_dir_all(dir).map_err(fail)?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let temp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let written = File::create(&temp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(fail(e));
    }
    Ok(())
}

/// The computer's folder in `home`: `computers/default`.
pub fn computer_dir(home: &Path) -> PathBuf {
    home.join("computers").join("default")
}

/// The test receipt at `path`, if there is a file there.
pub fn read_receipt(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// A module for `dream stage`, with what lies beside it.
pub struct Staged {
    /// The module's bytes.
    pub wasm: Vec<u8>,
    /// The text of its test receipt, `<name>.receipt.json`, if there is one.
    pub receipt: Option<String>,
    /// Its release signature, `<module>.sig`, if there is one.
    pub signature: Option<Vec<u8>>,
}

/// The module at `module` for `dream stage`, its receipt and signature.
pub fn read_staged(module: &Path) -> Result<Staged, String> {
    let wasm =
        read_kernel(module).map_err(|why| format!("cannot stage {}: {why}", module.display()))?;
    let stem = module
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let receipt_path = module.with_file_name(format!("{stem}.receipt.json"));
    let receipt = match fs::read_to_string(&receipt_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(format!("cannot read {}: {e}", receipt_path.display())),
    };
    let mut signature_path = module.as_os_str().to_owned();
    signature_path.push(".sig");
    let signature_path = PathBuf::from(signature_path);
    let signature = match fs::read(&signature_path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(format!("cannot read {}: {e}", signature_path.display())),
    };
    Ok(Staged {
        wasm,
        receipt,
        signature,
    })
}

/// The binary that runs, if it is a copy that an upgrade of the computer
/// in `computer` kept (`supervisor/<sha12>/dream`) and is still there.
pub fn running_kept_binary(computer: &Path) -> Option<PathBuf> {
    let path = current_binary().ok()?;
    (path.starts_with(supervisor_dir(computer)) && path.is_file()).then_some(path)
}

/// Where the binary that runs can be read, also when its file was
/// replaced or removed since it started (on Linux, `/proc/self/exe`).
pub fn running_binary() -> Result<PathBuf, String> {
    if cfg!(target_os = "linux") {
        return Ok(PathBuf::from("/proc/self/exe"));
    }
    current_binary()
}

/// The supervisor binary that runs.
pub fn current_binary() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find this dream binary: {e}"))
}
