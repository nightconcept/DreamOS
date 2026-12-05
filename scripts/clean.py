#!/usr/bin/env python3
"""Clean build and test outputs. Every output lives under target/.

  clean.py all   delete target/
  clean.py old   delete target/ but keep the current dream binaries
                 (target/debug/dream[.exe] and target/release/dream[.exe])
"""

from __future__ import annotations

import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "target"
EXE = ".exe" if sys.platform == "win32" else ""
KEEP = [Path("debug") / f"dream{EXE}", Path("release") / f"dream{EXE}"]


def size(path: Path) -> int:
    if not path.exists():
        return 0
    return sum(f.stat().st_size for f in path.rglob("*") if f.is_file())


def clean_all() -> None:
    freed = size(TARGET)
    shutil.rmtree(TARGET, ignore_errors=True)
    print(f"removed target/ ({freed / 1e6:.1f} MB)")


def clean_old() -> None:
    before = size(TARGET)
    with tempfile.TemporaryDirectory() as tmp:
        saved = []
        for rel in KEEP:
            src = TARGET / rel
            if src.is_file():
                dst = Path(tmp) / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dst)
                saved.append(rel)
        shutil.rmtree(TARGET, ignore_errors=True)
        for rel in saved:
            dst = TARGET / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(Path(tmp) / rel, dst)
    kept = ", ".join(f"target/{r.as_posix()}" for r in saved) or "nothing"
    print(f"freed {(before - size(TARGET)) / 1e6:.1f} MB; kept {kept}")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "all":
        clean_all()
    elif cmd == "old":
        clean_old()
    else:
        print(__doc__)
        sys.exit(2)
