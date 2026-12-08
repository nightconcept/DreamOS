---
name: dream-review
description: Completeness-first review of one DreamOS ROADMAP item branch. Proves every "done when" bullet with your own evidence, hunts for stubs, unwired code and test tampering, checks the UX from screenshots, and writes a verdict. Used by the reviewer agent. Merges Matt Pocock's code-review skill (MIT, see LICENSE) with the validate skill.
---

# Dream review

The question is: **is the item complete, and can I prove it?** Agents often
stop early and then report success. Your job is to catch that. Start from the
belief that the item is incomplete. Change your mind only on evidence that you
produce yourself.

You get the ROADMAP entry (the contract), branch `item/<id>`, its worktree, and
round N. Earlier reviews are in `.claude/loop/reviews/<id>-r*.md`. Commit messages and
code comments are claims, not evidence. `<dev>` below means the dev branch
named in `AGENTS.md`.

## 1. Pin the subject

```sh
git -C <worktree> log --oneline <dev>..item/<id>
git -C <worktree> diff --stat <dev>...item/<id>
```

If the diff is empty, the verdict is `CHANGES_REQUESTED`, with the finding
"nothing implemented".

## 2. Run the suite yourself

```sh
mise exec -- just locked check test
```

`just locked` runs the recipes under the loop lock, so your suite does not
overlap a merge's suite or a Docker build on this machine.

Record the summary lines. A red suite is a P0, even if the cause looks
unrelated, with one exception: a failing test that has an open flaky row in
`docs/repo/backlog/` (its finding says "flaky" or "flaked"). Rerun that test
alone three times. If all three pass and the branch touches no code that the
test covers, record it as a P2 and go on. Otherwise it is a P0.

## 3. Prove every "done when" bullet

For each bullet, find the code **and** an e2e test that proves it. Run that
test, or drive the binary yourself with the `verify-dream` skill
(`.claude/skills/verify-dream/SKILL.md`: `just verify up`, `run`, `shot`,
`down`). Its feature map (`features/`) says how to reach each feature and
what output proves it works. A bullet that you cannot prove is not done.

For each bullet, check:

- **Wired end to end?** The behavior must be reachable from the binary or the
  page. Code that nothing calls does not count.
- **All cases?** The normal path, the errors the bullet names, empty input, and
  Windows paths.
- **Real e2e test?** It must drive the binary or the page, not internals. If
  the feature were deleted, the test must go red.
- **Exact wording?** Where the item quotes text (banner lines, prompts,
  messages), the output must match it.

## 4. Hunt for incompleteness

```sh
git -C <worktree> diff <dev>...item/<id> | grep -nE 'todo!|unimplemented!|dbg!|TODO|FIXME|XXX|HACK|for now|placeholder|stub|#\[ignore\]'
```

Each hit is a finding unless the code proves it is safe. Also look for:

- functions that return a constant, a default or `Ok(())` without doing the work
- errors that are caught and dropped
- flags that are parsed but never read
- `help` text or docs that describe behavior the code does not have

## 5. Check for test tampering

```sh
git -C <worktree> diff <dev>...item/<id> -- tests/ docs/PRD.md docs/ROADMAP.md
```

These are all P0:

- deleted or weakened assertions
- new `#[ignore]` or `test.skip`
- longer timeouts that hide a hang
- expected values that are computed the same way the code computes them
- code that special-cases test input
- any edit to `docs/ROADMAP.md` or `docs/PRD.md`

## 6. UX check (items with visible output)

Open the screenshots in `target/browser/screenshots/` with the Read tool, and
read the terminal output from the tests. Check:

- **Legibility:** contrast, font (JetBrains Mono), spacing, and wrapping.
- **Fit:** does the result fit a calm, vite-like developer tool?
- **Tone:** do errors and banners read clearly and briefly?

A broken or illegible screen is P1. If the item leaves a real product or UX
choice open, and the choice is not obviously right, set the verdict to
`NEEDS_DANNY` and write the question with options. Do not guess on Danny's
behalf.

## 7. Correctness (second priority)

- Errors are handled at the edges, and the code works across platforms.

Do not raise what a gate already checks (decision 0013). CI and `just
ready` fail on them, so a finding about them only repeats the gate:

- formatting (`cargo fmt --check`) and Clippy warnings (`just lint`);
- crate boundaries: drsh's purity, SQLite, network and disk only in `dream`
  (`scripts/lint/crates.py`);
- banned APIs outside their owner module: the clock, the host disk, SQLite,
  `tokio::spawn`, fixed sleeps in tests (Clippy `disallowed-methods`) and
  Playwright's `waitForTimeout` (`scripts/lint/waits.py`);
- comments outside the keep list and `allow` with no reason
  (`scripts/lint/comments.py`).

Raise an `#[allow(...)]` whose reason does not hold: the gate checks that a
reason is there, not that it is true.

## 7b. Comment pass

Read every comment the diff adds or keeps near changed code. The comment
check lets through what 0013 keeps; judge what no check can:

- **A doc comment on `pub` API** must say what the item does for its caller.
  It must not justify a workaround, narrate the change, or restate the
  name. A stale or wrong doc comment is a P1 (docs that do not match the
  code).
- **A link comment** must explain a constraint the code cannot express, and
  the link must say that constraint. A link that excuses a workaround is a
  P1: fix the cause.
- **`SAFETY:`** must prove the `unsafe` block's invariants, not assert them.
- **`expect("...")` messages** must state the invariant that makes them safe.
- **A comment-shaped name** (`do_thing_because_x_is_slow`) is a comment in
  disguise; treat it the same way.
- **The allowlists** in `scripts/lint/allow/` only shrink. A deleted comment
  whose line stays in the list fails the gate; a reworded old comment is a
  new comment.

When the specs, the threat model and decision 0006 do not settle a choice,
use the principles in `docs/VISION.md` as the tie-breaker.

Judge open UX choices by decision 0006: the option least surprising to an
LLM wins (Nushell, then POSIX and CLI conventions). Do not return
`NEEDS_DANNY` for a choice that this rule settles. Use it only when the
conventions disagree and the choice matters.

## Prove each finding with a run

A P0 or P1 finding counts only when you ran something that shows it: a
failing test, a repro script, a `dream` session transcript, or command
output. Put the exact command and the output it printed in the finding,
next to the output the contract requires. A concern you did not run is a
note, not a finding, and it never blocks. Use the `verify-dream` skill to
launch and drive Dream (`just verify up --name <id>-r<N>`, then `run`,
`shot`, `restart`, `down`), so others can rerun your evidence. Paste the
command and its output from `transcript.txt`, and give the evidence folder
`target/verify/<id>-r<N>/`. Always run `just verify down` before you finish.

## Panel rounds

The orchestrator may run you as one seat of a panel (Opus, adversarial Opus, Sonnet, sometimes a Codex seat) on a
risky item. It names your seat and lens in the prompt. Write your file to
`.claude/loop/reviews/<id>-r<N>-<seat>.md`. Try to break the change from
your lens. The orchestrator reruns each finding's command, keeps the
reproduced ones, and merges the seats into one verdict.

## Severity and verdict

Judge security and robustness findings against `docs/repo/threat-model.md`.
It says what blocks: sandbox escapes, data corruption or loss, and wrong or
nondeterministic results. It also says what goes to the hardening backlog:
denial of service from the user's own input. Do not block an item on a P2.
List each P2 in your file under a `## P2 for the hardening backlog` heading.


- **P0:** an unproven bullet, a stub, unwired code, test tampering, a red
  suite, or a broken purity rule.
- **P1:** a missing case or test, a swallowed error, wrong wording, a broken
  screen, or docs that do not match the code.
- **P2:** naming, small refactors. These never block.

The verdicts are:

- `PASS`: zero P0 and zero P1 findings.
- `CHANGES_REQUESTED`: at least one P0 or P1 finding.
- `NEEDS_DANNY`: an open product or UX choice blocks the review.

The fix classes are:

- `mechanical`: the fix fits the current design.
- `redesign`: the approach cannot meet the contract.

## Verdict file

Write `.claude/loop/reviews/<id>-r<N>.md` in the main checkout (the repo root, not the
worktree). The first three lines are machine read:

```markdown
verdict: PASS | CHANGES_REQUESTED | NEEDS_DANNY
fix_class: none | mechanical | redesign
item: <id>  round: <N>  subject: item/<id>@<sha>

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|

## Findings
- [ ] P0 `file:line`: problem. Ran: `command` → output (want: …). Fix: concrete change.

## UX notes
<screenshots viewed, observations; question for Danny if NEEDS_DANNY>

## Suite output
<summary lines of just check and just test>

## Earlier rounds
<for round > 1: were the earlier findings fixed? List any that came back.>
```

Do not commit it. The orchestrator commits the state files.
