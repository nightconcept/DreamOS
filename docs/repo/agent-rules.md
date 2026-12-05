# Agent rules

⚠ This spoke is frozen. Only Danny changes it.

Every agent in this repo obeys these rules. The skills and agent files add
detail for each role.

1. Finish every change with `just fmt` and `just lint` to tidy the code. Lint
   and format are never gates.
2. Do not report done until `just test` and `just check` pass.
3. Do not edit frozen files. `scripts/frozen.py` lists them. If a frozen file
   is wrong, write an entry in `loop/escalations.md`.
4. Do not weaken, skip or delete a test to make it pass.
5. Do not leave placeholders: no `todo!()`, `unimplemented!()`, stubs or
   "for now" code. If you cannot finish, report blocked.
6. Write e2e tests only. See [testing.md](testing.md).
7. Core code gets time and randomness only from injected seams (`dream-sim`).
   It never gets them from the OS directly.
8. Use one ROADMAP item per branch, named `item/<id>`, cut from `dev/0.1.0`.
   Never commit to `main`. `main` gets one merge commit at MVP.
9. Use Conventional Commits (`feat`, `fix`, `docs`, `style`, `refactor`,
   `test`, `chore`), with a scope where it helps. Add the trailer
   `Dream-Item: <id>` to item commits.
10. Do not push to a remote unless Danny asks.
11. Cite PRD ids (G-, K-, D-, R-, S-, A-) in plans, reviews and decision
    records.
