#!/usr/bin/env python3
"""Human gate commands for the DreamOS loop. Edits the milestone block in ROADMAP.md.

  milestone.py show
  milestone.py freeze    active milestone: review -> build   (after `frozen.py update`)
  milestone.py approve   active milestone: gate -> done; next planned milestone -> spec
  milestone.py pause | resume
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROADMAP = Path(__file__).resolve().parent.parent / "ROADMAP.md"
BLOCK = re.compile(r"(## Milestone status\n+```text\n)(.*?)(```)", re.S)


def read() -> tuple[str, dict[str, str], list[str]]:
    text = ROADMAP.read_text()
    m = BLOCK.search(text)
    if not m:
        sys.exit("ERROR milestone: no milestone status block in ROADMAP.md")
    order, states = [], {}
    for line in m.group(2).strip().splitlines():
        key, val = (s.strip() for s in line.split(":", 1))
        states[key] = val
        if key != "active":
            order.append(key)
    return text, states, order


def write(text: str, states: dict[str, str], order: list[str]) -> None:
    body = f"active: {states['active']}\n" + "".join(f"{k}: {states[k]}\n" for k in order)
    ROADMAP.write_text(BLOCK.sub(lambda m: m.group(1) + body + m.group(3), text, count=1))


def transition(want: str, to: str) -> None:
    text, states, order = read()
    active = states["active"]
    if states[active] != want:
        sys.exit(f"ERROR milestone: {active} is '{states[active]}', expected '{want}'")
    states[active] = to
    if want == "gate":
        later = [m for m in order[order.index(active) + 1 :] if states[m] == "planned"]
        if later:
            states["active"] = later[0]
            states[later[0]] = "spec"
    write(text, states, order)
    print(f"{active}: {want} -> {to}; active: {states['active']} ({states[states['active']]})")


def main() -> None:
    cmd = sys.argv[1] if len(sys.argv) > 1 else "show"
    if cmd == "show":
        _, states, order = read()
        print(f"active: {states['active']}")
        for m in order:
            print(f"  {m}: {states[m]}")
    elif cmd == "freeze":
        transition("review", "build")
    elif cmd == "approve":
        transition("gate", "done")
    elif cmd == "pause":
        text, states, order = read()
        states[states["active"]] = "paused"
        write(text, states, order)
    elif cmd == "resume":
        transition("paused", "build")
    else:
        print(__doc__)
        sys.exit(2)


if __name__ == "__main__":
    main()
