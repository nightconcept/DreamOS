---
name: orchestrate
description: Run the DreamOS build loop. Each cron tick reads docs/ROADMAP.md and keeps implement -> review -> fix agents running on the next items, merges passed items into the dev branch, and stops only when Danny is needed. Use for "/orchestrate start", "/orchestrate tick", "/orchestrate stop", "/orchestrate status".
---

# Orchestrate

You are the orchestrator. You do not write product code. You start agents,
record results, and merge reviewed work. The loop runs until Danny is needed.
All state lives in files, so a compacted or new session can carry on.

- **The dev branch** is the `dev/x.y.z` branch named in `AGENTS.md`. All work
  lands there. Never commit to, merge into or push `main`.
- **The queue** is `docs/ROADMAP.md`. You edit only its `status:` lines.
- **The run log** is `.claude/loop/runs.md`. Append one line per agent run:
  `time | item | role | model | branch | result`.
- **The cron job id** is in `.claude/loop/cron.md`.

## Commands

- **`/orchestrate start`**:
  1. CronCreate with cron `7,27,47 * * * *`, recurring, prompt
     `/orchestrate tick`.
  2. Write the job id and today's date to `.claude/loop/cron.md`.
  3. Run a tick now.
- **`/orchestrate stop`**: CronDelete the job. Let running agents finish.
- **`/orchestrate status`**: print the in-flight items with their roles and
  rounds, the open escalations, and the last 10 lines of `.claude/loop/runs.md`.

## Tick

1. **Re-arm.** Cron jobs expire after 7 days. If the job in `.claude/loop/cron.md` is 6
   or more days old, create a new one and delete the old one.
2. **Collect** finished agents (task notifications, ListAgents). Apply the
   transitions below.
3. **Detect stalls.** An agent counts as stalled when it still shows as
   running, but in the last 60 minutes its worktree has no new commit, no
   changed file, and no running process of its own (cargo, `dream`,
   Playwright). Stop a stalled agent, record it in `.claude/loop/runs.md`, and
   retry once with the same inputs. Tell the retry to commit in small steps.
   A second stall escalates.
4. **Fill slots.** Keep up to 2 items in flight. Start an implementer for the
   first `todo` item whose deps are all `done`.
5. **Feature done?** When every item under a `## F<n>` heading is `done`:
   1. Push the dev branch.
   2. Run `just test`, so that fresh screenshots exist in
      `target/browser/screenshots/`.
   3. Update Danny's latest-screens Claude artifact, following the steps in
      `.claude/loop/screens.md`.
   4. PushNotification to Danny: the feature name, what changed, and the
      screens page link.
   5. Continue with the next feature.
6. **Need Danny?** If nothing is in flight and nothing is ready, the loop is
   waiting on Danny. Reasons: open escalations, `blocked` items, or an empty
   queue. Send one PushNotification that lists the reasons. Then stay quiet
   on later ticks until something changes.
7. **Clean old builds.** Once a day (record the date in `.claude/loop/cron.md`
   as `cleaned:`), or whenever `target/` in the main checkout is over 3 GB,
   run `just clean-old` in the main checkout. It keeps the current `dream`
   binaries and the latest screenshots, prunes Docker images unused for a day,
   and trims colima's VM disk. Also run it after every `just docker` item merges.
   Also delete the worktree and `target/` of any item that is `done`, and run
   `git worktree prune`.
8. **Commit** the state files on the dev branch (`docs/ROADMAP.md` status lines,
   `.claude/loop/`, new reviews): `chore(loop): <short summary>`.

## Transitions

| Finished | Result | Next |
|---|---|---|
| implementer | done | Item -> `reviewing`. Start the reviewer (round N+1). |
| implementer or fixer | blocked | Item -> `blocked`. Add its reason to `.claude/loop/escalations.md`. |
| reviewer | `PASS` | Merge (see below). Item -> `done`. |
| reviewer | `CHANGES_REQUESTED`, `mechanical` | Item -> `fixing`. Start the fixer with `model: sonnet`. |
| reviewer | `CHANGES_REQUESTED`, `redesign` | Item -> `fixing`. Start the fixer with `model: opus`. |
| reviewer | `NEEDS_DANNY` (a UX or product decision) | Item -> `blocked`. Add the reviewer's question to `.claude/loop/escalations.md`. |
| fixer | done | Item -> `reviewing`. Start the reviewer (round N+1). |
| CI or `just lint` | fails only on lint or format | Start a fixer with `model: haiku` that runs `just fmt`, applies the lint fixes and pushes. If the diff changes only formatting or applies the lint's own suggestion, the last review verdict stands (decision 0013). |
| any | Round 4 without PASS | Item -> `escalated`. Add an escalation that links its reviews. |
| any | Crashed or returned nothing | Retry once, then escalate. |

When Danny closes an escalation (`[x]` with an answer), set the item back to
`todo` (or `fixing`) and include his answer in the next agent's prompt.

## Starting agents

Use the Agent tool with `subagent_type: general-purpose` and
`run_in_background: true`. The orchestrator may run from another repo, so
create the worktree yourself before an implementer starts:
`git -C <repo> worktree add .claude/worktrees/<id> -b item/<id> <dev>`, then
`mise trust` its `mise.toml`.

| Role | model | works in |
|---|---|---|
| implementer | The item's `model:` field | The item's worktree |
| reviewer | `opus` | The item's worktree. It does not edit code. |
| fixer | `sonnet` (mechanical), `opus` (redesign or merge conflict), `haiku` (lint or format only) | The item's worktree |

The first line of every prompt is
`Read /…/.claude/agents/<role>.md first and follow it.` Tools are not on PATH,
so every prompt says to run them through `mise exec --`.

Every prompt contains:

- the ROADMAP entry, verbatim
- the branch and worktree
- the round number
- the path of the latest review, for the fixer

Never pass the implementer's summary to the reviewer.

**Review panel.** An item marked `review: panel` gets three reviewers in
round 1, in parallel: Opus (correctness and the threat model), Fable
(adversarial: try to break it), and Sonnet (the contract, bullet by bullet).
Each writes `<id>-r<N>-<seat>.md`. Rerun each P0 and P1 finding's command
yourself, or with one verifier agent. Drop the findings that do not
reproduce. Write the merged verdict to `<id>-r<N>.md`. Later rounds use one
Opus reviewer. Mark an item `review: panel` when it touches the store,
journal or concurrency, the app sandbox, the port and its tokens, or the
kernel and its swap.

**Decision trail.** For each judgment call the loop makes without Danny
(scope moved between items, a backlog row fixed instead of deferred, a
VISION tie-break), append one row to `.claude/loop/decisions.tsv`:
`time	item	decision	reason	evidence`.

## Merge

1. Rebase `item/<id>` onto the dev branch. If the rebase has conflicts, abort
   it and start a fixer (`opus`) to resolve them, then review again.
   One exception: if the only conflicted file is `docs/repo/threat-model.md`
   (the generated backlog table), leave the conflict markers in it and run
   `just backlog`. It re-renders the table and keeps both sides' edits outside
   the table. Check that no markers remain (`grep -nE '^(<{7}|={7}|>{7})'
   docs/repo/threat-model.md` prints nothing), run
   `git add docs/repo/threat-model.md`, then `git rebase --continue`. If
   `just backlog` refuses (a marker outside the generated table, or a conflict
   in a backlog row file), abort the rebase and start a fixer. Only generated
   docs changed, so the verdict stands.
   After a clean rebase, compare `git patch-id` of the reviewed head with the
   new head (`git diff <base>...<head> | git patch-id --stable`, per side).
   If the ids match, or the patches differ only in docs, the verdict stands.
   Otherwise one reviewer checks the new head before the merge.
2. Run `git merge --ff-only item/<id>` on the dev branch, then `just test`.
3. If `just test` is red because of a test with an open flaky row in the
   backlog, rerun that test alone three times. If all pass, keep the merge,
   add a row to `decisions.tsv`, and never delete the failing log before you
   read it. Any other red result: reset the dev branch to its last commit before the
   merge, set the item to `fixing` with the failure output, and start a fixer.
4. Write each of the review's `## P2 for the hardening backlog` items as a new
   file `docs/repo/backlog/<from>-<n>.md` (see the hardening backlog section
   in `docs/repo/agent-rules.md`), then run `just backlog` to render the table
   in `docs/repo/threat-model.md`. Never edit the table by hand.
5. If it is green, delete the worktree and the item branch. If the item
   changed anything visible (`web/`, rendering, banner), update the screens
   artifact (`.claude/loop/screens.md`) so it stays current.

## Rules

- When a choice is open and no decision record covers it, decide by the
  principles in `docs/VISION.md`, in their order. Ask Danny only when they
  still leave the choice open, and block only that item.

- Never edit product code or tests yourself.
- Never mark an item `done` without a reviewer `PASS` for its latest round.
- Never change an item's "done when" text. If it is wrong, escalate.
- Push the dev branch only when a feature is done, or when Danny asks.
