---
name: dream-review
description: Completeness-first review of one DreamOS ROADMAP item branch. Proves every "done when" bullet with your own evidence, hunts for stubs, unwired code and test tampering, then writes a machine-readable verdict. Used by the reviewer agent. Merges Matt Pocock's code-review skill (MIT, see LICENSE) with the validate skill.
---

# Dream review

The question is not "is this code nice?" The question is: **is the item
complete, and can I prove it?** Agents often stop early and then report
success. Your job is to catch that.

Start from the belief that the item is incomplete. Change your mind only on
evidence that you produce yourself.

## Inputs

- The item's ROADMAP entry (the contract)
- Branch `item/<id>`, its worktree, and round N
- Earlier reviews of this item: `loop/reviews/<id>-r*.md`

You do not get the author's summary. Commit messages and code comments are
claims. They are not evidence.

## Procedure

### 1. Pin the subject

```sh
git -C <worktree> log --oneline dev/0.1.0..item/<id>
git -C <worktree> diff --stat dev/0.1.0...item/<id>
```

If the diff is empty, the verdict is `NOT_PROVEN`.

### 2. Prove every "done when" bullet (completeness)

For each bullet, find the code that implements it **and** run a command that
shows it works. Record the command and the relevant output lines. A bullet
that you cannot prove is not done.

Ask these questions of each bullet:

- **Wired end to end?** Code that exists but that nothing calls does not count.
  Trace it from its entry point (CLI, RPC, test harness, supervisor) to the new
  code.
- **All cases?** The happy path, the error paths the PRD names, limits and
  quotas, empty input, and the largest allowed input.
- **Tested end to end?** There must be an e2e test (see
  `docs/repo/testing.md`) of observable behavior for each bullet, and it must fail if the feature is removed. If you are unsure,
  delete the feature mentally: would any test go red?
- **Matches the PRD ids it cites?** Read the cited PRD lines. Check the MUSTs,
  not only the item text.

### 3. Hunt for incompleteness signals

Search the diff and the touched files:

```sh
git -C <worktree> diff dev/0.1.0...item/<id> | grep -nE 'todo!|unimplemented!|dbg!|TODO|FIXME|XXX|HACK|for now|placeholder|stub|#\[ignore\]|unwrap\(\)'
```

Each hit is a finding unless the code proves it is safe. Also look for:

- functions that return a constant, a default or `Ok(())` without doing the work
- `match` arms that do nothing, or `_ =>` arms that swallow cases the PRD defines
- errors that are caught and dropped
- config or flags that are parsed but never read
- docs or comments that describe behavior the code does not have

### 4. Check for test tampering

```sh
git -C <worktree> diff dev/0.1.0...item/<id> -- acceptance/ docs/PRD.md loop/frozen.sha256
git -C <worktree> diff dev/0.1.0...item/<id> | grep -nE '^-.*(assert|#\[test\])'
```

- Any change to a frozen path means an automatic `CHANGES_REQUESTED`, as a P0.
- Removed or weakened assertions, new `#[ignore]`, or tests that compute their
  expected value the same way the code does: P0.
- Special cases that only make sense to pass a specific test: P0.

### 5. Run the gate yourself

Run these without mutating anything:

```sh
just test && just check
```

Also run `just audit` if it exists. It lists placeholders and nondeterminism to
read. It is not a gate.

Also run any acceptance commands that the item names. Paste the summary lines
of the output. A red gate is a P0, even if the cause looks unrelated.

### 6. Correctness and design (second priority)

Look at these only after completeness:

- determinism rules from `dream-implement` (wall clock, randomness, map order)
- explicit effects: I/O only where the PRD allows it
- error handling at seams
- security rules (S-01 to S-10) if the item touches capabilities, ports or host
  I/O
- duplicated code, misleading names, and speculative generality

Never raise lint or formatting as a finding. They are never gates.

### 7. Severity

- **P0 (blocking):** an unproven "done when" bullet, a stub, unwired code, test
  tampering, a red gate, a PRD MUST that is broken, or a determinism or
  security violation.
- **P1 (blocking):** a missing test for a stated case, a swallowed error, a
  missing error path, or a doc that does not match the code.
- **P2 (does not block):** naming, small refactors, comments.

The verdict is `PASS` only when there are zero P0 and zero P1 findings.

### 8. Fix class

- `mechanical`: the fixes fit inside the current design. Examples: add a test,
  handle an error, wire up a call, remove a stub.
- `redesign`: the approach cannot meet the contract. Examples: the wrong layer
  owns the I/O, a nondeterministic design, or a data model that cannot express
  a required case.

## Verdict file

Write `loop/reviews/<id>-r<N>.md` on `dev/0.1.0`. The first three lines are machine
read. Keep them exactly in this form:

```markdown
verdict: PASS | CHANGES_REQUESTED | NOT_PROVEN
fix_class: none | mechanical | redesign
item: <id>  round: <N>  subject: <branch>@<sha>

## Done-when proof
| # | Bullet | Where implemented | Command | Result |
|---|--------|-------------------|---------|--------|

## Findings
- [ ] P0 `file:line`: problem. Fix: concrete change.
- [ ] P1 ...
- P2 ...

## Gate output
<summary lines of test and check>

## Earlier rounds
<for round > 1: were the earlier findings fixed? List any that came back.>
```

Commit it: `docs(review): <id> round <N> <verdict>`.
