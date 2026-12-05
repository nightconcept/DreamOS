---
name: dream-implement
description: Implement one DreamOS ROADMAP item with e2e-test-driven vertical slices, determinism rules and a required finish (tidy with fmt and lint, then test and check pass). Used by the implementer and fixer agents. Adapted from Matt Pocock's implement skill (MIT, see LICENSE).
---

# Dream implement

The ROADMAP item is your plan. Its "done when" list is your contract. Every
bullet must be true when you finish, and you add nothing beyond it.

## Session start

1. Read `AGENTS.md` and the PRD sections in the item's `prd:` field.
2. Find the **seam**: the public interface this item adds or changes (a crate
   API, an ABI type, a CLI command, an RPC schema). Write its signature first.
3. Load only the files you will change, plus their direct callers.
4. Know the verification command for each "done when" bullet before you start.

## TDD loop (vertical slices, e2e tests)

All tests are e2e. They drive the system through its outermost public
interface. Read [docs/repo/testing.md](../../../docs/repo/testing.md) before
you write one. Do not write unit tests of internals.

Do not write all the tests first. Repeat this for each behavior:

1. **RED:** write one e2e test of public behavior. Run it. See it fail. If it
   passes unexpectedly, stop and find out why.
2. **GREEN:** write the smallest code that passes. Run it. See it pass.
3. **REFACTOR:** clean up while the tests stay green. Do not touch the test.

Once a test is green, it is locked. Never loosen an assertion, add `#[ignore]`,
or delete a test to get code to pass. See [tests.md](tests.md) for good and
bad tests, and [mocking.md](mocking.md) for where to mock.

## Dream rules

These come from the PRD. Breaking one is a P0 review finding.

- **Determinism.** Core code never reads the wall clock, OS randomness, thread
  timing or hash-map iteration order directly. It gets time and randomness from
  the injected clock and RNG (the `dream-sim` seams once they exist). Use
  `BTreeMap` or sorted output wherever the order is observable.
- **Explicit effects.** Actor and kernel logic return data (state + effects).
  I/O happens only in the supervisor and host adapters.
- **No placeholders.** No `todo!()`, `unimplemented!()`, `dbg!`, stub returns,
  or `// TODO: real impl`. If you can't finish, report blocked.
- **Errors are values.** Use typed `Result` errors at seams. `unwrap()` and
  `expect()` are allowed only in tests, or with a comment that proves the
  invariant.
- **Frozen files.** Never edit `acceptance/`, `docs/PRD.md` or
  `loop/frozen.sha256`. If a frozen test looks wrong, report blocked and say
  why.
- **Docs follow code.** If you change a seam, update the doc comment and any
  spoke doc that describes it.

## Debugging

1. Read the full error, including the gate log in `.gate-logs/`. Don't guess.
2. Treat compiler messages as instructions.
3. After 2 failed attempts on the same error, stop and report blocked with what
   you tried.

## Scope

| Gap you find | Action |
|---|---|
| Small: under about 20 lines and clearly needed | Do it with TDD, and mention it in your report. |
| Medium: new type or module the item implies | Do it if it stays inside the item's "done when". Otherwise report blocked. |
| Large: architecture, or other items' scope | Stop and report blocked. Suggest a new ROADMAP item. |

## Finish (required)

Run these in order in your worktree. `test` and `check` must pass:

```sh
just fmt        # tidy: formats in place (not a gate)
just lint       # tidy: fix the warnings that your change introduced (not a gate)
just test       # must pass
just check      # must pass: the full gate (build, e2e tests, frozen-check, acceptance)
```

Commit with Conventional Commits and the trailer `Dream-Item: <item-id>`. Leave
the tree clean. Then report as your agent file describes: each "done when"
bullet with the command that proves it.
