# Architecture

The long-term design is in [../PRD.md](../PRD.md) §3–§5. This spoke describes
what exists now. Update it when a crate, command or flag lands.

## MVP shape (v0.1.0)

```text
browser (web/: xterm.js + JetBrains Mono)
   │  HTTP  /            static page (embedded; served from disk with --dev)
   │  WS    /ws/terminal keystrokes up, output down
   ▼
dream (binary): CLI, banner, server, SQLite store   ← only crate that does I/O
   │  Input ─▶ update(state, input) ─▶ (state, effects)
   ▼
dream-shell (lib): line editor, commands, logical filesystem   ← pure
```

Each transition commits to SQLite before its output is sent. This mirrors the
PRD actor model in a small form. Later, a TypeScript actor on QuickJS replaces
`dream-shell`, behind the same `update` seam.

## Repo layout

```text
crates/dream/        binary
crates/dream-shell/  pure shell actor
web/                 index.html, terminal.js, style.css, vendor/xterm/, fonts/JetBrainsMono/
tests/e2e/           protocol e2e tests + harness (crate dream-e2e)
tests/browser/       Playwright tests
docs/                PRD.md, repo/ (spokes), research/, decisions/
scripts/             clean.py, release.py (Python 3.13, stdlib only)
loop/                runs.md, reviews/, escalations.md, cron.md
target/              every build and test output (gitignored)
```

## Runtime locations

`DREAM_HOME` defaults to `~/.config/dream/` on Linux and macOS, and to
`%APPDATA%\dream\` on Windows.

- `config.toml`: settings
- `computers/default/dream.db`: the journal and state of one computer

## Fonts

JetBrains Mono (SIL OFL 1.1), as variable woff2 files (regular and italic), in
`web/fonts/JetBrainsMono/` with `OFL.txt`. Ligatures are off in the terminal.
