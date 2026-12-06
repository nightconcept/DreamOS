#!/usr/bin/env python3
"""Hardening backlog: one file per row in docs/repo/backlog/.

The files are the only copy. The table is never committed; this prints it.

  backlog.py            print the table (From | Finding | Closed by)
  backlog.py --check    exit 1 if a row file is malformed: a bad line, a
                        missing field, an unknown severity, or a git
                        conflict marker
  backlog.py --open     list rows with no Closed by and no decision
  (add --root DIR to use another copy of the repo)

A row file is simple `key: value` lines (one line each): from, finding,
severity, closed-by, decision. Python stdlib only.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIELDS = ["from", "finding", "severity", "closed-by", "decision"]
REQUIRED = ("from", "finding", "severity")
SEVERITIES = {"P0", "P1", "P2", "P3"}
MARKER = re.compile(r"^(<{7}|={7}|>{7})( |$)", re.M)


class BadRow(Exception):
    pass


def parse(path):
    text = path.read_text(encoding="utf-8")
    if MARKER.search(text):
        raise BadRow(f"{path.name}: git conflict markers; resolve them by hand")
    row = {k: "" for k in FIELDS}
    for line in text.splitlines():
        if not line.strip():
            continue
        key, sep, value = line.partition(":")
        key = key.strip()
        if not sep or key not in FIELDS:
            raise BadRow(f"{path.name}: bad line {line!r} (fields: {', '.join(FIELDS)})")
        row[key] = value.strip()
    for k in REQUIRED:
        if not row[k]:
            raise BadRow(f"{path.name}: missing `{k}`")
    if row["severity"] not in SEVERITIES:
        raise BadRow(f"{path.name}: severity {row['severity']!r} is not one of {', '.join(sorted(SEVERITIES))}")
    row["file"] = path.name
    return row


def load_rows(folder):
    return [parse(path) for path in sorted(folder.glob("*.md"))]


def cell(text):
    return text.replace("|", "\\|")


def render(rows):
    out = ["| From | Finding | Closed by |", "|---|---|---|"]
    for r in rows:
        closed = r["closed-by"] or r["decision"]
        out.append(f"| {cell(r['from'])} | {cell(r['finding'])} | {cell(closed)} |")
    return "\n".join(out)


def main(argv):
    root = ROOT
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    if "--root" in argv:
        i = argv.index("--root")
        root = Path(argv[i + 1]).resolve()
        del argv[i : i + 2]
    try:
        rows = load_rows(root / "docs" / "repo" / "backlog")
    except BadRow as e:
        print(e)
        return 1
    if "--check" in argv:
        print(f"backlog ok: {len(rows)} rows")
        return 0
    if "--open" in argv:
        n = 0
        for r in rows:
            if not r["closed-by"] and not r["decision"]:
                n += 1
                print(f"{r['severity']}  {r['from']}  {r['finding']}  [{r['file']}]")
        print(f"{n} open of {len(rows)} rows")
        return 0
    print(render(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
