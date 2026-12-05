---
name: dream-validate
description: Fresh-context validation of a whole DreamOS milestone against its frozen acceptance tests and ROADMAP contracts, before the milestone goes to Danny's gate. Returns PASS, FAIL or NOT_PROVEN. Adapted from the validate skill.
---

# Dream validate

Per-item reviews prove that each item is complete. This skill proves that the
**milestone** is complete: the items work together on `dev/0.1.0`, and the frozen
acceptance tests pass. The orchestrator runs it once all items in a milestone
are `done`, before it sets the milestone to `gate`.

## Rules

1. **Fresh context.** You did not build or review any item in this milestone.
2. **Judge against the contract**: the milestone's frozen acceptance tests and
   the "done when" lists in `ROADMAP.md`. Never judge against summaries,
   reviews or commit messages.
3. **Read-only.** Run checks on a clean checkout of `dev/0.1.0`. Never run
   formatters or generators against it. Lint and format are not checks.
4. **No partial PASS.** PASS means that every acceptance test and every "done
   when" bullet in the milestone was checked and passed. If anything was
   skipped, the verdict is FAIL or NOT_PROVEN.

## Procedure

1. Run `git status`. The tree must be clean, on `dev/0.1.0`. Record the SHA.
2. Run `just frozen-check`. A mismatch is an automatic FAIL.
3. Run `just check`, then `just acceptance <milestone>`. Record the summary
   lines.
4. For each item, check its "done when" bullets on `dev/0.1.0`. Do it quickly, but
   do it yourself. Items can break each other when they are merged.
5. Run the milestone demo from `ROADMAP.md` if there is one.
6. Write `loop/reviews/<milestone>-validate.md`:

```markdown
verdict: PASS | FAIL | NOT_PROVEN
milestone: <id>  subject: dev/0.1.0@<sha>

| Check | Command | Result | Evidence |
|---|---|---|---|

## Failures
<For each one: the item it belongs to, the exact output, and a suggested new
ROADMAP item if the fix is new work.>
```

7. Commit: `docs(review): validate <milestone> <verdict>`.

The orchestrator sets the milestone to `gate` on PASS. On FAIL, it reopens the
items that are at fault, or adds fix items.
