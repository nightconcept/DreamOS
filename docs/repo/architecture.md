# Architecture

A short map of the system. The authority is [../PRD.md](../PRD.md) §3–§5.
Update this spoke when a crate or a seam is added.

## Layers (top to bottom)

| Layer | Implementation | PRD |
|---|---|---|
| Control gateway | Authenticated CLI, RPC, MCP adapter. RPC is canonical. | §12, §13 |
| Userspace | Restricted TypeScript actors, source authoritative (shell, desktop, apps) | §5, §12 |
| Actor runtime | QuickJS in WASM, a fresh context per handler | §4, §5 |
| Microkernel | Rust compiled to WASM. Proposes transitions, does no host I/O. | §6, §10 |
| Supervisor | A native Rust service. Owns commits, sandbox, effects and rescue. | §3, §9 |
| Host | Docker on Linux first (P0) | §16 |

## Invariants that every change keeps

- Handlers are pure: state + message in, state + effects out.
- Only the supervisor does durable writes and host I/O.
- Time, randomness and external results are recorded inputs, so replay is
  exact.
- There is one active writer, and commits happen in a deterministic global
  order.

## Crates

| Crate | Purpose | Since |
|---|---|---|
| `crates/dream` | Host CLI binary | M0a-01 |
| `crates/dream-sim` | Seeded RNG, virtual clock, event queue, fault injection | M0a-05, M0a-06 |

Add a row when a crate lands.
