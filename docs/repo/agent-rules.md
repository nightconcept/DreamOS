# Agent rules

Every agent in this repo obeys these rules.

1. Work on one ROADMAP item per branch: `item/<id>`, cut from the dev branch
   named in `AGENTS.md`. Never commit to `main`.
2. Write e2e tests only. They drive the real binary. See
   [testing.md](testing.md).
3. Finish with `just fmt` and `just lint` to tidy. Lint and format are not
   gates until F3-09; `just ready` reports them.
4. Do not report done until `mise exec -- just ready` ends with a `READY`
   line.
5. Do not weaken, skip or delete a test to make it pass.
6. Do not edit `docs/ROADMAP.md` or `docs/PRD.md`. If an item is wrong, write an
   entry in `.claude/loop/escalations.md`.
7. Do not leave placeholders: no `todo!()`, `unimplemented!()`, stubs or
   "for now" code. If you cannot finish, report blocked.
8. Keep `drsh` free of host I/O. Only the `dream` crate does I/O.
9. The drsh builtins are sealed. In the repo, add or change a builtin only
    when a ROADMAP item asks for it. Never add a way to edit, extend or shadow
    a builtin at runtime.
10. Use Conventional Commits, and add the trailer `Dream-Item: <id>` to item
   commits.
11. Do not push. `loop.py start <id> reviewer` pushes the item branch and starts CI during the review, and `loop.py merge` checks it. The orchestrator merges and pushes the dev branch.

**Open choices:** when the specs do not settle a behavior, pick the option an
LLM agent would most likely predict: Nushell first, then common POSIX and CLI
conventions (decision 0006). State the choice in your report. The threat
model and Danny's decision records always win.

- Never run `docker image prune`, `docker system prune` or `docker rmi` on images you did not build. Only `just clean-old` prunes, from the orchestrator. Tag review and fix images uniquely (not `dream:dev`), point tests at them with `DREAM_IMAGE`, and remove only those tags.

## The hardening backlog

Each row of the hardening backlog in [threat-model.md](threat-model.md) is one
file, `docs/repo/backlog/<from>-<n>.md` (for example `f2-02-r1-01.md`: the
item and review that found it, lowercase, then a two-digit number). The table
in the threat model is generated from the files. Never edit it by hand.

A file has one `key: value` line per field:

```
from: F2-02 r1
finding: What is wrong, in one line (a `|` is fine)
severity: P2
closed-by: F3-03a · name_of_the_test
decision:
```

- **Add a row:** create the file with `closed-by` and `decision` empty. Use
  the next free `<n>` for that `from`.
- **Close a row:** set `closed-by` to the item and the test that proves it.
- **Decide a row:** set `decision` (for example `moved to F3-06`). A row with a
  decision and no `closed-by` shows the decision in the table.
- Then run `just backlog` to render the table, and commit the files and the
  table together. `just backlog --open` lists rows with no `closed-by` and no
  decision. `just test` fails when the table and the files disagree.
- **Rebase conflicts in the table:** two branches that change rows next to
  each other conflict in `threat-model.md`, never in the row files.
  `just ready` and `loop.py merge` apply this rule themselves. By hand: if
  that is the only conflicted file, leave the conflict markers, run `just backlog`
  (it re-renders the table and keeps both sides' edits outside it), check that
  no markers remain, `git add docs/repo/threat-model.md`, and
  `git rebase --continue`. If `just backlog` refuses (markers outside the
  generated table, or a conflict in a backlog row file), abort the rebase and
  start a fixer. Do not edit the table by hand.
