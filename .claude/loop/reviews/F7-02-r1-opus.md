verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F7-02  round: 1  subject: item/F7-02@1ad9f8b

Seat: OPUS. Lens: correctness and the threat model. Scratch, probes and `repro.sh`: `target/review/F7-02-r1-opus/`.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just web-build` writes a static site in `target/web/`: `web/`, drsh and builtins in WASM, and the app engine | `scripts/web_build.py`, `justfile` web-build, `crates/drsh-quickjs/src/module.rs` | `[web-build] web.setup.mjs` passed; `target/web/` holds web/, `wasm/{kernel,shell,engine}.wasm`, `build.json` (stamp `2026-12-10 1ad9f8b`) | proven |
| 2 | No server found, so drsh runs in the browser; IndexedDB; files survive a reload | `web/browser/host.js` findServer, `worker.js`, `store.js` | web.spec "finds no server", "survive a reload", "second tab" in Chromium and Firefox; my probes also reloaded and resumed | proven |
| 3 | Themes, fonts, coreutils same as native; RPC/MCP left out and `help` says why | `builtins.rs` agents topic, `terminal.js` | web.spec parity (~40 lines vs real `dream`) and theme tests passed. I ran 26 more lines natively and in the browser (probe4.txt: `/sys`, `ps`, `du`, `kill`, `help --source`, `/tmp`, errors): all identical, except `kernel status`/`rollback`, which are refused on purpose. The limits matched too: 64 MiB, 2 s time limit and regex backtracking (probe1, probe5). **The JS stack limit does not match (finding 1).** | proven, except finding 1 |
| 4 | Playwright runs the static site from a local static server: type, reload, persist, screenshots in both themes | `tests/browser/static.mjs`, `web.spec.mjs` | passed in both projects; screenshots `web-{chromium,firefox}-{dark,light}.png` | proven |

## Findings

- [ ] P1 `crates/drsh-quickjs/src/sandbox.rs:33` (`MAX_STACK` = 1 MiB, used unchanged for `engine.wasm`): deep JS recursion in an app gives a different result in the browser than natively. Natively QuickJS throws a catchable `RangeError`. In the browser, the host's own wasm call stack runs out before QuickJS's 1 MiB shadow-stack check, so `engine.wasm` traps and the whole app call is killed. An app that catches the error works natively and fails in the browser, and the error text depends on the browser (threat model: wrong or nondeterministic results). The message also stutters.
  Ran: `target/review/F7-02-r1-opus/repro.sh` (probe3.txt, probe3-firefox.txt), app `deep2` = `try { f(0) } catch (e) { return \`caught ${e.name} …\` }` with unbounded recursion:
  - native → `caught RangeError at depth over 1000`
  - Chromium → `× the app \`deep2\` was stopped: the app engine failed (the app engine stopped (engine.wasm stopped: RangeError: Maximum call stack size exceeded))`
  - Firefox → `… (engine.wasm stopped: InternalError: too much recursion))`

  App `deep` (uncaught): native gives `drsh::app::failed … RangeError: Maximum call stack size exceeded` pointing at `main.ts:1:120`; the browser gives the engine-stopped error above, which points at `input:1:1`.
  Want: the same catchable RangeError as native, the same in both browsers.
  Fix: under `target_family = "wasm"`, set a `MAX_STACK` small enough that QuickJS's check fires before the browser's stack ends in both Chromium and Firefox. Add a web.spec line with `deep2` to the parity list, so it is compared with native. Optionally drop the doubled "the app engine … (the app engine stopped (…))" wording in `worker.js` `#app`.

- [ ] P1 `web/browser/worker.js:283-291` (the Web Lock is held by the Worker, not the page): a Worker restart (Ctrl-C on an app, the watchdog, a kernel trap) frees the lock. A second tab that is waiting gets it, and the first tab is locked out. The first tab's terminal still says "Dream restarted its shell from the last saved state", but its status badge now says "Dream is open in another tab … Close that tab, and this one starts", although it was the first tab. This contradicts architecture.md ("another tab … starts when the first one closes") and the test's contract ("a second tab waits for the first"). Nothing is corrupted, since only one tab runs at a time.
  Ran: `mise exec -- node target/review/F7-02-r1-opus/tabs.mjs` (tabs.txt):
  ```
  B status before: Dream is open in another tab of this browser, …
  A status after Ctrl-C: Dream is open in another tab of this browser, and one tab at a time runs its computer. Close that tab, and this one starts.
  B status after A's Ctrl-C: (empty; B has a prompt)
  A screen tail: ❯ spin^C / Stopped: Ctrl-C ended the app, and Dream restarted its shell from the last saved state.
  ```
  Want: A keeps the computer across its own restarts; B keeps waiting until A closes.
  Fix: take `navigator.locks.request("dream-computer", …)` in `BrowserLink` on the page and hold it for the page's life. Start Workers only while the page holds it, so restarts keep it. Add a web.spec case: two tabs, then Ctrl-C in the first, and the second still waits.

## P2 for the hardening backlog
- `worker.js` `start()` sends `Start` on every Worker restart, so after Ctrl-C or the watchdog the greeting banner and "Last login … from browser" print again (seen in probe2.txt). Native Ctrl-C prints only the error.
- There is no e2e test for the watchdog's "ran past its time limit inside a long built-in" path (`NOTES.time` in host.js). Every long JS case I tried, including regex backtracking, is stopped by QuickJS's own interrupt, so this path is untested.
- `store.js` `flush` failure (for example a quota error) restarts the Worker, which reloads from IndexedDB. That is consistent, but if the cause persists, every line fails with "a bug stopped it: …", with no hint about storage. A store that fails at boot leaves "Reload the page to try again" with no way out (for example clearing the store). Not run.
- `store.js` `#prune` lines: when the newest single line is larger than `keep.line_bytes`, the JS deletes every line, while sqlite's `id < (SELECT MIN …)` with an empty set deletes none. This is an edge case and was not run.
- `findServer`: a 200 answer that is not JSON (for example a proxy's HTML login page in front of a real Dream) silently switches to browser mode with a local IndexedDB store. Not run.
- `test.skip` on win32 for web.spec and web.setup is justified (no pinned wasi-sdk for Windows); noted only.

## Threat-model checks that held
- App sandbox: QuickJS in `engine.wasm` has no JS globals (`peek` test). Its imports are 9 WASI functions plus `dream_engine` syscall, write and take. `term.write` goes through the kernel's cap check and then `inert`. Caps are enforced by the kernel, as natively (`snoop` → `drsh::sys::denied`).
- 64 MiB memory and the 2 s time limit match native exactly (probe1, probe5). `term.read` is refused with `no_terminal` after the kernel checks it, as documented.
- Store: one IndexedDB transaction per flush, flushed before output. A kill between flushes leaves the input `accepted`, and it becomes `interrupted` at the next load. An app's write before a time-limit stop or Ctrl-C is rolled back in both builds (probe2: `ls ~` empty natively and in the browser).
- No off-origin loads: asset paths are relative, and the only URLs in `web/` are comments in the vendored xterm. Status text uses `textContent`, and terminal output goes to xterm.
- Supply chain: wasi-sdk 24 is pinned by SHA-256 per host and unpacked with `filter="data"`, and nothing is unpacked on a mismatch. No new npm dependencies.
- Deeply nested JSON in the shell behaves the same as native (probe6).

## UX notes
I viewed `web-chromium-dark.png` and `web-firefox-light.png`. Both are legible: JetBrains Mono with Nerd Font icons, the Tokyo Night colors, the table, and the miette error. They look the same as the native page. The chat button is hidden in browser mode.

## Suite output
`mise exec -- python3 scripts/looplib.py lock -- just check test` (worktree) → EXIT=0. Every cargo test binary passed. Playwright: `104 passed (1.7m)`, including web-build, 8 web-chromium and 8 web-firefox tests. Log: `target/review/F7-02-r1-opus/suite.log`.

## Earlier rounds
Round 1: none.
