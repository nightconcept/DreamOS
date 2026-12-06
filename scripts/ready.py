#!/usr/bin/env python3
"""`just ready`: the one check an agent runs before it reports done.

Run it in the item worktree, through mise: `mise exec -- just ready`.

  1. rebase    rebase the branch onto the dev branch (AGENTS.md); a conflict
               only in the generated backlog table is re-rendered, any other
               conflict stops here
  2. check     just check
  3. lint      just lint        (reported; a gate once F3-09 lands)
  4. fmt       cargo fmt --check (reported; a gate once F3-09 lands)
  5. test      just test        (under the loop lock, as are 6-9)
  6. wasm      just wasm-check
  7. container just docker <unique tag> and just docker-test, when Docker or
               container files changed; the tag is removed after
  8. msvc      cargo check for x86_64-pc-windows-msvc, where it can run
  9. repeat    each test the branch added, 5 times (Rust tests by their full
               path, `mod::name`; a run that selects no test fails; a spec
               whose added titles are template literals runs whole)

The last line is one of these (exit status 0 means ready):
  READY: every check passed on <sha>, <rebase>
  READY (lint or format issues: <steps>): every gate passed on <sha>, <rebase>
      while lint and fmt are reported, not gates (until F3-09); the
      orchestrator sends this to a Haiku fixer
  NOT READY: failed: <steps> (lint or format only); on <sha>, <rebase>
      once lint and fmt are gates (F3-09), when only they failed
  NOT READY: failed: <steps>; on <sha>, <rebase>
Python stdlib only.
"""
import os
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import looplib  # noqa: E402
from looplib import LoopError, git, mise, run, stream  # noqa: E402

REPEAT = 5
MSVC = "x86_64-pc-windows-msvc"
# Decision 0013: F3-09 makes lint and format gates; then this set is empty.
REPORT_ONLY = {"lint", "fmt"}
CONTAINER_FILES = re.compile(
    r"^(docker/|\.dockerignore$|tests/e2e/tests/container\.rs$|tests/e2e/src/container\.rs$|(.*/)?Dockerfile)"
)
RUST_TEST = re.compile(r"^\s*#\[test\]")
RUST_FN = re.compile(r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)")
RUST_MOD = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{")
PW_TEST = re.compile(r"""\btest(?:\.only)?\(\s*(['"`])(.+?)\1""")
RAN = re.compile(r"^running (\d+) tests?\s*$", re.M)


def rust_tests(text):
    """Test functions by their full path in the test binary (`outer::inner::name`)."""
    names, pending, mods, depth = set(), False, [], 0
    for line in text.splitlines():
        code = line.split("//")[0]
        m = RUST_MOD.match(code)
        if m:
            mods.append((m.group(1), depth))
        if RUST_TEST.match(line):
            pending = True
        elif pending:
            m = RUST_FN.match(line)
            if m:
                names.add("::".join([*(name for name, _ in mods), m.group(1)]))
                pending = False
        depth += code.count("{") - code.count("}")
        while mods and depth <= mods[-1][1]:
            mods.pop()
    return names


def playwright_tests(text):
    return {m.group(2) for m in PW_TEST.finditer(text)}


def added_tests(top, base):
    """{('rust', stem) | ('browser', file): [test names]} for tests the branch added."""
    changed = git(top, "diff", "--name-only", "--diff-filter=AM", f"{base}...HEAD").splitlines()
    found = {}
    for path in changed:
        if re.fullmatch(r"tests/e2e/tests/[^/]+\.rs", path):
            kind, parse, key = "rust", rust_tests, Path(path).stem
        elif re.fullmatch(r"tests/browser/[^/]+\.spec\.mjs", path):
            kind, parse, key = "browser", playwright_tests, Path(path).name
        else:
            continue
        old = git(top, "show", f"{git(top, 'merge-base', base, 'HEAD')}:{path}", check=False)
        before = parse(old.stdout) if old.returncode == 0 else set()
        new = sorted(parse((top / path).read_text(encoding="utf-8")) - before)
        if new:
            found[(kind, key)] = new
    return found


class Ready:
    def __init__(self, top):
        self.top = top
        self.results = []  # (step, status, note): status is ok, FAIL or skipped

    def record(self, step, status, note=""):
        self.results.append((step, status, note))

    def step(self, step, argv, cwd=None, env=None, fail_on_warnings=False):
        print(f"\n== ready: {step}: {' '.join(argv)}", flush=True)
        code, out = stream(argv, cwd=cwd or self.top, env=env)
        warnings = fail_on_warnings and re.search(r"^warning:", out, re.M)
        if code != 0:
            self.record(step, "FAIL", f"exit {code}")
        elif warnings:
            self.record(step, "FAIL", "warnings")
        else:
            self.record(step, "ok")
        return code == 0 and not warnings

    def failed(self, step):
        return any(s == step and st == "FAIL" for s, st, _ in self.results)

    def container(self, changed):
        hits = [p for p in changed if CONTAINER_FILES.match(p)]
        if not hits:
            self.record("container", "skipped", "no Docker or container files changed")
            return
        if run(mise("docker", "info"), cwd=self.top).returncode != 0:
            self.record("container", "FAIL", "Docker is not running: start it with `mise exec -- colima start`")
            return
        branch = git(self.top, "rev-parse", "--abbrev-ref", "HEAD")
        sha = git(self.top, "rev-parse", "--short=7", "HEAD")
        tag = "dream:ready-" + re.sub(r"[^a-z0-9_.-]+", "-", f"{branch}-{sha}".lower())
        try:
            if self.step("container", mise("just", "docker", tag)):
                self.results.pop()
                env = dict(os.environ, DREAM_IMAGE=tag)
                self.step("container", mise("just", "docker-test"), env=env)
        finally:
            run(mise("docker", "rmi", tag), cwd=self.top)

    def msvc(self):
        if os.name == "nt":
            self.record("msvc", "skipped", "this is Windows: check already builds for msvc")
            return
        installed = run(mise("rustup", "target", "list", "--installed"), cwd=self.top).stdout
        if MSVC not in installed.split():
            self.record("msvc", "skipped", f"target not installed (`rustup target add {MSVC}`)")
            return
        argv = mise("cargo", "check", "--workspace", "--all-targets", "--locked", "--target", MSVC)
        print(f"\n== ready: msvc: {' '.join(argv)}", flush=True)
        code, out = stream(argv, cwd=self.top)
        if code == 0:
            self.record("msvc", "ok")
        elif "failed to find tool" in out:
            self.record("msvc", "skipped", "no MSVC C tools here for the C dependencies; CI windows-latest checks it")
        else:
            self.record("msvc", "FAIL", f"exit {code}")

    def repeat(self, base):
        tests = added_tests(self.top, base)
        if not tests:
            self.record("repeat", "skipped", "the branch added no tests")
            return
        ok, count, empty, whole = True, 0, [], []
        for (kind, key), names in sorted(tests.items()):
            count += len(names)
            if kind == "rust":
                argv = mise("cargo", "test", "-p", "dream-e2e", "--locked", "--test", key, "--", "--exact", *names)
                for n in range(1, REPEAT + 1):
                    print(f"\n== ready: repeat {n}/{REPEAT}: {' '.join(argv)}", flush=True)
                    code, out = stream(argv, cwd=self.top)
                    ok = ok and code == 0
                    if code == 0 and sum(int(x) for x in RAN.findall(out)) == 0:
                        ok = False
                        if key not in empty:
                            empty.append(key)
            else:
                if any("${" in t for t in names):
                    select = []
                    whole.append(key)
                else:
                    select = ["-g", "|".join(re.sub(r"[.*+?^${}()|[\]\\/]", r"\\\g<0>", t) for t in names)]
                argv = mise(
                    "node", "node_modules/@playwright/test/cli.js", "test", key, *select,
                    "--repeat-each", str(REPEAT), "--output", "../../target/browser/test-results",
                )
                print(f"\n== ready: repeat: {' '.join(argv)}", flush=True)
                code, _ = stream(argv, cwd=self.top / "tests" / "browser")
                ok = ok and code == 0
        note = f"{count} added tests, {REPEAT} runs each"
        if whole:
            note += f"; whole file for template-literal titles: {', '.join(whole)}"
        if empty:
            note = f"selected no tests in {', '.join(empty)}; " + note
        self.record("repeat", "ok" if ok else "FAIL", note)

    def summary(self, head, rebased):
        print("\n== ready: summary")
        for step, status, note in self.results:
            print(f"  {step:<10} {status}{'  (' + note + ')' if note else ''}")
        failed = [s for s, st, _ in self.results if st == "FAIL"]
        gates = [s for s in failed if s not in REPORT_ONLY]
        where = f"on {head}, {rebased}"
        if not failed:
            print(f"READY: every check passed {where}")
            return 0
        if not gates:
            print(f"READY (lint or format issues: {', '.join(failed)}): every gate passed {where}")
            return 0
        only = " (lint or format only)" if set(failed) <= {"lint", "fmt"} else ""
        print(f"NOT READY: failed: {', '.join(failed)}{only}; {where}")
        return 1


def main():
    looplib.utf8_stdio()
    top = looplib.toplevel(Path.cwd())
    root = looplib.main_checkout(top)
    dev = looplib.dev_branch(top)
    if git(top, "status", "--porcelain", "--untracked-files=no"):
        print("NOT READY: uncommitted changes; commit them first (ready rebases the branch)")
        return 1
    branch = git(top, "rev-parse", "--abbrev-ref", "HEAD")
    print(f"== ready: rebase {branch} onto {dev}", flush=True)
    if branch in (dev, "HEAD"):
        rebased = f"not rebased ({'the dev branch' if branch == dev else 'detached HEAD'})"
    else:
        try:
            moved = looplib.rebase_onto(top, dev)
        except LoopError as e:
            print(f"NOT READY: {e}; resolve it, or ask for a fixer")
            return 1
        rebased = f"rebased onto {dev}" + (" (moved)" if moved else " (already on it)")
    ready = Ready(top)
    changed = git(top, "diff", "--name-only", f"{dev}...HEAD").splitlines()
    checked = ready.step("check", mise("just", "check"))
    ready.step("lint", mise("just", "lint"), fail_on_warnings=True)
    ready.step("fmt", mise("cargo", "fmt", "--all", "--check"))
    if not checked:
        for step in ("test", "wasm", "container", "msvc", "repeat"):
            ready.record(step, "skipped", "check failed")
    else:
        try:
            with looplib.Lock(root, f"just ready in {top}"):
                ready.step("test", mise("just", "test"))
                ready.step("wasm", mise("just", "wasm-check"))
                ready.container(changed)
                ready.msvc()
                ready.repeat(dev)
        except LoopError as e:
            print(f"NOT READY: {e}")
            return 1
    return ready.summary(git(top, "rev-parse", "--short=7", "HEAD"), rebased)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except LoopError as e:
        print(f"NOT READY: {e}")
        sys.exit(1)
