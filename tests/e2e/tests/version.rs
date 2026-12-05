use std::process::Command;

use dream_e2e::dream_bin;

#[test]
fn version_flag_prints_dream_0_1_0() {
    let out = Command::new(dream_bin())
        .arg("--version")
        .output()
        .expect("run dream binary (build it first with `cargo build -p dream`)");
    assert!(out.status.success(), "dream --version failed: {out:?}");
    let stdout = String::from_utf8(out.stdout).expect("stdout is utf-8");
    assert_eq!(stdout.trim_end(), "dream 0.1.0");
}
