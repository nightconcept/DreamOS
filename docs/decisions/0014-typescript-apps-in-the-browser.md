# 0014 · TypeScript apps in the browser: QuickJS on WASI, not a Web Worker

- Status: Accepted
- Date: 2026-12-09
- Deciders: Danny (with the orchestrator). Danny chose option A and the target browsers on 2026-12-10.
- Related: ROADMAP F7-01 (this spike), F7-02; [0002](0002-drsh-native-pipeline-language.md),
  [0003](0003-mvp-threat-model.md), [0009](0009-sealed-source-available-primitives.md),
  [0011](0011-versioned-syscall-abi.md); [drsh.md](../repo/drsh.md) "Apps"

## Context

F7-02 runs Dream as a static page with no server. drsh and its builtins
already build to WebAssembly (`shell.wasm`, unchanged here). Only the
TypeScript apps need an engine, behind the shell's synchronous `app` import
(`AppCall` as JSON). It must keep the app ABI (0011), a fresh sandbox per
call, the limits, the recorded clock and no ambient authority (0003).

Measured on this machine (NixOS, 8 cores), Playwright Chromium 159, pages
served from `127.0.0.1` with no cache; medians of 7 cold browser contexts,
warm figures over 140 lines. Release builds, `opt-level = "s"`, LTO. A's memory
and time probes ran in Node with the same `engine.wasm`, not in Chromium.

| | A: QuickJS, `wasm32-wasip1` | B: sandboxed Web Worker |
|---|---|---|
| What runs | `drsh-quickjs` as is (rquickjs 0.15, oxc 0.161), one thread | V8 in a fresh blob Worker per call, inside an `<iframe sandbox="allow-scripts">` with CSP; oxc as wasm strips types |
| Size, raw / gzip -9 / brotli 11 | engine.wasm 3,332,173 / 1,108,316 / 820,378 B | strip.wasm (oxc only) 2,636,312 / 782,134 / 548,050 B, plus glue |
| Compile, instantiate | 8.2 ms, 0.7 ms | strip.wasm ready 13.8 ms; iframe ready 68 ms after navigation |
| First app call (cold) | load 43.6 ms + call 13.9 ms; whole line 72.8 ms, through the real shell and sync bridge | strip 13.2 ms + new Worker 6.7 ms. Not like for like: no shell, no sync bridge, no `Value` conversion, so B's real figure is higher |
| Warm app call | load 3.7 ms + call 3.8 ms; whole line 8.5 ms | new Worker 5.9 ms (a reused Worker: 0.8 ms, but not a fresh sandbox) |
| Ambient I/O | none by construction: 9 WASI imports (clocks, random, environ, `fd_write`, …), no preopens, no `path_open` | removed by subtraction: opaque origin blocks IndexedDB (`SecurityError`); CSP blocks `eval` and `new Function`; the glue deletes `fetch`, `XMLHttpRequest`, `WebSocket`, `importScripts`, `indexedDB`, `caches`, … Each new Worker API is a new hole to close |
| Memory limit | 64 MiB in QuickJS's allocator: `hog` fails with `drsh::app::memory_limit` | none: a 512 MiB `Uint8Array` succeeds. No browser mechanism caps a Worker's heap (Node's `resourceLimits` has no equivalent; `performance.measureUserAgentSpecificMemory()` needs cross-origin isolation and is sampled and async), so a runaway app can crash the renderer |
| Time limit | interrupt handler: `spin` fails with `drsh::app::time_limit` at 2.0 s. One long native built-in (`slow`) blocked the caller's thread in Node (still running after 100 s), as natively. Under F7-02's plan (engine in a terminable Worker) `Worker.terminate()` should stop it too; not measured | `terminate()`: `spin` stopped at 2.0 s. Not shown for native built-ins: the `slow` probe finished in about 67 ms, before the limit, so `terminate()` never met a long native call |
| Recorded clock | the glue as natively; `eval` gives the same `EvalError` | the PoC's stand-in glue patches only `Date.now` and `Math.random`, and `Intl` leaked the host zone (`America/Los_Angeles`). The real `glue.js` (768 lines, plain JS) already hides the zone from `Date`, so B would run it plus an `Intl` removal; QuickJS has no `Intl`, so that stays an extra hole |
| Sync `app` import | a direct call, in every browser with wasm | needs JSPI: Chromium only today (137+; Firefox behind a pref, Safari unsupported). Or `SharedArrayBuffer` + `Atomics.wait`, which needs cross-origin isolation: GitHub Pages sends no COOP/COEP headers, but a service worker (coi-serviceworker) can inject them, at the cost of one reload on the first visit and HTTPS or localhost only. Or async app calls in drsh |
| Effort for F7-02 | the `wasm32-wasip1` module build (spike `module.rs`, about 90 lines), the 9-function WASI shim, wasi-sdk caching in CI, the Worker watchdog. Little new code; the Rust engine is reused | port `sandbox.rs` (693 lines: `Value` conversion, limits, errors) to JS; reuse `glue.js`; add an `Intl` removal; keep `compile.rs` as `strip.wasm`; the iframe, CSP and global-deletion harness; the sync bridge (JSPI, or a COI service worker plus `Atomics.wait`). More new code, and two engines to keep equal |

## Decision

Danny chose option A. F7-02 targets Chrome and Firefox. Option A needs only
wasm in both, with no JSPI or cross-origin isolation.

Option A: build `drsh-quickjs` for `wasm32-wasip1` as `engine.wasm`, with a
hand-written WASI shim of 9 functions, and call it from the shell's `app`
import. One engine, one sandbox and one glue for native and browser, so an
app behaves the same in both (principles 1, 2 and 4 of the vision).

The proof of concept runs `ls | where size > 1kb | wordcount` in Chromium
from a static page: the real `shell.wasm`, the engine above, and a fake
in-memory kernel in JS (the browser kernel and store are F7-02). Its output
is the table that `tests/e2e/tests/apps.rs` expects. It is not merged.

## Alternatives

- **B, a browser-native Worker engine.** Smaller (272 KB less brotli) and
  faster to start. Rejected: a second engine whose semantics differ from
  QuickJS (`Intl`, errors, stack traces), no memory limit (browsers cannot
  cap a Worker), ambient I/O closed only by deleting globals, `sandbox.rs`
  ported to JS, and a synchronous boundary that needs JSPI (Chromium only)
  or a COI service worker (reload on first visit). Its edge on native
  built-ins is not shown.
- **QuickJS for `wasm32-unknown-unknown`** (rquickjs-sys 0.15 vendors a
  libc for it). No WASI at all, but Rust's `Instant` panics there, so the
  time limit needs a clock import. A later size or purity step, not needed
  now.

## Consequences

F7-02 work for option A:

- `drsh-quickjs` gets a module build for `wasm32-wasip1`: run a call on the
  caller's thread instead of `on_thread`, and export `AppCall` as JSON (the
  spike's `module.rs` is about 90 lines). Add `wasm32-wasip1` to
  `mise.toml`. rquickjs-sys downloads wasi-sdk 24 with curl at build time
  (or `WASI_SDK`); CI must cache it.
- Run `shell.wasm` and `engine.wasm` in one dedicated Worker. The page is
  the watchdog: past the time limit plus `GRACE`, or on Ctrl-C, it
  terminates the Worker and starts a new one from the store (a long native
  built-in, as `MAX_STUCK` does natively).
- Wire `Port` to a JS import that calls the browser kernel, for apps with
  `caps`. `panic = "abort"` turns an engine panic into a trap: restart.
- About 0.8 MB brotli more on the first visit, then cached.

Rebuild and measure (spike sources in `target/spike/F7-01/` of the main
checkout, gitignored): `mise exec -- bash target/spike/F7-01/run.sh` from
the repo root. It builds `shell.wasm`, `engine.wasm` and `strip.wasm`, runs
the line in Node, then `measure.mjs` writes `out/summary.json` and the
screenshot `out/poc-option-a.png`. `site/probe-node.mjs probe hog spin`
runs the sandbox probes. Rust 1.100.1, Node 24.18.0, Playwright 1.65.2.
