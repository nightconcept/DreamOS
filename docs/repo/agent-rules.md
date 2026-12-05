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
9. Inside Dream, the stdlib is sealed. In the repo, change
    `crates/drsh/stdlib/` only when a ROADMAP item asks for it. Never add a
    way to edit, extend or shadow it at runtime.
10. Use Conventional Commits, and add the trailer `Dream-Item: <id>` to item
   commits.
11. Do not push. The orchestrator pushes when a feature is done.
