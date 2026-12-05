# 0005 · Storage behind a `Store` trait with a conformance suite

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator)
- Related: [0001](0001-storage.md); PRD §8, §9, §16, A08–A10, A30; ROADMAP
  F3-02, F7-02

## Context

[0001](0001-storage.md) chose SQLite for the journal, the state tree and the
outbox. SQLite fits Dream: it is embedded, durable, uses one file per
computer, and also runs in the browser as WASM. Danny wants to be able to try
other databases later. The browser build (F7) may also need a different
backend. If storage calls are spread through the `dream` crate, every
experiment becomes a refactor. Backends also differ in their durability
semantics (fsync, torn writes, lock behavior), so "it works" is not enough to
trust a new one.

## Decision

- **A `Store` trait.** All persistence goes through it, in the `dream` crate.
  It covers appending to the journal, committing a transition atomically
  (state, revision pointer and outbox together), reading and writing state
  nodes, and blobs. drsh never sees it. drsh keeps using the `Host` trait.
- **A conformance suite.** One test suite runs against every backend:
  - atomic commit or no commit
  - durability after SIGKILL at each commit boundary (A08–A10, A30)
  - the optimistic concurrency rule from F2-04 (drsh.md "Concurrency")
  - limits, ordering and restart recovery

  A backend counts as supported only when it passes the whole suite.
- **SQLite is the first backend and the only one in the MVP.** Others (for
  example redb, fjall, LMDB, libSQL, or a browser backend for F7) are added
  as experiments behind the trait, each with a decision record if it becomes
  supported.

## Alternatives

- **Call SQLite directly from the `dream` crate.** Simpler at first, but every
  experiment and the browser build would need a refactor. Rejected.
- **A generic key-value trait (get/put/scan).** Too low-level: atomic
  transitions, the journal and the outbox would be rebuilt on top of each
  backend, and they would drift apart. Rejected in favor of a trait that
  speaks Dream's own operations.
- **An ORM or a SQL abstraction layer (Diesel, SeaORM, sqlx Any).** It ties
  every backend to SQL. Rejected.

## Consequences

- F3-02 defines the trait and the suite together with the SQLite backend.
- Every new backend has to pass the same kill-and-recover tests, so a weaker
  durability model cannot ship quietly.
- The trait is a seam to keep stable. If it changes, every backend changes
  too, so it grows only when a real operation needs it.
