# 0014 · TypeScript apps in the browser: QuickJS on WASI, not a Web Worker

- Status: Proposed
- Date: 2026-12-09
- Deciders: Danny (with the orchestrator)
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
warm figures over 140 lines. Release builds, `opt-level = "s"`, LTO.

| | A: QuickJS, `wasm32-wasip1` | B: sandboxed Web Worker |
|---|---|---|
| What runs | `drsh-quickjs` as is (rquickjs 0.15, oxc 0.161), one thread | V8 in a fresh blob Worker per call, inside an `<iframe sandbox="allow-scripts">` with CSP; oxc as wasm strips types |
| Size, raw / gzip -9 / brotli 11 | engine.wasm 3,332,173 / 1,108,316 / 820,378 B | strip.wasm (oxc only) 2,636,312 / 782,134 / 548,050 B, plus glue |
| Compile, instantiate | 8.2 ms, 0.7 ms | strip.wasm ready 13.8 ms; iframe ready 68 ms after navigation |
| First app call (cold) | load 43.6 ms + call 13.9 ms; whole line 72.8 ms | strip 13.2 ms + new Worker 6.7 ms |
| Warm app call | load 3.7 ms + call 3.8 ms; whole line 8.5 ms | new Worker 5.9 ms (a reused Worker: 0.8 ms, but not a fresh sandbox) |
| Ambient I/O | none by construction: 9 WASI imports (clocks, random, environ, `fd_write`, …), no preopens, no `path_open` | removed by subtraction: opaque origin blocks IndexedDB (`SecurityError`); CSP blocks `eval` and `new Function`; the glue deletes `fetch`, `XMLHttpRequest`, `WebSocket`, `importScripts`, `indexedDB`, `caches`, … Each new Worker API is a new hole to close |
| Memory limit | 64 MiB in QuickJS's allocator: `hog` fails with `drsh::app::memory_limit` | none: a 512 MiB `Uint8Array` succeeds |
| Time limit | interrupt handler: `spin` fails with `drsh::app::time_limit` at 2.0 s. One long native built-in (`slow`) blocks the thread (still running after 100 s), as natively | `terminate()`: `spin` stopped at 2.0 s; also stops native built-ins |
| Recorded clock | the glue as natively; `eval` gives the same `EvalError` | patched `Date` works, but `Intl` leaks the host's time zone (`America/Los_Angeles`) |
| Sync `app` import | a direct call | needs JSPI (present in Chromium 159), or `SharedArrayBuffer` + `Atomics.wait`, which needs cross-origin isolation (COOP/COEP headers; GitHub Pages sets none), or async app calls in drsh |

## Decision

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
  stops native built-ins. Rejected: a second engine whose semantics differ
  from QuickJS (`Intl`, errors, stack traces), no memory limit, ambient I/O
  closed only by deleting globals, the glue and `Value` conversion ported
  to JS, and a synchronous boundary that only JSPI or cross-origin
  isolation can bridge.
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
