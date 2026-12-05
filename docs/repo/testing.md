# Testing

All tests are e2e. They drive the real `dream` binary and check what a user
sees. `just test` runs everything, and it is the only gate.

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
let dream = dream.restart()?;           // same DREAM_HOME: persistence tests
let page = dream.get("/")?;             // page.status, page.body
let mut dream = Dream::launch()?          // custom args and env
    .args(["up", "--port", "0", "--dev"])
    .env("HOME", "/some/dir")
    .start()?;
dream.expect_stdout("Data:", Duration::from_secs(5))?;  // dream.stdout(): all stdout so far
let reload = dream.socket("/__dream/reload")?;           // any WebSocket path
dream.interrupt()?;                                      // SIGINT (unix only)
let status = dream.wait_exit(Duration::from_secs(5))?;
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

## Seeing the page

To see the page, use the `dream-screenshot` skill (`.claude/skills/dream-screenshot/`).
Run `just screenshot <url> --type "ls\n" --wait-for "<text>"`. It prints a PNG path.
Read the PNG to see the page, and the `.txt` next to it for the visible text.

## Rules

- Do not write unit tests of internals or `#[cfg(test)]` blocks in `src/`.
- Use one behavior per test, named for what the user sees.
- Expected values are literals or recorded fixtures. Never compute them the
  same way that the code does.
- Wait on output with `expect`. Never sleep a fixed time.
- Tests run on Linux and Windows. Use temp dirs and `std::path`.
- Browser tests start the binary with `startDream({ home })` from
  `tests/browser/dream.mjs` (temp `DREAM_HOME`, `--port 0 --no-open
  --ready-json`). `relay()` keeps one address across a restart.
- Browser tests save screenshots to `target/browser/screenshots/`. The reviewer
  and Danny read them.
- All outputs go under `target/`.
