//! Paths in Dream's own filesystem. They are not host paths, and no host
//! path is ever reached: Dream has no mapping to the host's files at all.
//!
//! A path is absolute (`/home/notes`) or relative to the current folder
//! (`notes/a.txt`). `.` is the folder itself, `..` its parent (the parent of
//! `/` is `/`), and `~` is `/home`. Parts are separated by `/` only. A path
//! with a `\`, a control character, a drive (`C:`) or a URL scheme
//! (`file://`) is refused, so it can never look like a host path.
//!
//! [`resolve`] makes the absolute, normal path that every filesystem
//! syscall takes, and [`parts`] checks it again at the kernel's side.

use crate::abi::FsError;

/// The longest path, in bytes.
pub const MAX_PATH: usize = 4096;
/// The longest name of one entry, in bytes.
pub const MAX_NAME: usize = 255;
/// The most folders a path may nest.
pub const MAX_DEPTH: usize = 64;

/// The home folder, where a session starts.
pub const HOME: &str = "/home";

/// `text` for a message: at most 40 characters, with each control
/// character shown as `?`.
pub fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(40)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(40).is_some() {
        out.push('…');
    }
    out
}

/// `text` as an absolute, normal path, from the current folder `cwd`.
/// `Err` is the message for a path that is not allowed. The limits hold
/// for the absolute path, also below a deep current folder.
pub fn resolve(cwd: &str, text: &str) -> Result<String, String> {
    if text.is_empty() {
        return Err("a path cannot be empty".to_owned());
    }
    if text.len() > MAX_PATH {
        return Err(format!(
            "the path is too long (the limit is {MAX_PATH} bytes)"
        ));
    }
    let host_like = text.contains('\\')
        || text.chars().any(char::is_control)
        || text.contains("://")
        || is_drive(text);
    if host_like {
        return Err(format!(
            "`{}` is not a Dream path: Dream paths use `/`, and never reach the host's files",
            shown(text)
        ));
    }
    let (base, rest) = if text == "~" {
        (HOME, "")
    } else if let Some(rest) = text.strip_prefix("~/") {
        (HOME, rest)
    } else if text.starts_with('/') {
        ("/", text)
    } else {
        (cwd, text)
    };
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name if name.len() > MAX_NAME => {
                return Err(format!(
                    "the name `{}` is too long (the limit is {MAX_NAME} bytes)",
                    shown(name)
                ));
            }
            name => parts.push(name),
        }
    }
    if parts.len() > MAX_DEPTH {
        return Err(format!(
            "the path nests too deep (the limit is {MAX_DEPTH} folders)"
        ));
    }
    let path = format!("/{}", parts.join("/"));
    if path.len() > MAX_PATH {
        return Err(format!(
            "the path is too long (the limit is {MAX_PATH} bytes)"
        ));
    }
    Ok(path)
}

fn is_drive(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(c), Some(':')) if c.is_ascii_alphabetic()
    )
}

/// The last part of an absolute path (empty for `/`).
pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// `name` inside the folder `dir`.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The parts of an absolute, normal path, checked again at the kernel's
/// side with the name, path and depth limits, so no other path reaches
/// the filesystem.
pub fn parts(path: &str) -> Result<Vec<String>, FsError> {
    let rest = path.strip_prefix('/').ok_or(FsError::NotFound)?;
    if path.len() > MAX_PATH {
        return Err(FsError::PathTooLong(MAX_PATH));
    }
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<String> = rest.split('/').map(str::to_owned).collect();
    let bad = |p: &String| {
        p.is_empty() || p == "." || p == ".." || p.contains('\\') || p.chars().any(char::is_control)
    };
    if parts.iter().any(bad) {
        return Err(FsError::NotFound);
    }
    if parts.iter().any(|p| p.len() > MAX_NAME) {
        return Err(FsError::NameTooLong(MAX_NAME));
    }
    if parts.len() > MAX_DEPTH {
        return Err(FsError::TooDeep(MAX_DEPTH));
    }
    Ok(parts)
}

/// The absolute path of `parts` (`/` for the root).
pub fn of(parts: &[String]) -> String {
    if parts.is_empty() {
        "/".to_owned()
    } else {
        parts.iter().fold(String::new(), |mut p, part| {
            p.push('/');
            p.push_str(part);
            p
        })
    }
}
