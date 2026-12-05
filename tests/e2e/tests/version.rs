use std::path::PathBuf;
use std::process::Command;

fn dream_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("DREAM_BIN") {
        return PathBuf::from(path);
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    root.join("target")
        .join("debug")
        .join(format!("dream{}", std::env::consts::EXE_SUFFIX))
}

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
