# Testing

All tests are e2e. They drive the real `dream` binary and check what a user
sees. `just test` runs everything, and it is the only gate. Before an agent reports
done it runs `mise exec -- just ready`, which adds the rebase, wasm-check, the
container tests (when container files changed), the msvc check and 5 runs of
each test the branch added.

## Two layers

| Layer | Where | Drives | Use for |
|---|---|---|---|
| Protocol | `tests/e2e/` (crate `dream-e2e`) | The binary and its terminal WebSocket | Most tests: CLI, banner, shell commands, persistence |
| Browser | `tests/browser/` (Playwright) | A real browser on the page | Page loads, typing, rendering, screenshots |

## The harness (`tests/e2e`)

```rust
let dream = Dream::start()?;            // temp DREAM_HOME, --port 0 --no-open --ready-json
let mut term = dream.terminal()?;       // WebSocket to /ws/terminal
term.send("mkdir notes\r")?;
term.send("ls\r")?;
term.expect("notes", Duration::from_secs(5))?;   // timeout prints the screen it received
let dream = dream.restart()?;           // kill (SIGKILL / TerminateProcess), same DREAM_HOME
let key = term.session_key(WAIT)?;      // the server's {"session":"<key>"} control message
let term = dream.socket(&format!("/ws/terminal?session={key}"))?;  // the tab reconnects
let page = dream.get("/")?;             // page.status, page.body
let token = dream.token()?;             // DREAM_HOME/token
let reply = dream.rpc("fs.read", json!({"path": "a.txt"}))?;   // the JSON-RPC response (HTTP 200 only)
let resp = dream.rpc_raw(r#"{"jsonrpc":"2.0"}"#)?;  // POST /rpc with the token: resp.status, resp.body, resp.json()
let resp = dream.post("/rpc", &[("Origin", "http://x")], "{}")?;  // raw HTTP/1.1 with exactly these headers
let mut dream = Dream::launch()?          // custom args and env
    .args(["up", "--port", "0", "--dev"])
    .env("HOME", "/some/dir")
    .start()?;
dream.expect_stdout("Data:", Duration::from_secs(5))?;  // dream.stdout(): all stdout so far
let reload = dream.socket("/__dream/reload")?;           // any WebSocket path
let open = dream.socket_with("/ws/terminal", &[("Origin", "http://x")])?;  // Handshake::Open(term) or ::Refused(resp)
dream.interrupt()?;                                      // SIGINT (unix only)
let status = dream.wait_exit(Duration::from_secs(5))?;
dream_e2e::wait_until("the suite started", WAIT, || count() > 0)?;  // poll a condition
let term = dream_e2e::wait_for("a session", WAIT, || Ok(try_open()?))?;  // poll for a value
let took = Stopwatch::start();                           // took.elapsed(), for time limits
```

- The binary comes from `DREAM_BIN`, or `target/debug/dream[.exe]` if that is
  not set. `CARGO_TARGET_DIR` replaces `target/` when it is set.
  `just test` builds it first.
- Dropping a `Dream` kills the process.
- `Dream::start()` waits for the first stdout line that is JSON with a
  `url`. Other lines (the banner) are kept in `dream.stdout()`.
- `dream.home()` is the temp `DREAM_HOME`, `dream.url()` the base URL, and
  `dream.pid()` the process id. Test functions can return
  `Result<(), dream_e2e::Error>`.

- A terminal keeps the server's binary messages apart from the screen:
  `term.controls()`. The first is the session key.

## Store conformance suite

`tests/e2e/tests/store.rs` runs every test against each backend in its
`BACKENDS` list, chosen with `DREAM_STORE` (decision 0005). It covers
restart recovery, a kill after writes, atomic lines, the F2-04
concurrency rule, the limits and one writer per `DREAM_HOME`. For a kill
at each commit boundary it starts dream with
`DREAM_FAULT=<point>:<text>` (debug builds only; see `crates/dream/src/fault.rs`):
the process kills itself at `accept`, `before-commit`, `mid-commit` or
`after-commit` of the line that holds `<text>`. With a `wait-` prefix
(`wait-mid-commit`) it kills at that point of the commit a waiting line
makes when its timer fires. `panic-in-line` fails a host call of the
line's `save` instead (the line fails with `drsh::shell::internal`), and
`panic-in-change` and `panic-in-commit` panic in a host call, as a bug
would: the panic path must save nothing of the line. `kernel-trap` traps
the kernel as the line writes a file, `kernel-fuel` gives the line's next
kernel call too little fuel, and `shell-fuel` gives the shell's update of
the line too little fuel (`tests/e2e/tests/kernel.rs`).
`DREAM_FAULT=clock-jump:<minutes>` makes each reading of the wall clock
that much later than the one before (the app time test). A new backend joins
`BACKENDS` and must pass all of it.

## Kernel swaps and the ABI golden tests (F9-04)

`tests/e2e/tests/swap.rs` stages modules through the port. Its harness
(`tests/e2e/src/swap.rs`) builds the fixture kernels, each a cargo
feature of dream-kernel, into `target/fixtures/<name>/`:
`fixture-small-files` (a 1 KiB file limit), `fixture-old-abi` (serves
ABI 1.0 only), `fixture-diverge` (`open` gives upper case, so the shadow
replay differs), `fixture-unhealthy` (its health check fails),
`fixture-host-calls` (host calls 2.0) and `fixture-bad-migrate` (its
`migrate` fails); and one fixture shell, the drsh feature
`fixture-marked`, whose `version` ends in `(fixture-marked)`, for a
handover between two different shells. It writes passing receipts and
signs shells with the test release key, which only a debug `dream`
trusts. `DREAM_HOLD=keep` (debug builds only) holds a kernel stage
before it keeps its files until its kernel was rolled back, for the test
of a rollback during a stage. `kernel_release.py receipts` writes the
receipts from saved suite output with no build and no run; a test stages
what it writes and checks that a failed or empty suite signs nothing. `tests/e2e/tests/abi.rs` holds the ABI
golden tests, named `abi_<major>_<minor>_*`: `just kernel-release` runs
them per version against the candidate (`DREAM_TEST_KERNEL`, debug
builds only) and writes the outcome into its receipt. A new ABI version
adds its own `abi_<major>_<minor>_` tests.

`tests/e2e/tests/self_hosting.rs` is the self-hosting demo (F9-05,
[self-hosting.md](self-hosting.md)): the stand-in, told through the chat
box, works in a copy of the crates whose `kernel-release` is test-sized
(it builds the edited kernel into `target/self-hosting/`, runs the
kernel's unit tests and the golden tests against it, and writes the
receipt), so the run takes about a minute.

## Flake check for start-error tests

A test where dream must fail at startup gets dream's full stderr in the
`start()` error: the harness waits (up to 5 s, and says so if it times out)
for the stderr reader to finish before it reads stderr. To check the
start-error tests for flakes, build the test binary once, then run 30 copies
at the same time, 3 rounds (90 runs). Every run must pass:

```sh
cargo build -p dream && cargo test -p dream-e2e --test up --no-run
export DREAM_BIN=$PWD/target/debug/dream
BIN=$(ls -t target/debug/build/dream-e2e/*/out/up-???????????????? | head -1)
for round in 1 2 3; do
  for i in $(seq 30); do
    "$BIN" bad_config_toml_gives_a_one_line_error_that_names_the_file --exact >/dev/null 2>&1 || echo FAIL &
  done; wait
done
```

Repeat with the other start-error tests: `accessibility`
(`bad_screen_reader_in_config_toml_...`), `terminal_page`
(`unknown_theme_in_config_toml_...`) and `host`
(`host_that_is_not_an_ip_address_is_an_error`).

## Container tests

`tests/e2e/tests/container.rs` runs the `dream:dev` image. Build it with
`just docker`, then run `just docker-test`. `just test` skips them (they
print why). See [architecture.md](architecture.md#container-image).

```rust
if dream_e2e::skip_container() { return Ok(()); }  // prints the reason
let dream = Dream::container()?;        // temp volume at /data, free host port
dream.get("/")?; dream.terminal()?;     // same API as Dream
dream.exec(&["cat", "/data/config.toml"])?;
let dream = dream.restart()?;           // new container, same volume
```

## Browser build tests (F7-02)

`tests/browser/web.spec.mjs` runs Dream's static site (`just web-build`,
see [architecture.md](architecture.md#browser-build-f7-02)) from a local
static server, `serveStatic()` in `tests/browser/static.mjs` (files only, a
404 for the rest, `application/wasm` for the modules). Its Playwright
projects are `web-chromium` and `web-firefox`; both depend on the project
`web-build` (`web.setup.mjs`), which runs `just web-build` first, so `just
test` and `npx playwright test web.spec.mjs` always test a fresh site. They
skip on Windows. The tests type commands, reload, and check that the data
persists; one runs the same lines on a native `dream` and on the site and
compares the output. Screenshots: `target/browser/screenshots/web-<browser>-<dark or light>.png`.
Install Firefox for Playwright with `npx playwright install firefox` in
`tests/browser/`.

## Driving Dream by hand: verify-dream

To launch Dream, drive it like a user and keep the evidence, use the
`verify-dream` skill (`.claude/skills/verify-dream/SKILL.md`). Its helper is
`just verify <command>` (Node, standard library only):

```sh
just verify up --name F3-04-r1     # temp DREAM_HOME, --port 0, --no-open
just verify doctor                 # healthy (process, HTTP) and ready (a prompt)
just verify run "mkdir notes" "ls" --expect notes   # output and status of each line
just verify shot --type "ls\n" --wait-for notes      # a screenshot of the page
just verify restart --kill         # same DREAM_HOME, to check persistence
just verify down                   # stop, remove DREAM_HOME, check nothing is left
```

Transcripts and screenshots go to `target/verify/<name>/` and stay after
`down`. The feature map, `.claude/skills/verify-dream/features/`, says for
each user-facing feature how to drive it and what output proves it works.
`tests/browser/verify-dream.spec.mjs` runs every command of the helper, so
it cannot rot, and checks that each builtin family in `help` has a feature
file.

## Hostile input

`tests/e2e/tests/hostile.rs` takes every builtin from `help` (so a new
builtin is covered on day one) and runs it with empty, huge, deeply nested,
extreme-number (negative, `i64::MIN`/`MAX`, NaN, Infinity), Unicode and
wrong-type input, as arguments and piped in. Each line must end within the
harness wait with a value or an `Error: drsh::<name>` error, with no panic,
no `drsh::shell::internal` and no Rust debug text, and the session must
still answer `1 + 1`. `sleep` gets only arguments that fail or end at once.

## Seeing the page

To see the page, use the `dream-screenshot` skill (`.claude/skills/dream-screenshot/`).
Run `just screenshot <url> --type "ls\n" --wait-for "<text>"`. It prints a PNG path.
Read the PNG to see the page, and the `.txt` next to it for the visible text.

The loop tooling (`scripts/ready.py`, `.claude/skills/orchestrate/scripts/loop.py`) is tested in
`tests/e2e/tests/loop_tooling.rs` on a scratch git repo with a bare `origin`.
`just`, `cargo`, `mise`, `gh`, `rustup`, `docker` and `node` are fakes on
`PATH` there, so the tests run offline.

## Rules

- Do not write unit tests of internals or `#[cfg(test)]` blocks in `src/`.
- Use one behavior per test, named for what the user sees.
- Expected values are literals or recorded fixtures. Never compute them the
  same way that the code does.
- Wait on output with `expect`, or on a condition with `wait_until` or
  `wait_for`. Never sleep a fixed time, and never read the clock: measure
  with `Stopwatch`. Clippy enforces both (`tests/e2e/clippy.toml`), and
  `scripts/lint/waits.py` bans Playwright's `waitForTimeout`.
- `tests/e2e/tests/lint_gates.rs` proves each lint gate (decision 0013): each
  check fails on a real past mistake and passes on its fix.
- Tests run on Linux and Windows. Use temp dirs and `std::path`.
- `just test` and `just test-full` build every test binary, then `sync`, and
  only then run them. A fresh build leaves GBs of binaries to write back,
  and on btrfs that writeback stalls each commit's fsync for seconds. The
  timed tests (an app's time limit, a free line next to a busy one) then
  failed after a merge, though they pass on a quiet disk.
- Browser tests start the binary with `startDream({ home })` from
  `tests/browser/dream.mjs` (temp `DREAM_HOME`, `--port 0 --no-open
  --ready-json`). `relay()` keeps one address across a restart.
- Browser tests save screenshots to `target/browser/screenshots/`. The reviewer
  and Danny read them.
- All outputs go under `target/`.
