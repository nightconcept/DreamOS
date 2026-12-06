# Escalations

Questions for Danny. An open entry blocks its item. To answer, change `[ ]` to
`[x]` and write the answer below it. The orchestrator picks it up on the next
tick.


## 2026-12-06 · F3-06 (`;` separates commands) · reviews/F3-06-r1.md
- Q1: what should a bare `;` inside `( )` and `{ }` do? Today it is a plain word character, so `(mkdir g; touch g/x)` silently makes folders `g;`, `touch`, `g`. A) parse error (recommended by reviewer) · B) statement separator as in Nushell · C) keep.
- Q2: bullet 1 says output shows before the next pipeline runs; with `sleep` (which waits after the line) output appears only at the end. A) accept and reword the bullet (recommended) · B) error on a pipeline after `sleep` · C) redesign so the line pauses at `sleep`.
