#!/usr/bin/env python3
"""The wait check: Playwright tests do not sleep (docs/decisions/0013).

  waits.py [--root DIR]

Fails on `waitForTimeout(` in the browser tests (tests/browser/) and the
verify-dream driver. A fixed sleep races what it waits for; wait on what the
page shows instead. Old uses are listed in scripts/lint/allow/waits.txt,
which only shrinks. Python stdlib only.
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import comments
import ratchet

DIRS = ("tests/browser/", ".claude/skills/verify-dream/")
CALL = re.compile(r"\bwaitForTimeout\s*\(")
FIX = (
    "a fixed sleep (waitForTimeout); wait on what the page shows: "
    "expect(locator).toHaveText(...), expect.poll(...) or page.waitForFunction(...)"
)


def code_only(text):
    out = list(text)
    strings = []
    spans = [(at, at + len(src)) for _, _, src, at in comments.js_lex(text, strings)]
    for start, end in spans + strings:
        for k in range(start, min(end, len(out))):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


def main(argv):
    sys.stdout.reconfigure(encoding="utf-8")
    root = Path(argv[argv.index("--root") + 1]) if "--root" in argv else Path(__file__).resolve().parents[2]
    root = root.resolve()
    found = []
    for rel in comments.tracked(root):
        if not rel.startswith(DIRS) or Path(rel).suffix not in (".js", ".mjs"):
            continue
        text = (root / rel).read_text(encoding="utf-8")
        code = code_only(text)
        for m in CALL.finditer(code):
            line = code.count("\n", 0, m.start()) + 1
            found.append((rel, " ".join(text.splitlines()[line - 1].split()), line, FIX))
    errors = ratchet.check(root, "waits", found)
    if errors:
        print("\n".join(errors))
        print(f"wait check: {len(errors)} problem(s)")
        return 1
    print(f"wait check ok: {len(found)} allowlisted")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
