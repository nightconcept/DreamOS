"""Shrink-only allowlists for the lint checks (docs/decisions/0013).

An allowlist is scripts/lint/allow/<name>.txt: one `path<TAB>text` line per
old case a check lets pass. A check fails on a case that is not listed, on
a listed case that is gone (delete its line), and on a line that the dev
branch's copy of the list does not have (the list only shrinks).
Python stdlib only.
"""
import re
import subprocess
from collections import Counter
from pathlib import Path

DEV_RE = re.compile(r"The dev branch is `([^`]+)`")


def allow_path(root, name):
    return Path(root) / "scripts" / "lint" / "allow" / f"{name}.txt"


def parse(text):
    entries = Counter()
    for line in text.splitlines():
        if not line.strip():
            continue
        path, sep, rest = line.partition("\t")
        if sep:
            entries[(path, rest)] += 1
    return entries


def git(root, *args):
    proc = subprocess.run(
        ["git", "-C", str(root), *args], capture_output=True, text=True, encoding="utf-8"
    )
    return proc.stdout if proc.returncode == 0 else None


def base_entries(root, name):
    """The list on the dev branch at the merge base, or None if there is none."""
    agents = Path(root) / "AGENTS.md"
    if not agents.is_file():
        return None
    m = DEV_RE.search(agents.read_text(encoding="utf-8"))
    if m is None:
        return None
    rel = allow_path(".", name).as_posix().removeprefix("./")
    for ref in (f"origin/{m.group(1)}", m.group(1)):
        base = git(root, "merge-base", "HEAD", ref)
        if base:
            text = git(root, "show", f"{base.strip()}:{rel}")
            return None if text is None else parse(text)
    return None


def check(root, name, found):
    """Compare `found` ([(path, text, line, why)]) with the allowlist. Returns error lines."""
    path = allow_path(root, name)
    listed = parse(path.read_text(encoding="utf-8")) if path.is_file() else Counter()
    seen = Counter((p, t) for p, t, _, _ in found)
    errors = []
    budget = Counter(listed)
    for p, t, line, why in found:
        if budget[(p, t)] > 0:
            budget[(p, t)] -= 1
        else:
            errors.append(f"{p}:{line}: {why}: {t}")
    rel = path.relative_to(root).as_posix()
    for (p, t), n in sorted((listed - seen).items()):
        errors.append(
            f"{rel}: `{p}\t{t}` is gone from the code; delete {'its line' if n == 1 else f'{n} of its lines'} from the allowlist"
        )
    base = base_entries(root, name)
    if base is not None:
        for (p, t), n in sorted((listed - base).items()):
            errors.append(
                f"{rel}: `{p}\t{t}` was added to the allowlist, which only shrinks; fix the code instead"
            )
    return errors

