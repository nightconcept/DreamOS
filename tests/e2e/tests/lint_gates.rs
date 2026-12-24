//! F3-09: the lint gates of decision 0013 (docs/decisions/0013). Each check
//! fails on a real past mistake from this repo and passes on its fix.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn python() -> &'static str {
    for name in ["python3", "python", "py"] {
        if Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return name;
        }
    }
    panic!("no python on PATH (scripts are Python 3 stdlib only)");
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn write(at: &Path, rel: &str, body: &str) {
    let path = at.join(rel);
    fs::create_dir_all(path.parent().expect("a file path has a parent")).unwrap();
    fs::write(path, body).unwrap();
}

fn check(name: &str, args: &[&str]) -> Output {
    Command::new(python())
        .arg(
            root()
                .join("scripts")
                .join("lint")
                .join(format!("{name}.py")),
        )
        .args(args)
        .output()
        .unwrap()
}

fn comments(at: &Path) -> Output {
    check("comments", &["--root", at.to_str().unwrap()])
}

fn fails_with(out: &Output, needles: &[&str]) {
    let all = text(out);
    assert!(!out.status.success(), "the check passed:\n{all}");
    for needle in needles {
        assert!(all.contains(needle), "no {needle:?} in:\n{all}");
    }
}

fn passes(out: &Output) {
    assert!(out.status.success(), "the check failed:\n{}", text(out));
}

const MISPLACED_DOC: &str = r#"/// The ready URL (`--ready-json`) and the banner URLs for where dream listens.
/// The first banner URL is the one the browser opens; it is never empty.
/// Write `port` to `<home>/port` in one step: write a temp file in the same
/// folder, then rename it over the old file. A reader sees the old port or
/// the new one, never an empty file. The rename replaces the file on Windows
/// too.
fn write_port(home: &Path, port: u16) -> std::io::Result<()> {
    std::fs::write(home.join("port"), port.to_string())
}

fn addresses(port: u16) -> String {
    format!("http://localhost:{port}/")
}
"#;

const DOC_ON_PUBLIC_API: &str = r#"/// Write `port` to `<home>/port` in one step: write a temp file in the same
/// folder, then rename it over the old file. A reader sees the old port or
/// the new one, never an empty file. The rename replaces the file on Windows
/// too.
pub fn write_port(home: &Path, port: u16) -> std::io::Result<()> {
    std::fs::write(home.join("port"), port.to_string())
}

fn addresses(port: u16) -> String {
    format!("http://localhost:{port}/")
}
"#;

#[test]
fn the_misplaced_doc_comment_from_f3_03d_fails_and_a_doc_on_public_api_passes() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "crates/dream/src/home.rs", MISPLACED_DOC);
    fails_with(
        &comments(dir.path()),
        &[
            "crates/dream/src/home.rs:1: a doc comment on an item that is not `pub`",
            "crates/dream/src/home.rs:6: a doc comment",
            "a doc comment on public API (`pub`)",
            "comment check: 6 problem(s)",
        ],
    );
    write(dir.path(), "crates/dream/src/home.rs", DOC_ON_PUBLIC_API);
    passes(&comments(dir.path()));
}

const JUSTIFIED_SLEEP: &str = r#"fn a_long_native_built_in_is_stopped_at_its_time_limit() -> Result<(), Error> {
    let mut term = session(&dream)?;
    // The line uses the filesystem first, so it holds the filesystem lock.
    // (A line is drawn when its update ends, so the test waits a moment.)
    term.send("ls | slow\r")?;
    std::thread::sleep(Duration::from_millis(300));
    Ok(())
}
"#;

const OBSERVED_WAIT: &str = r#"fn a_long_native_built_in_is_stopped_at_its_time_limit() -> Result<(), Error> {
    let mut term = session(&dream)?;
    term.send("ls | slow\r")?;
    term.expect("❯\x1b[0m ls | slow", WAIT)?;
    Ok(())
}
"#;

#[test]
fn a_comment_that_justifies_a_fixed_sleep_fails_and_names_the_fix() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "tests/e2e/tests/apps.rs", JUSTIFIED_SLEEP);
    fails_with(
        &comments(dir.path()),
        &[
            "tests/e2e/tests/apps.rs:3: a comment that decision 0013 does not keep",
            "tests/e2e/tests/apps.rs:4: a comment",
            "Rename, add a type,",
            "docs/decisions/0013-lint-gates-for-architecture.md",
        ],
    );
    write(dir.path(), "tests/e2e/tests/apps.rs", OBSERVED_WAIT);
    passes(&comments(dir.path()));
}

const KEPT: &str = r##"// SPDX-License-Identifier: MIT OR Apache-2.0
//! A crate root: module docs describe the crate.

/// A public function.
pub fn kill(pid: i32) -> bool {
    let url = "https://example.com/not // a comment";
    let raw = r#"// nor this"#;
    let slash = '/';
    // SAFETY: kill(2) takes plain integers and has no memory effects.
    let sent = unsafe { libc::kill(pid, libc::SIGINT) } == 0;
    // Windows has no SIGINT: https://github.com/rust-lang/rust/issues/1234
    // explains the constraint.
    sent && !url.is_empty() && !raw.is_empty() && slash == '/'
}

/// A public enum.
pub enum Role {
    /// A variant of a public enum is public API.
    Title,
    // See docs/decisions/0013-lint-gates-for-architecture.md.
    Body,
}
"##;

#[test]
fn the_keep_list_passes_and_a_safety_comment_away_from_unsafe_fails() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "src/lib.rs", KEPT);
    passes(&comments(dir.path()));
    write(
        dir.path(),
        "src/lib.rs",
        "pub fn f() -> u8 {\n    // SAFETY: nothing unsafe follows.\n    1\n}\n",
    );
    fails_with(
        &comments(dir.path()),
        &["src/lib.rs:2: a comment that decision 0013 does not keep"],
    );
}

#[test]
fn an_allow_with_no_reason_fails_and_one_with_a_reason_passes() {
    let dir = TempDir::new().unwrap();
    let body = "#[allow(clippy::unnecessary_to_owned)]\npub fn name(n: &str) -> String {\n    n.to_owned()\n}\n";
    write(dir.path(), "tests/e2e/tests/hostile.rs", body);
    fails_with(
        &comments(dir.path()),
        &[
            "tests/e2e/tests/hostile.rs:1: an allow with no reason; add `reason = \"...\"` to it",
            "#[allow(clippy::unnecessary_to_owned)]",
        ],
    );
    let body = body.replace(
        "#[allow(clippy::unnecessary_to_owned)]",
        "#[allow(\n    clippy::unnecessary_to_owned,\n    reason = \"the caller keeps the name\"\n)]",
    );
    write(dir.path(), "tests/e2e/tests/hostile.rs", &body);
    passes(&comments(dir.path()));
}

fn git(at: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(at)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out));
}

#[test]
fn an_allowlist_only_shrinks_against_the_dev_branch() {
    let dir = TempDir::new().unwrap();
    let at = dir.path();
    let old = "// The temp file may be there or not; either way it must not stay.";
    write(at, "AGENTS.md", "The dev branch is `dev/0.1.0`.\n");
    write(at, "src/lib.rs", &format!("pub fn f() {{\n    {old}\n}}\n"));
    write(
        at,
        "scripts/lint/allow/comments.txt",
        &format!("src/lib.rs\t{old}\n"),
    );
    git(at, &["init", "-q", "-b", "dev/0.1.0"]);
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "dev"]);
    git(at, &["checkout", "-q", "-b", "item/X"]);
    passes(&comments(at));

    let new = "// Retry once: the port can lag the container.";
    write(
        at,
        "src/lib.rs",
        &format!("pub fn f() {{\n    {old}\n    {new}\n}}\n"),
    );
    write(
        at,
        "scripts/lint/allow/comments.txt",
        &format!("src/lib.rs\t{old}\nsrc/lib.rs\t{new}\n"),
    );
    fails_with(
        &comments(at),
        &["was added to the allowlist, which only shrinks; fix the code instead"],
    );

    write(at, "src/lib.rs", "pub fn f() {}\n");
    write(
        at,
        "scripts/lint/allow/comments.txt",
        &format!("src/lib.rs\t{old}\n"),
    );
    fails_with(
        &comments(at),
        &["is gone from the code; delete its line from the allowlist"],
    );

    write(at, "scripts/lint/allow/comments.txt", "");
    passes(&comments(at));
}

const FIXED_SLEEP_SPEC: &str = r##"test("one more session is refused", async ({ page }) => {
  await expect(page.locator("#status")).toHaveText("Dream is full. Reload the page to try again.");
  // It does not reconnect. An absence needs a window: the page would have
  // retried twice in 750 ms (250 ms, then 500 ms), so 1.5 s shows it.
  await page.waitForTimeout(1_500);
  const text = await screen(page);
});
"##;

const OBSERVED_SPEC: &str = r##"test("one more session is refused", async ({ page }) => {
  await expect(page.locator("#status")).toHaveText("Dream is full. Reload the page to try again.");
  const text = await screen(page);
  const note = "page.waitForTimeout(1) in a string is not a call";
});
"##;

#[test]
fn a_playwright_wait_for_timeout_fails_and_a_wait_on_the_page_passes() {
    let dir = TempDir::new().unwrap();
    let at = dir.path().to_str().unwrap();
    write(
        dir.path(),
        "tests/browser/persistence.spec.mjs",
        FIXED_SLEEP_SPEC,
    );
    fails_with(
        &check("waits", &["--root", at]),
        &[
            "tests/browser/persistence.spec.mjs:5: a fixed sleep (waitForTimeout); wait on what the page shows",
            "expect.poll(...)",
        ],
    );
    write(
        dir.path(),
        "tests/browser/persistence.spec.mjs",
        &FIXED_SLEEP_SPEC.replace(
            "  await page.waitForTimeout(1_500);\n",
            "  // page.waitForTimeout(1_500) in a comment is not a call.\n",
        ),
    );
    passes(&check("waits", &["--root", at]));
    write(
        dir.path(),
        "tests/browser/persistence.spec.mjs",
        OBSERVED_SPEC,
    );
    passes(&check("waits", &["--root", at]));
}

fn workspace_copy(at: &Path) {
    let repo = root();
    for rel in [
        "Cargo.toml",
        "Cargo.lock",
        "crates/dream/Cargo.toml",
        "crates/dream-kernel/Cargo.toml",
        "crates/drsh/Cargo.toml",
        "crates/drsh-quickjs/Cargo.toml",
        "tests/e2e/Cargo.toml",
    ] {
        let text = fs::read_to_string(repo.join(rel)).unwrap();
        write(at, rel, &text.replace("\r\n", "\n"));
    }
    write(at, "crates/dream/src/main.rs", "fn main() {}\n");
    write(at, "crates/dream-kernel/src/lib.rs", "");
    write(at, "crates/drsh/src/lib.rs", "");
    write(at, "crates/drsh-quickjs/src/lib.rs", "");
    write(at, "tests/e2e/src/lib.rs", "");
}

fn crates(at: &Path) -> Output {
    check(
        "crates",
        &["--manifest-path", at.join("Cargo.toml").to_str().unwrap()],
    )
}

#[test]
fn the_crate_check_passes_on_the_repo() {
    passes(&check("crates", &[]));
}

#[test]
fn drsh_quickjs_taking_the_host_clock_fails_the_crate_check() {
    let dir = TempDir::new().unwrap();
    workspace_copy(dir.path());
    passes(&crates(dir.path()));
    let manifest = dir.path().join("crates/drsh-quickjs/Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap().replace(
        "[dependencies]\n",
        "[dependencies]\nchrono = { version = \"0.4.45\", default-features = false, features = [\"clock\"] }\n",
    );
    fs::write(&manifest, text).unwrap();
    fails_with(
        &crates(dir.path()),
        &[
            "crates/drsh-quickjs/Cargo.toml: drsh-quickjs depends on chrono (a clock) through drsh-quickjs -> chrono.",
            "Rule: drsh-quickjs reaches the world only through drsh's Host.",
            "Allowed path: take what the app needs from drsh's Host",
        ],
    );
}

#[test]
fn drsh_taking_sqlite_fails_the_crate_check_and_names_the_allowed_path() {
    let dir = TempDir::new().unwrap();
    workspace_copy(dir.path());
    let manifest = dir.path().join("crates/drsh/Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap().replace(
        "[dependencies]\n",
        "[dependencies]\nrusqlite = { version = \"=0.43.0\", default-features = false, features = [\"bundled\"] }\n",
    );
    fs::write(&manifest, text).unwrap();
    fails_with(
        &crates(dir.path()),
        &[
            "drsh depends on rusqlite (SQLite) through drsh -> rusqlite.",
            "Rule: drsh is pure: it takes no I/O crate, no async runtime and no clock.",
            "Allowed path: add a method to drsh's Host",
        ],
    );
}

fn clippy(at: &Path) -> Output {
    Command::new("cargo")
        .args(["clippy", "--quiet", "--offline", "--", "-D", "warnings"])
        .env("CARGO_TARGET_DIR", at.join("target"))
        .env_remove("CLIPPY_CONF_DIR")
        .current_dir(at)
        .output()
        .unwrap()
}

fn fixture_crate(at: &Path, clippy_toml: &str, lints: &str, lib: &str) {
    write(
        at,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n\n{lints}"
        ),
    );
    write(
        at,
        "clippy.toml",
        &fs::read_to_string(root().join(clippy_toml)).unwrap(),
    );
    write(at, "src/lib.rs", lib);
}

const TEST_SLEEP: &str = "pub fn started(send: impl FnOnce()) {\n    send();\n    std::thread::sleep(std::time::Duration::from_millis(300));\n}\n";

const TEST_OBSERVED: &str = "pub fn started(send: impl FnOnce(), seen: &std::sync::mpsc::Receiver<()>) -> bool {\n    send();\n    seen.recv_timeout(std::time::Duration::from_secs(30)).is_ok()\n}\n";

#[test]
fn a_fixed_sleep_in_an_e2e_test_fails_clippy_and_points_to_wait_until() {
    let dir = TempDir::new().unwrap();
    fixture_crate(dir.path(), "tests/e2e/clippy.toml", "", TEST_SLEEP);
    fails_with(
        &clippy(dir.path()),
        &[
            "use of a disallowed method `std::thread::sleep`",
            "dream_e2e::wait_until",
        ],
    );
    write(dir.path(), "src/lib.rs", TEST_OBSERVED);
    passes(&clippy(dir.path()));
}

const CLOCK_IN_SESSION: &str = "pub fn clock_now() -> u128 {\n    std::time::SystemTime::now()\n        .duration_since(std::time::UNIX_EPOCH)\n        .map_or(0, |d| d.as_millis())\n}\n";

const CLOCK_IN_ITS_MODULE: &str = "#[allow(\n    clippy::disallowed_methods,\n    reason = \"the Host clock: the one place dream reads the time\"\n)]\npub mod clock {\n    pub fn now() -> u128 {\n        std::time::SystemTime::now()\n            .duration_since(std::time::UNIX_EPOCH)\n            .map_or(0, |d| d.as_millis())\n    }\n}\n";

#[test]
fn the_wall_clock_outside_the_clock_module_fails_clippy_and_names_the_owner() {
    let dir = TempDir::new().unwrap();
    fixture_crate(dir.path(), "clippy.toml", "", CLOCK_IN_SESSION);
    fails_with(
        &clippy(dir.path()),
        &[
            "use of a disallowed method `std::time::SystemTime::now`",
            "crates/dream/src/clock.rs (the Host clock)",
        ],
    );
    write(dir.path(), "src/lib.rs", CLOCK_IN_ITS_MODULE);
    passes(&clippy(dir.path()));
}

const DISK_OUTSIDE_THE_OWNER: &str = "pub async fn save(path: &std::path::Path) {\n    let _ = tokio::fs::write(path, b\"x\").await;\n    let _ = std::fs::File::create(path);\n}\n";

#[test]
fn disk_writes_outside_the_home_module_fail_clippy_and_name_the_owner() {
    let dir = TempDir::new().unwrap();
    fixture_crate(
        dir.path(),
        "clippy.toml",
        "[dependencies]\ntokio = { version = \"1\", features = [\"fs\"] }\n",
        DISK_OUTSIDE_THE_OWNER,
    );
    fails_with(
        &clippy(dir.path()),
        &[
            "use of a disallowed method `tokio::fs::write`",
            "use of a disallowed method `std::fs::File::create`",
            "crates/dream/src/home.rs",
        ],
    );
}

fn drsh_lints() -> String {
    let manifest = fs::read_to_string(root().join("crates/drsh/Cargo.toml")).unwrap();
    let start = manifest
        .find("[lints.clippy]")
        .expect("crates/drsh/Cargo.toml has a [lints.clippy] table");
    manifest[start..].to_owned()
}

#[test]
fn the_i64_min_remainder_panic_from_f2_02_fails_drsh_s_lints() {
    let dir = TempDir::new().unwrap();
    fixture_crate(
        dir.path(),
        "clippy.toml",
        &drsh_lints(),
        "pub fn rem(a: i64, b: i64) -> i64 {\n    a % b\n}\n",
    );
    fails_with(
        &clippy(dir.path()),
        &["arithmetic operation that can potentially result in unexpected side-effects"],
    );
    write(
        dir.path(),
        "src/lib.rs",
        "pub fn rem(a: i64, b: i64) -> Option<i64> {\n    a.checked_rem(b)\n}\n",
    );
    passes(&clippy(dir.path()));
}

#[test]
fn an_unwrap_fails_drsh_s_lints_and_an_expect_that_names_the_invariant_passes() {
    let dir = TempDir::new().unwrap();
    fixture_crate(
        dir.path(),
        "clippy.toml",
        &drsh_lints(),
        "pub fn first(text: &str) -> char {\n    text.chars().next().unwrap()\n}\n",
    );
    fails_with(
        &clippy(dir.path()),
        &["used `unwrap()` on an `Option` value"],
    );
    write(
        dir.path(),
        "src/lib.rs",
        "pub fn first(text: &str) -> char {\n    text.chars().next().expect(\"callers pass text that is not empty\")\n}\n",
    );
    passes(&clippy(dir.path()));
}
