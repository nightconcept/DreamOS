# Architecture

The long-term design is in [../PRD.md](../PRD.md) §3–§5. This spoke describes
what exists now. Update it when a crate, command or flag lands.

## MVP shape (v0.1.0)

```text
browser (web/: xterm.js)        agent (Claude Code, ...)
   │ HTTP / , WS /ws/terminal       │ dream mcp (stdio) ─▶ POST /rpc (token)
   ▼                                ▼
dream (binary): CLI, banner, server, RPC, SQLite store, Host impl   ← only I/O crate
   │  Input ─▶ update(state, input) ─▶ (state, effects)
   ▼
drsh (lib): line editor, rewrite to TS, QuickJS + drsh-stdlib.ts, renderer   ← no host I/O
   │  sys.* primitives (Host trait)
   ▼
Dream's own filesystem, processes and clock, provided by the dream crate
```

- **Humans and agents use the same path.** Terminal keystrokes and RPC calls
  both become shell inputs, in the same actor and the same journal.
- **drsh reads like Nushell and runs TypeScript.** Every command is a
  TypeScript function in `drsh-stdlib.ts`, and the command syntax is rewritten
  into calls to those functions. Commands pass `Value`s (records, lists,
  tables). See [drsh.md](drsh.md).
- **Userland tools** are `/apps/<name>/main.ts`. drsh loads them like stdlib
  commands. Each one is a pure function (args + input -> value) in a fresh
  QuickJS context with no ambient I/O. Effects such as writing a file happen through shell commands (`save`).
  Agents build tools inside Dream through MCP. This is how Dream dogfoods
  itself.
- **The coreutils are sealed.** `drsh-stdlib.ts` ships in the binary, is
  read-only at `/sys/drsh/`, and cannot be edited, extended or shadowed. New
  behavior comes from new tools with new names (`exa`, not a changed `ls`).
- **Apps** (`app({ init, update, view })`, PRD §5) keep state that persists.
  `view` returns a surface tree (`surface/1`, PRD §12). The browser renderer
  draws it in a pane beside the terminal, and UI events come back as
  messages. Apps never send HTML or JS.

Each transition commits to SQLite before its output is sent. This mirrors the
PRD actor model in a small form. Later, a TypeScript actor on QuickJS replaces
`drsh`, behind the same `update` seam.

## Repo layout

```text
crates/dream/        binary
crates/drsh/         the shell: editor, rewrite, QuickJS runtime, stdlib/*.ts
web/                 index.html, terminal.js, style.css, vendor/xterm/, fonts/JetBrainsMono/
tests/e2e/           protocol e2e tests + harness (crate dream-e2e)
tests/browser/       Playwright tests
docs/                PRD.md, repo/ (spokes), research/, decisions/
scripts/             clean.py, release.py (Python 3.13, stdlib only)
target/              every build and test output (gitignored)
```

## Crates and commands (now)

- `crates/dream`: the binary. Dependencies: tokio, axum (with `ws`), clap,
  serde_json.
  - `dream --version` prints `dream 0.1.0`.
  - `dream up --port <n> [--no-open] [--ready-json]` serves on `127.0.0.1`.
    `--port 0` lets the OS pick a port. `--ready-json` prints one line
    `{"url":"http://127.0.0.1:<port>"}` once it listens. `--no-open` is
    accepted (browser opening comes later). `--port` is required until F1-03 adds the
    default port. If `DREAM_HOME` is set, dream creates it.
  - `GET /` serves a minimal page titled `Dream`.
  - `/ws/terminal` is a WebSocket that echoes each text message back.
- `crates/drsh`: the shell library (empty so far).
- `tests/e2e` (crate `dream-e2e`): the harness (`src/lib.rs`) and the tests.
  Dependencies: tempfile, tungstenite, ureq, serde_json.

## Dream's filesystem (inside the OS)

Dream has its own layout. It is not POSIX (the PRD excludes POSIX
compatibility), but the names are familiar:

| Path | Holds |
|---|---|
| `/home` | Your files. The shell starts here. |
| `/apps` | Userland tools, one folder each, on the command path |
| `/sys` | Live read-only views: procs, history, info, `drsh/` (stdlib source), `apps.d.ts` |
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

The terminal font stack, vendored in `web/fonts/` with the licenses:

1. JetBrains Mono (SIL OFL 1.1): variable woff2, regular and italic. Ligatures
   are off.
2. Symbols Nerd Font Mono (MIT): powerline, devicons, codicons and Font Awesome
   glyphs, as a fallback, so the main font stays unpatched.
3. The system emoji font (Apple Color Emoji, Segoe UI Emoji or Noto Color
   Emoji). It is not shipped.

The xterm.js `unicode11` addon gives wide glyphs and emoji the right cell
width.
