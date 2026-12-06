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

fn git(at: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(at)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("run git")
}

fn git_ok(at: &Path, args: &[&str]) {
    let out = git(at, args);
    assert!(
        out.status.success(),
        "git {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Two branches that each add a row, the rows sorting next to each other,
/// conflict in the generated table. `just backlog` repairs the file.
#[test]
fn a_rebase_conflict_in_the_table_is_repaired_by_render() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    let row = |n: &str| {
        fs::write(
            at.join(format!("docs/repo/backlog/f9-99-r1-{n}.md")),
            format!("from: F9-99 r1\nfinding: Gap {n}\nseverity: P2\nclosed-by:\ndecision:\n"),
        )
        .unwrap();
    };
    git_ok(at, &["init", "-q", "-b", "dev"]);
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "base"]);
    git_ok(at, &["checkout", "-q", "-b", "item"]);
    row("02");
    assert!(backlog(at, &[]).status.success());
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "item row"]);
    git_ok(at, &["checkout", "-q", "dev"]);
    row("01");
    assert!(backlog(at, &[]).status.success());
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "dev row"]);
    git_ok(at, &["checkout", "-q", "item"]);

    let rebase = git(at, &["rebase", "dev"]);
    assert!(!rebase.status.success(), "expected a conflict");
    let doc_path = at.join("docs/repo/threat-model.md");
    let doc = fs::read_to_string(&doc_path).unwrap();
    assert!(doc.contains("<<<<<<<"), "the table has conflict markers");
    assert!(!backlog(at, &["--check"]).status.success());

    // Leave the markers in place: `just backlog` must repair them.
    assert!(backlog(at, &[]).status.success());
    let doc = fs::read_to_string(&doc_path).unwrap();
    assert!(!doc.contains("<<<<<<<") && !doc.contains(">>>>>>>"));
    assert!(doc.contains("| F9-99 r1 | Gap 01 |") && doc.contains("| F9-99 r1 | Gap 02 |"));
    assert!(backlog(at, &["--check"]).status.success());

    git_ok(at, &["add", "-A"]);
    let cont = Command::new("git")
        .current_dir(at)
        .env("GIT_EDITOR", "true")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "rebase",
            "--continue",
        ])
        .output()
        .unwrap();
    assert!(
        cont.status.success(),
        "{}",
        String::from_utf8_lossy(&cont.stderr)
    );
    assert!(backlog(at, &["--check"]).status.success());
}

/// Append `suffix` to line `idx` (0-based) of the threat model.
fn edit_prose(at: &Path, idx: usize, suffix: &str) {
    let path = at.join("docs/repo/threat-model.md");
    let doc = fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = doc.lines().map(String::from).collect();
    lines[idx].push_str(suffix);
    fs::write(&path, lines.join("\n") + "\n").unwrap();
}

/// Start a rebase of `item` onto `dev` where each side adds a row (adjacent
/// in the table) and edits one prose line of the threat model. Leaves the
/// repo in the conflicted state.
fn conflicted_rebase(at: &Path, item_line: usize, dev_line: usize) {
    let row = |n: &str| {
        fs::write(
            at.join(format!("docs/repo/backlog/f9-98-r1-{n}.md")),
            format!("from: F9-98 r1\nfinding: Gap {n}\nseverity: P2\nclosed-by:\ndecision:\n"),
        )
        .unwrap();
    };
    assert!(
        !fs::read_to_string(at.join("docs/repo/threat-model.md"))
            .unwrap()
            .is_empty()
    );
    git_ok(at, &["init", "-q", "-b", "dev"]);
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "base"]);
    git_ok(at, &["checkout", "-q", "-b", "item"]);
    row("02");
    edit_prose(at, item_line, " (ITEM PROSE)");
    assert!(backlog(at, &[]).status.success());
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "item"]);
    git_ok(at, &["checkout", "-q", "dev"]);
    row("01");
    edit_prose(at, dev_line, " (DEV PROSE)");
    assert!(backlog(at, &[]).status.success());
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "dev"]);
    git_ok(at, &["checkout", "-q", "item"]);
    let rebase = git(at, &["rebase", "dev"]);
    assert!(!rebase.status.success(), "expected a conflict");
}

/// The documented merge flow: both sides edit prose outside the table (on
/// different lines) and add adjacent rows. Leave the markers, run
/// `just backlog`, `git add`, `git rebase --continue`: both prose edits stay.
#[test]
fn the_documented_merge_flow_keeps_prose_edits_from_both_sides() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    conflicted_rebase(at, 0, 19);
    let doc_path = at.join("docs/repo/threat-model.md");
    assert!(fs::read_to_string(&doc_path).unwrap().contains("<<<<<<<"));

    let out = backlog(at, &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = fs::read_to_string(&doc_path).unwrap();
    assert!(!doc.contains("<<<<<<<") && !doc.contains(">>>>>>>") && !doc.contains("\n=======\n"));
    assert!(doc.contains("(ITEM PROSE)"), "item's prose edit lost");
    assert!(doc.contains("(DEV PROSE)"), "dev's prose edit lost");
    assert!(doc.contains("| F9-98 r1 | Gap 01 |") && doc.contains("| F9-98 r1 | Gap 02 |"));

    git_ok(at, &["add", "docs/repo/threat-model.md"]);
    let cont = Command::new("git")
        .current_dir(at)
        .env("GIT_EDITOR", "true")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "rebase",
            "--continue",
        ])
        .output()
        .unwrap();
    assert!(
        cont.status.success(),
        "{}",
        String::from_utf8_lossy(&cont.stderr)
    );
    let doc = fs::read_to_string(&doc_path).unwrap();
    assert!(doc.contains("(ITEM PROSE)") && doc.contains("(DEV PROSE)"));
    assert!(backlog(at, &["--check"]).status.success());
}

/// Both sides edit the same prose line, so a marker sits outside the table.
/// `just backlog` must refuse and leave the file as it is.
#[test]
fn a_conflict_marker_outside_the_table_makes_render_refuse() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    conflicted_rebase(at, 0, 0);
    let doc_path = at.join("docs/repo/threat-model.md");
    let before = fs::read(&doc_path).unwrap();

    let out = backlog(at, &[]);
    assert!(!out.status.success(), "render must refuse");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("conflict markers outside the generated table"),
        "{err}"
    );
    assert_eq!(fs::read(&doc_path).unwrap(), before, "file must not change");
}

#[test]
fn check_fails_when_the_file_has_any_conflict_marker() {
    let tmp = copy_of_repo();
    let path = tmp.path().join("docs/repo/threat-model.md");
    assert!(backlog(tmp.path(), &["--check"]).status.success());
    let doc = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("<<<<<<< HEAD\n{doc}")).unwrap();
    let out = backlog(tmp.path(), &["--check"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("conflict markers"));
}
