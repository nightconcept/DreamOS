# 0007 · The MVP is the self-hosting threshold, with a swappable DreamKernel

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator)
- Related: PRD §3, §6, §10, §18 (M1, M7), A14, A27, A28; [0001](0001-storage.md),
  [0002](0002-drsh-native-pipeline-language.md), [0005](0005-store-trait.md),
  [0008](0008-claude-code-outside-through-ports.md),
  [0009](0009-sealed-source-available-primitives.md); docs/VISION.md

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

**The kernel boundary in the MVP (revised 2026-12-05 after Danny's review):**

- **DreamKernel.** A pure Rust crate (`dream-kernel`) compiled to
  `kernel.wasm` and run on Wasmtime with fuel metering. It holds the system's
  rules:
  - **System calls:** dispatch, with a capability check on every call.
  - **Processes:** the process and session table (`ps`, `kill`).
  - **The filesystem:** Dream's rules for paths, limits and optimistic
    concurrency.
  - **Scheduling:** time and work budgets.
  - **Transitions:** inputs become state and effects.
  - **Audit.**

  The kernel reaches the supervisor only through a narrow, versioned set of
  host calls. It holds no I/O and no secrets.
- **Userspace.** drsh, its builtins and TypeScript apps. They talk to the
  kernel through system calls. drsh runs as its own module, `shell.wasm`,
  under the supervisor, beside `kernel.wasm`. A signed Dream release can
  hot-swap it the same way as the kernel. Users, apps and agents cannot. The `Host` trait becomes the versioned syscall
  ABI (PRD K-07).
  - drsh and the builtins are sealed, source-available primitives that
    nothing inside Dream can replace (decision 0009).
  - Apps reach the kernel through the `sys` syscall API, so users and agents
    can build replacements next to the primitives.
- **Supervisor.** The native `dream` binary. It owns the server, the `Store`
  (SQLite), the clock, the QuickJS host, the port and the kernel lifecycle.
  It cannot swap itself live (PRD §10). A supervisor upgrade is a controlled
  restart: re-exec with socket handoff, restore from the journal, and fall
  back to the previous binary if the new one fails its health check.
- **What can change live.** Apps change on their next call. The DreamKernel
  and `shell.wasm` change through staged swaps. Everything else changes
  through a supervisor restart that keeps all state.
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
- **drsh as the kernel** (this record's first draft). It was convenient,
  because a swap would be easy to see. But the shell is a userspace program,
  not the system's rules, and Danny keeps drsh sealed (decision 0009).
  Rejected.

## Consequences

- A new feature, "Self-hosting: supervisor, WASM kernel and live swap", goes
  in the MVP. It is placed after F5 (apps) and before surfaces and the
  browser build.
- The `Host` trait becomes the syscall ABI. It is versioned, and a change to
  it needs a migration plan (PRD K-07). The filesystem rules and the session
  table move from the supervisor into the DreamKernel.
- Wasmtime brings deterministic fuel metering. That closes the
  time-budget item in the hardening backlog for kernel code.
- F8 (polish and release) leaves the MVP. Danny cut it.
