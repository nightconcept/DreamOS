# Escalations

Questions for Danny. An open entry blocks its item. To answer, change `[ ]` to
`[x]` and write the answer below it. The orchestrator picks it up on the next
tick.


## 2026-12-05 · F3-06 (`;` separates commands) · reviews/F3-06-r1.md
- Q1: what should a bare `;` inside `( )` and `{ }` do? Today it is a plain word character, so `(mkdir g; touch g/x)` silently makes folders `g;`, `touch`, `g`. A) parse error (recommended by reviewer) · B) statement separator as in Nushell · C) keep.
- Q2: bullet 1 says output shows before the next pipeline runs; with `sleep` (which waits after the line) output appears only at the end. A) accept and reword the bullet (recommended) · B) error on a pipeline after `sleep` · C) redesign so the line pauses at `sleep`.
- [x] Resolved 2026-12-05 (see the note under the next entry).

## 2026-12-05 · Hardening rows proposed for after the MVP (one batch)
Each reviewer agreed to defer. Danny: "defer all" or name rows to fix now.
1. Error text not counted in the 1 MiB output cap (input cap bounds it to ~250 KB)
2. Tables overflow on a 6-column terminal (below documented minimum)
3. Two disk syncs per line (~5–10 ms; durability trade-off; revisit at F4)
4. App time budget in time, not steps (needs Wasmtime fuel, F9)
5. A stuck native call can run for days (needs a killable app process)
6. Stuck-call cap can overshoot (bounded by the 64-session cap)
7. Blank headless WebGL screenshot at DPR 2–3 (headless quirk); plus a one-time manual check on a real Retina screen and phone, or drop it

- [x] Resolved 2026-12-05: Danny took the orchestrator's recommendations. F3-06: Q1 → B (`;` separates statements in `( )` and `{ }`), Q2 → A (output in order at line end; bullet reworded). After-MVP batch: all 7 deferred (row files record it).

## 2026-12-10 · F7-01 (spike: TypeScript apps in the browser) · reviews/F7-01-r2.md, docs/decisions/0014 on item/F7-01
- [x] Which engine runs TypeScript apps in the browser build (F7-02), and which browsers must it support?
  - **Danny (2026-12-10): A, QuickJS. Target Chrome and Firefox.**
  - A) QuickJS on `wasm32-wasip1` (recommended): same engine, glue and limits as native, including the 64 MiB memory cap; the sync `app` call works in every browser with wasm; about 820 KB brotli on first visit; little new code.
  - B) the browser's own JS in a sandboxed Worker: about 272 KB smaller and faster to start; no memory limit; sandbox closed by deleting globals; the sync call needs JSPI (Chromium only) or a COI service worker; port sandbox.rs to JS and keep two engines in step.

## 2026-12-10 · F7-02 (browser build) · round 4 without PASS · reviews/F7-02-r1.md … F7-02-r4.md
Every bullet is proven and the suite is green (110 Playwright tests, Chrome and Firefox). Fixed so far: the insecure-origin data loss (P0), the tab lock on Ctrl-C, and runtime engine crashes from deep recursion in every path probed (plain, JSON, Proxy, iterator helpers, ~100 mixed shapes). Two P1s are left, both about apps hitting the browser's smaller stack:
- P1-1: an app recursing over the deepest value drsh holds (127 levels from `from json`) works natively but throws a catchable RangeError in the browser from ~120 levels. Likely fix: raise engine.wasm's stack limit (~170 KiB) or trim the per-frame cost, plus a test.
- P1-2: the new 256-level source-nesting guard can be bypassed (multi-line `?:`/`=`/`**` chains, `{} / ((…)) / 1`), and the bypass still crashes the engine at app load in the browser (the shell survives). Likely fix: make the guard only over-count.
- [x] How should F7-02 proceed?
  - **Danny (2026-12-10): A. Then just document gaps on the next round. No more work on trying to go deeper after this.**
  - A) Allow a round 5: one more Opus fixer for these two P1s, then review (recommended; both fixes look mechanical).
  - B) Accept both as documented browser limits now: fix the docs only, then review and merge; the two P1s go to the hardening backlog.
  - C) Something else.

## 2026-12-10 · F7-03 (GitHub Pages) · reviews/F7-03-r1.md, docs/repo/ci.md
F7-03 passed review. Its `pages` workflow deploys on each push to `dev/0.1.0`, which publishes the site at https://nightconcept.github.io/DreamOS/. The loop holds the dev push that would start the first deploy until you set these:
- [x] Settings > Pages > Source = GitHub Actions.
- [x] Settings > Environments > github-pages > Deployment branches: add `dev/0.1.0` (or `dev/*`); `main` is allowed by default.
  - **Danny (2026-12-10): "Pages set". Verified: build_type=workflow; branch policies dev/*, main.**
Tick both (or say "pages set") and the loop pushes dev, which runs the first deploy and its smoke test.

## 2026-12-10 · F8-02 (release v0.1.0) · reviews/F8-02-r2.md, docs/repo/release-0.1.0.md
The release prep is merged into dev (676f8bb) and pushed. Both "done when" bullets are Danny's hand steps; F8-02 stays blocked on them:
- [ ] Walk the README quick start on macOS (docs/repo/release-0.1.0.md, section 1).
- [ ] Stop the loop (tell the orchestrator, or `/orchestrate stop`), commit the main checkout's loop files, then run `mise exec -- just release 0.1.0` from ~/git/DreamOS (section 2).
