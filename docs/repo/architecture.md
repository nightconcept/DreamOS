# Architecture

The long-term design is in [../PRD.md](../PRD.md) §3–§5. This spoke describes
what exists now. Update it when a crate, command or flag lands.

## MVP shape (v0.1.0)

```text
browser (web/: xterm.js)        agent (Claude Code, ...)
   │ HTTP / , WS /ws/terminal       │ dream mcp (stdio) ─▶ POST /rpc (token)
   ▼                                ▼
dream (binary): CLI, banner, server, RPC, SQLite store, QuickJS tool runner  ← only I/O crate
   │  Input ─▶ update(state, input) ─▶ (state, effects)
   ▼
dream-shell (lib): parser, Values, Nushell-style commands, filesystem   ← pure
```

- **Humans and agents use the same path.** Terminal keystrokes and RPC calls
  both become shell inputs, in the same actor and the same journal.
- **The shell follows Nushell.** Commands pass `Value`s (records, lists,
  tables). Text appears only when the final value is rendered.
- **Userland tools** are `/apps/<name>/main.ts`. Each one is a pure function
  (args + input -> value) that runs in a fresh QuickJS context with no ambient
  I/O. Effects such as writing a file happen through shell commands (`save`).
  Agents build tools inside Dream through MCP. This is how Dream dogfoods
  itself.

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

## Dream's filesystem (inside the OS)

Dream has its own layout. It is not POSIX (the PRD excludes POSIX
compatibility), but the names are familiar:

| Path | Holds |
|---|---|
| `/home` | Your files. The shell starts here. |
| `/apps` | Userland tools, one folder each, on the command path |
| `/sys` | Live read-only views: procs, history, info, `apps.d.ts` |
| `/config` | Shell and system config |
| `/tmp` | Scratch space, empty at each boot |

## Runtime locations (on the host)

`DREAM_HOME` defaults to `~/.config/dream/` on Linux and macOS, and to
`%APPDATA%\dream\` on Windows.

- `config.toml`: settings
- `computers/default/dream.db`: the journal and state of one computer
- `token`: the RPC bearer token (0600)
- `run.json`: the URL and process id of the running computer (removed on exit)

## Fonts

JetBrains Mono (SIL OFL 1.1), as variable woff2 files (regular and italic), in
`web/fonts/JetBrainsMono/` with `OFL.txt`. Ligatures are off in the terminal.
