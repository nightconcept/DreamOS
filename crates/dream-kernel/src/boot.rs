//! The boot of a computer: the layout of Dream's own filesystem.
//!
//! Dream's layout is its own, not POSIX:
//!
//! - `/home`: your files. The shell starts here.
//! - `/apps`: userland TypeScript apps, one folder each (`/apps/<name>/main.ts`).
//! - `/sys`: live views that are read-only. The shell makes them on demand;
//!   they are never stored (see [`crate::fs`]), so the boot makes nothing
//!   there.
//! - `/config`: the shell and system config (`/config/shell.toml`).
//! - `/tmp`: scratch space, empty at each boot.
//!
//! [`layout`] runs on the filesystem as the store gives it: empty for a new
//! computer, or as it was saved. It makes each missing top folder and a
//! commented `/config/shell.toml` if there is none, empties `/tmp`, and
//! stages that as one unit. Everything else it keeps.

use serde::{Deserialize, Serialize};

use crate::abi::{FsError, FsKind, LineEnd, Time};
use crate::fs::{Fs, TOP, describe};

/// The commented defaults of `/config/shell.toml`, made on the first boot.
pub const SHELL_TOML: &str = "\
# drsh settings. Every setting is commented out and shows its default.
# Remove the leading `# ` from a line to change it. A new session reads it.

# Print the greeting when a session starts.
# greeting = true

# The segments of the prompt's info line.
# [prompt]
# clock = true    # the time, first on the line
# folder = true   # the current folder
# apps = true     # the running apps count, when it is more than 0
# took = true     # how long the last line ran, when it took more than 2 s
";

/// Make the layout on `fs` and empty `/tmp`, staged as one unit. An error
/// names the path that is in the way, such as a file where a top folder
/// must be; then nothing is staged.
pub fn layout(fs: &mut Fs, now: Time) -> Result<(), String> {
    let done = make_layout(fs, now);
    fs.end(if done.is_ok() {
        LineEnd::Commit
    } else {
        LineEnd::Rollback
    });
    done
}

fn make_layout(fs: &mut Fs, now: Time) -> Result<(), String> {
    let fail = |path: &str, e: FsError| {
        format!("cannot boot Dream's filesystem: {path}: {}", describe(&e))
    };
    for top in TOP {
        let path = format!("/{top}");
        match fs.stat(&path) {
            Ok(entry) if entry.kind == FsKind::Dir => {}
            Ok(_) => {
                return Err(format!(
                    "cannot boot Dream's filesystem: {path}: it is a file, but it must be a folder"
                ));
            }
            Err(FsError::NotFound) => fs.mkdir(&path, now).map_err(|e| fail(&path, e))?,
            Err(e) => return Err(fail(&path, e)),
        }
    }
    for entry in fs.list("/tmp").map_err(|e| fail("/tmp", e))? {
        let path = format!("/tmp/{}", entry.name);
        fs.remove(&path).map_err(|e| fail(&path, e))?;
    }
    let config = "/config/shell.toml";
    match fs.stat(config) {
        Ok(_) => {}
        Err(FsError::NotFound) => fs
            .write(config, SHELL_TOML.to_owned(), now)
            .map_err(|e| fail(config, e))?,
        Err(e) => return Err(fail(config, e)),
    }
    Ok(())
}

/// An app of the old host folder of apps, `computers/default/apps/<name>/`,
/// that the supervisor read once to move it into Dream's own `/apps`
/// (F5-01).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldApp {
    pub name: String,
    /// The text of its `main.ts`, or why it cannot be moved.
    pub main: Result<String, String>,
}

/// What [`move_apps`] did with one app of the old host folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Outcome {
    /// It is now `/apps/<name>/main.ts`.
    Moved(String),
    /// `/apps/<name>` was there already, with the same `main.ts`: an
    /// earlier boot moved it.
    Already(String),
    /// It stayed out of `/apps`, and why.
    Kept(String, String),
}

/// Move each app of the old host folder into `/apps/<name>/main.ts`,
/// staged as one unit. A name that `/apps` has already keeps Dream's own
/// copy.
pub fn move_apps(fs: &mut Fs, apps: Vec<OldApp>, now: Time) -> Vec<Outcome> {
    let moved = apps.into_iter().map(|app| move_app(fs, app, now)).collect();
    fs.end(LineEnd::Commit);
    moved
}

fn move_app(fs: &mut Fs, app: OldApp, now: Time) -> Outcome {
    let OldApp { name, main } = app;
    let text = match main {
        Ok(text) => text,
        Err(why) => return Outcome::Kept(name, why),
    };
    let folder = format!("/apps/{name}");
    let path = format!("{folder}/main.ts");
    match fs.stat(&folder) {
        Err(FsError::NotFound) => {}
        Ok(_) if fs.read(&path).is_ok_and(|have| have == text) => return Outcome::Already(name),
        Ok(_) => {
            return Outcome::Kept(
                name,
                format!("{folder} is in Dream already, and Dream's own copy stays"),
            );
        }
        Err(e) => return Outcome::Kept(name, format!("{folder}: {}", describe(&e))),
    }
    let made = fs.mkdir(&folder, now).and_then(|()| {
        fs.write(&path, text, now).inspect_err(|_| {
            let _ = fs.remove(&folder);
        })
    });
    match made {
        Ok(()) => Outcome::Moved(name),
        Err(e) => Outcome::Kept(name, format!("{path}: {}", describe(&e))),
    }
}
