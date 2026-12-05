# ROADMAP

The build queue for DreamOS. The orchestrator (`/orchestrate`) reads this file
every tick. **Only the orchestrator edits `status:` lines.** Danny owns
everything else. Agents that think an item is wrong write to
`loop/escalations.md`.

## Milestone status

```text
active: M0a
M0a: review
M0b: planned
```

Milestone states: `planned`, `spec`, `review`, `build`, `gate`, `done`. See
[docs/repo/loop.md](docs/repo/loop.md).

## Item format

```markdown
### <ID> · <title>
- status: todo | implementing | reviewing | fixing | done | blocked | escalated
- deps: <ids> | none
- model: opus | sonnet          (implementer model; reviewer is always opus)
- prd: <PRD section or ids>
- done when:
  - <checkable bullet>
- verify: <commands that prove it>
```

---

## M0a · Harness (back-pressure first)

Goal: give every later item a strong, fast, agent-readable check before any OS
code exists. Exit gate: Danny signs off on the harness.

### M0a-01 · Cargo workspace and toolchain
- status: todo
- deps: none
- model: sonnet
- prd: §4, G9
- done when:
  - Root `Cargo.toml` is a workspace with `resolver = "3"` and edition 2024. Members live under `crates/`. `[workspace.package]` sets `license = "MIT OR Apache-2.0"`, and every crate inherits it.
  - The toolchain comes from `mise.toml` (rust 1.100.1). `rust-toolchain.toml` pins the same version, with the `rustfmt` and `clippy` components (used for tidying only).
  - `Cargo.lock` is committed. `just build` and `just test` use `--locked`.
  - A first binary crate `crates/dream` (the future host CLI) prints its version with `dream --version`. One e2e test in `crates/dream/tests/` runs the built binary and checks that output.
  - `just build`, `just test` and `just check` pass on a clean clone after `mise install`. The GitHub CI workflow is green on Linux and Windows.
- verify: `mise install && just check`

### M0a-02 · Dev container
- status: todo
- deps: M0a-01
- model: sonnet
- prd: §16 (unprivileged container)
- done when:
  - `docker/dev.Dockerfile` builds an image with mise (rust, python, node, just) and the Claude Code CLI. It runs as a non-root user and uses the same versions as `mise.toml`.
  - `docker/compose.yaml` bind-mounts the repo, keeps a named volume for `~/.claude` and cargo caches, and reads `CLAUDE_CODE_OAUTH_TOKEN` from `.env`, which is gitignored.
  - `just box` starts colima if it is down, builds the image and opens a shell in the container.
  - `just box-check` runs `just check` inside the container, and it passes.
  - `docs/container.md` explains first-time setup in 10 lines or fewer.
- verify: `just box-check`

### M0a-03 · Gate script with logs
- status: todo
- deps: M0a-01
- model: opus
- prd: §19 (automated suites)
- done when:
  - `scripts/gate.py` (stdlib only) is built from `.claude/skills/dream-gate/scripts/gate.template.py`, with `--fast`, `--explain` and `--verbose`.
  - Each step writes `.gate-logs/<run>/<NN>-<step>.log`. The console prints one line per step. A failure prints `ERROR <step>: <reason>` and the log path.
  - `CHANGE_RULES` covers `crates/**`, `acceptance/**`, `scripts/**`, `docs/**` and `*.md`. Unmatched files run the full baseline.
  - Gate steps: frozen-check, build, test, determinism (full), acceptance (full). No lint or format step.
  - `just check` and `just check-fast` call the gate. The pre-commit hook (`just hooks`) runs `just check-fast`.
  - `scripts/checks/tests/` has a test showing that an unmatched file triggers the full baseline.
- verify: `just check && python3 scripts/gate.py --explain`

### M0a-04 · Reviewer audit report (not a gate)
- status: todo
- deps: M0a-01
- model: sonnet
- prd: §5 (untracked time/randomness)
- done when:
  - `just audit` (`scripts/audit.py`, stdlib only) prints a report of placeholder markers (`todo!`, `unimplemented!`, `dbg!`, `TODO`, `FIXME`) and direct OS time and randomness (`SystemTime::now`, `Instant::now`, `thread_rng`, `rand::random`) in `crates/**/src`, as `file:line: kind`.
  - `just audit` always exits 0. It is a reading aid for reviewers and never a gate or CI step.
  - An e2e test runs `scripts/audit.py` on a fixture tree and checks that the report lists each seeded marker.
- verify: `just audit && just test`

### M0a-05 · dream-sim: seeded RNG, virtual clock, event scheduler
- status: todo
- deps: M0a-01
- model: opus
- prd: K-04, R-04, §21 (nondeterminism risk)
- done when:
  - The crate `crates/dream-sim` exposes a `Sim` with a seeded RNG (a documented algorithm, stable across platforms), a virtual monotonic clock, and a deterministic event queue. Events at the same time are ordered by insertion sequence.
  - All time and randomness come through injectable traits (`Clock`, `Entropy`). They have sim versions and real versions. Only the real versions may touch the OS.
  - The sim produces a canonical trace and a stable `trace_hash()` (sha256 over a canonical encoding).
  - e2e tests in `crates/dream-sim/tests/` drive the public API only. Generated seeds and event programs (proptest) show that two runs give the same trace hash, and that different seeds give different hashes on a non-trivial program.
- verify: `cargo test -p dream-sim`

### M0a-06 · Fault injection hooks
- status: todo
- deps: M0a-05
- model: opus
- prd: R-07, A30, §9
- done when:
  - The sim has named fault points that code under test can declare, such as `before_commit` and `after_commit_before_ack`. A seeded fault plan can trigger crash, torn write, lost fsync, and duplicated, delayed or dropped messages at those points.
  - A simulated storage device (an in-memory block store) models fsync. Unsynced writes can be lost or torn on a simulated crash.
  - e2e tests through the public API show that each fault kind fires at a chosen point, and that the same seed and plan reproduce the same fault sequence.
  - The crate docs explain how a later crate declares its own fault points.
- verify: `cargo test -p dream-sim`

### M0a-07 · Determinism check in the gate
- status: todo
- deps: M0a-03, M0a-05
- model: sonnet
- prd: A03, R-04
- done when:
  - `just determinism [N]` runs N seeds (default 64) of the sim's sample programs twice, in separate processes, and fails if any trace hash differs. It prints the first differing seed.
  - `just determinism-seed <seed>` replays one seed and prints its trace, for debugging.
  - The full gate profile runs `determinism` with N=64, and it finishes in under 60 seconds.
- verify: `just determinism && just check`

### M0a-08 · Acceptance runner
- status: todo
- deps: M0a-03
- model: opus
- prd: §19 (A01–A32)
- done when:
  - `acceptance/` is a workspace crate. Each PRD acceptance test A01–A32 has a registry entry with its id, milestone and status: `not_started`, `pending` (the test exists but is expected to fail) or `active`.
  - `just acceptance [milestone|id]` runs the tests and prints one line per A-id: `PASS`, `FAIL`, `PENDING` or `NOT_STARTED`.
  - An `active` test that fails makes the full gate fail, because active tests are the regression ratchet. A `pending` test never fails the gate.
  - The registry is in `loop/frozen.sha256` (via `just freeze`). Agents cannot flip a test from `active` back to `pending`.
- verify: `just acceptance && just check`

### M0a-09 · Doctor
- status: todo
- deps: M0a-02, M0a-03
- model: sonnet
- prd: —
- done when:
  - `scripts/doctor.py` checks that:
    - the mise tools are installed at the pinned versions
    - the git hooks are installed and executable
    - `.gate-logs/`, `target/` and `.env` are gitignored
    - `.github/workflows/ci.yml` and the gate contain no lint or format step
    - every agent named in `.claude/skills/orchestrate/SKILL.md` exists in `.claude/agents/`
    - `loop/frozen.sha256` matches
    - `ROADMAP.md` parses: every item has the required fields, and the deps point to real ids
  - `just doctor` prints one line per check and exits 1 on any failure.
- verify: `just doctor`

## M0b · Feasibility spikes (inside the harness)

Status: planned. A spec agent expands these items when M0a passes its gate.
Each spike ends with a decision record in `docs/decisions/`.

- Wasmtime host: fuel metering (`consume_fuel`), NaN canonicalization, and interrupting an infinite loop (seed for A06)
- QuickJS compiled to WASM: a fresh context per handler; measure cold and warm cost (§21, interpreter overhead)
- Pinned TypeScript checker and transpiler, with restricted-profile AST checks (seed for A05)
- SQLite WAL/FULL durability under fault injection: kill at each boundary (seeds for A08–A10)
- Record and replay: canonical state hash compare (seed for A03)
- Go/no-go runtime decision record for Danny

## M1–M8

Status: planned. Each milestone gets a spec pass when it becomes active. See
PRD §18 for the exit deliverable of each one.
