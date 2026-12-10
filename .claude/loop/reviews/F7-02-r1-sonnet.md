verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F7-02  round: 1  subject: item/F7-02@1ad9f8b

Seat: Sonnet, lens: the contract. Evidence folder: target/review/F7-02-r1-sonnet/ (repro.sh, probe.mjs, recur.mjs, logs).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just web-build` makes a static site: web/ page, drsh and builtins as wasm, the chosen engine | scripts/web_build.py | I ran `just web-build` under the loop lock: kernel.wasm 1.28 MB, shell.wasm 2.21 MB, engine.wasm 3.45 MB, build.json; wasi-sdk pinned by SHA-256 | PROVEN |
| 2 | No server found, drsh runs in the browser; IndexedDB; files survive reload | web/browser/{host,worker,store}.js, terminal.js | web.spec.mjs "finds no server" and "survive a reload", web-chromium and web-firefox, all green in my run; my probe also showed /apps files kept and /tmp empty after reload | PROVEN |
| 3 | Themes, fonts, coreutils behave as native; RPC/MCP left out and `help` says why | builtins.rs `help agents` text; parity test of 40 lines | parity test green in both browsers; theme and font tests green. One parity break found (finding 1) | PARTIAL (see finding 1) |
| 4 | Playwright e2e on a local static server: type, reload, persist, screenshots in both themes | tests/browser/web.spec.mjs, static.mjs | 17/17 pass (`npx playwright test --project=web-chromium --project=web-firefox`); screenshots web-{chromium,firefox}-{dark,light}.png written; I viewed web-chromium-light.png: legible, JetBrains Mono, Tokyo Night colours | PROVEN |

## Findings
- [ ] P1 `crates/drsh-quickjs/src/sandbox.rs:33` (MAX_STACK, 1 MiB, tuned for the native thread) and `crates/drsh-quickjs/src/module.rs`: deep recursion in an app is not the same in the browser. QuickJS's stack check counts the shadow stack, so V8's own wasm call stack overflows first. The engine instance traps, and the app cannot catch the error. The app is `run() { const f=(n)=>f(n+1)+1; try { f(0) } catch (e) { return "caught " + e.name } return "no" }`. Ran in the browser (target/review/F7-02-r1-sonnet/recur.mjs, `mise exec -- node target/review/F7-02-r1-sonnet/recur.mjs`) → `Error: drsh::app::failed  × the app 'catchy' was stopped: the app engine failed (the app engine stopped (engine.wasm stopped: RangeError: Maximum call stack size exceeded))`. Ran natively (`dream run catchy` on the worktree binary) → `caught RangeError`. Want: the same result. The plain `deep` app also gives `the app 'deep' failed: RangeError: Maximum call stack size exceeded` with a source span natively, and the engine-failed text in the browser (probe.mjs, probe-chromium.log). It is contained (no escape; a fresh engine takes the next call), but the contract says apps behave as native and the parity claim in architecture.md and decision 0014 says "the same engine, the same sandbox". Fix: under `cfg(target_family = "wasm")` set a smaller QuickJS max stack (a few hundred KiB, tuned so QuickJS's RangeError fires before V8's limit in both Chromium and Firefox), and add a parity line to SAME_AS_NATIVE with a try/catch recursion app.

## What I pressed and found sound (no finding)
- Sandbox: an app's globals are the QuickJS set only (no fetch, indexedDB, postMessage, WebAssembly, self, importScripts, setTimeout); `eval` behaves as native. The WASI imports are the 9 listed, with no files or preopens.
- Limits: `spin` stops with `drsh::app::time_limit` at 2.0 s in Chromium and Firefox. `hog` stops with `drsh::app::memory_limit` (64 MiB) in 0.3 s. Ctrl-C and the watchdog end the Worker, and a new one resumes from the store (test green).
- Injection: a file named `<img src=x onerror=alert(1)>` listed with `ls` creates 0 DOM elements; output goes through xterm. UI events are validated in `uiEvent`.
- Off-origin: 0 requests outside the static server's origin (Chromium; the probe's `off-origin requests: []`).
- Supply chain: wasi-sdk 24 archive checked against a SHA-256 pin before unpacking (`filter="data"`); no new npm or vendored JS.
- Two tabs: Web Lock `dream-computer`; test green in both browsers.
- Test tampering: none. ROADMAP.md and PRD.md are untouched. The grep for stubs found only the Windows `test.skip` (documented, Linux CI) and an HTML `placeholder` attribute.

## P2 for the hardening backlog
- `store.js` `flush()` empties its queue before the IndexedDB transaction commits. A quota error or aborted transaction leaves memory ahead of disk until the Worker restarts. It surfaces as a restart note, so no silent loss, but the batch is dropped rather than retried. I did not run a quota-error repro.
- web.spec.mjs is skipped on Windows (wasi-sdk is pinned for Linux and macOS only).
- The unpacking step in web_build.py does not verify the `.part` file's length against the server's before the hash (the hash covers it, so harmless).

## UX notes
Viewed target/browser/screenshots/web-chromium-light.png (dark and Firefox shots were also written by the passing tests). The prompt, the table, the error box and the Nerd Font icons render as in native. The `ls` modified column shows a local offset (`-08:00`), which equals native on this host. No broken screens.

## Suite output
- `just check` (worktree, under lock): Finished `dev` profile, no errors.
- Playwright `web-chromium` and `web-firefox` (plus the `web-build` setup): 17 passed (36.0 s).
- `just test` (worktree, under lock): every Rust `test result:` line ok, 0 failed. The Playwright stage ended `2 failed, 102 passed`: web.spec.mjs "files, the folder and the history survive a reload" in web-chromium and web-firefox (`expect(stored).toContain("dream")`, received `["dream:/"]`). I do not count this against 1ad9f8b. While I reviewed, the worktree held uncommitted edits by someone else (`git status` shows web/browser/{store,worker,host,wasm}.js, sandbox.rs, tests/browser/web.spec.mjs, docs modified; HEAD still 1ad9f8b). The store now names its database `dream:/`, and the spec file changed under my run (the failure trace shows line 143, the file now has the check at line 173). My own findings and the 17/17 run were on the committed 1ad9f8b build (built 08:03, before those edits). The orchestrator should rerun on the committed subject.

## Earlier rounds
Round 1, none.
