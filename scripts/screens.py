#!/usr/bin/env python3
"""Build one self-contained page with the latest Dream screenshots.

  screens.py build     write target/screens/index.html (images inlined, one file)
  screens.py site      write target/screens/site/ (index.html + image files, for a Claude artifact)
  screens.py publish   build, then publish to Artifact Share (same link each time)

Screens are the named PNGs in target/browser/screenshots/ (timestamped ad-hoc
shots from `just screenshot` are skipped). Images are inlined as data URIs, so
the page has no external requests. Colors come from web/theme/tokyo-night.css.
"""

from __future__ import annotations

import base64
import datetime as dt
import html
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHOTS = ROOT / "target" / "browser" / "screenshots"
OUT = ROOT / "target" / "screens" / "index.html"
SITE = ROOT / "target" / "screens" / "site"
THEME_CSS = ROOT / "web" / "theme" / "tokyo-night.css"
LOGO = ROOT / "docs" / "assets" / "dreamos-logo.png"
PUBLISH = Path.home() / "git" / "home" / "skills" / "publish-artifact" / "scripts" / "publish.py"
TITLE = "DreamOS · latest screens"
ARTIFACT_SHARE_PAGE_LIMIT = 1_900_000
ADHOC = re.compile(r"^\d{4}-\d{2}-\d{2}T")


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def caption(stem: str) -> str:
    words = stem.replace("_", "-").split("-")
    return " · ".join(w.capitalize() for w in words if w)


def data_uri(path: Path) -> str:
    return "data:image/png;base64," + base64.b64encode(path.read_bytes()).decode()


def screens() -> list[Path]:
    if not SHOTS.is_dir():
        return []
    files = [p for p in SHOTS.glob("*.png") if not ADHOC.match(p.name)]
    return sorted(files, key=lambda p: p.stat().st_mtime, reverse=True)


def build(site: bool = False) -> Path:
    shots = screens()
    out = SITE / "index.html" if site else OUT
    if site:
        shutil.rmtree(SITE, ignore_errors=True)
        (SITE / "shots").mkdir(parents=True)

    def src(path: Path, name: str) -> str:
        if not site:
            return data_uri(path)
        shutil.copy2(path, SITE / name)
        return name

    sha = git("rev-parse", "--short", "HEAD") or "unknown"
    branch = git("branch", "--show-current") or "detached"
    now = dt.datetime.now().strftime("%Y-%m-%d %H:%M")
    css = THEME_CSS.read_text() if THEME_CSS.exists() else ""
    cards = []
    for p in shots:
        when = dt.datetime.fromtimestamp(p.stat().st_mtime).strftime("%Y-%m-%d %H:%M")
        cards.append(
            f'<figure><img src="{src(p, "shots/" + p.name)}" alt="{html.escape(caption(p.stem))}" loading="lazy">'
            f'<figcaption><b>{html.escape(caption(p.stem))}</b><span>{when} · {html.escape(p.name)}</span></figcaption></figure>'
        )
    body = "\n".join(cards) or '<p class="empty">No screens yet. Run <code>just test</code> to make them.</p>'
    logo = f'<img class="logo" src="{src(LOGO, "logo.png")}" alt="DreamOS">' if LOGO.exists() else "<h1>DreamOS</h1>"
    page = f"""<!doctype html>
<html lang="en" data-theme="tokyo-night-dark"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{TITLE}</title>
<style>
{css}
* {{ box-sizing: border-box; }}
body {{ margin: 0; background: var(--bg); color: var(--fg); font: 15px/1.5 ui-monospace, "JetBrains Mono", Menlo, monospace; }}
header {{ padding: 32px 24px 8px; text-align: center; }}
.logo {{ width: min(420px, 80vw); }}
.meta {{ color: var(--fg-muted); font-size: 13px; }}
main {{ display: grid; gap: 24px; padding: 24px; grid-template-columns: repeat(auto-fill, minmax(min(560px, 100%), 1fr)); }}
figure {{ margin: 0; background: var(--bg-alt); border: 1px solid var(--border); border-radius: 10px; overflow: hidden; }}
figure img {{ display: block; width: 100%; height: auto; background: var(--bg-highlight); }}
figcaption {{ display: flex; justify-content: space-between; gap: 12px; padding: 10px 14px; font-size: 13px; }}
figcaption span {{ color: var(--fg-muted); }}
.empty {{ grid-column: 1 / -1; text-align: center; color: var(--fg-muted); }}
code {{ color: var(--accent); }}
</style></head>
<body>
<header>{logo}
<p class="meta">{len(shots)} screens · {html.escape(branch)}@{html.escape(sha)} · built {now}</p></header>
<main>
{body}
</main>
</body></html>
"""
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(page)
    size = sum(f.stat().st_size for f in out.parent.rglob("*") if f.is_file()) if site else out.stat().st_size
    print(f"wrote {out.relative_to(ROOT)} ({len(shots)} screens, {size / 1e6:.2f} MB)")
    if not site and size > ARTIFACT_SHARE_PAGE_LIMIT:
        print(f"ERROR screens: page is {size / 1e6:.2f} MB; Artifact Share allows 2 MiB. Remove or shrink screenshots.")
        sys.exit(1)
    return out


def publish() -> None:
    out = build()
    if not PUBLISH.exists():
        print(f"ERROR screens: publish helper not found at {PUBLISH}")
        sys.exit(1)
    res = subprocess.run([sys.executable, str(PUBLISH), "publish", str(out), "--title", TITLE])
    sys.exit(res.returncode)


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "build"
    {"build": build, "site": lambda: build(site=True), "publish": publish}.get(cmd, lambda: (print(__doc__), sys.exit(2)))()
