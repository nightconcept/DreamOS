#!/usr/bin/env python3
"""Release a version: merge dev/<version> into main with a merge commit.

  release.py <version> [next]

Steps, all checked before anything changes:
  1. The tree is clean, and dev/<version> exists.
  2. `just test` passes on dev/<version>.
  3. The workspace version in Cargo.toml equals <version>.
Then:
  4. On main, `git merge --no-ff dev/<version>` and tag v<version>.
  5. Push main, the tag and dev/<version> to origin.
  6. Create dev/<next> from main (default: the next minor version), update the
     dev branch line in AGENTS.md, and push it.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def git(*args: str, capture: bool = False) -> str:
    res = subprocess.run(["git", *args], cwd=ROOT, check=True, text=True,
                         capture_output=capture)
    return res.stdout.strip() if capture else ""


def fail(msg: str) -> None:
    print(f"ERROR release: {msg}")
    sys.exit(1)


def next_minor(version: str) -> str:
    major, minor, _ = (int(p) for p in version.split("."))
    return f"{major}.{minor + 1}.0"


def main() -> None:
    if len(sys.argv) < 2 or not re.fullmatch(r"\d+\.\d+\.\d+", sys.argv[1]):
        print(__doc__)
        sys.exit(2)
    version = sys.argv[1]
    nxt = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] else next_minor(version)
    dev = f"dev/{version}"

    if git("status", "--porcelain", capture=True):
        fail("working tree is not clean")
    if not git("branch", "--list", dev, capture=True):
        fail(f"branch {dev} does not exist")

    git("checkout", dev)
    cargo = (ROOT / "Cargo.toml").read_text() if (ROOT / "Cargo.toml").exists() else ""
    m = re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"', cargo, re.M | re.S)
    if not m or m.group(1) != version:
        fail(f"Cargo.toml [workspace.package] version is not {version}")
    if subprocess.run(["just", "test"], cwd=ROOT).returncode != 0:
        fail("just test failed")

    git("checkout", "main")
    git("merge", "--no-ff", dev, "-m", f"chore(release): v{version}")
    git("tag", "-a", f"v{version}", "-m", f"v{version}")
    git("push", "origin", "main", f"v{version}", dev)

    new_dev = f"dev/{nxt}"
    git("checkout", "-b", new_dev)
    agents = ROOT / "AGENTS.md"
    agents.write_text(re.sub(r"dev/\d+\.\d+\.\d+", new_dev, agents.read_text()))
    git("commit", "-am", f"chore(release): open {new_dev}")
    git("push", "-u", "origin", new_dev)
    print(f"released v{version}; now on {new_dev}")


if __name__ == "__main__":
    main()
