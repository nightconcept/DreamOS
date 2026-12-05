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
  - Using the existing Playwright setup in `tests/browser` (from the `dream-screenshot` skill), add `playwright.config` with output in `target/browser/`. Add a test that opens the page, types `hello`, sees the echo, and saves `target/browser/screenshots/terminal.png`.
  - CI caches the Playwright browsers and runs this test on Linux and Windows.

## F2 · Dream shell (Nushell-style)

The shell follows Nushell: commands pass structured values (records, lists and
tables), not text. Text is only how a value looks at the end of a pipeline.

### F2-01 · Shell actor, values and line editor
- status: todo
- deps: F1-04
- model: opus
- done when:
  - `dream-shell` exposes `Shell::init() -> State` and `Shell::update(state, Input) -> (State, Vec<Effect>)`. It has no I/O dependencies: no tokio, no rusqlite, no std::fs or std::net use.
  - A `Value` type covers nothing, bool, int, float, string, filesize, duration, datetime, list, record and table, and serializes to and from JSON losslessly.
  - Line editing works: insert, backspace, left and right, home and end, Ctrl-C (cancel the line), Ctrl-L (clear). Up and down walk the history. Tab completes command names and paths.
  - The prompt shows the current directory (`dream:/home $ `).
  - The server routes terminal input through the shell and writes the output effects back.
  - e2e protocol tests cover each editing key, history and completion.

### F2-02 · Pipelines and table rendering
- status: todo
- deps: F2-01
- model: opus
- done when:
  - The parser handles pipelines (`a | b | c`), quoted strings, numbers with units (`10kb`, `5sec`), and column paths (`$it.name`).
  - Tables render in Nushell's style: rounded borders, a `#` index column, a header row, and colors for each type. The width fits the terminal, and wide tables truncate with `…`.
  - Records render as two-column key and value tables. Lists render as indexed tables.
  - Parse errors and command errors render in Nushell's style: the error name, the source line, and a `╰──` marker under the span that caused it.
  - e2e tests cover rendering at 80 and 120 columns, and an error for an unknown command and for a bad argument.

### F2-03 · Core commands and filters
- status: todo
- deps: F2-02
- model: opus
- done when:
  - These filesystem commands return structured values: `ls` (a table of name, type, size and modified), `cd`, `pwd`, `mkdir`, `rm`, `mv`, `cp`, `open` (parses `.json` and `.toml`, otherwise gives a string), and `save` (writes the pipeline input to a file).
  - These filters work: `where <cond>`, `sort-by`, `select`, `get`, `first`, `last`, `length`, `reverse`, `each { }`, `to json`, `from json`, `lines`.
  - These others work: `echo`, `help` (with `help <cmd>`), `clear`, `history`, `ps`.
  - e2e tests cover each command, plus these pipelines: `ls | where type == dir | sort-by name`, `open data.json | get items | length`, and `"hi" | save /tmp/a.txt`.

## F3 · Filesystem and persistence

### F3-01 · Dream filesystem layout
- status: todo
- deps: F2-03
- model: opus
- done when:
  - A fresh computer boots with this layout, which is Dream's own and not POSIX:
    - `/home`: your files (persisted). The shell starts here.
    - `/apps`: userland tools, one folder for each tool (`/apps/<name>/`). These are on the command path.
    - `/sys`: live views that are read-only: `/sys/procs`, `/sys/history`, `/sys/info`. They are made on demand and never stored.
    - `/config`: the shell and system config (`/config/shell.toml`).
    - `/tmp`: scratch space, empty at each boot.
  - Writes to `/sys` fail with a clear error.
  - `help paths` explains the layout in five lines.
  - e2e tests cover the layout on boot, `/sys` being read-only, and `/tmp` being cleared on restart.

### F3-02 · SQLite journal and restart
- status: todo
- deps: F3-01
- model: opus
- done when:
  - Each shell transition commits atomically to `computers/default/dream.db` (SQLite, WAL, `synchronous=FULL`) before its output is sent. Only the `dream` crate writes to it.
  - After a restart, `/home`, `/apps`, `/config`, the history and the current directory are all restored.
  - e2e test: write files, kill the process with SIGKILL (or TerminateProcess on Windows), restart, and check that every committed file is back.
  - A second browser tab attaches to the same computer and sees the same files.

## F4 · Agent interface

Agents use the same operations as humans, through RPC, the CLI or MCP (PRD §13).

### F4-01 · RPC endpoint
- status: todo
- deps: F3-02
- model: opus
- done when:
  - `POST /rpc` speaks JSON-RPC 2.0 with these methods:
    - `shell.run {line}`: returns `{value, text}`. The value is structured JSON, and the text is the rendered output.
    - `fs.read`, `fs.write`, `fs.list`, `fs.remove`.
    - `sys.info`.
  - Each call needs the bearer token from `DREAM_HOME/token` (created at first boot, file mode 0600 where supported). Without it, the call gets HTTP 401.
  - On start, `dream` writes `DREAM_HOME/run.json` with the URL and process id, and removes it on a clean exit.
  - Agent calls go through the same shell actor and journal as the terminal does, so their changes persist and show up in the web terminal.
  - e2e tests cover every method, the 401 case, and a change made over RPC that becomes visible to the terminal.

### F4-02 · `dream run` and `dream mcp`
- status: todo
- deps: F4-01
- model: opus
- done when:
  - `dream run "<line>" [--json]` runs a line on the running computer (found through `run.json`), and prints the rendered text or the JSON value. If no computer is running, it says so and exits with code 1.
  - `dream mcp` is a stdio MCP server that forwards to the RPC. Its tools are `dream_run`, `dream_read`, `dream_write`, `dream_list` and `dream_info`, each with a one-line description and a JSON schema.
  - The repo's `.mcp.json` registers `dream mcp`, so Claude Code sessions in this repo can drive Dream.
  - `help agents` explains how to connect an agent.
  - e2e tests cover `dream run` in both modes, and an MCP client that lists the tools and calls `dream_run`.

## F5 · Userland tools, built inside Dream

Tools are TypeScript, as the PRD requires for userspace, and run on QuickJS.
Each tool is a pure function: arguments and pipeline input go in, and a value
comes out. Side effects go through shell commands such as `save`. This is the
first form of the PRD's functional actors.

### F5-01 · TypeScript tool runtime
- status: todo
- deps: F4-02
- model: opus
- done when:
  - A tool is `/apps/<name>/main.ts`, which exports `default command({ name, description, params, run(args, input) })`. `params` declares the flags and positional arguments with their types.
  - The `dream` crate strips the types (with oxc) and runs the tool in a fresh QuickJS context for each call. The context has no ambient I/O: no fs, no network, no clock. It has time and memory limits. A runaway loop is stopped with a clear error, and the shell keeps working.
  - Values cross the boundary as `Value` JSON, so a tool works in pipelines: `ls | my-tool | where …`.
  - An edit to `main.ts` takes effect on the next call, with no restart (hot reload).
  - `help <tool>` shows the tool's description and params.
  - A syntax or type-strip error is shown in Nushell's error style, pointing at the line in `main.ts`.
  - e2e tests cover a tool in a pipeline, args and flags, hot reload, the runaway-loop limit, and an error report.

### F5-02 · Build tools from inside Dream
- status: todo
- deps: F5-01
- model: opus
- done when:
  - `new tool <name>` scaffolds `/apps/<name>/main.ts` from a commented template that runs as is.
  - `apps` lists the installed tools as a table: name, description and modified.
  - `/sys/apps.d.ts` is a generated, read-only file with the `dream` module types, for agents and editors.
  - `help agents` documents this workflow for agents: discover with `apps` and `help`, write with `dream_write`, run with `dream_run`, then fix and repeat.
  - Dogfood e2e test: an MCP client (scripted, with no LLM) writes `/apps/wordcount/main.ts`, then runs `open /home/notes.txt | wordcount` and gets a table of word counts.
  - From this item on, new userland tools are built inside Dream through MCP, not in Rust. This note is added to `docs/repo/agent-rules.md`.

## F6 · Polish and release

### F6-01 · UX pass from Danny's feedback
- status: blocked
- deps: F5-02
- model: opus
- done when:
  - Danny fills this in from the screenshots.

### F6-02 · Release v0.1.0
- status: blocked
- deps: F6-01
- model: sonnet
- done when:
  - The README's quick start is checked by hand on macOS, and has a screenshot.
  - Danny runs `just release 0.1.0`.

## Later (after the MVP)

- Move the core commands (`ls`, `where`, …) out of Rust into TypeScript tools in
  `/apps`, built inside Dream
- An in-Dream editor, and a Dream-side TypeScript checker
- A dev container for the loop (colima, `docker/`)
- PRD M0: tools in WASM on Wasmtime, actors with state, ports and effects
- A deterministic simulator, fault injection and replay (PRD §9)
- Capabilities, crash bundles, kernel replacement, the Apollo desktop
