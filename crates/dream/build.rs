//! Build script for the `dream` binary.
//!
//! - Rebuild when anything in `web/` changes, so the embedded assets stay
//!   current (a directory path makes cargo scan every file under it).
//! - Stamp the build info (see "Build info" in `docs/repo/drsh.md`):
//!   `DREAM_BUILD_VERSION` is `0.1.0 (2026-12-04 a1b2c3d)` for a dev build and
//!   `0.1.0` for a build of the release tag `v0.1.0`. `DREAM_BUILD_STAMP` is the
//!   part in parentheses, or empty for a release.
//! - Build the built-in `kernel.wasm` and `shell.wasm` (the DreamKernel and
//!   drsh for `wasm32-unknown-unknown`, as `just kernel` does) into
//!   `target/wasm`, and copy them to `OUT_DIR` for the binary to embed.
//! - Compile both with Wasmtime for the binary's target (`kernel.cwasm`,
//!   `shell.cwasm` in `OUT_DIR`), so a boot does not compile them. If
//!   Wasmtime cannot compile for the target, the files are empty and the
//!   binary compiles the modules when it boots.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/wasm_config.rs"]
mod wasm_config;

const MODULES: [(&str, &str, &str); 2] = [
    ("dream-kernel", "kernel.wasm", KERNEL_FLAGS),
    ("drsh", "shell.wasm", SHELL_FLAGS),
];

const KERNEL_FLAGS: &str = "-Clink-arg=--export=__stack_pointer";
const SHELL_FLAGS: &str = "-Clink-arg=--export=__stack_pointer\x1f-Clink-arg=-zstack-size=8388608";

fn main() {
    println!("cargo:rerun-if-changed=../../web");
    build_modules();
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

#[allow(
    clippy::disallowed_methods,
    reason = "a build script writes its outputs into OUT_DIR, not DREAM_HOME"
)]
fn build_modules() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .expect("crates/dream is two folders below the workspace")
        .to_path_buf();
    for watched in [
        "crates/dream-kernel",
        "crates/drsh",
        "Cargo.lock",
        "Cargo.toml",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("target"), PathBuf::from)
        .join("wasm");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets it"));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for (krate, file, flags) in MODULES {
        let status = Command::new(&cargo)
            .current_dir(&root)
            .args([
                "rustc",
                "--quiet",
                "--locked",
                "--release",
                "--lib",
                "--features",
                "module",
            ])
            .args([
                "--target",
                "wasm32-unknown-unknown",
                "--crate-type",
                "cdylib",
                "-p",
                krate,
            ])
            .arg("--target-dir")
            .arg(&target)
            .env("CARGO_ENCODED_RUSTFLAGS", flags)
            .env_remove("RUSTFLAGS")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("CLIPPY_ARGS")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_TARGET")
            .status()
            .unwrap_or_else(|e| panic!("cannot run cargo to build {file}: {e}"));
        assert!(
            status.success(),
            "cannot build {file} from {krate}; is the wasm32-unknown-unknown target installed? \
             (`rustup target add wasm32-unknown-unknown`)"
        );
        let built = target
            .join("wasm32-unknown-unknown")
            .join("release")
            .join(format!("{}.wasm", krate.replace('-', "_")));
        std::fs::copy(&built, out.join(file))
            .unwrap_or_else(|e| panic!("cannot copy {}: {e}", built.display()));
    }
    precompile(&out);
}

#[allow(
    clippy::disallowed_methods,
    reason = "a build script writes its outputs into OUT_DIR, not DREAM_HOME"
)]
fn precompile(out: &Path) {
    println!("cargo:rerun-if-changed=src/wasm_config.rs");
    let target = std::env::var("TARGET").expect("cargo sets it");
    let engine = wasm_config::config()
        .target(&target)
        .map_err(|e| e.to_string())
        .and_then(|config| wasmtime::Engine::new(config).map_err(|e| e.to_string()));
    for (_, file, _) in MODULES {
        let wasm = out.join(file);
        let code = engine.as_ref().map_err(String::clone).and_then(|engine| {
            let bytes = std::fs::read(&wasm).map_err(|e| e.to_string())?;
            engine.precompile_module(&bytes).map_err(|e| e.to_string())
        });
        let code = code.unwrap_or_else(|why| {
            println!("cargo:warning=cannot compile {file} for {target} ahead of time ({why}); dream compiles it when it boots");
            Vec::new()
        });
        let compiled = wasm.with_extension("cwasm");
        std::fs::write(&compiled, code)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", compiled.display()));
    }
}
