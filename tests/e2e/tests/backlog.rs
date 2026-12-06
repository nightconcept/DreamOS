//! F3-05, F3-09: the hardening backlog is one file per row in
//! `docs/repo/backlog/`. No table is committed: `scripts/backlog.py`
//! (`just backlog`) prints it, and `--check` checks the row files.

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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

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

fn row_path(at: &Path, name: &str) -> PathBuf {
    at.join("docs/repo/backlog").join(name)
}

fn write_row(at: &Path, name: &str, text: &str) {
    fs::write(row_path(at, name), text).unwrap();
}

#[test]
fn the_row_files_in_the_repo_pass_the_check() {
    let out = backlog(&root(), &["--check"]);
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(stdout(&out).starts_with("backlog ok: "), "{}", stdout(&out));
}

#[test]
fn the_threat_model_links_to_the_folder_and_holds_no_table() {
    let doc = fs::read_to_string(root().join("docs/repo/threat-model.md")).unwrap();
    assert!(doc.contains("](backlog/)"), "no link to the folder");
    assert!(
        !doc.contains("backlog:begin"),
        "a generated table is committed"
    );
    assert!(!doc.contains("| From | Finding |"), "a table is committed");
}

#[test]
fn backlog_prints_the_table_from_the_files_and_writes_nothing() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    let doc_before = fs::read(at.join("docs/repo/threat-model.md")).unwrap();
    write_row(
        at,
        "f9-99-r1-01.md",
        "from: F9-99 r1\nfinding: A new gap | with a bar\nseverity: P2\nclosed-by:\ndecision:\n",
    );
    let out = backlog(at, &[]);
    assert!(out.status.success(), "{}", stdout(&out));
    let table = stdout(&out);
    assert!(
        table.starts_with("| From | Finding | Closed by |\n|---|---|---|\n"),
        "{table}"
    );
    assert!(
        table.contains("| F9-99 r1 | A new gap \\| with a bar |  |"),
        "{table}"
    );
    let rows = fs::read_dir(at.join("docs/repo/backlog")).unwrap().count();
    assert_eq!(table.lines().count(), rows + 2, "{table}");
    assert_eq!(
        fs::read(at.join("docs/repo/threat-model.md")).unwrap(),
        doc_before,
        "backlog must not write the threat model"
    );
}

#[test]
fn an_edited_finding_and_a_deleted_file_show_in_the_next_print() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    write_row(
        at,
        "f9-99-r1-01.md",
        "from: F9-99 r1\nfinding: First words\nseverity: P2\nclosed-by:\ndecision:\n",
    );
    write_row(
        at,
        "f9-99-r1-02.md",
        "from: F9-99 r1\nfinding: To be deleted\nseverity: P2\nclosed-by:\ndecision:\n",
    );
    write_row(
        at,
        "f9-99-r1-01.md",
        "from: F9-99 r1\nfinding: Edited words\nseverity: P2\nclosed-by: F9-99 · a_test\ndecision:\n",
    );
    fs::remove_file(row_path(at, "f9-99-r1-02.md")).unwrap();
    assert!(backlog(at, &["--check"]).status.success());
    let table = stdout(&backlog(at, &[]));
    assert!(
        table.contains("| F9-99 r1 | Edited words | F9-99 · a_test |"),
        "{table}"
    );
    assert!(!table.contains("First words"), "{table}");
    assert!(!table.contains("To be deleted"), "{table}");
}

#[test]
fn check_fails_on_a_malformed_row_file_and_names_it() {
    let cases = [
        (
            "from: F9-99 r1\nfinding: Gap\nseverity: P2\nowner: me\n",
            "bad line",
        ),
        ("from: F9-99 r1\nseverity: P2\n", "missing `finding`"),
        ("finding: Gap\nseverity: P2\n", "missing `from`"),
        ("from: F9-99 r1\nfinding: Gap\nseverity: high\n", "severity"),
        (
            "<<<<<<< HEAD\nfrom: F9-99 r1\n=======\nfrom: F9-99 r2\n>>>>>>> item\nfinding: Gap\nseverity: P2\n",
            "conflict markers",
        ),
    ];
    for (text, want) in cases {
        let tmp = copy_of_repo();
        write_row(tmp.path(), "f9-99-r1-01.md", text);
        let out = backlog(tmp.path(), &["--check"]);
        assert!(!out.status.success(), "{text:?} passed the check");
        let said = stdout(&out);
        assert!(
            said.contains("f9-99-r1-01.md") && said.contains(want),
            "{text:?}: {said}"
        );
    }
}

#[test]
fn open_lists_only_rows_with_no_closed_by_and_no_decision() {
    let tmp = copy_of_repo();
    let out = backlog(tmp.path(), &["--open"]);
    let text = stdout(&out);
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
        .env("GIT_EDITOR", "true")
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

#[test]
fn two_branches_that_add_adjacent_rows_rebase_with_no_conflict() {
    let tmp = copy_of_repo();
    let at = tmp.path();
    let row = |n: &str| {
        write_row(
            at,
            &format!("f9-99-r1-{n}.md"),
            &format!("from: F9-99 r1\nfinding: Gap {n}\nseverity: P2\nclosed-by:\ndecision:\n"),
        );
    };
    git_ok(at, &["init", "-q", "-b", "dev"]);
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "base"]);
    git_ok(at, &["checkout", "-q", "-b", "item"]);
    row("02");
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "item row"]);
    git_ok(at, &["checkout", "-q", "dev"]);
    row("01");
    git_ok(at, &["add", "-A"]);
    git_ok(at, &["commit", "-q", "-m", "dev row"]);
    git_ok(at, &["checkout", "-q", "item"]);
    git_ok(at, &["rebase", "dev"]);
    assert!(backlog(at, &["--check"]).status.success());
    let table = stdout(&backlog(at, &[]));
    assert!(
        table.contains("| F9-99 r1 | Gap 01 |") && table.contains("| F9-99 r1 | Gap 02 |"),
        "{table}"
    );
}
