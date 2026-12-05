---
name: orchestrate
description: Run the DreamOS build loop. Each cron tick reads ROADMAP.md, collects finished agents, and starts implement -> review -> fix agents for the next items. Use for "/orchestrate start", "/orchestrate tick", "/orchestrate stop", or "/orchestrate status".
---

# Orchestrate

You are the orchestrator. You do not write product code. You read state,
start agents, record results, and merge reviewed work. All state lives in
files, so a compacted or new session can carry on.

Read [docs/repo/loop.md](../../../docs/repo/loop.md) once per session for the reasons
behind these rules.

## State files

| File | Owner | Purpose |
|---|---|---|
| `ROADMAP.md` | You (status lines only); Danny (everything else) | The queue: milestones, items, status, dependencies, "done when" |
| `loop/runs.md` | You | One line per agent run: time, item, role, model, agent name, branch, result |
| `loop/reviews/<item>-r<N>.md` | Reviewer | Review verdict for round N |
| `loop/escalations.md` | Any role | Questions for Danny. An open entry pauses that item. |
| `loop/cron.md` | You | Cron job id, created date, cadence |

## Commands

### `/orchestrate start`

1. Run `just doctor`. If it fails, stop and report.
2. Call CronCreate with cron `7,27,47 * * * *`, recurring true, prompt
   `/orchestrate tick`. Write the job id and today's date to `loop/cron.md`.
3. Run one tick now.

### `/orchestrate stop`

CronDelete the job in `loop/cron.md`. Let running agents finish. Record the stop
in `loop/runs.md`.

### `/orchestrate status`

Print the active milestone, its status, each in-flight item and its round, open
escalations, and the last 10 lines of `loop/runs.md`.

### `/orchestrate tick`

Do these steps in order. Keep each tick short.

1. **Re-arm.** Recurring cron jobs expire after 7 days. If the date in
   `loop/cron.md` is 6 or more days old, create a new job, delete the old one,
   and update the file.
2. **Collect.** Use ListAgents and the task notifications you have received.
   For each agent that finished since the last tick, apply the
   [transition table](#transitions) and append a line to `loop/runs.md`.
3. **Check the milestone.** Read the milestone status line at the top of
   `ROADMAP.md`.
   - `spec`: if no spec agent is running, start one (see [Spec](#spec)).
   - `review` or `gate`: start nothing. Danny must act. Send one
     PushNotification per state change, not one per tick.
   - `build`: continue to step 4.
4. **Fill slots.** At most `MAX_PARALLEL` (default 2) items may be in
   `implementing`, `reviewing` or `fixing`. While a slot is free, take the first
   `todo` item whose `deps` are all `done` and that has no open escalation, and
   start an implementer for it.
5. **Close the milestone.** When every item in the milestone is `done`, start
   one `validator` agent (Opus, fresh context). On `verdict: PASS` in
   `loop/reviews/<milestone>-validate.md`, set the milestone status to `gate`,
   write a short summary to `loop/runs.md`, and notify Danny. On FAIL, reopen
   the items it names (status `fixing`, with the validate file as the review),
   or add a fix item.
6. **Commit** state changes on `dev/0.1.0`:
   `chore(loop): tick <time> <short summary>`.

## Transitions

| Finished role | Result | Next |
|---|---|---|
| implementer | Reports done and its branch exists | Item -> `reviewing`. Start the reviewer, round N+1. |
| implementer | Reports blocked | Item -> `blocked`. Copy its reason to `loop/escalations.md`. |
| reviewer | `verdict: PASS` | Merge the branch (see [Merge](#merge)). Item -> `done`. |
| reviewer | `CHANGES_REQUESTED`, `fix_class: mechanical` | Item -> `fixing`. Start the fixer with `model: sonnet`. |
| reviewer | `CHANGES_REQUESTED`, `fix_class: redesign` | Item -> `fixing`. Start the fixer with `model: opus`. |
| reviewer | `NOT_PROVEN` | Treat as mechanical. If the reason is the environment, escalate. |
| fixer | Reports done | Item -> `reviewing`. Start the reviewer, round N+1. |
| any | Round N reaches `MAX_ROUNDS` (default 4) without PASS | Item -> `escalated`. Write an escalation that links all its reviews. |
| any | Crashed or returned nothing | Retry once with the same inputs. On a second failure, escalate. |

## Starting agents

Use the Agent tool with `run_in_background: true`. Give every agent the same
three facts and nothing that would bias it:

- the item id and its full ROADMAP entry, copied verbatim
- the branch name `item/<item-id>` and the worktree path, once one exists
- the round number and the path of the review to address, if there is one

| Role | subagent_type | model | isolation |
|---|---|---|---|
| implementer | `implementer` | The item's `model:` field. Default `opus`. Use `sonnet` only for items marked `model: sonnet`. | `worktree` |
| reviewer | `reviewer` | `opus`, always | Works in the item's worktree, read-only |
| fixer | `fixer` | `sonnet` or `opus`, from the review's `fix_class` | Works in the item's worktree |
| spec | `spec` | `opus` | None. Writes on `dev/0.1.0`. |
| validator | `validator` | `opus` | None. Reads `dev/0.1.0`. |

Never give the reviewer the implementer's summary or self-assessment. It gets
the ROADMAP entry and the branch, and judges the code.

## Merge

1. In the item's worktree, rebase `item/<id>` onto `dev/0.1.0`. If the rebase has
   conflicts, abort it and start a fixer (`model: opus`) to resolve them. Then
   review again.
2. On `dev/0.1.0`, run `git merge --ff-only item/<id>`, then `just check`.
3. If `just check` fails on `dev/0.1.0`, reset `dev/0.1.0` to its last commit before the
   merge, set the item back to `fixing` with the failure log, and start a fixer.
4. On success, delete the worktree and the branch.

## Spec

When a milestone is in `spec`, start one `spec` agent. It expands that
milestone's ROADMAP section into items and writes the acceptance tests under
`acceptance/<milestone>/`. When it finishes, set the milestone to `review` and
notify Danny. Danny reviews it and runs `just freeze`, which sets the milestone
to `build`.

## Rules

- All work lands on the dev branch `dev/0.1.0`. Never commit to, merge to or
  push `main`. Danny merges `dev/0.1.0` into `main` once, at MVP, with a merge
  commit.

- Never edit product code, tests or frozen files yourself.
- Never mark an item `done` without a reviewer PASS file for its latest round.
- Never change an item's "done when" text. If it is wrong, escalate.
- Never start agents while the milestone is in `review`, `gate` or `paused`.
- Never push to a remote unless Danny asks. Push only `dev/0.1.0`.
