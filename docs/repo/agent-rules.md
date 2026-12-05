# Agent rules

Every agent in this repo obeys these rules.

1. Work on one ROADMAP item per branch: `item/<id>`, cut from the dev branch
   named in `AGENTS.md`. Never commit to `main`.
2. Write e2e tests only. They drive the real binary. See
   [testing.md](testing.md).
3. Finish with `just fmt` and `just lint` to tidy. Lint and format are never
   gates.
4. Do not report done until `just check` and `just test` pass.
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
11. Do not push. The orchestrator pushes when a feature is done.

**Open choices:** when the specs do not settle a behavior, pick the option an
LLM agent would most likely predict: Nushell first, then common POSIX and CLI
conventions (decision 0006). State the choice in your report. The threat
model and Danny's decision records always win.

- Never run `docker image prune`, `docker system prune` or `docker rmi` on images you did not build. Only `just clean-old` prunes, from the orchestrator. Tag review and fix images uniquely (not `dream:dev`), point tests at them with `DREAM_IMAGE`, and remove only those tags.
