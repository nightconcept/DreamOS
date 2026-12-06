#!/usr/bin/env python3
"""Shared helpers for scripts/ready.py and .claude/skills/orchestrate/scripts/loop.py (Python stdlib only).

  looplib.py lock -- <command...>   run a command while holding the loop lock

The loop lock is one file, `.claude/loop/heavy.lock` in the main checkout
(every worktree shares it). It stops the post-merge suite, Docker builds and
review test runs from overlapping on this machine. The OS drops the lock when
its holder exits, so a crashed holder never leaves it stuck. A process that
holds it sets DREAM_LOOP_LOCK_HELD, so its children (`just docker` inside
`just ready`) do not wait on their own parent.

DREAM_LOOP_LOCK_WAIT sets how many seconds to wait for the lock (default 3600).
"""
import os
import re
import shutil
import socket
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

DEV_RE = re.compile(r"The dev branch is `(dev/[^`]+)`")
HELD_ENV = "DREAM_LOOP_LOCK_HELD"
WAIT_ENV = "DREAM_LOOP_LOCK_WAIT"
BACKLOG_TABLE = "docs/repo/threat-model.md"
RUNS_LOG = ".claude/loop/runs.md"
MARKER = re.compile(r"^(<{7}|={7}|>{7})( |$)", re.M)


class LoopError(Exception):
    """A refusal or failure with a message for the user."""


def utf8_stdio():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")


def now_minute():
    return datetime.now().astimezone().strftime("%Y-%m-%d %H:%M")


def stamp():
    return datetime.now().astimezone().strftime("%Y%m%d-%H%M%S")


def resolve(argv):
    """Resolve argv[0] on PATH (Windows needs this to find .cmd and .exe files)."""
    found = shutil.which(argv[0])
    if found is None:
        raise LoopError(f"`{argv[0]}` is not on PATH (run through `mise exec --`)")
    return [found, *argv[1:]]


def run(argv, cwd=None, check=False, env=None):
    """Run a command and capture its output (stdout and stderr together)."""
    proc = subprocess.run(
        resolve(argv),
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        stdin=subprocess.DEVNULL,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if check and proc.returncode != 0:
        raise LoopError(f"`{' '.join(argv)}` failed:\n{proc.stdout.strip()}")
    return proc


def stream(argv, cwd=None, env=None, log=None):
    """Run a command, echo its output live (and to `log`), return (code, output)."""
    proc = subprocess.Popen(
        resolve(argv),
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        stdin=subprocess.DEVNULL,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    lines = []
    for line in proc.stdout:
        lines.append(line)
        sys.stdout.write(line)
        sys.stdout.flush()
        if log is not None:
            log.write(line)
            log.flush()
    return proc.wait(), "".join(lines)


def git(cwd, *args, check=True):
    proc = run(["git", *args], cwd=cwd)
    if check and proc.returncode != 0:
        raise LoopError(f"git {' '.join(args)} failed:\n{proc.stdout.strip()}")
    return proc.stdout.strip() if check else proc


def toplevel(cwd):
    return Path(git(cwd, "rev-parse", "--show-toplevel")).resolve()


def main_checkout(cwd):
    """The main checkout of the repo that holds `cwd` (worktrees share it)."""
    common = Path(git(cwd, "rev-parse", "--path-format=absolute", "--git-common-dir"))
    return common.parent.resolve() if common.name == ".git" else toplevel(cwd)


def dev_branch(root):
    text = (Path(root) / "AGENTS.md").read_text(encoding="utf-8")
    m = DEV_RE.search(text)
    if m is None:
        raise LoopError("AGENTS.md does not name the dev branch (`The dev branch is `dev/x.y.z``)")
    return m.group(1)


def mise(*argv):
    """A tool command run through mise, so the pinned toolchain is used."""
    return ["mise", "exec", "--", *argv]


def union(text):
    """Resolve conflict markers by keeping both sides' lines (theirs after ours)."""
    out, side = [], None
    for line in text.splitlines(keepends=True):
        if line.startswith("<<<<<<< ") or line.rstrip("\r\n") == "<<<<<<<":
            side = "ours"
        elif side and line.startswith("|||||||"):
            side = "base"
        elif side and line.rstrip("\r\n") == "=======":
            side = "theirs"
        elif side and line.startswith(">>>>>>>"):
            side = None
        elif side != "base":
            out.append(line)
    return "".join(out)


def rebase_onto(worktree, onto):
    """Rebase the branch checked out in `worktree` onto `onto`.

    A conflict only in the generated backlog table is repaired by re-rendering
    it (docs/repo/agent-rules.md); a conflict in the run log keeps both sides'
    lines. Any other conflict aborts the rebase and raises LoopError naming the
    files. Returns True if the head moved.
    """
    before = git(worktree, "rev-parse", "HEAD")
    env = dict(os.environ, GIT_EDITOR="true")
    proc = run(["git", "rebase", onto], cwd=worktree, env=env)
    while proc.returncode != 0:
        conflicted = git(worktree, "diff", "--name-only", "--diff-filter=U").split()
        if not conflicted or not set(conflicted) <= {BACKLOG_TABLE, RUNS_LOG}:
            git(worktree, "rebase", "--abort", check=False)
            if not conflicted:
                raise LoopError(f"rebase onto {onto} failed:\n{proc.stdout.strip()}")
            raise LoopError(f"rebase onto {onto} conflicts in: {', '.join(conflicted)}")
        if RUNS_LOG in conflicted:
            runs = Path(worktree) / RUNS_LOG
            runs.write_text(union(runs.read_text(encoding="utf-8")), encoding="utf-8", newline="")
            git(worktree, "add", RUNS_LOG)
        if BACKLOG_TABLE not in conflicted:
            proc = run(["git", "rebase", "--continue"], cwd=worktree, env=env)
            continue
        render = run(
            [sys.executable, str(Path(worktree) / "scripts" / "backlog.py"), "--root", str(worktree)],
            cwd=worktree,
        )
        table = (Path(worktree) / BACKLOG_TABLE).read_text(encoding="utf-8")
        if render.returncode != 0 or MARKER.search(table):
            git(worktree, "rebase", "--abort", check=False)
            raise LoopError(
                f"rebase onto {onto} conflicts in {BACKLOG_TABLE} and `just backlog` "
                f"could not repair it: {render.stdout.strip()}"
            )
        git(worktree, "add", BACKLOG_TABLE)
        proc = run(["git", "rebase", "--continue"], cwd=worktree, env=env)
    return git(worktree, "rev-parse", "HEAD") != before


class Lock:
    """The machine-wide loop lock. Use as a context manager."""

    def __init__(self, root, what):
        self.path = Path(root) / ".claude" / "loop" / "heavy.lock"
        self.who = self.path.with_name("heavy.lock.who")
        self.what = what
        self.file = None

    def holder(self):
        try:
            return self.who.read_text(encoding="utf-8").strip() or "unknown"
        except OSError:
            return "unknown"

    def _try(self):
        if os.name == "nt":
            import msvcrt

            self.file.seek(0)
            msvcrt.locking(self.file.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            fcntl.flock(self.file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)

    def held(self):
        """True when another process holds the lock now."""
        if not self.path.exists():
            return False
        with open(self.path, "a+b") as self.file:
            try:
                self._try()
            except OSError:
                return True
            finally:
                if os.name == "nt":
                    self._unlock_quietly()
        self.file = None
        return False

    def _unlock_quietly(self):
        import msvcrt

        try:
            self.file.seek(0)
            msvcrt.locking(self.file.fileno(), msvcrt.LK_UNLCK, 1)
        except OSError:
            pass

    def __enter__(self):
        if os.environ.get(HELD_ENV) == str(self.path):
            return self
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.file = open(self.path, "a+b")
        wait = float(os.environ.get(WAIT_ENV, "3600"))
        deadline = time.monotonic() + wait
        told = False
        while True:
            try:
                self._try()
                break
            except OSError:
                if time.monotonic() >= deadline:
                    self.file.close()
                    self.file = None
                    raise LoopError(
                        f"the loop lock {self.path} is held by {self.holder()} "
                        f"(waited {wait:.0f} s)"
                    )
                if not told:
                    print(f"waiting for the loop lock, held by {self.holder()}", flush=True)
                    told = True
                time.sleep(1)
        self.who.write_text(
            f"pid {os.getpid()} on {socket.gethostname()} since {now_minute()}: {self.what}\n",
            encoding="utf-8",
        )
        os.environ[HELD_ENV] = str(self.path)
        return self

    def __exit__(self, *exc):
        if self.file is None:
            return False
        os.environ.pop(HELD_ENV, None)
        try:
            self.who.unlink()
        except OSError:
            pass
        if os.name == "nt":
            import msvcrt

            self.file.seek(0)
            msvcrt.locking(self.file.fileno(), msvcrt.LK_UNLCK, 1)
        self.file.close()
        self.file = None
        return False


def lock_main(argv):
    if not argv or argv[0] != "--" or len(argv) < 2:
        print("usage: looplib.py lock -- <command...>", file=sys.stderr)
        return 2
    command = argv[1:]
    root = main_checkout(Path.cwd())
    try:
        with Lock(root, " ".join(command)) as lock:
            print(f"loop lock taken: {lock.path}", flush=True)
            return subprocess.call(resolve(command))
    except LoopError as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    utf8_stdio()
    if len(sys.argv) > 1 and sys.argv[1] == "lock":
        sys.exit(lock_main(sys.argv[2:]))
    print(__doc__)
    sys.exit(2)
