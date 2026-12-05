#!/usr/bin/env python3
"""Frozen-file manifest for the DreamOS loop.

  frozen.py check    exit 1 if any frozen file differs from loop/frozen.sha256
  frozen.py update   rewrite the manifest (human only, via `just freeze`)

ROADMAP.md is hashed with `- status:` lines and the milestone status block
removed, so the orchestrator can move items without unfreezing the contracts.
"""

from __future__ import annotations

import hashlib
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "loop" / "frozen.sha256"

FROZEN_GLOBS = (
    "docs/PRD.md",
    "docs/repo/loop.md",
    "docs/repo/testing.md",
    "docs/repo/ci.md",
    "docs/repo/agent-rules.md",
    ".github/**/*",
    "ROADMAP.md",
    "acceptance/**/*",
    ".claude/agents/*.md",
    ".claude/skills/**/*",
    ".claude/settings.json",
    "scripts/frozen.py",
    "scripts/milestone.py",
    "mise.toml",
    "justfile",
)

STATUS_LINE = re.compile(r"^- status: .*$", re.M)
MILESTONE_BLOCK = re.compile(r"## Milestone status\n.*?```\n.*?```\n", re.S)


def tracked_files() -> list[Path]:
    out = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout.split()
    return [Path(p) for p in out]


def frozen_files() -> list[Path]:
    files = tracked_files()
    hits = {f for f in files for g in FROZEN_GLOBS if f.match(g) or f.as_posix() == g}
    return sorted(f for f in hits if (ROOT / f).is_file())


def digest(rel: Path) -> str:
    data = (ROOT / rel).read_bytes()
    if rel.as_posix() == "ROADMAP.md":
        text = data.decode()
        text = MILESTONE_BLOCK.sub("## Milestone status\n", text)
        text = STATUS_LINE.sub("- status:", text)
        data = text.encode()
    return hashlib.sha256(data).hexdigest()


def current() -> dict[str, str]:
    return {f.as_posix(): digest(f) for f in frozen_files()}


def load() -> dict[str, str]:
    if not MANIFEST.exists():
        return {}
    pairs = (line.split("  ", 1) for line in MANIFEST.read_text().splitlines() if line)
    return {path: h for h, path in pairs}


def check() -> int:
    want, have = load(), current()
    if not want:
        print("ERROR frozen-check: loop/frozen.sha256 missing; run `just freeze`")
        return 1
    bad = []
    for path in sorted(set(want) | set(have)):
        if path not in have:
            bad.append(f"ERROR frozen-check: {path}: frozen file deleted")
        elif path not in want:
            bad.append(f"ERROR frozen-check: {path}: new file in frozen area")
        elif want[path] != have[path]:
            bad.append(f"ERROR frozen-check: {path}: changed since last freeze")
    for line in bad:
        print(line)
    if not bad:
        print(f"ok frozen-check: {len(have)} files match")
    return 1 if bad else 0


def update() -> int:
    have = current()
    MANIFEST.parent.mkdir(parents=True, exist_ok=True)
    MANIFEST.write_text("".join(f"{h}  {p}\n" for p, h in sorted(have.items())))
    print(f"froze {len(have)} files -> {MANIFEST.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "check"
    sys.exit({"check": check, "update": update}.get(cmd, lambda: print(__doc__) or 2)())
