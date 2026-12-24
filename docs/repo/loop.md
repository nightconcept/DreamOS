# The build loop

Agents build Dream from [docs/ROADMAP.md](../ROADMAP.md). The loop runs until
Danny is needed. Research: [../research/agentic-loop.md](../research/agentic-loop.md).

## How it runs

1. Danny opens a Claude Code session in the repo and runs `/orchestrate start`.
2. The session creates a cron job that runs `/orchestrate tick` every 20
   minutes. Background agents also wake the session when they finish.
3. Each tick keeps up to 2 ROADMAP items moving through this cycle:

```text
todo ─▶ implementing ─▶ reviewing ─┬─ PASS ─▶ merge into dev/x.y.z ─▶ done
                         ▲          ├─ CHANGES_REQUESTED ─▶ fixing ─┐
                         └──────────┼───────────────────────────────┘
                                    └─ NEEDS_DANNY ─▶ blocked (escalation)
4 rounds without PASS ─▶ escalated
```

   The orchestrate skill's script, `.claude/skills/orchestrate/scripts/loop.py`,
   does each mechanical step: `start <id>
   <role>` (worktree, status line, run-log row, the agent prompt from
   `.claude/loop/templates/`), `merge <id>` and `status`. Agents finish on
   `just ready`. `start <id> reviewer` pushes the branch and starts CI, which
   runs during the review; `merge` refuses until CI is green on the exact
   commit it merges. One lock, `.claude/loop/heavy.lock`, keeps the
   post-merge suite, Docker builds and review test runs from overlapping on
   this machine (`just ready`, `loop.py merge`, `just docker` and
   `just locked` take it).
4. When a feature (`## F<n>`) is done, the orchestrator:
   1. pushes the dev branch
   2. runs `just test` for fresh screenshots
   3. pings Danny
5. When nothing is in flight and nothing is ready, the loop waits for Danny and
   pings once.

## Roles

| Role | Model | Does |
|---|---|---|
| Orchestrator | The session | Starts agents, edits status lines, merges, pushes after features |
| Implementer | Opus, or Sonnet for items marked `model: sonnet` | Builds one item test-first (`dream-implement`) |
| Reviewer | Opus, always | Proves completeness, checks screenshots, writes a verdict (`dream-review`) |
| Fixer | Sonnet for mechanical fixes, Opus for redesigns and conflicts | Fixes the review findings |

## Why it holds up

- The reviewer is a separate Opus agent with a fresh context. It never sees the
  implementer's summary, and it proves every bullet with its own runs.
- Tests are e2e against the real binary, so they are hard to game.
- The reviewer treats a weakened test or an edit to `docs/ROADMAP.md` or the PRD as a
  blocking failure.
- Lint and format are CI gates (decision 0013). A failure that is only lint or format goes to a Haiku fixer.
  `just ready` already reports them.

## Where Danny comes in

- Answer escalations in `.claude/loop/escalations.md`: change `[ ]` to `[x]` and write
  the answer.
- Edit `docs/ROADMAP.md` to add, change or reorder items.
- Review the screenshots after each feature.
- Run `just release <version>` at the MVP.

## Limits

- **Cron jobs live only in the session.** Keep it open. The orchestrator
  re-arms the job before its 7-day expiry.
- **Cron fires only when the session is idle.** Ticks are kept short.
