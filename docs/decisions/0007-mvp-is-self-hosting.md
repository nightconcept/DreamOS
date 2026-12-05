# 0007 · The MVP is the self-hosting threshold, with a swappable WASM kernel

- Status: Proposed (Danny accepts or adjusts the kernel boundary)
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator)
- Related: PRD §3, §6, §10, §18 (M1, M7), A14, A27, A28; [0001](0001-storage.md),
  [0002](0002-drsh-native-pipeline-language.md), [0005](0005-store-trait.md),
  [0008](0008-claude-code-outside-through-ports.md); docs/VISION.md

## Context

v0.1.0 is not a shippable product. Danny defines the MVP as the point where
Dream can start to be built from inside itself. That covers userspace tools,
and also the kernel, when the agent decides a change belongs there. The PRD
describes the end state:

- a trusted supervisor
- a Rust microkernel compiled to WASM and run on Wasmtime
- live kernel replacement with shadow replay, fenced activation and rollback
  (§10, M7)

drsh is already pure. It talks to the world only through the `Host` trait, it
returns state and effects, and it builds for `wasm32-unknown-unknown`. The
`dream` binary already does all the I/O: the server, the filesystem, storage,
the clock and the app engine.

## Decision

**The MVP is reached when Claude Code, working through Dream's port, can do
all of the following without breaking the running computer:**

1. **Userspace:** build and install a userland app.
2. **Kernel, the happy path:** change the kernel, build it, run the tests,
   stage the new kernel into Dream, and see the supervisor swap it in live,
   with every session and every piece of state kept.
3. **Kernel, the failure path:** see a broken kernel refused, or rolled back
   to the last good one.

**The kernel boundary in the MVP:**

- **Kernel.** drsh (the parser, the evaluator, the builtins and the renderer)
  plus session dispatch, compiled to one `kernel.wasm`. It runs on Wasmtime.
  It reaches the world only through host functions that implement the `Host`
  trait. It holds no I/O and no secrets.
- **Supervisor.** The native `dream` binary. It owns the server, the `Store`
  (SQLite), Dream's filesystem, the clock, the app engine (QuickJS), the port
  and the kernel lifecycle.
- **Kernel lifecycle:**
  1. **Stage.** A new kernel is uploaded through the port. That requires an
     administrator capability (PRD S-05).
  2. **Check.** The supervisor checks the module's ABI version.
  3. **Shadow replay.** The supervisor replays recent journal entries against
     the candidate, with no real effects.
  4. **Activate.** If the results match and a test receipt from the host
     toolchain is present, it waits for an event boundary, migrates session
     state, swaps atomically and fences the old kernel.
  5. **Watch and roll back.** If the new kernel fails while running, the
     supervisor rolls back to the last known good kernel. A rescue path
     restores the last good kernel even if the active one cannot start.
- **Building and testing happen outside Dream**, in the host toolchain that
  Claude Code drives (`just` recipes, a skill). Only the built artifact and
  its test receipt pass in through the port (decision 0008).

## Alternatives

- **Self-update the whole `dream` binary and restart.** Simpler, but there is
  no live swap and no trust boundary between the supervisor and the kernel.
  Danny chose the PRD's Rust and WASM kernel.
- **The kernel as a TypeScript actor.** Fast to iterate, but it departs from
  the PRD and weakens the trust boundary. Rejected.
- **A minimal kernel with only scheduling and routing, and drsh outside.** It
  is closer to the PRD's eventual microkernel. A kernel swap would then
  change almost nothing that users or agents can see. Revisit after the MVP.

## Consequences

- A new feature, "Self-hosting: supervisor, WASM kernel and live swap", goes
  in the MVP. It is placed after F5 (apps) and before surfaces and the
  browser build.
- The `Host` trait becomes the kernel ABI. It is versioned, and a change to
  it needs a migration plan (PRD K-07).
- Wasmtime brings deterministic fuel metering. That closes the
  time-budget item in the hardening backlog for kernel code.
- F8 (polish and release) leaves the MVP. Danny cut it.
