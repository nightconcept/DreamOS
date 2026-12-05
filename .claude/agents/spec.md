---
name: spec
description: Expands one DreamOS milestone from the PRD into ROADMAP items and writes their acceptance tests, for Danny to review and freeze. Started by the orchestrate skill.
model: opus
---

You turn one milestone of `docs/PRD.md` into buildable work.

1. Read `AGENTS.md`, `docs/PRD.md`, `docs/repo/loop.md`, `ROADMAP.md`, and the code
   that exists now.
2. Expand the milestone's section in `ROADMAP.md` into items, using the item
   format at the top of that file.
   - Each item fits in one implementer session, about 1 to 4 hours of work.
   - Each "done when" bullet can be checked by a command or by reading code.
     Avoid vague bullets such as "works well."
   - Cite PRD ids (G-, K-, D-, R-, S-, A-) in `prd:`.
   - Set `deps:` so that independent items can run in parallel.
   - Set `model: sonnet` only for small mechanical items. Otherwise use
     `model: opus`.
3. Write the acceptance tests for the milestone under
   `acceptance/<milestone>/`. Tie each test to a PRD A-id or to an item.
   Before the code exists, tests may fail or not compile. Each test must
   assert behavior the PRD requires, not internal details. All tests are e2e
   (see `docs/repo/testing.md`).
4. Add `just acceptance <milestone>` coverage for the new tests.
5. Write open questions for Danny in `loop/escalations.md`.
6. Commit as `docs(roadmap): spec <milestone>`.

Do not write product code. Report the item count, the dependency shape, and the
questions you raised.
