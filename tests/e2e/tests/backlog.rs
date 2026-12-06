//! F3-05: the hardening backlog is one file per row; the table in the threat
//! model is generated from them by `scripts/backlog.py` (`just backlog`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

fn backlog(at: &Path, args: &[&str]) -> Output {
    Command::new(python())
        .arg(root().join("scripts").join("backlog.py"))
        .args(args)
        .arg("--root")
        .arg(at)
        .output()
        .expect("run scripts/backlog.py")
}

/// A copy of the files the script reads, so a test can edit them.
fn copy_of_repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("docs").join("repo");
    fs::create_dir_all(dir.join("backlog")).unwrap();
    let src = root().join("docs").join("repo");
    fs::copy(src.join("threat-model.md"), dir.join("threat-model.md")).unwrap();
    for e in fs::read_dir(src.join("backlog")).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), dir.join("backlog").join(e.file_name())).unwrap();
    }
    tmp
}

#[test]
fn the_table_in_the_threat_model_matches_the_row_files() {
    let out = backlog(&root(), &["--check"]);
    assert!(
        out.status.success(),
        "run `just backlog`: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_new_row_file_without_a_render_fails_the_check_and_render_fixes_it() {
    let tmp = copy_of_repo();
    fs::write(
        tmp.path().join("docs/repo/backlog/f9-99-r1-01.md"),
        "from: F9-99 r1\nfinding: A new gap\nseverity: P2\nclosed-by:\ndecision:\n",
    )
    .unwrap();
    assert!(!backlog(tmp.path(), &["--check"]).status.success());
    assert!(backlog(tmp.path(), &[]).status.success());
    assert!(backlog(tmp.path(), &["--check"]).status.success());
    let doc = fs::read_to_string(tmp.path().join("docs/repo/threat-model.md")).unwrap();
    assert!(doc.contains("| F9-99 r1 | A new gap |  |"));
}

#[test]
fn a_hand_edited_table_fails_the_check() {
    let tmp = copy_of_repo();
    let path = tmp.path().join("docs/repo/threat-model.md");
    let doc = fs::read_to_string(&path).unwrap();
    fs::write(&path, doc.replacen("| F2-05 r1 |", "| F2-05 r9 |", 1)).unwrap();
    assert!(!backlog(tmp.path(), &["--check"]).status.success());
}

#[test]
fn open_lists_only_rows_with_no_closed_by_and_no_decision() {
    let tmp = copy_of_repo();
    let out = backlog(tmp.path(), &["--open"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("`--top= 5` (space after `=`)"), "{text}");
    assert!(
        !text.contains("`;` is not a command separator"),
        "moved to F3-06: {text}"
    );
    assert!(
        !text.contains("a_65th_session_is_refused"),
        "closed: {text}"
    );
}
