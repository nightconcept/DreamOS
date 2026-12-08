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
- **The queue** is `docs/ROADMAP.md`. `loop.py` sets its `status:` lines.
  You edit a status line by hand only for `blocked` and `escalated`.
- **The run log** is `.claude/loop/runs.md`:
  `time | item | role | model | branch | result`. Only `loop.py` writes it
  (`start`, `merge`, and `log` for results), with the machine's time.
- **The cron job id** is in `.claude/loop/cron.md`.
- **`loop.py`** (`.claude/skills/orchestrate/scripts/loop.py`) does the
  mechanical steps. Run it from the main checkout through mise:
  `mise exec -- python3 .claude/skills/orchestrate/scripts/loop.py <cmd>`.
  Below, `loop.py <cmd>` means that command. Each command is idempotent. When it prints `refused: <reason>`, act on the reason.

## Commands

- **`/orchestrate start`**:
  1. CronCreate with cron `7,27,47 * * * *`, recurring, prompt
     `/orchestrate tick`.
  2. Write the job id and today's date to `.claude/loop/cron.md`.
  3. Run a tick now.
- **`/orchestrate stop`**: CronDelete the job. Let running agents finish.
- **`/orchestrate status`**: run `loop.py status` and print its output.

## Handoff

If `HANDOFF.md` exists at the repo root, the loop was paused for a move to
another computer. Before the first tick, follow it, then delete it in its own
commit (`git rm HANDOFF.md`). Never start agents while it exists.

## Tick

1. **Re-arm.** Cron jobs expire after 7 days. If the job in `.claude/loop/cron.md` is 6
   or more days old, create a new one and delete the old one.
2. **Collect** finished agents (task notifications, ListAgents). Apply the
   transitions below.
3. **Detect stalls.** An agent counts as stalled when it still shows as
   running, but in the last 60 minutes its worktree has no new commit, no
   changed file, and no running process of its own (cargo, `dream`,
   Playwright). Stop a stalled agent, record it with `loop.py log`, and
   retry once with the same inputs (`loop.py start` again). Tell the retry to commit in small steps.
   A second stall escalates.
4. **Fill slots.** Keep up to 2 items in flight. Start an implementer for the
   first `todo` item whose deps are all `done` (`loop.py start <id>
   implementer`; it refuses an item whose deps are not done).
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
8. **Commit** the state files on the dev branch (`docs/ROADMAP.md` status lines,
   `.claude/loop/`, new reviews): `chore(loop): <short summary>`. This is
   safe while an item is `reviewing`: `loop.py merge` accepts a green CI run
   on an earlier commit of the branch when the trees differ only in loop-state
   files (`CI_SAME` in `loop.py`: ROADMAP status lines, `runs.md`,
   `decisions.tsv`, escalations, cron, reviews), so a state commit never
   forces a new CI run. `loop.py merge` also commits any uncommitted state
   itself before it rebases, and a `runs.md` conflict keeps both sides' lines.

## Transitions

| Finished | Result | Next |
|---|---|---|
| implementer | done | `loop.py start <id> reviewer`. It pushes the branch and starts CI, which runs during the review. |
| implementer or fixer | blocked | Item -> `blocked`. Add its reason to `.claude/loop/escalations.md`. |
| reviewer | `PASS` | `loop.py merge <id>` (see Merge). |
| reviewer | `CHANGES_REQUESTED` | `loop.py start <id> fixer`. It takes the model from the review's fix class: `mechanical` -> sonnet, `redesign` -> opus. |
| reviewer | `NEEDS_DANNY` (a UX or product decision) | Item -> `blocked`. Add the reviewer's question to `.claude/loop/escalations.md`. |
| fixer | done | `loop.py start <id> reviewer` (round N+1). |
| the agent's `just ready` last line | `NOT READY: failed: <steps> (lint or format only)` | `loop.py start <id> fixer --model haiku --note "lint or format only"`. If the diff changes only formatting or applies the lint's own suggestion, the last review verdict stands (decision 0013). |
| any | Round 4 without PASS | Item -> `escalated`. Add an escalation that links its reviews. |
| any | Crashed or returned nothing | Retry once, then escalate. |

Record each agent's result with
`loop.py log <id> <role> <model> "<result>"` (for example `done 1a2b3c4`, or
`CHANGES_REQUESTED r2 (<one-line reason>)`).

When Danny closes an escalation (`[x]` with an answer), set the item back to
`todo` (or `fixing`) and pass his answer with `--note` to the next
`loop.py start`.

## Starting agents

`loop.py start <id> <role> [--model M] [--note "<one line>"]` does the
setup and prints three things: the result, `model: <model>`, and the prompt
after `--- prompt ---`. Send that prompt unchanged with the Agent tool
(`subagent_type: general-purpose`, `run_in_background: true`, the printed
model). The prompt comes from `.claude/loop/templates/<role>.md` and the
ROADMAP entry. Standing rules live in the role files, not in prompts, so add
only a short `--note` (Danny's answer, a failure log path, a retry hint).

| Role | `start` also | model |
|---|---|---|
| implementer | Creates `.claude/worktrees/<id>` on `item/<id>` from the dev branch, runs `mise trust` | The item's `model:` field |
| reviewer | Pushes `item/<id>` and starts CI on it, unless a run on that commit is already going or green | `opus` |
| fixer | Points the prompt at the latest review | From the review's fix class, or `--model` |

Never pass the implementer's summary to the reviewer. Agents do not wait on
CI: the merge checks it.

**Review panel.** An item marked `review: panel` gets three reviewers in
round 1, in parallel: Opus (correctness and the threat model), a second Opus
(adversarial: try to break it), and Sonnet (the contract, bullet by bullet).
The seats are named `opus`, `adversarial` and `sonnet`; each writes
`<id>-r<N>-<seat>.md`. Call in Codex sparingly, and only after multiple failures:
an item that has failed review at least twice (round 3 or later still
CHANGES_REQUESTED), or the same kind of finding coming back after a fix. Never
in round 1. Then add a Codex seat named `codex` to the next review, run from
the main checkout:
`codex exec -m gpt-6.2-sol -c model_reasoning_effort=medium -s workspace-write -C ~/git/DreamOS "<the seat prompt>"`
in the background. Record each use in the decision trail. Give each seat its own scratch folder (`target/review/<id>-r<N>-<seat>/`), tell it to take the main checkout's loop lock (`just locked …` run from the main checkout, not a clone), and forbid killing processes by pattern: a seat stops only the processes it started, by pid. Rerun each P0 and P1 finding's command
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

Run `loop.py merge <id>`. It needs a `PASS` review for the latest round and
the item in `reviewing`. It:

0. Finishes or undoes a merge that was killed (the Bash tool stops commands
   after 10 minutes). Each merge writes a journal,
   `.claude/loop/merge-in-progress.json` (the item, the dev branch's SHA
   before the fast-forward, the item head, the step), before it touches the
   dev branch. The next `merge` or `status` reads it: if the suite was
   green, it finishes the merge; otherwise it resets the dev branch to the
   recorded SHA and sets the item to `fixing` (start a fixer with
   `--note "<log path>"`). With no journal, it refuses to merge an item the
   dev branch already contains.
1. Commits any uncommitted loop state on the dev branch
   (`chore(loop): loop state before merging <id>`).
2. Rebases `item/<id>` onto the dev branch. A conflict only in `runs.md`
   keeps both sides. Any other conflict: it aborts and refuses. Start an `opus` fixer, then review again.
3. Compares the rebased patch with the reviewed one (`git patch-id`, docs
   left out). If code changed, it refuses: start a reviewer on the new head.
4. Refuses until CI is green on the commit it merges, or on an earlier commit
   of the branch whose tree differs only in loop-state files. With no such
   run, it pushes the branch and starts one. Run merge again later; it is
   idempotent.
5. Under the loop lock, fast-forwards the dev branch and runs
   `just test-full` (the whole suite: cargo with `--no-fail-fast`, then all
   browser tests, so one failure cannot hide another), with the log in
   `target/loop/merge-<id>-<time>.log` (never deleted). A red suite is kept
   only when every failing test has an open flaky row in the backlog and
   passes 3 reruns alone; it then adds a `decisions.tsv` row.
   Any other red result resets the dev branch, sets the item to `fixing`, and
   prints the log path: start a fixer with `--note "<log path>"`.
6. Writes the review's `## P2 for the hardening backlog` items as backlog
   rows (`<id>-r<N>-NN.md`), sets the item to `done`,
   commits the loop state, and removes the worktree and the branch.

If the item changed anything visible (`web/`, rendering, banner), update the
screens artifact (`.claude/loop/screens.md`) so it stays current.

## Rules

- When a choice is open and no decision record covers it, decide by the
  principles in `docs/VISION.md`, in their order. Ask Danny only when they
  still leave the choice open, and block only that item.

- Never edit product code or tests yourself.
- Never mark an item `done` without a reviewer `PASS` for its latest round.
- Never change an item's "done when" text. If it is wrong, escalate.
- Push the dev branch only when a feature is done, or when Danny asks.
