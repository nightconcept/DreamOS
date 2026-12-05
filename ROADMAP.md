# ROADMAP

The build queue. The orchestrator (`/orchestrate`) works through it from top
to bottom. **Only the orchestrator edits `status:` lines.** Danny edits
everything else. An agent that thinks an item is wrong writes to
`loop/escalations.md`.

Target: **v0.1.0 MVP.** Run `dream`, and a vite-style banner prints and a
browser opens a web terminal into the Dream shell. Files and history survive a
restart.

## Item format

```markdown
### <ID> · <title>
- status: todo | implementing | reviewing | fixing | done | blocked | escalated
- deps: <ids> | none
- model: opus | sonnet          (implementer model; reviewer is always opus)
- done when:
  - <checkable bullet, proven by an e2e test or a command>
```

A feature (`## F<n>`) is done when all its items are done. Then the
orchestrator pushes the dev branch and pings Danny with screenshots.

---

## F1 · Walking skeleton

### F1-01 · Workspace and dream binary
- status: todo
- deps: none
- model: sonnet
- done when:
  - The root `Cargo.toml` is a virtual workspace (`resolver = "3"`, edition 2024). `[workspace.package]` sets `version = "0.1.0"` and `license = "MIT OR Apache-2.0"`.
  - The members are `crates/dream` (bin), `crates/dream-shell` (lib) and `tests/e2e` (crate `dream-e2e`). `Cargo.lock` is committed.
  - `dream --version` prints `dream 0.1.0`.
  - `just build`, `just check` and `just test` pass. CI is green on Linux and Windows.

### F1-02 · e2e harness
- status: todo
- deps: F1-01
- model: opus
- done when:
  - `tests/e2e` provides `Dream::start()`. It finds the built binary through `DREAM_BIN`, or `target/debug/dream[.exe]` if that is not set. It runs `dream up --port 0 --no-open --ready-json` with a temp `DREAM_HOME`, then reads the ready line `{"url": ...}`.
  - `Dream::restart()` reuses the same `DREAM_HOME`. Dropping a `Dream` kills the process.
  - `Dream::terminal()` opens the terminal WebSocket. `send(text)` and `expect(text, timeout)` work on its output stream. A timeout error prints the screen it received.
  - One e2e test starts `dream`, fetches `/`, and gets HTTP 200 with the page title `Dream`.
  - It works on Linux and Windows (CI).

### F1-03 · `dream up`: server, banner, open browser
- status: todo
- deps: F1-02
- model: opus
- done when:
  - `dream` with no subcommand is the same as `dream up`.
  - It serves on `localhost:7777` by default, or on the next free port if 7777 is taken, and prints a banner like vite's: the version, the ready time in ms, a `➜  Local:` URL line, and a `➜  Data:` path line.
  - It opens the default browser, unless `--no-open` is set.
  - `DREAM_HOME` defaults to `~/.config/dream` on Linux and macOS and `%APPDATA%\dream` on Windows. It creates `config.toml` (commented defaults) and `computers/default/`.
  - Ctrl-C shuts down cleanly with exit code 0.
  - `--dev` serves `web/` from disk and pushes a reload event to the page when a file in it changes. Without `--dev`, the binary serves the `web/` assets that are embedded in it.
  - e2e tests cover the banner fields, the port fallback, `DREAM_HOME` creation, and clean shutdown.

### F1-04 · Web terminal page
- status: todo
- deps: F1-03
- model: opus
- done when:
  - `web/index.html` shows a full-window terminal using vendored xterm.js (`web/vendor/xterm/`, with its license). There is no bundler.
  - JetBrains Mono variable woff2 files (regular and italic) are vendored in `web/fonts/JetBrainsMono/` with `OFL.txt`. The terminal uses them, with ligatures off.
  - The page connects to `/ws/terminal`. Keystrokes go up and output comes down. It reconnects after a server restart without a page reload.
  - For now, the server echoes the input lines back (the shell replaces this in F2).
  - `tests/browser` is set up with Playwright (pinned in `package.json`, output in `target/browser/`). A test opens the page, types `hello`, sees the echo, and saves `target/browser/screenshots/terminal.png`.
  - CI caches the Playwright browsers and runs this test on Linux and Windows.

## F2 · Dream shell

### F2-01 · Shell actor and line discipline
- status: todo
- deps: F1-04
- model: opus
- done when:
  - `dream-shell` exposes `Shell::init() -> State` and `Shell::update(state, Input) -> (State, Vec<Effect>)`. It has no I/O dependencies: no tokio, no rusqlite, no std::fs or std::net use.
  - Line editing works: insert, backspace, left and right, home and end, Ctrl-C (cancel the line), Ctrl-L (clear). Up and down walk the history.
  - The prompt shows the current directory (`dream:/home $ `).
  - The server routes terminal input through the shell and writes the output effects back.
  - e2e protocol tests cover each editing key and history navigation.

### F2-02 · Logical filesystem and core commands
- status: todo
- deps: F2-01
- model: opus
- done when:
  - These commands work: `help`, `echo`, `pwd`, `cd`, `ls`, `cat`, `mkdir`, `write <file> <text>`, `rm`, `clear`, `history`, `ps`.
  - The files are Dream's own logical filesystem in shell state. The commands never touch the host filesystem.
  - Errors are clear one-line messages in red. An unknown command suggests `help`.
  - `help` lists every command with a one-line description.
  - An e2e test for each command covers its normal use and one error case.

## F3 · Persistence

### F3-01 · SQLite journal and restart
- status: todo
- deps: F2-02
- model: opus
- done when:
  - Each shell transition commits atomically to `computers/default/dream.db` (SQLite, WAL, `synchronous=FULL`). Only the `dream` crate writes to it.
  - After a restart, the filesystem, the history and the current directory are all restored.
  - e2e test: write files, kill the process with SIGKILL (or TerminateProcess on Windows), restart, and check that every committed file is back.
  - A second browser tab attaches to the same computer and sees the same files.

## F4 · Polish and release

### F4-01 · UX pass from Danny's feedback
- status: blocked
- deps: F3-01
- model: opus
- done when:
  - Danny fills this in from the F3 screenshots.

### F4-02 · Release v0.1.0
- status: blocked
- deps: F4-01
- model: sonnet
- done when:
  - `README.md` has a quick start (install, `dream`, screenshot).
  - Danny runs `just release 0.1.0`.

## Later (after the MVP)

- A dev container for the loop (colima, `docker/`)
- PRD M0: Wasmtime and QuickJS spikes, the TypeScript actor runtime, then
  moving `dream-shell` to a TypeScript actor
- A deterministic simulator, fault injection and replay (PRD §9)
- Capabilities, crash bundles, hot reload, Apollo desktop
