# DreamOS

⚠ This file is hard-limited to ≤100 lines. Update spokes, not the hub.

## Intent

Dream is an AI-native, hosted, functional virtual operating system, and Apollo
is its first distribution. AI agents build this repo in a loop, and Danny
approves each milestone.

## Stack

- Rust 1.100.1 (pinned in `mise.toml`): supervisor, microkernel (WASM), host CLI
- Wasmtime and QuickJS-in-WASM: runtime for restricted TypeScript actors
- SQLite: journal and state
- Python 3.13 (stdlib only): loop and gate scripts
- just: task runner. mise: toolchain. colima and Docker: dev container.
- License: MIT OR Apache-2.0

## Essential Commands

- **Setup**: `mise install`
- **Build**: `just build`
- **Test**: `just test` (e2e only)
- **Gate**: `just check` (full) and `just check-fast`
- **Format**: `just fmt` (tidy only, never a gate)
- **Lint**: `just lint` (tidy only, never a gate)
- **Loop status**: `just status`

## Spoke Index

- [PRD](docs/PRD.md): the product spec (frozen). Cite its ids.
- [ROADMAP](ROADMAP.md): the build queue, milestones and "done when" contracts.
- [Agent rules](docs/repo/agent-rules.md): rules for every agent. Read this first.
- [Build loop](docs/repo/loop.md): orchestrator, roles, models and human gates.
- [Testing](docs/repo/testing.md): e2e-only test policy.
- [CI](docs/repo/ci.md): the GitHub workflow on Linux and Windows.
- [Architecture](docs/repo/architecture.md): layers, invariants and crates.
- [Loop research](docs/research/agentic-loop.md): sources for the loop design.
- [Decisions](docs/decisions/): decision records from spikes and design.

## Skills and Agents

- `/orchestrate`: run the build loop (start, tick, stop, status).
- `dream-implement`: implement one ROADMAP item.
- `dream-review`: completeness-first review of one item.
- `dream-validate`: validate a whole milestone before its gate.
- `dream-gate`: run and extend the gate.
- Agents in `.claude/agents/`: implementer, reviewer, fixer, spec and validator.

## Branches and Commits

- Work on `dev/0.1.0`, the dev branch. `main` gets one merge commit at MVP.
- Use Conventional Commits: `type(scope): summary`, for example `feat(sim): add virtual clock`.

## Human Gates

- `just freeze`: accept a spec. The milestone goes from review to build.
- `just approve`: accept a milestone. The next milestone goes to spec.
- `just pause` and `just resume`: stop and restart the loop.
