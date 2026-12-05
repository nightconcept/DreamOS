# The Dream build loop

Status: v2, designed with Danny on 2026-12-04.
Research: [../research/agentic-loop.md](../research/agentic-loop.md).

## Goal

AI agents build Dream from [PRD.md](../PRD.md). Danny steers at milestone gates.
Between the gates, the loop runs without him.

## Core rule

An agent saying "done" proves nothing. An item is done only when an Opus
reviewer with a fresh context proves every "done when" bullet with its own
evidence. A milestone is done only when a fresh validator passes it on `dev/0.1.0`
against tests that the builders cannot edit.

## Decisions

| Topic | Decision |
|---|---|
| Driver | A long-lived Claude Code session schedules itself with cron. Each tick runs `/orchestrate tick`. |
| Orchestration | Lives in this repo: `.claude/skills/orchestrate/` and `.claude/agents/` |
| Queue | `ROADMAP.md`. Items carry "done when" contracts, deps and a model hint. |
| Per-item loop | implement -> review -> fix -> review ..., until PASS or 4 rounds, then escalate |
| Models | Implementer: Opus (Sonnet for items marked `model: sonnet`). Reviewer: always Opus. Fixer: Sonnet for mechanical fixes, Opus for redesigns. Spec and validator: Opus. |
| Review focus | Completeness first: every bullet proven, wired end to end, no stubs, no test tampering. See the `dream-review` skill. |
| Finishing | Implementers and fixers run `just fmt` and `just lint` to tidy their work, then `just test` and `just check`. |
| Gates | Build, e2e tests, frozen-check and acceptance only. Lint and format are never gates, here or in CI. |
| Tests | e2e only. See [testing.md](testing.md). |
| CI | GitHub Actions on Linux and Windows: build and test, with caching. See [ci.md](ci.md). |
| Human checkpoints | Spec freeze (`just freeze`), milestone gate (`just approve`), and escalations |
| Oracle | The spec agent drafts the tests. Danny reviews them and freezes them. A hash manifest (`loop/frozen.sha256`) guards them. |
| M0 | M0a builds the harness: gate, sim, fault injection, determinism, acceptance runner. M0b runs the PRD spikes inside it. |
| Branches | Work on `dev/0.1.0`. Item branches `item/<id>` fast-forward into it. `main` gets one merge commit at MVP. The version stays 0.1.0 until MVP. |
| Toolchain | mise, with Rust pinned to the latest stable (1.100.1 on 2026-12-04) |
| Sandbox | A dev container on the Mac through colima (M0a-02). Until then, the loop runs on the host. |

## Flow

```text
cron (every 20 min) ──▶ /orchestrate tick
  collect finished agents ─▶ apply transitions ─▶ fill free slots (max 2)

item:  todo ─▶ implementing ─▶ reviewing ─┬─ PASS ─▶ merge ─▶ done
                                ▲          └─ CHANGES ─▶ fixing ─┐
                                └────────────────────────────────┘
       (4 rounds without PASS ─▶ escalated)

milestone: planned ─▶ spec ─▶ review ─(just freeze)─▶ build
           build ─(all items done + validator PASS)─▶ gate ─(just approve)─▶ done
```

Background agents notify the session when they finish, so most transitions
happen right away. The cron tick is the heartbeat. It starts new work, re-arms
itself before the 7-day cron limit, and catches anything that was missed.

## Roles

| Role | Model | Writes | Skill |
|---|---|---|---|
| orchestrator (the session) | session model | `ROADMAP.md` status lines, `loop/*`, merges to `dev/0.1.0` | `orchestrate` |
| spec | opus | ROADMAP items and acceptance tests for one milestone | — |
| implementer | opus / sonnet | Its item branch, in its own worktree | `dream-implement` |
| reviewer | opus | `loop/reviews/<id>-r<N>.md` only | `dream-review` |
| fixer | sonnet / opus | Its item branch | `dream-implement` |
| validator | opus | `loop/reviews/<M>-validate.md` only | `dream-validate` |

## Defense in depth

1. **Prompts and skills** state the rules.
2. **The reviewer** checks the diff for test tampering, stubs and unwired code.
   Its verdict file is the only way an item becomes `done`.
3. **`just frozen-check`**, in the gate, fails on any change to frozen files.
   ROADMAP status lines are excluded, so the orchestrator can move items.
4. **The audit report** (`just audit`, M0a-04) lists placeholders and
   nondeterminism for the reviewer. It never fails the gate. Repeated review
   findings become e2e tests or reviewer checklist entries (`dream-gate`).
5. **The acceptance ratchet** (M0a-08): an `active` acceptance test that fails
   makes the gate fail.
6. **The validator** re-checks the whole milestone on `dev/0.1.0` before the gate.

## Known limits

- **Cron jobs exist only for the session.** If the session exits, the loop
  stops. Run it in a terminal that stays open (tmux, or later the container).
  Recurring jobs expire after 7 days, so the orchestrator re-arms them on day 6.
- **Cron fires only when the session is idle.** A long tick delays the next one.
- **Hooks are not role-aware yet.** Frozen files are protected by the gate and
  the reviewer, not by a PreToolUse hook. Add a guard hook if the reviewers
  catch tampering.

## Open questions

- Budget per milestone, in dollars or iterations.
- Should the orchestrator push `dev/0.1.0` to GitHub after each merge, so that CI runs?
- Should the orchestrator run in the container from the start, or only after
  M0a-02 lands?
