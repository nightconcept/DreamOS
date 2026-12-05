#!/usr/bin/env python3
"""Clean build and test outputs. Every output lives under target/.

  clean.py all   delete target/
  clean.py old   delete target/ but keep the current dream binaries
                 (target/debug/dream[.exe], target/release/dream[.exe]) and the
                 latest screenshots (target/browser/screenshots/), then prune
                 Docker images unused for a day (dream:dev is kept) and trim
                 colima's VM disk so the space returns to the Mac
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "target"
EXE = ".exe" if sys.platform == "win32" else ""
KEEP = [Path("debug") / f"dream{EXE}", Path("release") / f"dream{EXE}"]
KEEP_DIRS = [Path("browser") / "screenshots"]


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
        for rel in KEEP_DIRS:
            src = TARGET / rel
            if src.is_dir():
                shutil.copytree(src, Path(tmp) / rel)
                saved.append(rel)
        shutil.rmtree(TARGET, ignore_errors=True)
        for rel in saved:
            dst = TARGET / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            if (Path(tmp) / rel).is_dir():
                shutil.copytree(Path(tmp) / rel, dst)
            else:
                shutil.copy2(Path(tmp) / rel, dst)
    kept = ", ".join(f"target/{r.as_posix()}" for r in saved) or "nothing"
    print(f"freed {(before - size(TARGET)) / 1e6:.1f} MB; kept {kept}")
    prune_docker()


def prune_docker() -> None:
    """Free Docker space: images not used for a day (dream:dev is kept), then
    trim colima's VM disk so the freed space returns to the Mac."""
    if shutil.which("docker") is None:
        return
    keep = subprocess.run(["docker", "image", "inspect", "dream:dev"], capture_output=True).returncode == 0
    res = subprocess.run(
        ["docker", "image", "prune", "--all", "--force", "--filter", "until=24h"],
        capture_output=True, text=True,
    )
    if res.returncode != 0:
        print("skipped docker prune: the Docker daemon is not running")
        return
    lines = [line for line in res.stdout.splitlines() if line.startswith("Total reclaimed space")]
    print(f"docker: {lines[0] if lines else 'nothing to prune'}" + ("" if keep else " (no dream:dev image)"))
    if shutil.which("colima") is not None:
        trim = subprocess.run(["colima", "ssh", "--", "sudo", "fstrim", "-a"], capture_output=True, text=True)
        print("colima: trimmed the VM disk" if trim.returncode == 0 else "skipped colima trim: the VM is not running")


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "all":
        clean_all()
    elif cmd == "old":
        clean_old()
    else:
        print(__doc__)
        sys.exit(2)
