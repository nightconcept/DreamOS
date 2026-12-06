#!/usr/bin/env python3
"""The build loop's mechanical steps. The orchestrator decides; this does.

Run it from the main checkout:
`mise exec -- python3 .claude/skills/orchestrate/scripts/loop.py <cmd>`.

  loop.py start <id> <role> [--model M] [--note TEXT]
      role is implementer, reviewer or fixer. Sets the ROADMAP status line,
      appends a runs.md row stamped with this machine's time, and prints the
      model and the agent prompt (.claude/loop/templates/<role>.md filled from
      the ROADMAP entry). implementer: creates the worktree and branch from the
      dev branch and runs `mise trust`. reviewer: pushes item/<id> and starts
      CI on it, unless a run for that commit is already going or green.
  loop.py merge <id>
      Needs a PASS review. Loop state (status lines, runs.md, reviews) may be
      uncommitted: it is committed after a green merge, so it never moves the
      dev branch under a commit that CI is testing. Rebases item/<id> onto the dev branch (re-rendering
      a backlog-table-only conflict), checks the rebased patch against the
      reviewed one, refuses until CI is green on the exact commit, then under
      the loop lock: fast-forwards the dev branch and runs `just test`. A red
      suite is kept only by the flake rule (every failing test has an open
      flaky backlog row and passes 3 reruns alone); otherwise the dev branch is
      reset and the item goes to fixing. The log stays in target/loop/. Then it
      writes the review's P2s as backlog rows, re-renders the table, commits
      the loop state, and removes the worktree and the branch.
  loop.py log <id> <role> <model> <result>
      Append a runs.md row for an agent's result, stamped with this
      machine's time (the only way rows are written).
  loop.py status
      In-flight items, CI for reviewing items, the lock, open escalations and
      the last 10 runs.

Every command is idempotent and refuses (exit 1) with a reason when the state
is wrong. Python stdlib only.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "scripts"))
import looplib  # noqa: E402
from looplib import LoopError, git, mise, run  # noqa: E402

ROLES = ("implementer", "reviewer", "fixer")
STATUS_FOR = {"implementer": "implementing", "reviewer": "reviewing", "fixer": "fixing"}
FIX_MODEL = {"mechanical": "sonnet", "redesign": "opus"}
STATE_PATHS = ("docs/ROADMAP.md", ".claude/loop/", "docs/repo/backlog/", looplib.BACKLOG_TABLE)
P2_HEADING = "## P2 for the hardening backlog"
NO_FINDING = re.compile(r"^\(?(none|nothing)\b", re.I)


class Repo:
    def __init__(self, root):
        self.root = Path(root)
        self.dev = looplib.dev_branch(self.root)
        self.roadmap = self.root / "docs" / "ROADMAP.md"
        self.loop = self.root / ".claude" / "loop"
        self.runs = self.loop / "runs.md"
        self.reviews = self.loop / "reviews"
        self.backlog = self.root / "docs" / "repo" / "backlog"

    def worktree(self, item):
        return self.root / ".claude" / "worktrees" / item

    def branch(self, item):
        return f"item/{item}"

    def has_branch(self, item):
        return git(self.root, "rev-parse", "--verify", "--quiet", f"refs/heads/{self.branch(item)}", check=False).returncode == 0

    def sha(self, ref, short=False):
        return git(self.root, "rev-parse", *(["--short=7"] if short else []), ref)


    def entry(self, item):
        lines = self.roadmap.read_text(encoding="utf-8").splitlines(keepends=True)
        start = next((i for i, l in enumerate(lines) if l.startswith(f"### {item} ")), None)
        if start is None:
            raise LoopError(f"{item} is not an item in docs/ROADMAP.md")
        end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith(("### ", "## "))), len(lines))
        while end > start and not lines[end - 1].strip():
            end -= 1
        return start, end, lines

    def entry_text(self, item):
        start, end, lines = self.entry(item)
        return "".join(lines[start:end]).rstrip("\n")

    def field(self, item, name):
        m = re.search(rf"^- {name}: *(.*)$", self.entry_text(item), re.M)
        return m.group(1).strip() if m else ""

    def items(self):
        text = self.roadmap.read_text(encoding="utf-8")
        return re.findall(r"^### (\S+) ", text, re.M)

    def set_status(self, item, status):
        start, end, lines = self.entry(item)
        for i in range(start, end):
            if lines[i].startswith("- status:"):
                new = f"- status: {status}\n"
                if lines[i] != new:
                    lines[i] = new
                    self.roadmap.write_text("".join(lines), encoding="utf-8", newline="\n")
                return
        raise LoopError(f"{item} has no `- status:` line in docs/ROADMAP.md")


    def rounds(self, item):
        found = []
        for p in self.reviews.glob(f"{item}-r*.md"):
            m = re.fullmatch(rf"{re.escape(item)}-r(\d+)\.md", p.name)
            if m:
                found.append(int(m.group(1)))
        return sorted(found)

    def review(self, item, n):
        path = self.reviews / f"{item}-r{n}.md"
        text = path.read_text(encoding="utf-8")
        head = {k: v for k, v in re.findall(r"^(verdict|fix_class): *(\S+)", text, re.M)}
        subject = re.search(r"subject: *\S+@([0-9a-f]{4,40})", text)
        return {
            "path": path,
            "text": text,
            "verdict": head.get("verdict", ""),
            "fix_class": head.get("fix_class", ""),
            "subject": subject.group(1) if subject else "",
        }

    def latest_review(self, item):
        rounds = self.rounds(item)
        return self.review(item, rounds[-1]) if rounds else None


    def last_run(self, item):
        rows = [l for l in self.runs.read_text(encoding="utf-8").splitlines() if l.startswith("- ")]
        mine = [l for l in rows if l.split(" | ")[1:2] == [item]]
        return mine[-1] if mine else ""

    def log_run(self, item, role, model, result, key=None):
        """Append a row; skip it when the item's last row already starts the same way (a re-run)."""
        fields = f" | {item} | {role} | {model} | {self.branch(item)} | "
        row = f"- {looplib.now_minute()}{fields}{result}"
        if (fields + (key or result)) in self.last_run(item):
            return
        text = self.runs.read_text(encoding="utf-8")
        if not text.endswith("\n"):
            text += "\n"
        self.runs.write_text(text + row + "\n", encoding="utf-8", newline="\n")

    def log_decision(self, item, decision, reason, evidence):
        path = self.loop / "decisions.tsv"
        text = path.read_text(encoding="utf-8")
        if not text.endswith("\n"):
            text += "\n"
        row = "\t".join([looplib.now_minute(), item, decision, reason, evidence])
        path.write_text(text + row + "\n", encoding="utf-8", newline="\n")


    def dirty(self, path):
        return run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=path, check=True).stdout.rstrip()

    def commit_state(self, message):
        paths = [p for p in STATE_PATHS if (self.root / p).exists()]
        git(self.root, "add", "-A", "--", *paths)
        if git(self.root, "diff", "--cached", "--name-only"):
            git(self.root, "commit", "-q", "-m", message)

    def ci_runs(self, item):
        proc = run(
            ["gh", "run", "list", "--workflow", "ci.yml", "--branch", self.branch(item),
             "--json", "headSha,status,conclusion,url", "--limit", "20"],
            cwd=self.root,
        )
        if proc.returncode != 0:
            raise LoopError(f"`gh run list` failed: {proc.stdout.strip()}")
        return json.loads(proc.stdout or "[]")

    def ci_for(self, item, sha):
        """The newest CI run on `sha` (gh lists newest first), or None."""
        return next((r for r in self.ci_runs(item) if r.get("headSha") == sha), None)

    def push_and_start_ci(self, item):
        branch = self.branch(item)
        git(self.root, "push", "--force-with-lease", "-u", "origin", f"{branch}:{branch}")
        head = self.sha(branch)
        found = self.ci_for(item, head)
        if found and not (found.get("status") == "completed" and found.get("conclusion") != "success"):
            return f"CI already {found.get('conclusion') or found.get('status')} on {head[:7]}: {found.get('url', '')}"
        run(["gh", "workflow", "run", "ci.yml", "--ref", branch], cwd=self.root, check=True)
        return f"pushed {branch} and started CI on {head[:7]}"


def fill(template, values):
    out = template
    for key, value in values.items():
        out = out.replace("{" + key + "}", value)
    return out




def start(repo, item, role, model, note):
    if role not in ROLES:
        raise LoopError(f"role must be one of {', '.join(ROLES)}, not {role!r}")
    status = repo.field(item, "status")
    wt, branch = repo.worktree(item), repo.branch(item)
    rounds = repo.rounds(item)
    latest = repo.latest_review(item)
    review_path = ""
    key = None
    if role == "implementer":
        if status not in ("todo", "implementing"):
            raise LoopError(f"{item} is `{status}`; an implementer starts only on a `todo` item")
        deps = [d.strip() for d in repo.field(item, "deps").split(",") if d.strip() not in ("", "none")]
        waiting = [d for d in deps if repo.field(d, "status") != "done"]
        if waiting:
            raise LoopError(f"{item} waits on deps that are not done: {', '.join(waiting)}")
        if not wt.exists():
            if repo.has_branch(item):
                git(repo.root, "worktree", "add", str(wt), branch)
            else:
                git(repo.root, "worktree", "add", str(wt), "-b", branch, repo.dev)
        elif git(wt, "rev-parse", "--abbrev-ref", "HEAD") != branch:
            raise LoopError(f"{wt} exists but is not on {branch}")
        run(["mise", "trust", str(wt / "mise.toml")], cwd=repo.root, check=True)
        model = model or repo.field(item, "model") or "opus"
        rnd = (rounds[-1] if rounds else 0) + 1
        result = "started"
    else:
        if not wt.exists() or not repo.has_branch(item):
            raise LoopError(f"{item} has no worktree {wt} or branch {branch}; start an implementer first")
        if repo.dirty(wt):
            raise LoopError(f"{wt} has uncommitted changes; the agent must commit before a {role} starts")
        if role == "reviewer":
            if status not in ("implementing", "fixing", "reviewing"):
                raise LoopError(f"{item} is `{status}`; a reviewer starts after an implementer or a fixer")
            if repo.sha(branch) == repo.sha(repo.dev):
                raise LoopError(f"{branch} has no commits beyond {repo.dev}; nothing to review")
            rnd = (rounds[-1] if rounds else 0) + 1
            model = model or "opus"
            review_path = str(repo.reviews / f"{item}-r{rnd}.md")
            key = f"started r{rnd};"
            result = f"started r{rnd}; " + repo.push_and_start_ci(item)
        else:
            changes = latest is not None and latest["verdict"] == "CHANGES_REQUESTED"
            if not (changes or status == "fixing" or model == "haiku"):
                verdict = latest["verdict"] if latest else "no review"
                raise LoopError(
                    f"{item} is `{status}` and its latest review is `{verdict}`; a fixer needs "
                    "CHANGES_REQUESTED, status `fixing`, or `--model haiku` (lint or format only)"
                )
            rnd = rounds[-1] if rounds else 1
            model = model or (FIX_MODEL.get(latest["fix_class"], "opus") if changes else "sonnet")
            review_path = str(latest["path"]) if latest else ""
            result = f"started r{rnd}"
    repo.set_status(item, STATUS_FOR[role])
    repo.log_run(item, role, model, result, key)
    template = (repo.loop / "templates" / f"{role}.md").read_text(encoding="utf-8")
    prompt = fill(template, {
        "agent_file": str(wt / ".claude" / "agents" / f"{role}.md"),
        "id": item,
        "round": str(rnd),
        "branch": branch,
        "worktree": str(wt),
        "dev": repo.dev,
        "review": review_path,
        "note": note or "",
        "entry": repo.entry_text(item),
    })
    prompt = re.sub(r"\n{3,}", "\n\n", prompt).strip()
    print(f"{result}")
    print(f"model: {model}")
    print("--- prompt ---")
    print(prompt)
    return 0



NEXTEST_FAIL = re.compile(r"^\s*FAIL \[[^\]]*\]\s+(?:\(\s*\d+/\d+\)\s+)?(\S+?)::(\S+)\s+(\S+)\s*$")
CARGO_RUNNING = re.compile(r"^\s*Running (?:unittests )?(?:\S*[/\\])?([\w-]+)\.rs\b")
CARGO_FAIL = re.compile(r"^test (\S+) \.\.\. FAILED")
PW_FAIL = re.compile(r"^\s*\d+\) \[[^\]]+\] › (?:\S*[/\\])?([\w.-]+\.spec\.mjs):(\d+):\d+ › ")


def failing_tests(output):
    """Failing tests in `just test` output: a list of (kind, file, name)."""
    found, binary = [], None
    for line in output.splitlines():
        m = NEXTEST_FAIL.match(line)
        if m:
            found.append(("rust", m.group(2), m.group(3)))
            continue
        m = CARGO_RUNNING.match(line)
        if m:
            binary = m.group(1)
            continue
        m = CARGO_FAIL.match(line)
        if m and binary:
            found.append(("rust", binary, m.group(1)))
            continue
        m = PW_FAIL.match(line)
        if m:
            found.append(("browser", m.group(1), m.group(2)))
    return list(dict.fromkeys(found))


def flaky_row(repo, test):
    kind, file, name = test
    needle = name if kind == "rust" else file
    for path in sorted(repo.backlog.glob("*.md")):
        row = dict(
            (k.strip(), v.strip())
            for k, _, v in (l.partition(":") for l in path.read_text(encoding="utf-8").splitlines() if ":" in l)
        )
        finding = row.get("finding", "")
        if not row.get("closed-by") and "flak" in finding.lower() and needle in finding:
            return path.name
    return None


def rerun(repo, test, log):
    kind, file, name = test
    if kind == "rust":
        argv, cwd = mise("cargo", "test", "-p", "dream-e2e", "--locked", "--test", file, "--", "--exact", name), repo.root
    else:
        argv = mise("node", "node_modules/@playwright/test/cli.js", "test", f"{file}:{name}",
                    "--output", "../../target/browser/test-results")
        cwd = repo.root / "tests" / "browser"
    for n in range(1, 4):
        header = f"\n== merge: rerun {n}/3: {' '.join(argv)}\n"
        sys.stdout.write(header)
        log.write(header)
        code, _ = looplib.stream(argv, cwd=cwd, log=log)
        if code != 0:
            return False
    return True


def p2_findings(text):
    lines = text.splitlines()
    try:
        start = next(i for i, l in enumerate(lines) if l.strip() == P2_HEADING)
    except StopIteration:
        return []
    findings = []
    for line in lines[start + 1:]:
        if line.startswith("## "):
            break
        if re.match(r"^[-*] ", line):
            findings.append(line[2:].strip())
        elif line.strip() and findings and line[:1].isspace():
            findings[-1] += " " + line.strip()
    return [" ".join(f.split()) for f in findings if f and not NO_FINDING.match(f)]


def write_p2_rows(repo, item, rnd, review_text):
    origin = f"{item} r{rnd}"
    prefix = f"{item.lower()}-r{rnd}-"
    existing = {}
    for path in repo.backlog.glob(f"{prefix}*.md"):
        m = re.search(r"^finding: *(.*)$", path.read_text(encoding="utf-8"), re.M)
        existing[m.group(1).strip() if m else ""] = path.name
    numbers = [int(m.group(1)) for p in repo.backlog.glob(f"{prefix}*.md") if (m := re.fullmatch(rf"{re.escape(prefix)}(\d+)\.md", p.name))]
    written = []
    for finding in p2_findings(review_text):
        if finding in existing:
            continue
        n = max(numbers, default=0) + 1
        numbers.append(n)
        name = f"{prefix}{n:02d}.md"
        (repo.backlog / name).write_text(
            f"from: {origin}\nfinding: {finding}\nseverity: P2\nclosed-by:\ndecision:\n",
            encoding="utf-8", newline="\n",
        )
        written.append(name)
    return written


def patch_id(repo, base, head):
    diff = git(repo.root, "diff", f"{base}...{head}", "--", ".", ":(exclude)docs", ":(exclude)*.md")
    if not diff:
        return ""
    proc = subprocess.run(
        looplib.resolve(["git", "patch-id", "--stable"]), cwd=repo.root, input=diff + "\n",
        capture_output=True, text=True, encoding="utf-8",
    )
    return proc.stdout.split(" ")[0]


def cleanup(repo, item):
    wt, branch = repo.worktree(item), repo.branch(item)
    if wt.exists():
        if repo.dirty(wt):
            raise LoopError(f"{wt} has uncommitted changes; not removing it")
        git(repo.root, "worktree", "remove", "--force", str(wt))
    git(repo.root, "worktree", "prune")
    if repo.has_branch(item):
        git(repo.root, "branch", "-D", branch)


def merge(repo, item):
    branch, wt = repo.branch(item), repo.worktree(item)
    status = repo.field(item, "status")
    if git(repo.root, "rev-parse", "--abbrev-ref", "HEAD") != repo.dev:
        raise LoopError(f"the main checkout {repo.root} must be on {repo.dev}")
    if status == "done":
        if repo.has_branch(item) and git(repo.root, "merge-base", "--is-ancestor", branch, repo.dev, check=False).returncode == 0:
            cleanup(repo, item)
            print(f"{item} was merged; removed its worktree and branch")
        else:
            print(f"{item} is already merged")
        return 0
    if status != "reviewing":
        raise LoopError(f"{item} is `{status}`; merge needs a `reviewing` item with a PASS review")
    latest = repo.latest_review(item)
    if latest is None or latest["verdict"] != "PASS":
        raise LoopError(f"{item}'s latest review is `{latest['verdict'] if latest else 'missing'}`, not PASS")
    rnd = repo.rounds(item)[-1]
    if not repo.has_branch(item) or not wt.exists():
        raise LoopError(f"{item} has no branch {branch} or worktree {wt}")
    if repo.dirty(wt):
        raise LoopError(f"{wt} has uncommitted changes")
    other = [l for l in repo.dirty(repo.root).splitlines() if not l[3:].startswith(STATE_PATHS)]
    if other:
        raise LoopError(f"the main checkout has uncommitted changes outside the loop state: {'; '.join(other)}")

    try:
        looplib.rebase_onto(wt, repo.dev)
    except LoopError as e:
        raise LoopError(f"{e}; start an opus fixer to resolve it, then review again") from e
    head = repo.sha(branch)
    reviewed = latest["subject"]
    if reviewed and not head.startswith(reviewed):
        if git(repo.root, "cat-file", "-e", f"{reviewed}^{{commit}}", check=False).returncode != 0:
            raise LoopError(f"the reviewed commit {reviewed} is not in this repo; review {head[:7]} again")
        base_then = git(repo.root, "merge-base", reviewed, repo.dev)
        if patch_id(repo, base_then, reviewed) != patch_id(repo, repo.dev, head):
            raise LoopError(
                f"the rebased head {head[:7]} changes code differently from the reviewed {reviewed[:7]}; "
                f"start a reviewer on it (`loop.py start {item} reviewer`)"
            )

    found = repo.ci_for(item, head)
    if found is None:
        raise LoopError(f"no CI run on {head[:7]} yet; {repo.push_and_start_ci(item)}. Run merge again when it is green")
    if found.get("status") != "completed":
        raise LoopError(f"CI is {found.get('status')} on {head[:7]}: {found.get('url', '')}. Run merge again when it is green")
    if found.get("conclusion") != "success":
        raise LoopError(
            f"CI {found.get('conclusion')} on {head[:7]}: {found.get('url', '')} "
            f"(`gh run view <id> --log-failed`); start a fixer"
        )

    log_dir = repo.root / "target" / "loop"
    log_dir.mkdir(parents=True, exist_ok=True)
    log_path = log_dir / f"merge-{item}-{looplib.stamp()}.log"
    flaky = []
    with looplib.Lock(repo.root, f"merge {item}"):
        before = repo.sha("HEAD")
        merged = git(repo.root, "merge", "--ff-only", "-q", branch, check=False)
        if merged.returncode != 0:
            raise LoopError(f"`git merge --ff-only {branch}` failed: {merged.stdout.strip()}")
        with open(log_path, "w", encoding="utf-8") as log:
            print(f"== merge: just test (log: {log_path})", flush=True)
            code, out = looplib.stream(mise("just", "test"), cwd=repo.root, log=log)
            green = code == 0
            if not green:
                failing = failing_tests(out)
                rows = {t: flaky_row(repo, t) for t in failing}
                if failing and all(rows.values()) and all(rerun(repo, t, log) for t in failing):
                    green = True
                    flaky = [(t, rows[t]) for t in failing]
        if not green:
            git(repo.root, "reset", "--keep", "-q", before)
            repo.set_status(item, "fixing")
            repo.log_run(item, "merge", "-", f"post-merge just test red; {repo.dev} reset; log {log_path}")
            raise LoopError(
                f"`just test` is red after the merge; {repo.dev} is reset to {before[:7]} and {item} is `fixing`. "
                f"The log is kept: {log_path}"
            )

    for (kind, file, name), row in flaky:
        test = name if kind == "rust" else f"{file}:{name}"
        repo.log_decision(
            item, "keep the merge despite a failed post-merge run",
            f"{test} has the open flaky row {row} and passed 3 reruns alone", str(log_path),
        )
    rows = write_p2_rows(repo, item, rnd, latest["text"])
    if rows:
        run([sys.executable, str(repo.root / "scripts" / "backlog.py"), "--root", str(repo.root)], cwd=repo.root, check=True)
    repo.set_status(item, "done")
    note = f"; flaky kept: {', '.join(r for _, r in flaky)}" if flaky else ""
    repo.log_run(item, "merge", "-", f"PASS r{rnd}, merged {head[:7]}; {len(rows)} P2 rows; log {log_path}{note}")
    repo.commit_state(f"chore(loop): merge {item}")
    cleanup(repo, item)
    print(f"merged {item} at {head[:7]} into {repo.dev}; {len(rows)} backlog rows; log {log_path}")
    return 0




def status(repo):
    flight = ("implementing", "reviewing", "fixing")
    print("in flight:")
    shown = False
    for item in repo.items():
        st = repo.field(item, "status")
        if st not in flight:
            continue
        shown = True
        rounds = repo.rounds(item)
        head = repo.sha(repo.branch(item), short=True) if repo.has_branch(item) else "no branch"
        line = f"  {item:<8} {st:<12} reviews {len(rounds)}  {repo.branch(item)} @ {head}"
        if st == "reviewing" and repo.has_branch(item):
            try:
                ci = repo.ci_for(item, repo.sha(repo.branch(item)))
                line += f"  CI {ci.get('conclusion') or ci.get('status')} {ci.get('url', '')}" if ci else "  CI none"
            except LoopError as e:
                line += f"  CI unknown ({e})"
        print(line)
    if not shown:
        print("  none")
    blocked = [i for i in repo.items() if repo.field(i, "status") in ("blocked", "escalated")]
    print(f"blocked or escalated: {', '.join(blocked) or 'none'}")
    esc = repo.loop / "escalations.md"
    sections = re.split(r"^## ", esc.read_text(encoding="utf-8"), flags=re.M)[1:] if esc.exists() else []
    open_esc = sum("[x]" not in sec for sec in sections)
    print(f"open escalations: {open_esc}")
    lock = looplib.Lock(repo.root, "")
    print(f"loop lock: {'held by ' + lock.holder() if lock.held() else 'free'}")
    rows = [l for l in repo.runs.read_text(encoding="utf-8").splitlines() if l.startswith("- ")]
    print("last runs:")
    for row in rows[-10:]:
        print(f"  {row}")
    return 0


def main(argv):
    looplib.utf8_stdio()
    parser = argparse.ArgumentParser(prog="loop.py", description="The build loop's mechanical steps.")
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("start", help="start an agent: worktree, status, runs row, prompt")
    p.add_argument("item")
    p.add_argument("role", choices=ROLES)
    p.add_argument("--model", help="override the model (haiku for a lint or format fixer)")
    p.add_argument("--note", help="one short free-text note for the prompt")
    p = sub.add_parser("merge", help="merge a PASSed item into the dev branch")
    p.add_argument("item")
    p = sub.add_parser("log", help="append a runs.md row stamped with this machine's time")
    p.add_argument("item")
    p.add_argument("role")
    p.add_argument("model")
    p.add_argument("result")
    sub.add_parser("status", help="in-flight items, CI, lock, escalations, last runs")
    args = parser.parse_args(argv)
    try:
        repo = Repo(looplib.main_checkout(Path(__file__).resolve().parent))
        if args.cmd == "start":
            return start(repo, args.item, args.role, args.model, args.note)
        if args.cmd == "merge":
            return merge(repo, args.item)
        if args.cmd == "log":
            repo.entry(args.item)
            repo.log_run(args.item, args.role, args.model, args.result)
            print(repo.last_run(args.item))
            return 0
        return status(repo)
    except LoopError as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
