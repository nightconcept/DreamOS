//! Paths in Dream's own filesystem. They are not host paths, and no host
//! path is ever reached: Dream has no mapping to the host's files at all.
//!
//! A path is absolute (`/home/notes`) or relative to the current folder
//! (`notes/a.txt`). `.` is the folder itself, `..` its parent (the parent of
//! `/` is `/`), and `~` is `/home`. Parts are separated by `/` only. A path
//! with a `\`, a control character, a drive (`C:`) or a URL scheme
//! (`file://`) is refused, so it can never look like a host path.

use crate::eval::shown;

/// The longest path, in bytes.
pub const MAX_PATH: usize = 4096;
/// The longest name of one entry, in bytes.
pub const MAX_NAME: usize = 255;
/// The most folders a path may nest.
pub const MAX_DEPTH: usize = 64;

/// The home folder, where the shell starts.
pub const HOME: &str = "/home";

/// `text` as an absolute, normal path, from the current folder `cwd`.
/// `Err` is the message for a path that is not allowed.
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
    // The limits hold for the absolute path, also below a deep current
    // folder.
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

/// `C:` or `c:/…`: a drive letter, as on Windows.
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

/// Does `name` match `pattern`? `*` matches any run of characters and `?`
/// any one. Linear in the lengths: no backtracking blowup.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    // The last `*` seen, and the name position it is trying.
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}
