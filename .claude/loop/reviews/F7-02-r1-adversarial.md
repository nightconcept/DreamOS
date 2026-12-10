verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F7-02  round: 1  subject: item/F7-02@1ad9f8b

Seat: ADVERSARIAL (Opus). Lens: break it. Evidence folder:
`target/review/F7-02-r1-adversarial/` (`probe.mjs`, `repro.sh`, one `.txt`
per run). The probes run the site built at 1ad9f8b (`build.json` stamp
`2026-12-10 1ad9f8b`) from `tests/browser/static.mjs`, beside a native
`dream` (`startDream`), in Playwright Chromium and Firefox.

## Done-when proof

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just web-build` writes a static site: `web/`, drsh to wasm, the chosen engine | `scripts/web_build.py`, `justfile` | `just locked web-build` (suite.log); `diff -r web target/web` shows only `wasm/` and `build.json` added; wasm/kernel.wasm, shell.wasm, engine.wasm present | proven |
| 2 | No server: drsh runs in the browser; IndexedDB; files survive a reload | `web/browser/host.js` `findServer`, `worker.js`, `store.js` | web.spec "finds no server", "survive a reload"; my probes reload and read files back | proven on a secure origin. On a non-secure origin the one-tab rule fails and data is lost (F1) |
| 3 | Themes, fonts, coreutils behave as native; RPC and MCP left out, `help` says why | `builtins.rs` agents topic | web.spec parity test (~40 lines), theme tests, "help says why" | coreutils, themes and fonts proven by the suite. Apps do not behave as native under recursion (F2) |
| 4 | Playwright runs the static site: type, reload, persist, screenshots in both themes | `tests/browser/web.spec.mjs`, projects web-chromium and web-firefox | suite run; `target/browser/screenshots/web-{chromium,firefox}-{dark,light}.png` | proven (see Suite output) |

## Findings

- [ ] P0 `web/browser/worker.js:287-290` (`run`, `if (!navigator.locks) { await boot(); return; }`): on an origin that is not a secure context, the Web Locks API does not exist. The Worker then boots with no lock, so two tabs run the computer at once. Each tab has its own copy of the store in memory and its own counters (`last_line`, `last_input`, commit `seq`), so their writes overwrite each other's rows in IndexedDB. Serving the site over plain http on a LAN address hits this, for example `python3 -m http.server` or any static server on a LAN IP. That is the same reach as `dream --host 0.0.0.0`.
  Ran: `node target/review/F7-02-r1-adversarial/probe.mjs insecure chromium`. Chromium maps `dream.test` to 127.0.0.1, so the page loads from `http://dream.test:<port>/`, which is not a secure context. Output (`insecure-chromium.txt`):
  ```
  A isSecureContext: false locks: undefined
  B opened (should wait): true          <- tab B shows a prompt; status ""
  A cat a.txt: "v2 from A"
  B cat a.txt: "from tab A"             <- B reads stale data
  A after reload history: [... "cat a.txt", "\"line one of B\" | save b.txt", "echo marker-B", "echo marker-A", ...]
  ```
  Tab A's history lines `"v2 from A" | save --force a.txt` and `"line one of A" | save a2.txt` are gone: tab B's rows took the same ids. The `inputs` and `commits` rows collide in the same way. Want: tab B waits ("Dream is open in another tab"), and no saved line is lost. The threat model counts losing saved state as P0. architecture.md also says "One tab runs the computer (the Web Lock `dream-computer`)", with no exception.
  Fix: without `navigator.locks`, do not boot. Post `failed`/`waiting` with a one-line reason, for example: "Dream in the browser needs a secure page (https or localhost) to keep one tab on its files". The other option is a lock that works without a secure context, such as an IndexedDB lease with a heartbeat. Add a web.spec test that loads the site from a non-secure origin (Chromium `--host-resolver-rules`) and checks the second tab.

- [ ] P1 `crates/drsh-quickjs/src/sandbox.rs:33` (`MAX_STACK`, used unchanged by the wasm build) with `scripts/web_build.py` (engine.wasm): QuickJS's stack check measures the wasm shadow stack, but the browser's own native stack for wasm frames runs out first. Deep JS recursion therefore traps the whole engine, so the app's own `try/catch` never sees the `RangeError`. The depth an app reaches also differs between native, Chromium and Firefox. The decision this item builds on (0014, option A) picked one engine "so an app behaves the same in both", and the threat model counts "a break in determinism" and wrong results as P1.
  Ran: `APPS=catcher,d1000,d3000 node target/review/F7-02-r1-adversarial/probe.mjs limits <browser>` (`catch-*.txt`, `depth-*.txt`):
  ```
  app                                         native                     Chromium                              Firefox
  try { f(∞) } catch (e) { "caught "+e.name } "caught RangeError"        drsh::app::failed: the app engine     ... engine.wasm stopped:
                                                                         failed (... engine.wasm stopped:      InternalError: too much
                                                                         RangeError: Maximum call stack ...)   recursion)
  f(1000) (plain recursion)                   1000                       drsh::app::failed (engine trapped)    1000
  f(3000)                                     RangeError (app failed)    drsh::app::failed (engine trapped)    3000
  ```
  Want: the native answers in both browsers (1000; a `RangeError` that the app catches and that drsh shows at its place in `main.ts`).
  Fix: on `target_family = "wasm"`, give QuickJS a stack limit that throws before either browser's wasm stack ends. Measure it in Chromium and Firefox. Natively, size the limit so that the same depth works on both hosts, for example by limiting the JS call depth rather than bytes. Add a web.spec case that checks `f(1000)` and a caught overflow against native, as the parity test does.

## P2 for the hardening backlog

- `web/browser/wasm.js:84-96`: `Guest.save()` and `Guest.restore()` are never called, so they are dead code. A trap restarts the Worker instead of restoring the shell's memory, as architecture.md says. Remove them, or wire up the native "only that line fails" path.
- `web/browser/store.js:1` and `worker.js` (`DB = "dream"`, lock `dream-computer`): the database and lock names are not scoped to the site's path. Two Dream sites on one origin (`user.github.io/a/` and `/b/`), or another page on that origin, share and can write the same files. Any page on the origin can also plant `/apps/*/main.ts` or `/config` files that Dream then loads.
- The error after an engine trap nests three times: "the app engine failed (the app engine stopped (engine.wasm stopped: …))". Say it once.
- A quota error in `flush()` throws inside `#drain`. The page then restarts the Worker with "a bug stopped it: QuotaExceededError". It does not say that storage is full. I could not trigger a quota error: Chromium's `Storage.overrideQuotaForOrigin` did not take effect on IndexedDB in my run (`quota-chromium.txt`). Untested, not a finding.
- Pressed with no finding:
  - Ctrl-C between quick app calls of one line (`ctrlc-chromium.txt`, 3 runs, each caught).
  - Time limit (`spin`: same `drsh::app::time_limit` error as native).
  - 64 MiB memory limit (`hog`: same `drsh::app::memory_limit`).
  - Long native built-in: the watchdog restarts and keeps the files, as documented.
  - The app's globals (`fetch`, `indexedDB`, `postMessage`, `WebAssembly`, `self` are undefined, per web.spec).
  - Off-origin loads: only the site's own origin is requested, in both browsers (`origins.txt`).
  - wasi-sdk archive: its SHA-256 matches the pin; it is unpacked with `filter="data"`, and CI caches only the archive.
  - HTML injection: status text uses `textContent`, and surfaces go through the existing renderer.

## UX notes

Viewed `web-firefox-light.png`. It matches the native look: JetBrains Mono, Nerd Font glyphs, Tokyo Night Day colors, a readable error frame. The red one-line restart note ("Stopped: Ctrl-C ended the app, and Dream restarted its shell from the last saved state.") reads clearly.

## Suite output

`mise exec -- just locked web-build check test` from the worktree at 1ad9f8b: EXIT 0
(`target/review/F7-02-r1-adversarial/suite.log`). Every cargo `test result: ok`,
0 failed. Playwright: `104 passed (1.4m)`. That includes web-build, and all 8
web.spec tests in web-chromium and in web-firefox.

## Earlier rounds

Round 1: none.
