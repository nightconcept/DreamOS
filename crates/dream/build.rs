//! Build script for the `dream` binary.
//!
//! - Rebuild when anything in `web/` changes, so the embedded assets stay
//!   current (a directory path makes cargo scan every file under it).
//! - Stamp the build info (see "Build info" in `docs/repo/drsh.md`):
//!   `DREAM_BUILD_VERSION` is `0.1.0 (2026-12-04 a1b2c3d)` for a dev build and
//!   `0.1.0` for a build of the release tag `v0.1.0`. `DREAM_BUILD_STAMP` is the
//!   part in parentheses, or empty for a release.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../web");
    println!("cargo:rerun-if-env-changed=DREAM_BUILD_SHA");
    println!("cargo:rerun-if-env-changed=DREAM_BUILD_DATE");
    let version = env!("CARGO_PKG_VERSION");
    watch_git();
    let stamp = stamp(version);
    let full = if stamp.is_empty() {
        version.to_owned()
    } else {
        format!("{version} ({stamp})")
    };
    println!("cargo:rustc-env=DREAM_BUILD_VERSION={full}");
    println!("cargo:rustc-env=DREAM_BUILD_STAMP={stamp}");
}

/// Run git in this crate's directory. `None` if git is missing or fails.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// Rebuild when HEAD moves: `HEAD`, the branch it points to, packed refs and
/// tags (a release tag turns the stamp off).
fn watch_git() {
    let (Some(git_dir), Some(common)) = (
        git(&["rev-parse", "--absolute-git-dir"]),
        git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]),
    ) else {
        return;
    };
    let git_dir = PathBuf::from(git_dir);
    let common = PathBuf::from(common);
    let mut watch = vec![
        git_dir.join("HEAD"),
        common.join("packed-refs"),
        common.join("refs").join("tags"),
    ];
    if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch.push(common.join(head_ref));
    }
    for path in watch {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// `2026-12-04 a1b2c3d`, empty for a release build, or `unknown`.
fn stamp(version: &str) -> String {
    let env = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
    let (env_sha, env_date) = (env("DREAM_BUILD_SHA"), env("DREAM_BUILD_DATE"));
    if env_sha.is_none() && env_date.is_none() {
        let tags = git(&["tag", "--points-at", "HEAD"]).unwrap_or_default();
        let release = format!("v{version}");
        if tags.lines().any(|t| t.trim() == release) {
            return String::new();
        }
    }
    let sha = env_sha
        .map(|s| s.trim().chars().take(7).collect::<String>())
        .or_else(|| git(&["rev-parse", "--short=7", "HEAD"]));
    let date = env_date.map(|d| d.trim().to_owned()).or_else(|| {
        git(&["log", "-1", "--format=%ct", "HEAD"])
            .and_then(|t| t.parse::<i64>().ok())
            .map(utc_date)
    });
    match (date, sha) {
        (Some(date), Some(sha)) => format!("{date} {sha}"),
        (None, Some(sha)) => sha,
        (Some(date), None) => date,
        (None, None) => "unknown".to_owned(),
    }
}

/// Unix seconds to a UTC `YYYY-MM-DD` (Howard Hinnant's civil_from_days).
fn utc_date(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}
