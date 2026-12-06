# Escalations

Questions for Danny. An open entry blocks its item. To answer, change `[ ]` to
`[x]` and write the answer below it. The orchestrator picks it up on the next
tick.


## 2026-12-05 · F3-06 (`;` separates commands) · reviews/F3-06-r1.md
- Q1: what should a bare `;` inside `( )` and `{ }` do? Today it is a plain word character, so `(mkdir g; touch g/x)` silently makes folders `g;`, `touch`, `g`. A) parse error (recommended by reviewer) · B) statement separator as in Nushell · C) keep.
- Q2: bullet 1 says output shows before the next pipeline runs; with `sleep` (which waits after the line) output appears only at the end. A) accept and reword the bullet (recommended) · B) error on a pipeline after `sleep` · C) redesign so the line pauses at `sleep`.

## 2026-12-05 · Hardening rows proposed for after the MVP (one batch)
Each reviewer agreed to defer. Danny: "defer all" or name rows to fix now.
1. Error text not counted in the 1 MiB output cap (input cap bounds it to ~250 KB)
2. Tables overflow on a 6-column terminal (below documented minimum)
3. Two disk syncs per line (~5–10 ms; durability trade-off; revisit at F4)
4. App time budget in time, not steps (needs Wasmtime fuel, F9)
5. A stuck native call can run for days (needs a killable app process)
6. Stuck-call cap can overshoot (bounded by the 64-session cap)
7. Blank headless WebGL screenshot at DPR 2–3 (headless quirk); plus a one-time manual check on a real Retina screen and phone, or drop it

### Resolved 2026-12-05: Danny took the orchestrator's recommendations. F3-06: Q1 → B (`;` separates statements in `( )` and `{ }`), Q2 → A (output in order at line end; bullet reworded). After-MVP batch: all 7 deferred (row files record it).
