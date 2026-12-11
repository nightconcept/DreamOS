# ROADMAP

The build queue. The orchestrator (`/orchestrate`) works through it from top
to bottom. **Only the orchestrator edits `status:` lines.** Danny edits
everything else. An agent that thinks an item is wrong writes to
`.claude/loop/escalations.md`.

Target: **v0.1.0 MVP, the self-hosting threshold** (decision 0007). It is not a
shippable product. It is the point where Dream can start to be built from inside
itself. Claude Code runs outside Dream, its session is shown in Dream's chat
box, and it works through Dream's port only (decision 0008). Through that port
it can build and install userland apps, and it can change the WASM kernel. The
supervisor then swaps the DreamKernel live, or refuses it or rolls it back, without
losing any state.

Items run in file order. IDs are stable labels, not the order.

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

drsh is a Nushell-style pipeline language, parsed and evaluated natively in
Rust. The coreutils are sealed Rust builtins. TypeScript is only for userland
apps, which run on QuickJS when a pipeline calls them. The full design is in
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

### F2-02 · Pipeline language: parser and evaluator
- status: done
- deps: F2-01
- model: opus
- done when:
  - drsh parses and evaluates each line natively in Rust, in `crates/drsh`, with the grammar in "The pipeline language" in `docs/repo/drsh.md`: commands with positional args and `--flags`, pipelines `|`, literals (strings, ints, floats, bools, `null`), unit literals (`1kb`, `5sec`), lists, records, subexpressions `( … )`, and `each { |it| … }` blocks.
  - `let x = <pipeline>` stores a session variable, and `$x` reads it. Column paths work (`$x.name.0`). Session variables are `Value`s kept in Rust, and they persist between lines. A line that fails changes no variable.
  - `where` takes row conditions with comparison, boolean and arithmetic operators. A bare identifier is a column of the current row, and a variable is always `$name`.
  - The parser has explicit limits on nesting depth and input size. A line past a limit fails with a clean one-line error, and the session keeps working.
  - This evaluator replaces the interim evaluator (`eval.rs`). `echo` and `sleep` keep working.
  - e2e tests cover each grammar form, `let` and `$x` across lines, column paths, row conditions, `each` blocks and unit literals. Hostile tests send deep nesting of every bracket kind and huge inputs: a crafted line never crashes the process, and another session still answers.

### F2-03 · Rendering and errors
- status: done
- deps: F2-02
- model: opus
- done when:
  - Tables render in Nushell's style: rounded borders, a `#` index column, colors for each type, fitted to the terminal width, with `…` truncation. Every color comes from `drsh::theme::Role` (an ANSI palette index from the role table in `docs/repo/design.md`), never a hex value, so output follows the theme. Records and lists render as `docs/repo/drsh.md` describes.
  - Errors render in Nushell's style: the name, the source line, and a `╰──` marker. The span comes straight from the parser.
  - e2e tests cover rendering at 80 and 120 columns, a parse error, a runtime error, and an unknown command.

### F2-04 · Builtins: files and system
- status: done
- deps: F2-03
- model: opus
- done when:
  - The Files and System rows of the builtins table in `docs/repo/drsh.md` are implemented as Rust builtins, each returning structured values. `help <cmd>` shows each builtin's help text, which lives in Rust.
  - An e2e test for each command covers its normal use and one error case.

### F2-07 · Greeting: no first-boot line
- status: done
- deps: F2-01
- model: sonnet
- done when:
  - A first boot shows only the greeting's first line (the crescent, `DreamOS` and the build info), with no second line. The `Welcome. This is a fresh computer.` text is gone from the code. Later sessions still show `Last login: … from <client>`.
  - The F2-01 e2e test `first_session_greets_a_fresh_computer` and the browser screenshots change to the new spec (Danny removed the line).

### F2-05 · Builtins: filters, text, formats and math
- status: done
- deps: F2-04
- model: opus
- done when:
  - `echo` follows Nushell: `echo a b` gives a list (decision 0006). The F2-01 tests that relied on joining with spaces are updated to the new spec.
  - The Filters, Text, Formats and Math rows of the builtins table in `docs/repo/drsh.md` are implemented as Rust builtins.
  - These pipelines work in e2e tests: `ls | where type == dir | sort-by name`, `open data.json | get items | length`, `cat notes.txt | lines | grep todo`, `ls | group-by type | columns`, and `ls | get size | math sum`.
  - An e2e test for each command covers its normal use.

### F2-06 · App runtime: TypeScript apps on QuickJS
- status: done
- deps: F2-05
- model: opus
- note: Reuses the QuickJS sandbox work on branch app-runtime/base (reviews F2-06-pre-r1.md and F2-06-pre-r2.md list the hardening it must keep); the per-line TypeScript evaluation on that branch is removed.
- done when:
  - Values with no JSON form (`Infinity`, `NaN` from float arithmetic) are handled at the app boundary: they are rejected with a clear error, or given a documented encoding, and never break the round trip.
  - An app is `main.ts` that exports `default command({ name, description, params, run(args, input) })`, as "Apps" in `docs/repo/drsh.md` describes. Until F3, the app directory is the interim host folder `DREAM_HOME/computers/default/apps/<name>/main.ts`. F5 moves it into the logical `/apps`.
  - An app works in a pipeline like a builtin: `ls | where size > 1kb | wordcount`.
  - drsh runs an app only when a pipeline calls it: on QuickJS through the `Engine` trait, in a fresh sandboxed context for each call, with types stripped by oxc. drsh's own code has no dependency that blocks `wasm32` (only the QuickJS implementation may).
  - Each call has time and memory limits, a recorded clock, no ambient I/O and a panic guard. It runs on a dedicated thread with a large stack. The app gets copies of its args and pipeline input as `Value`s, and returns a `Value`. Input past a size limit for each call fails with a clear error.
  - No app may take a builtin's name. Such an app does not load, and the error suggests another name.
  - e2e tests cover an app in a pipeline, args and flags, a copy that the app changes without changing the caller's value, the time and memory limits, the recorded clock, a rejected builtin name, and the hostile cases from those reviews that still apply to apps (deep nesting in app source, runaway loops in several sessions, out-of-memory paths, patched built-ins, host clock paths). Each ends with one error line and a working session.

## F3 · Filesystem and persistence

### F3-01 · Dream filesystem layout
- status: done
- deps: F2-03
- model: opus
- done when:
  - A fresh computer boots with this layout, which is Dream's own and not POSIX:
    - `/home`: your files (persisted). The shell starts here.
    - `/apps`: userland TypeScript apps, one folder for each app (`/apps/<name>/main.ts`). These are on the command path.
    - `/sys`: live views that are read-only: `/sys/procs`, `/sys/history` and `/sys/info`. They are made on demand and never stored.
    - `/config`: the shell and system config (`/config/shell.toml`).
    - `/tmp`: scratch space, empty at each boot.
  - Writes to `/sys` fail with a clear error.
  - `help paths` explains the layout in five lines.
  - e2e tests cover the layout on boot, `/sys` being read-only, and `/tmp` being cleared on restart.

### F3-02 · SQLite journal and restart
- status: done
- deps: F3-01
- model: opus
- done when:
  - All persistence goes through a `Store` trait in the `dream` crate (decision 0005), with SQLite as the only backend. A conformance suite runs against every backend and covers atomic commit, SIGKILL durability at each commit boundary, the F2-04 concurrency rule, limits and restart recovery. The SQLite backend passes it.
  - The storage follows decision record `docs/decisions/0001-storage.md`: an ordered journal of inputs, and atomic per-line commits that keep the F2-04 concurrency rule. A flat file table is allowed if its schema leaves room for tree nodes and revision records without a breaking migration.
  - Each shell transition commits atomically to `computers/default/dream.db` (SQLite, WAL, `synchronous=FULL`) before its output is sent. Only the `dream` crate writes to it.
  - After a restart, `/home`, `/apps`, `/config`, the history and the current directory are all restored.
  - e2e test: write files, kill the process with SIGKILL (or TerminateProcess on Windows), restart, and check that every committed file is back.
  - `tmp_is_empty_after_a_restart` (from F3-01) proves the clearing: it writes to `/tmp` and `/home`, restarts, and finds `/tmp` empty while `/home` is kept. The interim host files for last login and the old host `shell.toml` are gone; last login lives in the store.
  - A second browser tab attaches to the same computer and sees the same files.

### F3-03a · Hardening: shell language, rendering and help
- status: done
- deps: F3-02
- model: opus
- area: rows from F2-02, F2-03 and F2-05, plus the F2-04 and F3-01 rows about typo hints, help, `which`, short flags and doc comments
- done when:
  - For every backlog row in this item's area (the "Hardening backlog" table in `docs/repo/threat-model.md`), either fix it, or propose moving it past the MVP, with a one-line reason, under a `Proposed after MVP` list in the item's report. The orchestrator collects those proposals and asks Danny in one batch. Danny's decision is recorded in the table.
  - Each fix has an e2e test that fails without it. The table records the item and test that closed each row (a `Closed by` column).
  - No fix weakens an existing test or the threat model's P0 and P1 rules. Decision 0006 decides UX choices.

### F3-03b · Hardening: filesystem, store, sessions and concurrency
- status: done
- deps: F3-02
- model: opus
- area: the F2-04, F3-01 and F3-02 rows about locks, commit caps, `du`, sync cost, journal growth, panic-reused state and fault hooks; the F2-02 row about total variable memory; the F2-06-pre rows about the session cap and the 256 MiB stack; history shared across sessions (Nushell, decision 0006)
- done when:
  - For every backlog row in this item's area (the "Hardening backlog" table in `docs/repo/threat-model.md`), either fix it, or propose moving it past the MVP, with a one-line reason, under a `Proposed after MVP` list in the item's report. The orchestrator collects those proposals and asks Danny in one batch. Danny's decision is recorded in the table.
  - Each fix has an e2e test that fails without it. The table records the item and test that closed each row (a `Closed by` column).
  - No fix weakens an existing test or the threat model's P0 and P1 rules. Decision 0006 decides UX choices.
  - At least: a cap on concurrent sessions with a clear message when full; a documented, bounded stack and memory cost per session; journal and history retention under an explicit policy (PRD D-05).

### F3-03c · Hardening: app runtime
- status: done
- deps: F3-02
- model: opus
- area: every F2-06 and F2-06-pre row (stuck calls, counters, Ctrl-C paste, key handling, `eval`/`Function`, the deterministic time budget, host time zone, raw app output, error kinds, flags)
- done when:
  - For every backlog row in this item's area (the "Hardening backlog" table in `docs/repo/threat-model.md`), either fix it, or propose moving it past the MVP, with a one-line reason, under a `Proposed after MVP` list in the item's report. The orchestrator collects those proposals and asks Danny in one batch. Danny's decision is recorded in the table.
  - Each fix has an e2e test that fails without it. The table records the item and test that closed each row (a `Closed by` column).
  - No fix weakens an existing test or the threat model's P0 and P1 rules. Decision 0006 decides UX choices.

### F3-03d · Hardening: UI, container and test infrastructure
- status: done
- deps: F3-02
- model: sonnet
- area: the F1-06 (`--host ::` banner, healthcheck port), F1-09 (WebGL test skips on CI), F2-01 (prompt repaint after resize), F2-03 (device pixel ratio 2–3 test) and F3-02 (greeting after reconnect) rows, plus the F2-06 r2 row "a session does not see `kill` until its queued keys have run" (the fix is in the session loop, `session.rs`)
- done when:
  - For every backlog row in this item's area (the "Hardening backlog" table in `docs/repo/threat-model.md`), either fix it, or propose moving it past the MVP, with a one-line reason, under a `Proposed after MVP` list in the item's report. The orchestrator collects those proposals and asks Danny in one batch. Danny's decision is recorded in the table.
  - Each fix has an e2e test that fails without it. The table records the item and test that closed each row (a `Closed by` column).
  - No fix weakens an existing test or the threat model's P0 and P1 rules. Decision 0006 decides UX choices.
  - A browser test runs at device pixel ratio 2, and the terminal fits the viewport there.

### F3-04 · `verify-dream`: one way for agents to drive Dream
- status: done
- deps: F3-02
- model: opus
- done when:
  - A repo skill `.claude/skills/verify-dream/` gives exact Launch (temp `DREAM_HOME`, free port, `--no-open`), Doctor (healthy and ready), Drive (send lines through the terminal socket and the browser page), Evidence (transcripts and screenshots under `target/verify/`) and Cleanup (no process, port or folder left) steps, with helper scripts that run on macOS, Linux and Windows.
  - A feature map, `.claude/skills/verify-dream/features/`, has one file per user-facing feature (the shell and its builtin families, apps, files and persistence, sessions and history, the look, limits and errors). Each file states how to drive the feature and what output proves it works.
  - The skill was followed once end to end, and the evidence survived the cleanup. An e2e test runs the helper scripts so they cannot rot.
  - The reviewer skill, the implementer skill and `docs/repo/testing.md` point to it.

### F3-05 · One backlog file per row
- status: done
- deps: F3-03c, F3-03d
- model: sonnet
- done when:
  - The hardening backlog moves out of the single table in `docs/repo/threat-model.md` into one file per row (`docs/repo/backlog/<from>-<n>.md`, with from, finding, severity, closed by and decision fields). Two items that close different rows can no longer conflict.
  - A script (`scripts/backlog.py`, also `just backlog`) renders the table in the threat model from those files, and an e2e test fails when the rendered table and the files disagree.
  - Every existing row moves over unchanged, with its `Closed by` value. The orchestrate skill's merge step writes new P2s as files.

### F3-07 · Fix: flaky pixel-ratio browser test
- status: done
- deps: F3-03d
- model: sonnet
- done when:
  - `tests/browser/pixel-ratio.spec.mjs` ("device pixel ratio 2, desktop … (dom renderer)") waits for an observable condition that the last column is drawn, not for time, before it reads pixels. It failed twice: `probe.last` was `[233,233,237,255]` where `probe.first` was `[72,94,48,255]`.
  - The spec passes 30 runs in a row locally (`--repeat-each 30`) and on the CI run of the final commit. No assertion is weakened.

### F3-06 · `;` separates commands
- status: done
- deps: F3-02
- model: sonnet
- done when:
  - `;` ends a pipeline and starts the next one on the same line, as in Nushell. `mkdir d; touch d/x` makes the folder `d` and the file `d/x`. Each pipeline's output is shown in order when the line ends (as `sleep` already waits after the line), and the line's result is the last pipeline's. (Reworded with Danny, 2026-12-05.)
  - An error in one pipeline stops the line there, as in Nushell. Later pipelines do not run, and files they would touch stay unchanged.
  - `;` inside quotes and records keeps its current meaning. Inside `( )` and `{ }` blocks, `;` separates statements as in Nushell: `(mkdir g; touch g/x)` runs both, and `each { |x| let y = $x * 2; $y }` returns each `$y`; a block's result is its last statement's. A trailing `;` and `;;` behave as in Nushell. (Changed with Danny, 2026-12-05.)
  - The whole line is still one journal entry and one commit, so a crash cannot save half of it. e2e tests prove each bullet, and drsh.md documents `;`.

### F3-08 · Fix: load-sensitive and Windows-flaky tests
- status: done
- deps: F3-05, F3-07
- model: opus
- done when:
  - Each test in the backlog's flaky rows passes under load: `apps.rs an_app_that_needs_too_much_memory_is_stopped` (hit `time_limit` at load 20–33), `files.rs a_waiting_line_checks_the_limits_again_when_it_commits` ("filesystem is full" under load), and the unidentified post-merge failure (row merge-f3-03c-01), found or closed with evidence.
  - `tests/browser/verify-dream.spec.mjs` no longer fails on Windows with EPERM when it removes a temp folder (CI run 47605182964).
  - Each fix removes the cause (for example a test that measures memory instead of racing a time limit, or a cleanup that waits for the process to release its files), not a longer timeout or a retry, and no assertion is weakened.
  - A repeat run proves it: each fixed test passes 30 times in a row while another `just test` runs at the same time, and on the CI run of the final commit. The backlog rows record the closing item and test.

### F3-10 · Loop tooling: `just ready`, a loop script, CI during review
- status: done
- deps: F3-05
- model: opus
- done when:
  - `just ready` is the one check an agent runs before it reports done. It rebases the item branch onto the dev branch (and stops with a clear message on a conflict), then runs check, lint, the format check, test and wasm-check through `mise`; the container tests when Docker or container files changed; the Windows msvc check where it can run; and each test the branch added, 5 times. It ends with one line: ready or not, and why. The implement skill and the implementer and fixer files require it.
  - A loop script with the orchestrate skill (`.claude/skills/orchestrate/scripts/loop.py`, run by the orchestrator, with no `just` recipe; changed with Danny, 2026-12-05) does the orchestrator's mechanical steps: `start <id> <role>` (worktree, `mise trust`, status line, a `runs.md` row with the machine's date and time, and the agent prompt built from the ROADMAP entry and a template per role, printed for the orchestrator to send); `merge <id>` (rebase, the backlog re-render rule, fast-forward, `just test` with the flake rule, keep or reset, backlog files from the review's P2 list, worktree and branch cleanup, a `runs.md` row); and `status`. Each command is idempotent and refuses with a clear message when the state is wrong. e2e tests run each command on a scratch repo.
  - CI runs during review: `start <id> reviewer` pushes the item branch and starts CI. `merge` refuses until CI is green on the exact commit it merges. Agents no longer wait on CI.
  - One lock (a file under `.claude/loop/`) stops the post-merge suite, Docker builds and review test runs from overlapping on this machine; `just ready` and `merge` take it.
  - The orchestrate skill uses these commands instead of the hand steps, and the hand-step text is deleted.

### F3-09 · Guardrails: architecture, comment and lint gates (decision 0013)
- status: done
- deps: F3-08, F3-10
- model: opus
- done when:
  - CI has a lint job that runs `just lint` (Clippy on every crate and target, warnings denied) and `cargo fmt --check`, and fails the build on either. The tree passes both.
  - Dune-style bans: Clippy `disallowed-methods`/`disallowed-types` (in `clippy.toml`, with a reason that names the allowed path) ban the APIs that caused real mistakes here, except inside the module that owns them. At least: wall-clock and monotonic time outside the `Host` clock and the supervisor's clock module; `std::fs` and SQLite outside `dream`'s fs and store modules; `std::thread::sleep` and fixed sleeps in e2e tests (wait on an observable condition, as F3-07 and F3-08 did); raw `tokio::spawn` for line evaluation outside the session module. The Playwright tests ban `waitForTimeout` the same way, by a check in `just lint`. Existing uses are fixed or listed in a shrink-only allowlist.
  - A crate-boundary check (a script run by `just lint`, using `cargo metadata`) fails when a crate takes a forbidden dependency: only `dream` may use SQLite, the network server or the disk; `drsh` takes no I/O crate and no clock; `drsh-quickjs` reaches the world only through drsh's `Host`. Its error names the rule and the allowed path.
  - A comment check fails on code comments outside decision 0013's keep list, and on an `#[allow(...)]` with no reason. Existing comments are either removed (with the code reshaped where it needed explaining) or listed in an allowlist that the check lets only shrink.
  - drsh also denies Clippy's `unwrap_used`, `arithmetic_side_effects`, `cast_precision_loss` and `indexing_slicing`, and the `dream` crate denies `unwrap_used`. The test harness gains a `wait_until` helper that the sleep ban points to.
  - A hostile-input e2e test runs every builtin with empty, huge, deeply nested, negative, NaN, Unicode and wrong-type input, and asserts each returns a value or a named drsh error within the limits, never a panic, hang or raw debug text.
  - The generated backlog table is no longer committed: `just backlog` prints it (and `--open`), `docs/repo/threat-model.md` links to the folder, and `--check` checks the files only.
  - Each check has an e2e test that shows it failing on a real past mistake from this repo's history (for example the misplaced doc comment from F3-03d, or a comment that justified a workaround), and passing on the fix.
  - AGENTS.md, docs/repo/ci.md, docs/repo/agent-rules.md, the implement and review skills and the implementer, reviewer and fixer files follow decision 0013. agent-rules.md has a table pairing each rule with what enforces it. The review skill gains a comment pass (the keep list from 0013) and stops raising what a gate already checks.

## F4 · Agent interface

Agents use the same operations as humans, through RPC, the CLI or MCP (PRD §13).

### F4-01 · RPC endpoint
- status: done
- deps: F3-03a, F3-03b, F3-03c, F3-03d, F3-04, F3-06, F3-08, F3-09
- review: panel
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
- status: done
- deps: F4-01, F4-04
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

### F4-03 · Chat box: a window onto an external Claude Code session
- status: done
- deps: F4-02
- model: opus
- done when:
  - A host bridge, `dream chat` (or a `just` recipe), runs one Claude Code session on the host. It streams that session's view, input and output into Dream's chat box through Dream's port, as decision 0008 describes. The bridge gains no authority over Dream: Claude Code acts on Dream only through MCP and RPC, with the agent token.
  - The page has a chat box that is always available. It does not break look A: it is collapsed by default, and a key opens it. It renders the Claude Code session faithfully enough to work in, and sends typed input back.
  - Speech to text and text to speech are not in scope. The box is built so that voice input and output can be added later.
  - When the box is collapsed, a small corner button (bottom right, theme colors, no window chrome) opens it, so it is findable and works on a phone. (Added with Danny, 2026-12-06.)
  - The chat session acts only on Dream: Claude Code gets Dream's MCP tools and no host tools. (Decided with Danny, 2026-12-06; a repo mode comes with F9-07.)
  - e2e tests use a scripted stand-in for Claude Code. A message asks for a change, the stand-in calls `dream_run` over MCP, and both the change and the reply appear in the box. A browser screenshot shows the box open and closed in both themes.

### F4-04 · Fix: the web terminal's WebSocket refuses other origins
- status: done
- deps: F4-01
- model: opus
- review: panel
- done when:
  - `/ws/terminal` refuses a WebSocket handshake whose `Origin` is not Dream's own page (and a non-local `Host`), with the same rules and the same guard code as `/rpc`. A page on another site cannot open a terminal session, even with the user's browser on the same machine. Found by the F4-01 panel (reviews/F4-01-r1-fable.md): `Origin: http://evil.example` got `101` and ran a line.
  - Dream's own page still connects from `localhost`, `127.0.0.1` and `[::1]` on its port, and from the `--host` address the banner shows. Reconnect after a restart still works.
  - e2e tests: a foreign `Origin`, a missing `Origin` with browser fetch metadata from another site, a DNS-rebinding `Host`, and Dream's own page; each fails without the fix. The threat model records the rule.

## F5 · Userland tools, built inside Dream

A tool is a TypeScript app in `/apps`. drsh runs it with the app runtime from
F2-06, so tools need no separate runtime.

### F5-01 · Tools in /apps
- status: done
- deps: F4-02
- model: opus
- done when:
  - Apps move from the interim host folder (`DREAM_HOME/computers/default/apps/`) into the logical `/apps`. `/apps/<name>/main.ts` exports `default command({ name, description, params, run(args, input) })` and runs under the F2-06 sandbox and limits.
  - A tool works in a pipeline, with args and flags: `ls | my-tool --top 3`.
  - An edit to `main.ts` takes effect on the next call, with no restart.
  - `help <tool>` and `which <tool>` show the description, the params and the source path. `which` tells a builtin from an app.
  - A syntax error points at the line in `main.ts`, in drsh's error style.
  - No app may take a builtin's name. A tool at `/apps/ls/` does not load, and `apps` and `help` show why.
  - e2e tests cover a tool in a pipeline, args and flags, hot reload, an error report, and a rejected `/apps/ls` while `ls | exa` works with `/apps/exa`.

### F5-02 · Build tools from inside Dream
- status: done
- deps: F5-01
- model: opus
- done when:
  - `new tool <name>` scaffolds `/apps/<name>/main.ts` from a commented template that runs as is.
  - `apps` lists the installed tools as a table: name, description and modified.
  - `/sys/apps.d.ts` is a generated, read-only file with the `dream` module types, for agents and editors.
  - `help agents` documents this workflow for agents: discover with `apps` and `help`, write with `dream_write`, run with `dream_run`, then fix and repeat.
  - Dogfood e2e test: an MCP client (scripted, with no LLM) writes `/apps/wordcount/main.ts`, then runs `open /home/notes.txt | wordcount` and gets a table of word counts.
  - From this item on, new userland tools are built inside Dream through MCP, not in Rust. This note is added to `docs/repo/agent-rules.md`.

## F9 · Self-hosting: DreamKernel, syscalls and live swap

This feature defines the MVP (decisions 0007, 0009). The DreamKernel holds the
system's rules and runs as `kernel.wasm` on Wasmtime under the native
supervisor. drsh and its builtins stay sealed, source-available userspace
primitives. Apps call the kernel through syscalls. The kernel is built and
tested outside Dream. Only the artifact and its test receipt pass in through
the port (decision 0008).

### F9-01 · Extract the DreamKernel and the syscall ABI
- status: done
- deps: F5-02
- model: opus
- review: panel
- done when:
  - A pure crate, `crates/dream-kernel`, holds the system's rules. They move there from the supervisor and drsh:
    - syscall dispatch, with a capability check on every call
    - the process and session table
    - Dream's filesystem rules (path resolution, limits, the F2-04 optimistic concurrency) over a narrow host interface for storage
    - work and time budgets
    - audit records
  - The `Host` trait becomes the versioned syscall ABI. drsh and the builtins reach the system only through it, and the kernel implements it. The kernel reaches the supervisor only through a small, versioned set of host calls (storage, clock, terminal I/O, the app engine).
  - The syscall ABI and the host-call interface each carry a `MAJOR.MINOR` version (decision 0011). The kernel declares the range it supports, and each syscall has a schema for each version.
  - `dream-kernel` builds for `wasm32-unknown-unknown` (`just wasm-check`) and has no host I/O.
  - Every existing e2e test passes, with no behavior change.

### F9-02 · Run the DreamKernel and the shell on Wasmtime under the supervisor
- status: done
- deps: F9-01
- model: opus
- review: panel
- done when:
  - `just kernel` builds `kernel.wasm`. The supervisor runs it on Wasmtime with fuel metering, and every syscall and host call crosses the WASM boundary. The native in-process kernel path is gone.
  - Every existing e2e test passes with the kernel in WASM. Fuel replaces the wall-clock work budget where the backlog calls for it.
  - A kernel trap or running out of fuel fails only the current line, with a clear error. Sessions and state survive.
  - The supervisor embeds a known-good kernel. `dream rescue` boots with it even if the stored active kernel cannot start (A14 in small).
  - drsh and its builtins run as a separate module, `shell.wasm`, under the supervisor. It reaches the system only through DreamKernel syscalls. It stays sealed (decision 0009): only an artifact signed for a Dream release can replace it. The supervisor also embeds a known-good `shell.wasm` for rescue.

### F9-03 · Syscalls for apps
- status: done
- deps: F9-02
- model: opus
- review: panel
- done when:
  - TypeScript apps get a `sys` API that calls the DreamKernel's syscalls: the filesystem, sessions and processes, terminal I/O for interactive apps, running other apps, and the clock. Each call is checked against the capabilities the app declares in `command({...})` or `app({...})`. A call without the capability fails with a clear error. Every call is limited and audited.
  - The syscall API is documented as a versioned public API in `docs/repo/syscalls.md`, with examples and error codes, and `/sys/apps.d.ts` gives its types.
  - Apps declare the ABI they need in `command({...})` or `app({...})`. An app that the running kernel cannot serve fails at load with an error naming both versions (decision 0011).
  - drsh, the builtins and their source can be read inside Dream, read-only (`help --source <cmd>` and a read-only source tree), as decision 0009 describes.
  - e2e tests cover these, and each hostile case ends with one error line and a working session:
    - an app that lists and writes files through `sys`
    - an app denied a capability it did not declare
    - a small replacement shell app that reads input and runs other apps
    - `help --source ls`
    - hostile syscall use: bad paths, limit abuse, and calls after the app's call has ended

### F9-04 · Stage, check and activate a kernel through the port
- status: done
- deps: F9-03
- model: opus
- review: panel
- done when:
  - The port takes a staged kernel (RPC and MCP `kernel.stage`) as the `.wasm` bytes plus a test receipt. Staging needs an administrator capability, separate from the agent token (PRD S-05), and every attempt is audited.
  - A host toolchain recipe (`just kernel-release`) builds the kernel, runs the full e2e suite against it, and writes a test receipt bound to the artifact hash. The supervisor refuses a kernel that has no matching receipt.
  - **Checks before activation:**
    - the candidate supports every syscall ABI version used by installed apps and by `shell.wasm`, and its host-call version matches the supervisor (decision 0011)
    - the ABI golden tests for each version it supports pass as part of its test receipt
    - a shadow replay of recent journal entries on the candidate gives the same results with no real effects (PRD §10)

    An administrator override must name the apps that would stop working, and it is audited.
  - **Activation:** it happens at an event boundary, with the candidate's `migrate` and an atomic swap. The old kernel is fenced. Every session and every piece of state survives, and no queued input is lost (A27 in small).
  - **Watch and roll back:** if the new kernel traps or fails its health check within a watch window, the supervisor rolls back to the last known good kernel automatically (A28 in small). `kernel status` and `kernel rollback` exist as builtins and port operations.
  - `shell.wasm` swaps through the same path: stage, check, shadow replay, activate and roll back. It is accepted only with a Dream release signature (a release key on the host toolchain). The agent token and the administrator capability alone are not enough, so users, apps and agents cannot replace the sealed shell.
  - e2e tests cover a good swap with live sessions, a swap that changes a kernel rule (for example a filesystem limit), refusals for a missing receipt, a wrong ABI and a shadow-replay mismatch, and an automatic rollback. Tests also cover a signed shell swap with live sessions, and an unsigned shell refused.

### F9-08 · Fix: a first app call over its time limit on Windows, and the flaky timing tests
- status: done
- deps: F9-03
- model: opus
- done when:
  - The cause is found and removed for `apps.rs the_apps_of_one_line_share_a_time_limit` failing on Windows CI: its first call of a tiny app (`work | describe`) ran past its 2 s time limit, 3 times in a row on item/F9-04 (CI run 48248093941, attempts 1–3), and it fails on most Windows runs since F9-02. If start-up work (compiling a module, loading QuickJS, the first sandbox) is charged to the app's time, it is not; if a first call is simply slow, it is made fast. (Added with Danny, 2026-12-09.)
  - `apps.rs a_line_without_files_does_not_wait_for_a_line_that_holds_them` (1.09 s against a 1 s bound on Windows) and the `syscalls.rs` time-limit tests that fail under heavy load have their causes removed too.
  - Each fix removes the cause, not a longer timeout or a retry, and no assertion is weakened. Each fixed test passes 30 times in a row while another `just test` runs, and on Windows CI for the final commit. Backlog rows ci-2026-12-06-02 and ci-2026-12-07-01 record the closing item and test.

### F9-06 · Supervisor upgrade by re-exec
- status: done
- deps: F9-04, F3-02
- model: opus
- done when:
  - `dream upgrade <binary>` (on the host) and an administrator port operation (`supervisor.upgrade`, with a test receipt for the new binary) upgrade the running supervisor without losing state. The supervisor:
    1. drains, finishing or parking in-flight lines
    2. commits everything to the journal
    3. re-execs the new binary and hands over its listening sockets, so the URL and port never go away
    4. restores every session from the store in the new supervisor
  - Browser tabs and the chat box reconnect on their own, and the pause is under 2 s on the reference machine.
  - A small launcher falls back to the previous binary if the new one fails its health check, and reports why.
  - e2e tests cover an upgrade with live sessions (state, variables, files and history kept), a broken new binary that rolls back to the old one, and an upgrade refused without a receipt.

### F9-07 · Chat repo mode: a chat session that can build Dream
- status: done
- deps: F4-03, F9-04
- model: opus
- review: panel
- done when:
  - `dream chat --repo <path>` starts the chat box's Claude Code session with repo and toolchain tools scoped to that checkout (edit, and the `just`/`mise` commands the self-hosting path needs), so the session you watch in the box can change the kernel, build it, run its tests and stage it through the port (decision 0007). Only the person at the host can start it; nothing in the page or the port can switch a session into repo mode.
  - The box shows a clear, always-visible marker while a session is in repo mode, and which checkout it holds.
  - The threat model records repo mode: what it grants, who can start it, and why the page cannot escalate into it. e2e tests prove a Dream-only session still has no host tools, and a page cannot start or upgrade a session.
  - (Decided with Danny, 2026-12-06: the chat box is Dream-only until this item.)

### F9-05 · Self-hosting demo, end to end
- status: done
- deps: F9-06, F4-03, F9-07
- model: opus
- done when:
  - A scripted run of Claude Code, through the chat box bridge and the port only, does all of the following:
    1. builds and installs a userland app that uses syscalls
    2. changes a DreamKernel rule, then builds, tests and stages it, and the swap happens live
    3. shows the new rule working in a running session
    4. stages a deliberately broken kernel, which is refused or rolled back
  - The run shows that Dream never lost a session or any state, that no host file was shared, and that drsh and the builtins were never modified.
  - `docs/repo/self-hosting.md` documents the loop for agents, and the `dream-instance` skill covers it.

## F6 · Apps and surfaces

This feature covers the PRD's Process interface (§5) and its declarative surface
protocol (§12). An app is a TypeScript actor with its own state and a view. Its
UI is data, and the trusted browser renderer draws it. Apps can never inject
HTML or JS.

### F6-01 · App contract (Process interface)
- status: done
- deps: F5-02
- model: opus
- done when:
  - `/apps/<name>/main.ts` can export `default app({ name, init(), update(state, msg), view(state) })`. The types follow PRD §5, and they appear in `/sys/apps.d.ts`.
  - The state is a serializable `Value`. drsh validates it after every `update`, and it persists through the journal like everything else. A restart restores it.
  - Each `update` runs in a fresh QuickJS context, under the sandbox and limits of an app call (F2-06). A throwing `update` leaves the old state unchanged, shows the error, and the app keeps running.
  - `run <app>` starts an app. `ps` lists running apps. `kill <app>` stops one, and its state stays.
  - Agents can send messages through RPC (`app.send {app, msg}`) and read state (`app.state {app}`). Both are also MCP tools.
  - An edit to `main.ts` takes effect at the next message, and the state is kept (hot reload, PRD §10 in its simplest form).
  - e2e tests cover the lifecycle, a persisted state across a restart, a throwing update, hot reload, and RPC send and state.

### F6-02 · Surface protocol and renderer
- status: done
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
- status: done
- deps: F6-02
- model: opus
- done when:
  - Scripted e2e (an MCP client, with no LLM): write `/apps/counter/main.ts` (an app with + and − buttons), run it, click + in the browser three times and see `3`, change the source live to step by 2 and see the state kept, kill and restart `dream`, and see the counter come back with its state.
  - `help agents` walks through this flow as a tutorial.

## F7 · Dream in the browser (GitHub Pages)

The PRD lists a browser-contained mode (§16). It runs the same page and drsh
fully in the browser, with no server, and is published on GitHub Pages so
anyone can try Dream.

### F7-01 · Spike: TypeScript apps in the browser
- status: done
- deps: F6-03
- model: opus
- done when:
  - drsh and its builtins compile to WebAssembly natively. Only TypeScript apps need an engine in the browser, and the spike is only about that engine.
  - A decision record in `docs/decisions/` (the next free number, per `docs/decisions/README.md`), compares at least two options with measurements:
    - QuickJS built for `wasm32-wasip1` and run with a browser WASI shim
    - a browser-native `Engine` that runs the apps in a sandboxed Web Worker
  - For each option it records the size, the cold-start time, the sandbox guarantees (no ambient I/O, limits) and the effort, and it recommends one.
  - A throwaway proof of concept runs `ls | where size > 1kb | wordcount` in the browser with the recommended option. It is not merged.
  - The verdict is `NEEDS_DANNY`. Danny picks the option before F7-02 starts.

### F7-02 · Browser build
- status: done
- deps: F7-01
- model: opus
- review: panel
- done when:
  - `just web-build` produces a static site in `target/web/`: the same `web/` page, plus drsh and its builtins compiled to WebAssembly, and the app engine Danny chose.
  - The page detects that no server is present and runs drsh in the browser. The filesystem layout and persistence use IndexedDB or OPFS. Files survive a reload.
  - The Tokyo Night themes, the fonts and the coreutils all behave as they do in the native build. Agent RPC and MCP are left out, and `help` says why.
  - Playwright e2e tests run the static site from a local static server: type commands, reload, and see the data persist, with screenshots in both themes.

### F7-03 · Publish to GitHub Pages
- status: done
- deps: F7-02
- model: sonnet
- done when:
  - A `pages` workflow builds `just web-build` and deploys it to GitHub Pages on each push to the dev branch, and later to `main`, with caching.
  - The README links to the live page.
  - A Playwright smoke test runs against the deployed URL after each deploy.

## F8 · Polish and release (after the MVP)

### F8-01 · UX pass from Danny's feedback
- status: done
- deps: F7-03
- model: opus
- done when:
  - Danny fills this in from the screenshots.
  - Danny, 2026-12-10: "needs no changes. ux looks fine." No UX changes for 0.1.0; closed on his sign-off with no code work.

### F8-02 · Release v0.1.0
- status: implementing
- deps: F8-01
- model: sonnet
- done when:
  - The README's quick start is checked by hand on macOS, and has a screenshot.
  - Danny runs `just release 0.1.0`.

## F10 · Packages and distros (after the MVP)

Packages and distros are built together, after the MVP, in a content-addressed
store (decision 0012). Each package version is stored by its hash, and a
package pins its dependencies and the syscall ABI it needs when it is built.
`/apps/<name>` points to a hash, with atomic upgrades and rollback. A distro
pins a sealed Dream release, package hashes and config, and installs
reproducibly. Items get written when the MVP is done.

## Later (after the MVP)

- An in-Dream editor, and a Dream-side TypeScript checker
- Apps that call builtins, and `sys` primitives offered to apps through the sandbox
- A dev container for running the loop itself (colima)
- PRD M0: tools in WASM on Wasmtime, actors with state, ports and effects
- A deterministic simulator, fault injection and replay (PRD §9)
- Capabilities, crash bundles, kernel replacement, the Apollo desktop
