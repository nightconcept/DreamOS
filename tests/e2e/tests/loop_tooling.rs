//! F3-10: the loop tooling on a scratch repo. `.claude/skills/orchestrate/scripts/loop.py`,
//! `scripts/ready.py` (`just ready`) and the loop lock run for real against a
//! scratch git repo with a bare `origin`. `just`, `cargo`, `mise`, `gh`,
//! `rustup`, `docker` and `node` are fakes on PATH that log each call and
//! answer from rules the test writes, so the tests run offline and fast.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn python() -> String {
    for name in ["python3", "python", "py"] {
        if let Ok(out) = Command::new(name)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            && out.status.success()
        {
            return String::from_utf8_lossy(&out.stdout).trim().to_owned();
        }
    }
    panic!("no python on PATH (scripts are Python 3 stdlib only)");
}

const FAKE: &str = r#"import json, os, shutil, subprocess, sys
tool, args = sys.argv[1], sys.argv[2:]
line = " ".join([tool, *args])
image = os.environ.get("DREAM_IMAGE")
with open(os.environ["FAKE_LOG"], "a", encoding="utf-8") as f:
    f.write(line + (f" [DREAM_IMAGE={image}]" if image else "") + "\n")
if tool == "mise" and args[:2] == ["exec", "--"]:
    sys.exit(subprocess.call([shutil.which(args[2]), *args[3:]]))
cfg = os.environ["FAKE_CONFIG"]
rules = json.load(open(cfg, encoding="utf-8")) if os.path.exists(cfg) else []
state = json.load(open(cfg + ".state")) if os.path.exists(cfg + ".state") else {}
for i, rule in enumerate(rules):
    if line.startswith(rule["match"]):
        used = state.get(str(i), 0)
        if "times" in rule and used >= rule["times"]:
            continue
        state[str(i)] = used + 1
        json.dump(state, open(cfg + ".state", "w"))
        if "wait_for" in rule:
            import time
            start = time.time()
            while not os.path.exists(rule["wait_for"]) and time.time() - start < 60:
                time.sleep(0.05)
        sys.stdout.write(rule.get("out", ""))
        sys.exit(rule.get("exit", 0))
"#;

const TOOLS: [&str; 7] = ["just", "cargo", "mise", "gh", "rustup", "docker", "node"];

const ROADMAP: &str = "# ROADMAP

## F9 · Scratch

### F9-01 · First item
- status: done
- deps: none
- model: sonnet
- done when:
  - It works.

### F9-02 · Second item
- status: todo
- deps: F9-01
- model: sonnet
- done when:
  - `two` prints 2.
  - Its words stay verbatim.

### F9-03 · Third item
- status: todo
- deps: F9-02
- model: opus
- done when:
  - Waits on F9-02.
";

const ITEM: &str = "F9-02";
const LOOP: &str = ".claude/skills/orchestrate/scripts/loop.py";
const BRANCH: &str = "item/F9-02";

struct Scratch {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    origin: PathBuf,
    bin: PathBuf,
    log: PathBuf,
    config: PathBuf,
    hooks: PathBuf,
    python: String,
}

impl Scratch {
    fn new() -> Scratch {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let s = Scratch {
            repo: base.join("repo"),
            origin: base.join("origin.git"),
            bin: base.join("bin"),
            log: base.join("calls.log"),
            config: base.join("fake.json"),
            hooks: base.join("no-hooks"),
            python: python(),
            _tmp: tmp,
        };
        s.write_fakes();
        let r = &s.repo;
        let write = |rel: &str, text: &str| {
            let path = r.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("AGENTS.md", "# Scratch\n\nThe dev branch is `dev/0.1.0`.\n");
        write("docs/ROADMAP.md", ROADMAP);
        write(
            "docs/repo/threat-model.md",
            "# Threat model\n\nThe rows are in [`backlog/`](backlog/).\n",
        );
        write(
            "docs/repo/backlog/f9-01-r1-01.md",
            "from: F9-01 r1\nfinding: apps.rs `flaky_one` flaked under load\nseverity: P2\nclosed-by:\ndecision:\n",
        );
        write(
            ".claude/loop/runs.md",
            "# Loop runs\n\n`time | item | role | model | branch | result`\n\n- 2026-01-01 00:00 | F9-01 | reviewer | opus | item/F9-01 | PASS r1, merged\n",
        );
        write(
            ".claude/loop/decisions.tsv",
            "time\titem\tdecision\treason\tevidence\n",
        );
        write(
            ".claude/loop/escalations.md",
            "# Escalations\n\nTo answer, change `[ ]` to `[x]`.\n\n## 2026-01-01 · F9-09\n- Q1: a question for Danny\n\n## 2026-01-01 · F9-08\n- [x] answered: yes\n",
        );
        write(".claude/loop/reviews/.gitkeep", "");
        write("mise.toml", "[tools]\n");
        write("src.txt", "one\n");
        write(
            ".gitignore",
            "target/\n__pycache__/\n.claude/worktrees/\n.claude/loop/heavy.lock*\n.claude/loop/merge-in-progress.*\n",
        );
        for t in ["implementer", "reviewer", "fixer"] {
            let src = root()
                .join(".claude/loop/templates")
                .join(format!("{t}.md"));
            write(
                &format!(".claude/loop/templates/{t}.md"),
                &fs::read_to_string(src).unwrap(),
            );
        }
        write(
            ".claude/skills/orchestrate/scripts/loop.py",
            &fs::read_to_string(root().join(".claude/skills/orchestrate/scripts/loop.py")).unwrap(),
        );
        for f in ["looplib.py", "ready.py", "backlog.py"] {
            write(
                &format!("scripts/{f}"),
                &fs::read_to_string(root().join("scripts").join(f)).unwrap(),
            );
        }
        s.git_ok(r, &["init", "-q", "-b", "dev/0.1.0"]);
        s.git_ok(r, &["add", "-A"]);
        s.git_ok(r, &["commit", "-q", "-m", "base"]);
        s.git_ok(&base, &["init", "-q", "--bare", "origin.git"]);
        s.git_ok(r, &["remote", "add", "origin", s.origin.to_str().unwrap()]);
        s.git_ok(r, &["push", "-q", "origin", "dev/0.1.0"]);
        s.fake(json!([]));
        s
    }

    fn write_fakes(&self) {
        fs::create_dir_all(&self.bin).unwrap();
        fs::create_dir_all(&self.hooks).unwrap();
        fs::write(self.bin.join("fake.py"), FAKE).unwrap();
        for tool in TOOLS {
            if cfg!(windows) {
                fs::write(
                    self.bin.join(format!("{tool}.cmd")),
                    format!("@\"{}\" \"%~dp0fake.py\" {tool} %*\r\n", self.python),
                )
                .unwrap();
            } else {
                let path = self.bin.join(tool);
                fs::write(
                    &path,
                    format!(
                        "#!/bin/sh\nexec \"{}\" \"$(dirname \"$0\")/fake.py\" {tool} \"$@\"\n",
                        self.python
                    ),
                )
                .unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
        }
    }

    fn cmd(&self, program: &str, cwd: &Path) -> Command {
        let mut path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        path.insert(0, self.bin.clone());
        let mut c = Command::new(program);
        c.current_dir(cwd)
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("FAKE_LOG", &self.log)
            .env("FAKE_CONFIG", &self.config)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_CONFIG_COUNT", "3")
            .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
            .env("GIT_CONFIG_VALUE_0", "false")
            .env("GIT_CONFIG_KEY_1", "core.hooksPath")
            .env("GIT_CONFIG_VALUE_1", &self.hooks)
            .env("GIT_CONFIG_KEY_2", "core.autocrlf")
            .env("GIT_CONFIG_VALUE_2", "false")
            .env_remove("DREAM_LOOP_LOCK_HELD")
            .env_remove("DREAM_LOOP_LOCK_WAIT")
            .env_remove("DREAM_IMAGE")
            .stdin(Stdio::null());
        c
    }

    fn ok(&self, out: &Output) {
        assert!(out.status.success(), "{}", text(out));
    }

    fn git(&self, at: &Path, args: &[&str]) -> Output {
        self.cmd("git", at).args(args).output().unwrap()
    }

    fn git_ok(&self, at: &Path, args: &[&str]) -> String {
        let out = self.git(at, args);
        assert!(out.status.success(), "git {args:?}: {}", text(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn loop_(&self, args: &[&str]) -> Output {
        self.cmd(&self.python, &self.repo)
            .arg(LOOP)
            .args(args)
            .output()
            .unwrap()
    }

    fn ready(&self) -> Output {
        self.cmd(&self.python, &self.wt())
            .arg("scripts/ready.py")
            .output()
            .unwrap()
    }

    fn wt(&self) -> PathBuf {
        self.repo.join(".claude").join("worktrees").join(ITEM)
    }

    fn fake(&self, rules: Value) {
        fs::write(&self.config, rules.to_string()).unwrap();
        let _ = fs::remove_file(self.config.with_extension("json.state"));
    }

    fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn count(&self, prefix: &str) -> usize {
        self.calls()
            .lines()
            .filter(|l| l.starts_with(prefix))
            .count()
    }

    fn file(&self, rel: &str) -> String {
        fs::read_to_string(self.repo.join(rel)).unwrap()
    }

    fn backlog_table(&self) -> String {
        let out = self
            .cmd(&self.python, &self.repo)
            .args(["scripts/backlog.py"])
            .output()
            .unwrap();
        self.ok(&out);
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn status_of(&self, item: &str) -> String {
        let doc = self.file("docs/ROADMAP.md");
        let at = doc.find(&format!("### {item} ")).unwrap();
        let line = doc[at..]
            .lines()
            .find(|l| l.starts_with("- status:"))
            .unwrap();
        line["- status:".len()..].trim().to_owned()
    }

    fn commit(&self, at: &Path, rel: &str, body: &str, msg: &str) -> String {
        let path = at.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        self.git_ok(at, &["add", "-A"]);
        self.git_ok(at, &["commit", "-q", "-m", msg]);
        self.git_ok(at, &["rev-parse", "HEAD"])
    }

    fn sha(&self, rev: &str) -> String {
        self.git_ok(&self.repo, &["rev-parse", rev])
    }

    fn implemented(&self) -> String {
        self.ok(&self.loop_(&["start", ITEM, "implementer"]));
        self.commit(&self.wt(), "two.txt", "2\n", "feat: two")
    }

    fn review(&self, round: u32, verdict: &str, fix_class: &str, subject: &str, p2: &str) {
        fs::write(
            self.repo.join(format!(".claude/loop/reviews/{ITEM}-r{round}.md")),
            format!(
                "verdict: {verdict}\nfix_class: {fix_class}\nitem: {ITEM}  round: {round}  subject: {BRANCH}@{}\n\n## Findings\nNone.\n\n## P2 for the hardening backlog\n{p2}\n## UX notes\nNone.\n",
                &subject[..7]
            ),
        )
        .unwrap();
    }

    /// The item implemented, in review, with a PASS review of its head.
    fn passed(&self, p2: &str) -> String {
        let head = self.implemented();
        self.ok(&self.loop_(&["start", ITEM, "reviewer"]));
        self.review(1, "PASS", "none", &head, p2);
        head
    }

    fn ci(&self, sha: &str, status: &str, conclusion: &str) -> Value {
        json!({"match": "gh run list", "out": json!([{
            "headSha": sha, "status": status, "conclusion": conclusion,
            "url": "https://ci.example/run/1"
        }]).to_string()})
    }

    /// True when the dev branch holds `rel` (the item's file shows it is merged).
    fn on_dev(&self, rel: &str) -> bool {
        self.git(&self.repo, &["cat-file", "-e", &format!("dev/0.1.0:{rel}")])
            .status
            .success()
    }

    fn subjects(&self, n: usize) -> Vec<String> {
        self.git_ok(
            &self.repo,
            &["log", "--format=%s", &format!("-{n}"), "dev/0.1.0"],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    fn journal(&self) -> PathBuf {
        self.repo.join(".claude/loop/merge-in-progress.json")
    }

    fn runs_rows(&self) -> Vec<String> {
        self.file(".claude/loop/runs.md")
            .lines()
            .filter(|l| l.starts_with("- "))
            .map(str::to_owned)
            .collect()
    }
}

fn text(out: &Output) -> String {
    format!(
        "status {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

fn last_line(out: &Output) -> String {
    stdout(out)
        .trim_end()
        .lines()
        .last()
        .unwrap_or("")
        .to_owned()
}

#[test]
fn start_implementer_cuts_the_worktree_sets_the_status_logs_the_machine_time_and_prints_the_prompt()
{
    let s = Scratch::new();
    let out = s.loop_(&["start", ITEM, "implementer"]);
    s.ok(&out);
    let printed = stdout(&out);
    let date = s.git_ok(
        &s.repo,
        &["log", "-1", "--format=%cd", "--date=format-local:%Y-%m-%d"],
    );

    assert!(printed.contains("model: sonnet"), "{printed}");
    let entry = &ROADMAP[ROADMAP.find("### F9-02").unwrap()..ROADMAP.find("### F9-03").unwrap()];
    let entry = entry.replace("- status: todo", "- status: implementing");
    assert!(
        printed.contains(entry.trim_end()),
        "entry not verbatim: {printed}"
    );
    let agent = Path::new(".claude")
        .join("worktrees")
        .join(ITEM)
        .join(".claude")
        .join("agents")
        .join("implementer.md");
    assert!(printed.contains(&agent.display().to_string()), "{printed}");
    assert!(
        printed.contains("branch item/F9-02, cut from dev/0.1.0"),
        "{printed}"
    );
    assert!(
        printed.len() < 1200,
        "prompt is short: {} bytes",
        printed.len()
    );

    assert_eq!(
        s.git_ok(&s.wt(), &["rev-parse", "--abbrev-ref", "HEAD"]),
        BRANCH
    );
    assert!(s.calls().contains("mise trust"), "{}", s.calls());
    assert!(s.calls().contains("mise.toml"), "{}", s.calls());
    assert_eq!(s.status_of(ITEM), "implementing");
    let rows = s.runs_rows();
    let row = rows.last().unwrap();
    assert!(row.starts_with(&format!("- {date} ")), "{row} vs {date}");
    assert!(
        row.ends_with(" | F9-02 | implementer | sonnet | item/F9-02 | started"),
        "{row}"
    );
    let time = &row[13..18];
    assert!(
        time.as_bytes()[2] == b':' && time.replace(':', "").chars().all(|c| c.is_ascii_digit()),
        "{row}"
    );

    let again = s.loop_(&["start", ITEM, "implementer"]);
    s.ok(&again);
    assert_eq!(s.runs_rows().len(), rows.len(), "a re-run adds no row");
    assert!(stdout(&again).contains("`two` prints 2."));
}

#[test]
fn start_refuses_with_a_reason_when_the_state_is_wrong() {
    let s = Scratch::new();
    let out = s.loop_(&["start", "F9-03", "implementer"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("deps that are not done: F9-02"),
        "{}",
        text(&out)
    );

    let out = s.loop_(&["start", "F9-99", "implementer"]);
    assert!(
        stderr(&out).contains("F9-99 is not an item"),
        "{}",
        text(&out)
    );

    let out = s.loop_(&["start", ITEM, "reviewer"]);
    assert!(
        stderr(&out).contains("start an implementer first"),
        "{}",
        text(&out)
    );

    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    let out = s.loop_(&["start", ITEM, "reviewer"]);
    assert!(stderr(&out).contains("nothing to review"), "{}", text(&out));

    let out = s.loop_(&["start", ITEM, "fixer"]);
    assert!(
        stderr(&out).contains("needs CHANGES_REQUESTED"),
        "{}",
        text(&out)
    );

    let out = s.loop_(&["start", "F9-01", "implementer"]);
    assert!(stderr(&out).contains("F9-01 is `done`"), "{}", text(&out));
    assert_eq!(s.count("gh"), 0);
}

#[test]
fn start_reviewer_pushes_the_branch_and_starts_ci_once_per_commit() {
    let s = Scratch::new();
    let head = s.implemented();
    let out = s.loop_(&["start", ITEM, "reviewer"]);
    s.ok(&out);
    let printed = stdout(&out);
    assert!(printed.contains("model: opus"), "{printed}");
    assert!(printed.contains(&format!("{ITEM}-r1.md")), "{printed}");
    assert!(printed.contains("Round: 1"), "{printed}");
    assert_eq!(s.status_of(ITEM), "reviewing");
    assert_eq!(
        s.git_ok(&s.origin, &["rev-parse", "refs/heads/item/F9-02"]),
        head
    );
    assert_eq!(s.count("gh workflow run ci.yml --ref item/F9-02"), 1);
    let rows = s.runs_rows();
    assert!(
        rows.last()
            .unwrap()
            .contains("| reviewer | opus | item/F9-02 | started r1; pushed")
    );

    s.fake(json!([s.ci(&head, "in_progress", "")]));
    let again = s.loop_(&["start", ITEM, "reviewer"]);
    s.ok(&again);
    assert!(
        stdout(&again).contains("CI already in_progress"),
        "{}",
        text(&again)
    );
    assert_eq!(s.count("gh workflow run"), 1, "no second CI run");
    assert_eq!(s.runs_rows().len(), rows.len(), "a re-run adds no row");
}

#[test]
fn start_fixer_takes_its_model_and_review_from_the_latest_review() {
    let s = Scratch::new();
    let head = s.implemented();
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    s.review(1, "CHANGES_REQUESTED", "mechanical", &head, "None.\n");
    let out = s.loop_(&["start", ITEM, "fixer"]);
    s.ok(&out);
    assert!(stdout(&out).contains("model: sonnet"), "{}", text(&out));
    assert!(
        stdout(&out).contains(&format!("{ITEM}-r1.md")),
        "{}",
        text(&out)
    );
    assert_eq!(s.status_of(ITEM), "fixing");

    s.review(1, "CHANGES_REQUESTED", "redesign", &head, "None.\n");
    let out = s.loop_(&["start", ITEM, "fixer", "--note", "the answer is 42"]);
    assert!(stdout(&out).contains("model: opus"), "{}", text(&out));
    assert!(stdout(&out).contains("the answer is 42"), "{}", text(&out));
}

#[test]
fn merge_refuses_without_a_pass_review() {
    let s = Scratch::new();
    let head = s.implemented();
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(
        stderr(&out).contains("`missing`, not PASS"),
        "{}",
        text(&out)
    );
    s.review(1, "CHANGES_REQUESTED", "mechanical", &head, "None.\n");
    let out = s.loop_(&["merge", ITEM]);
    assert!(
        stderr(&out).contains("`CHANGES_REQUESTED`, not PASS"),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0);
}

#[test]
fn merge_refuses_until_ci_is_green_on_the_exact_commit() {
    let s = Scratch::new();
    let head = s.passed("None.\n");

    s.fake(json!([s.ci(
        "0000000000000000000000000000000000000000",
        "completed",
        "success"
    )]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(&format!("no CI run on {}", &s.sha(BRANCH)[..7])),
        "{}",
        text(&out)
    );
    assert_eq!(
        s.count("gh workflow run ci.yml --ref item/F9-02"),
        2,
        "merge starts CI"
    );

    s.fake(json!([s.ci(&head, "in_progress", "")]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(stderr(&out).contains("CI is in_progress"), "{}", text(&out));

    s.fake(json!([s.ci(&head, "completed", "failure")]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(stderr(&out).contains("CI failure"), "{}", text(&out));

    assert!(!s.on_dev("two.txt"), "the item is not on dev");
    assert_eq!(s.count("just test"), 0);
    assert_eq!(s.status_of(ITEM), "reviewing");
}

#[test]
fn merge_fast_forwards_runs_the_suite_files_the_p2s_and_cleans_up() {
    let s = Scratch::new();
    let head = s.passed("- The `| pipe` case is untested\n  across two lines.\n- A second gap.\n");
    s.fake(json!([s.ci(&head, "completed", "success")]));
    let out = s.loop_(&["merge", ITEM]);
    s.ok(&out);

    assert_eq!(
        s.subjects(3),
        [
            "chore(loop): merge F9-02",
            "feat: two",
            "chore(loop): loop state before merging F9-02"
        ],
        "the loop state is committed before and after the item"
    );
    assert_eq!(
        s.count("gh workflow run"),
        1,
        "the state commit needs no new CI run"
    );
    assert_eq!(s.count("just test-full"), 1);
    assert_eq!(
        fs::read_to_string(s.repo.join("docs/repo/backlog/f9-02-r1-01.md")).unwrap(),
        "from: F9-02 r1\nfinding: The `| pipe` case is untested across two lines.\nseverity: P2\nclosed-by:\ndecision:\n"
    );
    assert!(
        s.file("docs/repo/backlog/f9-02-r1-02.md")
            .contains("finding: A second gap.")
    );
    assert_eq!(
        s.file("docs/repo/threat-model.md"),
        "# Threat model\n\nThe rows are in [`backlog/`](backlog/).\n",
        "no table is written into the threat model"
    );
    assert!(
        s.backlog_table()
            .contains("| F9-02 r1 | A second gap. |  |")
    );
    assert_eq!(s.status_of(ITEM), "done");
    assert!(s.runs_rows().last().unwrap().contains("PASS r1, merged"));
    assert!(!s.wt().exists(), "worktree removed");
    assert!(
        !s.git(&s.repo, &["rev-parse", "--verify", "refs/heads/item/F9-02"])
            .status
            .success()
    );
    assert_eq!(
        s.git_ok(&s.repo, &["status", "--porcelain"]),
        "",
        "state committed"
    );
    let logs: Vec<_> = fs::read_dir(s.repo.join("target").join("loop"))
        .unwrap()
        .collect();
    assert_eq!(logs.len(), 1);

    let again = s.loop_(&["merge", ITEM]);
    s.ok(&again);
    assert!(
        stdout(&again).contains("already merged"),
        "{}",
        text(&again)
    );
    assert_eq!(s.count("just test"), 1);
}

#[test]
fn merge_takes_adjacent_backlog_rows_without_a_conflict_and_refuses_a_code_conflict() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    let row = |at: &Path, n: &str| {
        fs::write(
            at.join(format!("docs/repo/backlog/f9-01-r1-{n}.md")),
            format!("from: F9-01 r1\nfinding: Gap {n}\nseverity: P2\nclosed-by:\ndecision:\n"),
        )
        .unwrap();
    };
    row(&s.wt(), "03");
    let reviewed = s.commit(&s.wt(), "two.txt", "2\n", "feat: two");
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    s.review(1, "PASS", "none", &reviewed, "None.\n");
    row(&s.repo, "02");
    s.git_ok(&s.repo, &["add", "-A"]);
    s.git_ok(&s.repo, &["commit", "-q", "-m", "dev row"]);

    let out = s.loop_(&["merge", ITEM]);
    assert!(stderr(&out).contains("no CI run on"), "{}", text(&out));
    let head = s.sha(BRANCH);
    assert_ne!(head, reviewed, "rebased");
    s.fake(json!([s.ci(&head, "completed", "success")]));
    s.ok(&s.loop_(&["merge", ITEM]));
    let table = s.backlog_table();
    assert!(
        table.contains("| F9-01 r1 | Gap 02 |  |") && table.contains("| F9-01 r1 | Gap 03 |  |"),
        "{table}"
    );

    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    let reviewed = s.commit(&s.wt(), "src.txt", "item\n", "feat: item");
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    s.review(1, "PASS", "none", &reviewed, "None.\n");
    let dev = s.commit(&s.repo, "src.txt", "dev\n", "feat: dev");
    let out = s.loop_(&["merge", ITEM]);
    assert!(
        stderr(&out).contains("conflicts in: src.txt; start an opus fixer"),
        "{}",
        text(&out)
    );
    assert_eq!(s.sha(BRANCH), reviewed, "rebase aborted");
    assert_eq!(s.git_ok(&s.wt(), &["status", "--porcelain"]), "");
    assert_eq!(s.sha("dev/0.1.0"), dev);
}

#[test]
fn a_red_post_merge_suite_resets_dev_and_keeps_the_log() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([
        s.ci(&head, "completed", "success"),
        {"match": "just test", "exit": 1, "out": "        FAIL [   0.120s] dream-e2e::files a_real_failure\n"}
    ]));
    let before = s.sha("dev/0.1.0");
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("`just test-full` is red after the merge"),
        "{}",
        text(&out)
    );
    assert_eq!(
        s.subjects(1),
        ["chore(loop): loop state before merging F9-02"],
        "dev is reset to the commit before the item"
    );
    assert_eq!(s.sha("dev/0.1.0~1"), before);
    assert!(!s.on_dev("two.txt"), "the item is not on dev");
    assert!(!s.journal().exists(), "the journal is cleared");
    assert_eq!(s.status_of(ITEM), "fixing");
    let log = err
        .trim_end()
        .rsplit("The log is kept: ")
        .next()
        .unwrap()
        .trim();
    assert!(
        fs::read_to_string(log).unwrap().contains("a_real_failure"),
        "log at {log}"
    );
    assert!(
        s.runs_rows()
            .last()
            .unwrap()
            .contains("is red after the merge")
    );
    assert_eq!(s.count("cargo test"), 0, "no flaky row: no reruns");
    let fixer = s.loop_(&["start", ITEM, "fixer", "--note", log]);
    s.ok(&fixer);
}

#[test]
fn a_failure_with_an_open_flaky_row_is_kept_after_three_green_reruns() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([
        s.ci(&head, "completed", "success"),
        {"match": "just test", "exit": 1, "times": 1, "out": "        FAIL [   2.000s] dream-e2e::apps flaky_one\n"}
    ]));
    let out = s.loop_(&["merge", ITEM]);
    s.ok(&out);
    assert_eq!(
        s.count("cargo test -p dream-e2e --locked --test apps -- --exact flaky_one"),
        3
    );
    assert_eq!(s.count("just test-full"), 1);
    assert!(s.on_dev("two.txt"));
    let decisions = s.file(".claude/loop/decisions.tsv");
    assert!(
        decisions
            .contains("flaky_one has the open flaky row f9-01-r1-01.md and passed 3 reruns alone"),
        "{decisions}"
    );
    assert_eq!(s.status_of(ITEM), "done");
}

#[test]
fn ready_rebases_runs_every_step_through_mise_and_repeats_the_added_tests() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    s.commit(
        &s.wt(),
        "tests/e2e/tests/demo.rs",
        "#[test]\nfn new_one() {}\n\nfn helper() {}\n\n#[test]\n#[cfg(unix)]\nfn new_two() {}\n",
        "test: demo",
    );
    s.commit(
        &s.wt(),
        "tests/browser/demo.spec.mjs",
        "test('shows the demo', async () => {});\n",
        "test: page",
    );
    s.commit(
        &s.wt(),
        "docker/Dockerfile",
        "FROM scratch\n",
        "build: image",
    );
    let dev = s.commit(&s.repo, "other.txt", "x\n", "chore: dev moves");
    s.fake(json!([
        {"match": "rustup target list", "out": "aarch64-apple-darwin\nx86_64-pc-windows-msvc\n"},
        {"match": "cargo test", "out": "running 2 tests\n"}
    ]));

    let out = s.ready();
    s.ok(&out);
    assert!(
        last_line(&out).starts_with("READY: every check passed on "),
        "{}",
        text(&out)
    );
    assert!(last_line(&out).contains("rebased onto dev/0.1.0 (moved)"));
    assert!(
        s.git(&s.wt(), &["merge-base", "--is-ancestor", &dev, "HEAD"])
            .status
            .success(),
        "rebased onto dev"
    );
    for call in [
        "mise exec -- just check",
        "mise exec -- just lint",
        "mise exec -- cargo fmt --all --check",
        "mise exec -- just test",
        "mise exec -- just wasm-check",
        "mise exec -- docker info",
    ] {
        assert_eq!(s.count(call), 1, "{call}: {}", s.calls());
    }
    let sha = s.git_ok(&s.wt(), &["rev-parse", "--short=7", "HEAD"]);
    let tag = format!("dream:ready-item-f9-02-{sha}");
    assert_eq!(s.count(&format!("just docker {tag}")), 1, "{}", s.calls());
    assert_eq!(
        s.count(&format!("just docker-test [DREAM_IMAGE={tag}]")),
        1,
        "{}",
        s.calls()
    );
    assert_eq!(s.count(&format!("docker rmi {tag}")), 1, "{}", s.calls());
    if cfg!(windows) {
        assert!(stdout(&out).contains("this is Windows"));
    } else {
        assert_eq!(
            s.count(
                "cargo check --workspace --all-targets --locked --target x86_64-pc-windows-msvc"
            ),
            1
        );
    }
    assert_eq!(
        s.count("cargo test -p dream-e2e --locked --test demo -- --exact new_one new_two"),
        5
    );
    assert_eq!(
        s.count("node node_modules/@playwright/test/cli.js test demo.spec.mjs -g shows the demo --repeat-each 5"),
        1,
        "{}",
        s.calls()
    );
}

#[test]
fn ready_names_the_failed_steps_in_its_last_line() {
    let s = Scratch::new();
    s.implemented();
    s.fake(json!([{"match": "just lint", "out": "warning: unused variable: `x`\n"}]));
    let out = s.ready();
    assert!(!out.status.success());
    assert!(
        last_line(&out).starts_with("NOT READY: failed: lint (lint or format only); on "),
        "{}",
        text(&out)
    );
    assert!(stdout(&out).contains("repeat     skipped  (the branch added no tests)"));
    assert!(stdout(&out).contains("container  skipped  (no Docker or container files changed)"));

    s.fake(json!([
        {"match": "just test", "exit": 1},
        {"match": "cargo fmt", "exit": 1}
    ]));
    let out = s.ready();
    assert!(!out.status.success());
    assert!(
        last_line(&out).starts_with("NOT READY: failed: fmt, test;"),
        "{}",
        text(&out)
    );

    s.fake(json!([{"match": "just check", "exit": 1}]));
    let out = s.ready();
    assert!(
        last_line(&out).starts_with("NOT READY: failed: check;"),
        "{}",
        text(&out)
    );
    assert!(stdout(&out).contains("test       skipped  (check failed)"));
    assert_eq!(s.count("just test"), 2, "check failed: no third test run");
}

#[test]
fn ready_stops_with_a_clear_message_on_a_rebase_conflict() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    let item = s.commit(&s.wt(), "src.txt", "item\n", "feat: item");
    s.commit(&s.repo, "src.txt", "dev\n", "feat: dev");
    let out = s.ready();
    assert!(!out.status.success());
    assert_eq!(
        last_line(&out),
        "NOT READY: rebase onto dev/0.1.0 conflicts in: src.txt; resolve it, or ask for a fixer"
    );
    assert_eq!(
        s.git_ok(&s.wt(), &["rev-parse", "HEAD"]),
        item,
        "rebase aborted"
    );
    assert_eq!(s.git_ok(&s.wt(), &["status", "--porcelain"]), "");
    assert_eq!(s.count("mise exec -- just check"), 0);
}

struct Holder(Child);

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_loop_lock_makes_ready_and_merge_wait_for_its_holder() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    let mut child = s
        .cmd(&s.python, &s.repo)
        .args([
            "scripts/looplib.py",
            "lock",
            "--",
            &s.python,
            "-c",
            "import sys; sys.stdin.read()",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.starts_with("loop lock taken: "), "{first}");
    assert!(first.trim_end().ends_with("heavy.lock"), "{first}");
    let mut holder = Holder(child);

    let out = s
        .cmd(&s.python, &s.wt())
        .arg("scripts/ready.py")
        .env("DREAM_LOOP_LOCK_WAIT", "0")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        last_line(&out).contains("heavy.lock is held by pid"),
        "{}",
        text(&out)
    );
    assert!(
        last_line(&out).contains("looplib.py") || last_line(&out).contains("sys.stdin.read()"),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("mise exec -- just test"), 0);

    let status = s.loop_(&["status"]);
    assert!(
        stdout(&status).contains("loop lock: held by pid"),
        "{}",
        text(&status)
    );

    s.fake(json!([s.ci(&head, "completed", "success")]));
    let out = s
        .cmd(&s.python, &s.repo)
        .args([LOOP, "merge", ITEM])
        .env("DREAM_LOOP_LOCK_WAIT", "0")
        .output()
        .unwrap();
    assert!(
        stderr(&out).contains("heavy.lock is held by pid"),
        "{}",
        text(&out)
    );
    assert!(!s.on_dev("two.txt"), "the item is not on dev");
    assert!(!s.journal().exists());
    assert_eq!(s.count("mise exec -- just test"), 0);

    drop(holder.0.stdin.take());
    holder.0.wait().unwrap();
    s.ok(&s.loop_(&["merge", ITEM]));
    assert_eq!(s.count("mise exec -- just test"), 1);
}

#[test]
fn status_lists_in_flight_items_ci_escalations_the_lock_and_the_last_runs() {
    let s = Scratch::new();
    let head = s.implemented();
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    s.fake(json!([s.ci(&head, "completed", "success")]));
    let out = s.loop_(&["status"]);
    s.ok(&out);
    let printed = stdout(&out);
    assert!(printed.contains(&format!("  F9-02    reviewing    reviews 0  item/F9-02 @ {}  CI success https://ci.example/run/1", &head[..7])), "{printed}");
    assert!(printed.contains("open escalations: 1"), "{printed}");
    assert!(printed.contains("loop lock: free"), "{printed}");
    assert!(
        printed.contains("| F9-02 | reviewer | opus | item/F9-02 | started r1;"),
        "{printed}"
    );
    assert!(
        printed.contains("| F9-01 | reviewer | opus | item/F9-01 | PASS r1, merged"),
        "{printed}"
    );
}

#[test]
fn log_appends_a_result_row_with_the_machine_time_once() {
    let s = Scratch::new();
    let date = s.git_ok(
        &s.repo,
        &["log", "-1", "--format=%cd", "--date=format-local:%Y-%m-%d"],
    );
    let out = s.loop_(&["log", ITEM, "implementer", "sonnet", "done abc1234"]);
    s.ok(&out);
    let rows = s.runs_rows();
    let row = rows.last().unwrap();
    assert!(row.starts_with(&format!("- {date} ")), "{row}");
    assert!(
        row.ends_with(" | F9-02 | implementer | sonnet | item/F9-02 | done abc1234"),
        "{row}"
    );
    s.ok(&s.loop_(&["log", ITEM, "implementer", "sonnet", "done abc1234"]));
    assert_eq!(s.runs_rows().len(), rows.len(), "a re-run adds no row");
    let out = s.loop_(&["log", "F9-99", "implementer", "sonnet", "done"]);
    assert!(
        stderr(&out).contains("F9-99 is not an item"),
        "{}",
        text(&out)
    );
}

const RED: &str = "        FAIL [   0.120s] dream-e2e::files a_real_failure\n";

/// Starts `merge` with a `just test-full` that waits, kills it while the suite
/// runs, and lets the waiting fake go. Returns the dev SHA from before the merge
/// moved it (the commit under the item, read from git, not from loop.py).
fn kill_merge_during_its_suite(s: &Scratch, head: &str) -> String {
    let stop = s.repo.parent().unwrap().join("stop-suite");
    s.fake(json!([
        s.ci(head, "completed", "success"),
        {"match": "just test", "times": 1, "wait_for": stop.to_str().unwrap()},
        {"match": "just test", "exit": 1, "out": RED}
    ]));
    let mut child = s
        .cmd(&s.python, &s.repo)
        .args([LOOP, "merge", ITEM])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = dream_e2e::wait_until(
        "the suite started",
        std::time::Duration::from_secs(60),
        || s.count("just test-full") > 0,
    );
    assert!(started.is_ok(), "the suite never started: {}", s.calls());
    child.kill().unwrap();
    child.wait().unwrap();
    fs::write(&stop, "").unwrap();
    assert!(
        s.on_dev("two.txt"),
        "the killed merge left the untested item on dev"
    );
    assert!(s.journal().exists(), "the merge journal survives the kill");
    let before = s.sha("dev/0.1.0~1");
    assert_eq!(
        s.git_ok(&s.repo, &["log", "-1", "--format=%s", &before]),
        "chore(loop): loop state before merging F9-02"
    );
    before
}

#[test]
fn a_merge_killed_during_its_suite_is_undone_by_the_next_merge() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    let before = kill_merge_during_its_suite(&s, &head);

    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success(), "{}", text(&out));
    let err = stderr(&out);
    assert!(
        err.contains("the merge of F9-02 was interrupted before its suite finished"),
        "{err}"
    );
    assert!(
        err.contains(&format!("dev/0.1.0 is reset to {}", &before[..7])),
        "{err}"
    );
    assert_eq!(
        s.sha("dev/0.1.0"),
        before,
        "dev is back at the true before-SHA"
    );
    assert!(!s.on_dev("two.txt"), "the item is not on dev");
    assert_eq!(s.status_of(ITEM), "fixing");
    assert!(!s.journal().exists());
    assert_eq!(s.count("just test-full"), 1, "no second suite run");
    assert!(
        s.runs_rows()
            .last()
            .unwrap()
            .contains("interrupted before its suite finished")
    );
}

#[test]
fn a_merge_killed_during_its_suite_is_undone_by_status() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    let before = kill_merge_during_its_suite(&s, &head);

    let out = s.loop_(&["status"]);
    s.ok(&out);
    assert!(
        stdout(&out).contains(&format!(
            "the merge of F9-02 was interrupted before its suite finished; dev/0.1.0 is reset to {}",
            &before[..7]
        )),
        "{}",
        text(&out)
    );
    assert_eq!(s.sha("dev/0.1.0"), before);
    assert!(!s.on_dev("two.txt"));
    assert_eq!(s.status_of(ITEM), "fixing");
    assert!(!s.journal().exists());
}

/// Does by hand what a merge does up to the fast-forward: commits the loop
/// state, rebases the item and fast-forwards dev. Returns (before, item head).
fn fast_forward_by_hand(s: &Scratch) -> (String, String) {
    s.git_ok(&s.repo, &["add", "-A"]);
    s.git_ok(&s.repo, &["commit", "-q", "-m", "chore(loop): state"]);
    let before = s.sha("dev/0.1.0");
    s.git_ok(&s.wt(), &["rebase", "-q", "dev/0.1.0"]);
    let head = s.sha(BRANCH);
    s.git_ok(&s.repo, &["merge", "--ff-only", "-q", BRANCH]);
    (before, head)
}

#[test]
fn a_journal_with_a_green_suite_is_finished_by_the_next_merge() {
    let s = Scratch::new();
    let reviewed = s.passed("- A gap.\n");
    s.fake(json!([s.ci(&reviewed, "completed", "success")]));
    let (before, head) = fast_forward_by_hand(&s);
    let log = s.repo.join("target/loop/merge-F9-02.log");
    fs::write(
        s.journal(),
        json!({
            "item": ITEM, "round": 1, "dev": "dev/0.1.0", "before": before, "head": head,
            "step": "green", "log": log.to_str().unwrap(), "flaky": []
        })
        .to_string(),
    )
    .unwrap();

    let out = s.loop_(&["merge", ITEM]);
    s.ok(&out);
    assert!(
        stdout(&out).contains("finished the interrupted merge of F9-02 (its suite was green)"),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0, "the green suite is not run again");
    assert_eq!(s.status_of(ITEM), "done");
    assert_eq!(s.sha("dev/0.1.0~1"), head);
    assert!(
        s.file("docs/repo/backlog/f9-02-r1-01.md")
            .contains("A gap.")
    );
    assert!(!s.wt().exists());
    assert!(!s.journal().exists());
    assert_eq!(s.git_ok(&s.repo, &["status", "--porcelain"]), "");
}

#[test]
fn merge_refuses_an_item_dev_already_holds_when_no_journal_says_why() {
    let s = Scratch::new();
    let reviewed = s.passed("None.\n");
    s.fake(json!([s.ci(&reviewed, "completed", "success")]));
    let (_, head) = fast_forward_by_hand(&s);

    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(&format!(
            "dev/0.1.0 already contains item/F9-02 ({}), but no merge journal says how it got there",
            &head[..7]
        )),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0);
    assert_eq!(s.sha("dev/0.1.0"), head, "dev is left alone");
    assert_eq!(s.status_of(ITEM), "reviewing");
}

#[test]
fn merge_commits_uncommitted_loop_state_first_and_keeps_ci_when_the_item_changes_the_run_log() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    let runs = s.wt().join(".claude/loop/runs.md");
    let mut log = fs::read_to_string(&runs).unwrap();
    log.push_str("- 2026-01-02 00:00 | F9-02 | note | - | item/F9-02 | the item's own row\n");
    s.commit(&s.wt(), ".claude/loop/runs.md", &log, "docs: a run-log row");
    let head = s.commit(&s.wt(), "two.txt", "2\n", "feat: two");
    s.ok(&s.loop_(&["start", ITEM, "reviewer"]));
    s.review(1, "PASS", "none", &head, "None.\n");
    assert!(
        !s.git_ok(&s.repo, &["status", "--porcelain"]).is_empty(),
        "the loop state is uncommitted"
    );
    s.fake(json!([s.ci(&head, "completed", "success")]));

    let out = s.loop_(&["merge", ITEM]);
    s.ok(&out);
    assert_eq!(s.count("gh workflow run"), 1, "no new CI run");
    let runs = s.file(".claude/loop/runs.md");
    assert!(runs.contains("the item's own row"), "{runs}");
    assert!(
        runs.contains("| F9-02 | reviewer | opus | item/F9-02 | started r1;"),
        "{runs}"
    );
    assert!(
        !runs.contains("<<<<<<<") && !runs.contains(">>>>>>>"),
        "{runs}"
    );
    assert!(s.on_dev("two.txt"));
    assert_eq!(s.status_of(ITEM), "done");
    assert_eq!(s.git_ok(&s.repo, &["status", "--porcelain"]), "");
}

#[test]
fn merge_refuses_a_worktree_with_uncommitted_changes() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([s.ci(&head, "completed", "success")]));
    fs::write(s.wt().join("two.txt"), "changed after the review\n").unwrap();
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("worktrees") && stderr(&out).contains("has uncommitted changes"),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0);
    assert!(!s.on_dev("two.txt"));
    assert_eq!(s.status_of(ITEM), "reviewing");
}

#[test]
fn merge_refuses_a_main_checkout_with_changes_outside_the_loop_state() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([s.ci(&head, "completed", "success")]));
    fs::write(s.repo.join("src.txt"), "dirty\n").unwrap();
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(
            "the main checkout has uncommitted changes outside the loop state:  M src.txt"
        ),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0);
    assert!(!s.on_dev("two.txt"));
}

#[test]
fn merge_refuses_a_commit_added_after_the_pass() {
    let s = Scratch::new();
    let reviewed = s.passed("None.\n");
    let later = s.commit(&s.wt(), "three.txt", "3\n", "feat: three, not reviewed");
    s.fake(json!([
        s.ci(&later, "completed", "success"),
        s.ci(&reviewed, "completed", "success")
    ]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(&format!(
            "changes code differently from the reviewed {}; start a reviewer on it",
            &reviewed[..7]
        )),
        "{}",
        text(&out)
    );
    assert_eq!(s.count("just test"), 0);
    assert!(!s.on_dev("two.txt") && !s.on_dev("three.txt"));
}

#[test]
fn a_flaky_row_whose_reruns_fail_resets_dev() {
    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([
        s.ci(&head, "completed", "success"),
        {"match": "just test", "exit": 1, "out": "        FAIL [   2.000s] dream-e2e::apps flaky_one\n"},
        {"match": "cargo test", "exit": 1}
    ]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("`just test-full` is red after the merge"),
        "{}",
        text(&out)
    );
    assert_eq!(
        s.count("cargo test -p dream-e2e --locked --test apps -- --exact flaky_one"),
        1,
        "the first failed rerun ends it"
    );
    assert!(!s.on_dev("two.txt"), "dev is reset");
    assert_eq!(s.status_of(ITEM), "fixing");
    assert!(
        !s.file(".claude/loop/decisions.tsv")
            .contains("keep the merge")
    );
}

#[test]
fn the_post_merge_suite_runs_whole_so_one_flaky_failure_cannot_hide_a_real_one() {
    // a Windows checkout may use CRLF line endings
    let justfile = fs::read_to_string(root().join("justfile"))
        .unwrap()
        .replace("\r\n", "\n");
    let at = justfile.find("\ntest-full:").expect("a test-full recipe");
    let recipe = &justfile[at..at + justfile[at..].find("\n\n").unwrap()];
    for part in [
        "cargo nextest run --workspace --locked --no-tests=pass --no-fail-fast || rc=1",
        "cargo test --workspace --locked --no-fail-fast || rc=1",
        "npx playwright test --pass-with-no-tests",
        "exit $rc",
    ] {
        assert!(recipe.contains(part), "{part} in {recipe}");
    }
    let built = recipe
        .find("cargo test --workspace --locked --no-run")
        .expect("the test binaries are built first");
    let synced = recipe.find("then sync; fi").expect("the build is synced");
    let run = recipe.find("rc=0;").expect("the run");
    assert!(
        built < synced && synced < run,
        "build, sync, then run: {recipe}"
    );

    let s = Scratch::new();
    let head = s.passed("None.\n");
    s.fake(json!([
        s.ci(&head, "completed", "success"),
        {"match": "just test", "exit": 1, "out": format!("        FAIL [   2.000s] dream-e2e::apps flaky_one\n{RED}")}
    ]));
    let out = s.loop_(&["merge", ITEM]);
    assert!(!out.status.success());
    assert_eq!(s.count("mise exec -- just test-full"), 1, "{}", s.calls());
    assert_eq!(s.count("cargo test"), 0, "a real failure: no reruns");
    assert!(!s.on_dev("two.txt"));
}

#[test]
fn ready_repeats_a_test_in_a_mod_by_its_full_path_and_fails_a_repeat_that_selects_none() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    s.commit(
        &s.wt(),
        "tests/e2e/tests/demo.rs",
        "mod inner {\n    use super::*;\n\n    #[test]\n    fn added_in_mod() {\n        let _ = format!(\"{}\", 1);\n    }\n}\n\n#[test]\nfn after_the_mod() {}\n",
        "test: demo",
    );
    s.fake(json!([{"match": "cargo test", "out": "running 2 tests\n"}]));
    let out = s.ready();
    s.ok(&out);
    assert_eq!(
        s.count(
            "cargo test -p dream-e2e --locked --test demo -- --exact after_the_mod inner::added_in_mod"
        ),
        5,
        "{}",
        s.calls()
    );

    s.fake(json!([{"match": "cargo test", "out": "running 0 tests\n"}]));
    let out = s.ready();
    assert!(!out.status.success());
    assert!(
        last_line(&out).starts_with("NOT READY: failed: repeat;"),
        "{}",
        text(&out)
    );
    assert!(
        stdout(&out).contains("selected no tests in demo"),
        "{}",
        text(&out)
    );
}

#[test]
fn ready_repeats_a_whole_spec_when_an_added_title_is_a_template_literal() {
    let s = Scratch::new();
    s.ok(&s.loop_(&["start", ITEM, "implementer"]));
    s.commit(
        &s.wt(),
        "tests/browser/look.spec.mjs",
        "for (const name of ['dark', 'light']) {\n  test(`renders in ${name}`, async () => {});\n}\ntest('a plain title', async () => {});\n",
        "test: look",
    );
    let out = s.ready();
    s.ok(&out);
    assert_eq!(
        s.count("node node_modules/@playwright/test/cli.js test look.spec.mjs --repeat-each 5 "),
        1,
        "{}",
        s.calls()
    );
    assert_eq!(
        s.count("node node_modules/@playwright/test/cli.js test look.spec.mjs -g"),
        0
    );
    assert!(stdout(&out).contains("whole file for template-literal titles: look.spec.mjs"));
}

#[test]
fn ready_prints_the_lint_or_format_line_the_orchestrate_skill_acts_on() {
    let skill = fs::read_to_string(root().join(".claude/skills/orchestrate/SKILL.md")).unwrap();
    let s = Scratch::new();
    s.implemented();
    s.fake(json!([
        {"match": "just lint", "out": "warning: unused variable: `x`\n"},
        {"match": "cargo fmt", "exit": 1}
    ]));
    let out = s.ready();
    assert!(!out.status.success());
    assert!(
        last_line(&out).starts_with("NOT READY: failed: lint, fmt (lint or format only); on "),
        "{}",
        text(&out)
    );
    assert!(
        skill.contains("`NOT READY: failed: <steps> (lint or format only)`"),
        "{skill}"
    );
    assert!(!skill.contains("READY (lint or format issues"), "{skill}");
}

#[test]
fn the_kernel_and_supervisor_releases_build_and_sync_before_the_suite_like_just_test() {
    let script = fs::read_to_string(root().join("scripts").join("kernel_release.py"))
        .unwrap()
        .replace("\r\n", "\n");
    let at = script.find("def run_suite(").expect("a run_suite helper");
    let body = &script[at..at + script[at..].find("\n\n\n").unwrap()];
    let built = body
        .find("\"--no-run\"")
        .expect("the test binaries are built first");
    let synced = body.find("\"sync\"").expect("the build is synced");
    let run = body.find("run_tests(suite").expect("the run");
    assert!(
        built < synced && synced < run,
        "build, sync, then run: {body}"
    );
    assert!(!body.contains("retry"), "no retries in a receipt run");
    for caller in ["def release(", "def supervisor("] {
        let at = script.find(caller).unwrap();
        let end = at + script[at..].find("\n\n\n").unwrap();
        assert!(
            script[at..end].contains("run_suite(env"),
            "{caller} runs the suite through run_suite"
        );
    }
}
