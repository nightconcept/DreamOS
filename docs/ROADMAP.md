# ROADMAP

The build queue. The orchestrator (`/orchestrate`) works through it from top
to bottom. **Only the orchestrator edits `status:` lines.** Danny edits
everything else. An agent that thinks an item is wrong writes to
`.claude/loop/escalations.md`.

Target: **v0.1.0 MVP.** Run `dream`, and a vite-style banner prints and a
browser opens a web terminal into drsh, the Dream shell. Files and history survive a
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
- status: done
- deps: none
- model: sonnet
- done when:
  - The root `Cargo.toml` is a virtual workspace (`resolver = "3"`, edition 2024). `[workspace.package]` sets `version = "0.1.0"` and `license = "MIT OR Apache-2.0"`.
  - The members are `crates/dream` (bin), `crates/drsh` (lib) and `tests/e2e` (crate `dream-e2e`). `Cargo.lock` is committed.
  - `dream --version` prints `dream 0.1.0`.
  - `just build`, `just check` and `just test` pass. CI is green on Linux and Windows.

### F1-02 · e2e harness
- status: done
- deps: F1-01
- model: opus
- done when:
  - `tests/e2e` provides `Dream::start()`. It finds the built binary through `DREAM_BIN`, or `target/debug/dream[.exe]` if that is not set. It runs `dream up --port 0 --no-open --ready-json` with a temp `DREAM_HOME`, then reads the ready line `{"url": ...}`.
  - `Dream::restart()` reuses the same `DREAM_HOME`. Dropping a `Dream` kills the process.
  - `Dream::terminal()` opens the terminal WebSocket. `send(text)` and `expect(text, timeout)` work on its output stream. A timeout error prints the screen it received.
  - One e2e test starts `dream`, fetches `/`, and gets HTTP 200 with the page title `Dream`.
  - It works on Linux and Windows (CI).

### F1-03 · `dream up`: server, banner, open browser
- status: done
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
- status: done
- deps: F1-03
- model: opus
- done when:
  - `web/index.html` shows a full-window terminal using vendored xterm.js (`web/vendor/xterm/`, with its license). There is no bundler.
  - The font stack is vendored in `web/fonts/` with its licenses. It is JetBrains Mono (variable woff2, regular and italic, OFL), then Symbols Nerd Font Mono (MIT; powerline, devicons, codicons), then the system emoji font. Ligatures are off. The xterm.js `unicode11` addon is on, so wide glyphs and emoji take the right number of cells.
  - The page connects to `/ws/terminal`. Keystrokes go up and output comes down. It reconnects after a server restart without a page reload.
  - Colors come from `docs/repo/design.md`. The xterm theme loads from `web/theme/tokyo-night.json`. The page uses the semantic tokens in `web/theme/tokyo-night.css`, and no hex values are hard-coded elsewhere.
  - Tokyo Night Dark and Light are the defaults. `auto` follows the OS (`prefers-color-scheme`) and switches live when the OS changes. `theme = "auto" | "tokyo-night-dark" | "tokyo-night-light"` in `config.toml` overrides it.
  - For now, the server echoes the input lines back (the shell replaces this in F2).
  - Using the existing Playwright setup in `tests/browser` (from the `dream-screenshot` skill), add `playwright.config` with output in `target/browser/`. Add a test that opens the page, types `hello`, sees the echo, and saves `target/browser/screenshots/terminal-dark.png` and `terminal-light.png` (emulating each color scheme).
  - CI caches the Playwright browsers and runs this test on Linux and Windows.

### F1-05 · Theme in code
- status: done
- deps: F1-04
- model: sonnet
- done when:
  - `web/theme/tokyo-night.json` is the only place where colors are defined. A `build.rs` in `crates/drsh` generates `drsh::theme` from it: a `Role` enum (every role in the role table in `docs/repo/design.md`), `Role::ansi() -> u8`, and both palettes (hex, semantic tokens, ANSI 0–21) as `const` data.
  - The `dream up` banner takes its colors from `Role`. It hard-codes no ANSI codes.
  - A check fails the build if `tokyo-night.css` and `tokyo-night.json` disagree on any token or ANSI value. It is an e2e test of the shipped assets.
  - `docs/repo/design.md` says that code uses `drsh::theme::Role`, and never raw indices or hex.
  - e2e tests: the banner in a pseudo-TTY uses the role colors, and the generated palette matches the JSON.

### F1-06 · Alpine container image and container e2e
- status: done
- deps: F1-05
- model: opus
- done when:
  - `docker/Dockerfile` is a multi-stage build. A `rust:1.100.1-alpine` stage builds a static musl `dream`, and the final image is `alpine` (pinned) with only that binary. It runs as a non-root user, with `DREAM_HOME=/data` as a volume, exposes 7777, and has a `HEALTHCHECK` on `/`.
  - `dream up --host <addr>` binds the given address (default: loopback only, as now). The image runs `dream up --host 0.0.0.0 --no-open`.
  - `just docker` builds the image (`dream:dev`). `just docker-test` runs the container e2e suite.
  - The e2e harness gains `Dream::container()`. It runs the image with a temp volume and a free host port, reads the ready line from the container logs, and gives the same `get()` and `terminal()` API. Container e2e tests cover: the page serves, the terminal round-trips, the data persists in the volume across a container restart, and the process is non-root.
  - The tests skip with a clear message when Docker is not available. Locally, colima provides Docker.
  - CI has a `container` job on `ubuntu-latest` that builds the image (with layer caching) and runs `just docker-test`.
  - The image size is reported in the job summary. The target is under 30 MB.

### F1-07 · Terminal feel and accessibility basics
- status: done
- deps: F1-04
- model: sonnet
- done when:
  - `screen_reader = false` in `config.toml` (commented default) turns on xterm.js `screenReaderMode` when set to `true`. The value reaches the page through `/api/config`.
  - The page has `lang`, a meaningful `<title>`, and an accessible name on the terminal. The connection status badge is announced through an ARIA live region.
  - The cursor is a blinking bar in the accent color (xterm `cursorStyle: "bar"`, `cursorBlink: true`). `prefers-reduced-motion` turns off the blink and any other animation.
  - Playwright e2e tests cover screen-reader mode on and off (the accessibility tree contains the terminal rows), the live region announcing a disconnect, and reduced motion. An axe-core scan of the page has no serious or critical violations in either theme.

### F1-08 · Fix: Windows port fallback with a wildcard listener
- status: done
- deps: F1-04
- model: opus
- done when:
  - On Windows, when another process listens on `0.0.0.0:P` or `[::]:P` (without `SO_EXCLUSIVEADDRUSE`), `dream up` treats P as taken and moves to the next free port, as it already does on macOS and Linux. CI failure: `port_held_on_a_wildcard_address_falls_back_to_a_free_port` ("dream got port 61673, but 61673 was taken on 0.0.0.0"), run 47479793943.
  - The restart behavior from F1-04 still holds on every platform: a restart takes the same port over TIME_WAIT for IPv4 and IPv6 clients.
  - The per-platform reasoning in the `listen.rs` comment block and in `docs/repo/architecture.md` is updated, with links to the Windows socket documentation it relies on.
  - The GitHub CI `test` job is green on `windows-latest` and `ubuntu-latest` for the fix commit. The implementer may push the item branch and start the workflow with `workflow_dispatch` on that ref to prove it, since Windows cannot run locally.

### F1-09 · Premium terminal look (direction A, "Ghostty clean")
- status: done
- deps: F1-07
- model: opus
- done when:
  - Danny chose direction A from `docs/repo/terminal-look.md`: no chrome, a solid `bg`, generous padding and crisp type, at 15 px with flush-left text. The decision is recorded at the top of that doc.
  - `@xterm/addon-webgl` 0.19.0 is vendored as `web/vendor/xterm/addon-webgl.mjs` with `LICENSE-addon-webgl`, and has a row in `web/vendor/xterm/README.md`. It loads after `term.open()`. If loading throws or `onContextLoss` fires, the page disposes it and uses the DOM renderer. `document.body.dataset.renderer` is `"webgl"` or `"dom"`. Browser tests cover both paths, one of them forced.
  - The Terminal options are `fontSize: 15`, `lineHeight: 1.1`, `letterSpacing: 0`, `fontWeight: 400`, `fontWeightBold: 600`, `cursorInactiveStyle: "outline"`, `drawBoldTextInBrightColors: false` and `minimumContrastRatio` (see below). The F1-07 cursor settings are kept (bar, width 2, accent, blink off under reduced motion). A browser test reads `term.options` and checks each one.
  - Padding is `24px 28px 20px 28px`. Under 600 px wide it is `14px 12px 12px 14px` with a 13 px font. A 390×844 screenshot shows no horizontal scroll and no clipped glyph.
  - The scrollbar is an overlay slider, 4 px wide (6 px on hover) with a 2 px radius, colored from the `fg-subtle` and `fg-muted` tokens at run time. `--vscode-scrollbar-shadow` is transparent. No hex value is added outside `web/theme/`. The existing test that checks every vendored color is overridden still passes.
  - There is no top bar or window chrome. The F1-07 status badge, live region and its tests stay as they are.
  - `minimumContrastRatio` is reconciled with F2-01, which set it to 4.5 so that axe passes on the dark muted text (clock, build stamp). Either keep 4.5, or keep 1 and raise the muted-text role so that axe passes. Record the choice in `docs/repo/design.md`.
  - `document.title` follows OSC 0 and OSC 2 from the terminal (`term.onTitleChange`), and falls back to `Dream`.
  - Table borders render as continuous lines with WebGL. A screenshot shows a Nushell-style table written into the terminal by the test.
  - Screenshots `terminal-dark.png`, `terminal-light.png` and `terminal-phone.png` (390×844) look like `look-a-dark.png` and `look-a-light.png` from the study. The reviewer views them.
  - `just test` passes, including the axe-core scan in both themes.

### F1-10 · Fix: flaky start-error stderr in the e2e harness
- status: done
- deps: F1-08
- model: sonnet
- done when:
  - `start_error` in `tests/e2e/src/lib.rs` waits for the stderr drain thread to finish, after the child exits or is killed, before it reads the stderr buffer. A test that expects dream to fail at startup always sees dream's full stderr.
  - `bad_config_toml_gives_a_one_line_error_that_names_the_file` and every other start-error test pass 90 times out of 90 in a loop with 30 parallel copies. Before the fix, 24 of 90 failed (F1-08 review). The command for the loop is recorded in `docs/repo/testing.md`.
  - The harness never blocks forever: the join has a timeout, and on timeout the error message says so.

## F2 · drsh, the Dream shell

drsh reads like Nushell and runs TypeScript on QuickJS. Every command is a
TypeScript function in `drsh-stdlib.ts`. The full design is in
[docs/repo/drsh.md](repo/drsh.md). Every item below must match it.

### F2-01 · drsh crate, line editor and session
- status: done
- deps: F1-04
- model: opus
- done when:
  - `crates/drsh` exposes `Drsh::init() -> State` and `Drsh::update(state, Input, &mut dyn Host) -> (State, Vec<Effect>)`. `Host` is the trait for the `sys` primitives. drsh has no tokio, rusqlite, std::fs or std::net use.
  - Line editing works: insert, backspace, left and right, home and end, Ctrl-C (cancel the line), Ctrl-L (clear). Up and down walk the history.
  - Each new session starts with the greeting, and the prompt is the two-line Starship-style prompt. Both are specified in "Session start and prompt" in `docs/repo/drsh.md`: segments, glyphs, role colors, `❯` coloured by success or failure, the clock first on the info line, narrow-width behavior, and the `greeting` and segment toggles in `/config/shell.toml`.
  - The server routes terminal input through drsh and writes the output effects back.
  - e2e protocol tests cover each editing key, history navigation, the greeting (first boot and later sessions), the prompt after success and after failure, `took` shown only past 2 s, and the prompt at 60 and 120 columns.
  - Browser screenshots `target/browser/screenshots/shell-start-dark.png` and `shell-start-light.png` show a new session with the greeting, a successful line, a failed line and the prompt.
  - Build info follows "Build info" in `docs/repo/drsh.md`. The greeting, the `dream up` banner and `dream --version` all show the same string: `0.1.0 (YYYY-MM-DD <sha7>)` for a dev build, or `0.1.0` for a build from a release tag. e2e tests cover each place. The `dream --version` test changes because Danny changed the spec.

### F2-02 · TypeScript runtime and stdlib injection
- status: fixing
- deps: F2-01
- model: opus
- done when:
  - drsh embeds QuickJS (rquickjs) and strips TypeScript types with oxc. Each line runs in a fresh context that has the stdlib preloaded and only `sys` as host access, with time and memory limits.
  - `crates/drsh/stdlib/*.ts` is built into the binary and preloaded in every context. Each command's doc comment is its help text.
  - TypeScript lines work (`const x = 1 + 2`, then `x`). Session variables persist as `Value`s between lines.
  - A `Value` type (nothing, bool, int, float, string, filesize, duration, datetime, list, record, table) crosses the Rust and JS boundary losslessly.
  - A runaway loop is stopped with a clear error, and the session keeps working.
  - The JS engine sits behind an `Engine` trait, with QuickJS as the native implementation, so the browser build (F7) can supply its own. drsh's own code has no dependency that blocks `wasm32` (only the QuickJS implementation may).
  - The stdlib is sealed, as `docs/repo/drsh.md` describes: the prelude exports are frozen, and a declaration that takes a stdlib name (`const ls = 1`) fails with an error that suggests another name.
  - e2e tests cover a TypeScript line, persistence of variables, the loop limit, calling a stdlib function from TypeScript, and attempts to shadow or patch a stdlib command.

### F2-03 · Command syntax and the rewrite
- status: todo
- deps: F2-02
- model: opus
- done when:
  - The command syntax (`cmd arg --flag v | cmd2`) is rewritten into TypeScript calls, as `docs/repo/drsh.md` describes. Kebab-case names map to camelCase functions (`sort-by` becomes `sortBy`).
  - In predicates, a free identifier becomes a row column (`where size > 1kb` becomes `it => it.size > 1024`). Unit literals work.
  - Command syntax and TypeScript mix in one pipeline (`big | select name`).
  - Tab completes commands, flags and paths.
  - e2e tests cover the rewrite for pipelines, flags, predicates, units and mixing. Each test checks the result value, not the generated code.

### F2-04 · Rendering and errors
- status: todo
- deps: F2-03
- model: opus
- done when:
  - Tables render in Nushell's style: rounded borders, a `#` index column, colors for each type, fitted to the terminal width, with `…` truncation. Every color is an ANSI palette index from the role table in `docs/repo/design.md`, never a hex value, so output follows the theme. Records and lists render as `docs/repo/drsh.md` describes.
  - Errors render in Nushell's style: the name, the source line, and a `╰──` marker. TypeScript errors map back through the rewrite to the span the user typed.
  - e2e tests cover rendering at 80 and 120 columns, a parse error, a TypeScript runtime error, and an unknown command.

### F2-05 · Coreutils: files and system
- status: todo
- deps: F2-04
- model: opus
- done when:
  - The Files and System rows of the coreutils table in `docs/repo/drsh.md` are implemented as stdlib TypeScript, each returning structured values. Help text comes from the doc comments.
  - An e2e test for each command covers its normal use and one error case.

### F2-06 · Coreutils: filters, text, formats and math
- status: todo
- deps: F2-05
- model: opus
- done when:
  - The Filters, Text, Formats and Math rows of the coreutils table in `docs/repo/drsh.md` are implemented as stdlib TypeScript.
  - These pipelines work in e2e tests: `ls | where type == dir | sort-by name`, `open data.json | get items | length`, `cat notes.txt | lines | grep todo`, `ls | group-by type | columns`, and `ls | get size | math sum`.
  - An e2e test for each command covers its normal use.

## F3 · Filesystem and persistence

### F3-01 · Dream filesystem layout
- status: todo
- deps: F2-03
- model: opus
- done when:
  - A fresh computer boots with this layout, which is Dream's own and not POSIX:
    - `/home`: your files (persisted). The shell starts here.
    - `/apps`: userland tools, one folder for each tool (`/apps/<name>/`). These are on the command path.
    - `/sys`: live views that are read-only: `/sys/procs`, `/sys/history`, `/sys/info`, and `/sys/drsh/` (the stdlib source). They are made on demand and never stored.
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

### F3-03 · Hardening before agents connect
- status: todo
- deps: F3-02
- model: opus
- done when:
  - Every row in "Hardening backlog" in `docs/repo/threat-model.md` is fixed, or Danny moves it to after the MVP in that file, with a reason.
  - Each fix has an e2e test that fails without it. The backlog table records the item and test that closed each row.
  - At least: a cap on concurrent sessions with a clear message when full, and a stack and memory cost per session that is documented and bounded.

## F4 · Agent interface

Agents use the same operations as humans, through RPC, the CLI or MCP (PRD §13).

### F4-01 · RPC endpoint
- status: todo
- deps: F3-03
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

### F4-02 · MCP on the instance port, `dream run`, and the dream-instance skill
- status: todo
- deps: F4-01
- model: opus
- done when:
  - Each running Dream instance serves MCP on its own port at `/mcp`, using the MCP Streamable HTTP transport. It needs the same bearer token as `/rpc`. Its tools are `dream_run`, `dream_read`, `dream_write`, `dream_list` and `dream_info`, each with a one-line description and a JSON schema. They call the same operations as the RPC.
  - `dream mcp` is a thin stdio bridge for clients that only speak stdio. It finds the running instance through `DREAM_HOME/run.json` and the token, and forwards to that instance's `/mcp`. It holds no state of its own.
  - The repo's `.mcp.json` registers Dream for Claude Code sessions in this repo, through the port (the bridge if Claude Code needs stdio). A session can list the tools and call `dream_run` against a running `dream`.
  - `dream run "<line>" [--json]` runs a line on the running instance over the port, and prints the rendered text or the JSON value. If no instance is running, it says so and exits with code 1.
  - `.claude/skills/dream-instance/SKILL.md` explains how an agent talks into a Dream instance:
    - find it (`run.json`), authenticate (the token), and pick a path: MCP tools, RPC methods, or `dream run`
    - worked examples, the error codes, and the rule that agents act only through these primitives, never the host filesystem
  - `help agents` inside Dream says the same in five lines.
  - e2e tests cover:
    - an MCP client over HTTP that initializes, lists the tools and calls `dream_run`, with and without the token
    - the stdio bridge
    - `dream run` in both modes, and when no instance is running

## F5 · Userland tools, built inside Dream

A tool is a TypeScript file in `/apps`. drsh loads it like a stdlib command, so
tools need no separate runtime.

### F5-01 · Tools in /apps
- status: todo
- deps: F4-02
- model: opus
- done when:
  - `/apps/<name>/main.ts` exports `default command({ name, description, params, run(args, input) })`. It loads with the stdlib prelude and runs under the same sandbox and limits as a stdlib command.
  - A tool works in command syntax and from TypeScript: `ls | my-tool --top 3` and `myTool(ls(), { top: 3 })`.
  - An edit to `main.ts` takes effect on the next call, with no restart.
  - `help <tool>` and `which <tool>` show the description, the params and the source path.
  - A syntax error points at the line in `main.ts`, in drsh's error style.
  - A tool that takes a stdlib name (`/apps/ls/`) does not load. `apps` and `help` show why. A tool may call stdlib commands.
  - e2e tests cover a tool in a pipeline, args and flags, hot reload, an error report, and a rejected `/apps/ls` next to a working `/apps/exa` that calls `ls`.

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

## F6 · Apps and surfaces

This feature covers the PRD's Process interface (§5) and its declarative surface
protocol (§12). An app is a TypeScript actor with its own state and a view. Its
UI is data, and the trusted browser renderer draws it. Apps can never inject
HTML or JS.

### F6-01 · App contract (Process interface)
- status: todo
- deps: F5-02
- model: opus
- done when:
  - `/apps/<name>/main.ts` can export `default app({ name, init(), update(state, msg), view(state) })`. The types follow PRD §5, and they appear in `/sys/apps.d.ts`.
  - The state is a serializable `Value`. drsh validates it after every `update`, and it persists through the journal like everything else. A restart restores it.
  - Each `update` runs in a fresh QuickJS context, under the sandbox and limits of a stdlib command. A throwing `update` leaves the old state unchanged, shows the error, and the app keeps running.
  - `run <app>` starts an app. `ps` lists running apps. `kill <app>` stops one, and its state stays.
  - Agents can send messages through RPC (`app.send {app, msg}`) and read state (`app.state {app}`). Both are also MCP tools.
  - An edit to `main.ts` takes effect at the next message, and the state is kept (hot reload, PRD §10 in its simplest form).
  - e2e tests cover the lifecycle, a persisted state across a restart, a throwing update, hot reload, and RPC send and state.

### F6-02 · Surface protocol and renderer
- status: todo
- deps: F6-01
- model: opus
- done when:
  - `view(state)` returns a surface tree made of these primitives: `text`, `button`, `input`, `list`, `table`, `row`, `column` and `panel`. Each node has a stable id, and the schema is versioned (`surface/1`) and documented in `docs/repo/surfaces.md`.
  - drsh validates every tree. An unknown node, a bad prop, or raw HTML in it is rejected with an error. No surface path can inject HTML or JS.
  - The page shows a running app's surface in a pane beside the terminal. Several apps show as tabs. The renderer sends only the changed nodes. It uses the font stack and the surface/1 tokens from `docs/repo/design.md`, in both Tokyo Night themes, and it handles focus and keyboard access.
  - UI events (a click, an input change, a submit) become typed messages to `update`. They are recorded like any other input.
  - Commands can return a surface too: `ls | table --interactive` opens a sortable table pane.
  - Browser e2e tests (with screenshots) cover rendering each primitive, a click that changes state, an input submit, tabs with two apps, and a rejected bad tree.

### F6-03 · PRD first demo: an agent builds a counter app
- status: todo
- deps: F6-02
- model: opus
- done when:
  - Scripted e2e (an MCP client, with no LLM): write `/apps/counter/main.ts` (an app with + and − buttons), run it, click + in the browser three times and see `3`, change the source live to step by 2 and see the state kept, kill and restart `dream`, and see the counter come back with its state.
  - `help agents` walks through this flow as a tutorial.

## F7 · Dream in the browser (GitHub Pages)

The PRD lists a browser-contained mode (§16). It runs the same page and drsh
fully in the browser, with no server, and is published on GitHub Pages so
anyone can try Dream.

### F7-01 · Spike: drsh in WebAssembly
- status: todo
- deps: F6-03
- model: opus
- done when:
  - A decision record, `docs/decisions/0001-browser-runtime.md`, compares at least two options with measurements:
    - QuickJS built for `wasm32-wasip1` and run with a browser WASI shim
    - a browser-native `Engine` that runs the TypeScript in a sandboxed Web Worker
  - For each option it records the size, the cold-start time, the sandbox guarantees (no ambient I/O, limits) and the effort, and it recommends one.
  - A throwaway proof of concept runs `ls | where size > 1kb` in the browser with the recommended option. It is not merged.
  - The verdict is `NEEDS_DANNY`. Danny picks the option before F7-02 starts.

### F7-02 · Browser build
- status: blocked
- deps: F7-01
- model: opus
- done when:
  - `just web-build` produces a static site in `target/web/`: the same `web/` page, plus drsh compiled to WebAssembly with the engine Danny chose.
  - The page detects that no server is present and runs drsh in the browser. The filesystem layout and persistence use IndexedDB or OPFS. Files survive a reload.
  - The Tokyo Night themes, the fonts and the coreutils all behave as they do in the native build. Agent RPC and MCP are left out, and `help` says why.
  - Playwright e2e tests run the static site from a local static server: type commands, reload, and see the data persist, with screenshots in both themes.

### F7-03 · Publish to GitHub Pages
- status: blocked
- deps: F7-02
- model: sonnet
- done when:
  - A `pages` workflow builds `just web-build` and deploys it to GitHub Pages on each push to the dev branch, and later to `main`, with caching.
  - The README links to the live page.
  - A Playwright smoke test runs against the deployed URL after each deploy.

## F8 · Polish and release

### F8-01 · UX pass from Danny's feedback
- status: blocked
- deps: F7-03
- model: opus
- done when:
  - Danny fills this in from the screenshots.

### F8-02 · Release v0.1.0
- status: blocked
- deps: F8-01
- model: sonnet
- done when:
  - The README's quick start is checked by hand on macOS, and has a screenshot.
  - Danny runs `just release 0.1.0`.

## Later (after the MVP)

- An in-Dream editor, and a Dream-side TypeScript checker
- A dev container for running the loop itself (colima)
- PRD M0: tools in WASM on Wasmtime, actors with state, ports and effects
- A deterministic simulator, fault injection and replay (PRD §9)
- Capabilities, crash bundles, kernel replacement, the Apollo desktop
