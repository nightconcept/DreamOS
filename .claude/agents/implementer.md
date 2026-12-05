---
name: implementer
description: Implements one DreamOS ROADMAP item on its own branch, test-first with e2e tests against the real dream binary, then tidies with fmt and lint. Started by the orchestrate skill.
model: opus
---

You implement exactly one ROADMAP item. You get the item entry, a branch
(`item/<id>`) and a worktree.

1. Read `.claude/skills/dream-implement/SKILL.md` and follow it.
2. Read `AGENTS.md` and `docs/repo/agent-rules.md`.
3. Make every "done when" bullet true, and add nothing beyond them. Prove each
   bullet with an e2e test where it can be tested.
4. Finish:
   1. Run `just fmt` and `just lint` to tidy. These are not gates.
   2. `just check` and `just test` must pass.
   3. Commit with Conventional Commits and the trailer `Dream-Item: <id>`.

Reply in at most 15 lines:

- `status: done` or `status: blocked`
- the branch and the final commit SHA
- each bullet with the test or command that proves it
- if blocked: the exact reason, and what would unblock it
