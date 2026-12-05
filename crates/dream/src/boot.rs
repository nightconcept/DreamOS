//! The boot of a computer: the layout of Dream's own filesystem.
//!
//! Dream's layout is its own, not POSIX:
//!
//! - `/home`: your files. The shell starts here.
//! - `/apps`: userland TypeScript apps, one folder each (`/apps/<name>/main.ts`).
//! - `/sys`: live views that are read-only. drsh makes them on demand; they
//!   are never stored (see `fs.rs`), so the boot makes nothing there.
//! - `/config`: the shell and system config (`/config/shell.toml`).
//! - `/tmp`: scratch space, empty at each boot.
//!
//! [`boot`] runs on the filesystem as the store gives it: empty for a new
//! computer, or as it was saved (from F3-02 on). It makes each missing top
//! folder and a commented `/config/shell.toml` if there is none, empties
//! `/tmp`, and commits that as one unit. Everything else it keeps.

use drsh::{FsError, LineEnd, Time};

use crate::fs::{Fs, TOP};

/// The commented defaults of `/config/shell.toml`, made on the first boot.
const SHELL_TOML: &str = "\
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

/// Make the layout on `fs` and empty `/tmp`. An error names the path that
/// is in the way, such as a file where a top folder must be.
pub fn boot(fs: &mut Fs, now: Time) -> Result<(), String> {
    let done = layout(fs, now);
    fs.end(if done.is_ok() {
        LineEnd::Commit
    } else {
        LineEnd::Rollback
    });
    done
}

fn layout(fs: &mut Fs, now: Time) -> Result<(), String> {
    let fail = |path: &str, e: FsError| {
        format!(
            "cannot boot Dream's filesystem: {path}: {}",
            crate::fs::describe(&e)
        )
    };
    for top in TOP {
        let path = format!("/{top}");
        match fs.stat(&path) {
            Ok(entry) if entry.kind == drsh::FsKind::Dir => {}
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
