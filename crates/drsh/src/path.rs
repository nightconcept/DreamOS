//! Paths in Dream's own filesystem. They are not host paths, and no host
//! path is ever reached: Dream has no mapping to the host's files at all.
//!
//! A path is absolute (`/home/notes`) or relative to the current folder
//! (`notes/a.txt`). `.` is the folder itself, `..` its parent (the parent of
//! `/` is `/`), and `~` is `/home`. Parts are separated by `/` only. A path
//! with a `\`, a control character, a drive (`C:`) or a URL scheme
//! (`file://`) is refused, so it can never look like a host path.

pub use dream_kernel::path::{HOME, join, name, resolve};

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
