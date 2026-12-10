# DreamOS

⚠ This file is hard-limited to ≤100 lines. Update spokes, not the hub.

## Intent

DreamOS, "A Dream of Personal Computing": an experimental, AI-native fantasy OS built from a
few restricted primitives. AI agents build it from `docs/ROADMAP.md`. Read
[docs/VISION.md](docs/VISION.md) first: its principles decide open choices.

## Stack

- Rust 1.100.1: the `dream` binary (server, RPC, store) and `drsh` (the shell)
- drsh: a Nushell-style shell with Rust builtins; apps in TypeScript on QuickJS
- Web: plain HTML and JS, xterm.js, JetBrains Mono with Nerd Font symbols. No bundler.
- SQLite: journal and state, in `DREAM_HOME` (default `~/.config/dream/`)
- Tests: Rust e2e harness and Playwright (Node 24). Scripts: Python 3.13.14.
- Tools: mise (toolchain), just (tasks), watchexec (dev reload)
- License: MIT OR Apache-2.0

## Essential Commands

- **Setup**: `mise install`
- **Build**: `just build`
- **Dev**: `just dev` (live reload, like vite)
- **Check**: `just check` (fast compile check)
- **Test**: `just test` (e2e only)
- **Web build**: `just web-build` (Dream as a static site with no server, in `target/web/`)
- **Ready**: `mise exec -- just ready` (the one check before an agent reports done; see [agent rules](docs/repo/agent-rules.md))
- **Loop**: the orchestrator runs `.claude/skills/orchestrate/scripts/loop.py start|merge|log|status` (see [build loop](docs/repo/loop.md))
- **Format**: `just fmt`; CI gates on `cargo fmt --all --check` (decision 0013)
- **Lint**: `just lint`: Clippy (warnings denied), crate boundaries, comments, waits. A CI gate (decision 0013)
- **Clean**: `just clean` (all outputs). `just clean-old` keeps the current binaries.
- **Release**: `just release <version>`

## Branches and Commits

- The dev branch is `dev/0.1.0`. Do all work there. `main` gets one merge commit per release.
- Use Conventional Commits: `type(scope): summary`, for example `feat(shell): add ls`.

## Spoke Index

- [Vision](docs/VISION.md): mission, vision and how we decide. Read this first.
- [ROADMAP](docs/ROADMAP.md): the build queue and "done when" contracts.
- [Agent rules](docs/repo/agent-rules.md): rules for every agent. Read this first.
- [Threat model](docs/repo/threat-model.md): what blocks a review, and the hardening backlog.
- [Architecture](docs/repo/architecture.md): MVP shape, repo layout and runtime paths.
- [Syscalls](docs/repo/syscalls.md): the `sys` API for apps, versioned, with its error codes.
- [drsh](docs/repo/drsh.md): the shell design, the builtins list and the app runtime.
- [Surfaces](docs/repo/surfaces.md): `surface/1`, the UI trees apps draw beside the terminal, and their events.
- [Design](docs/repo/design.md): Tokyo Night colors, tokens, ANSI roles and contrast rules.
- [Terminal look](docs/repo/terminal-look.md): premium terminal design study and implementation checklist.
- [Testing](docs/repo/testing.md): e2e harness and browser tests.
- [Self-hosting](docs/repo/self-hosting.md): the loop that builds Dream from its chat box: apps, kernel release, stage, rollback.
- [Build loop](docs/repo/loop.md): orchestrator, roles and where Danny comes in.
- [CI](docs/repo/ci.md): GitHub workflow on Linux and Windows.
- [PRD](docs/PRD.md): the long-term product spec. Cite its ids.
- [Loop research](docs/research/agentic-loop.md): sources for the loop design.
- [Decisions](docs/decisions/README.md): decision records, their policy and the index.

## Skills and Agents

- `/orchestrate`: run the build loop (start, tick, stop, status).
- `dream-implement`: build one ROADMAP item test-first.
- `dream-review`: completeness-first review of one item, including the UX.
- `dream-screenshot`: screenshot the web UI (`just screenshot <url>`) to see it.
- `verify-dream`: launch Dream, drive it, keep evidence (`just verify up|run|shot|down`); has a feature map.
- `dream-instance`: how an agent talks into a running Dream (MCP, RPC, `dream run`).
- Agents in `.claude/agents/`: implementer, reviewer and fixer.
