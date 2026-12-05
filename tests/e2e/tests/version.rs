use std::process::Command;

use dream_e2e::{build_info_from_git, dream_bin};

// F2-01 changed the spec: the version carries the build info.
#[test]
fn version_flag_prints_dream_and_the_build_info() {
    let out = Command::new(dream_bin())
        .arg("--version")
        .output()
        .expect("run dream binary (build it first with `cargo build -p dream`)");
    assert!(out.status.success(), "dream --version failed: {out:?}");
    let stdout = String::from_utf8(out.stdout).expect("stdout is utf-8");
    let build = build_info_from_git().expect("git can read the build info");
    assert_eq!(stdout.trim_end(), format!("dream {build}"));
    assert!(
        stdout.starts_with("dream 0.1.0 (") || stdout.trim_end() == "dream 0.1.0",
        "{stdout:?}"
    );
}
