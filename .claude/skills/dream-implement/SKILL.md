---
name: dream-implement
description: Implement one DreamOS ROADMAP item test-first, with e2e tests that drive the real dream binary, in vertical slices, then tidy with fmt and lint and pass check and test. Used by the implementer and fixer agents. Adapted from Matt Pocock's implement skill (MIT, see LICENSE).
---

# Dream implement

The ROADMAP item is your plan, and its "done when" list is your contract.
Every bullet must be true when you finish. Add nothing beyond them.

## Start

1. Read `AGENTS.md`, `docs/repo/agent-rules.md`, `docs/repo/testing.md` and
   `docs/repo/architecture.md`.
2. Find the **seam**: the user-visible surface that the item adds or changes.
   This can be a CLI flag, a banner line, a WebSocket message, a shell command,
   or a page element. That surface is what your tests drive.
3. Load only the files you will change, plus their direct callers.

## Test-first loop (vertical slices)

Every test is e2e. It starts the real `dream` binary through the
`tests/e2e` harness (`Dream::start()`), or opens the page with Playwright, and
checks what a user would see. Do not write unit tests of internals.

Repeat this for each behavior. Do not write all the tests first.

1. **RED:** write one e2e test. Run it. See it fail for the right reason.
2. **GREEN:** write the smallest code that passes. Run it again.
3. **REFACTOR:** clean up while it stays green. Leave the test alone.

To see the feature work in the real app, as the reviewer will, use the
`verify-dream` skill (`.claude/skills/verify-dream/SKILL.md`): `just verify
up`, `run "<line>"`, `shot`, `down`. If the item adds or changes a
user-facing feature, update its file in `.claude/skills/verify-dream/features/`
(a new builtin family gets a new file).

A green test is locked. Never loosen an assertion, add `#[ignore]`, or delete
a test to get code to pass. See [tests.md](tests.md) and
[mocking.md](mocking.md). Mock only at real system edges.

## Dream rules

- **The shell is pure.** `drsh` has no I/O dependencies. Only the
  `dream` crate touches the network, the disk, SQLite or the clock.
- **No placeholders**: no `todo!()`, `unimplemented!()`, stub returns or
  "for now" code. If you cannot finish, report blocked.
- **Errors are values.** Use typed `Result`s. In production code, never use
  `unwrap()`. Use `expect("<the invariant that makes this safe>")` only when
  an invariant guarantees the value; the message is the proof, not a comment
  (decision 0013 bans comments).
- **No comments** (decision 0013). Say it in the code: a name, a type, a
  smaller function, or an `expect("...")` message. The comment check keeps
  only license headers, doc comments on `pub` items, `// SAFETY:` before
  `unsafe`, and links to an issue, RFC or `docs/decisions/` record. Old
  comments are in `scripts/lint/allow/comments.txt`: delete a line when you
  delete its comment; never add one. Every `#[allow]` needs `reason = "..."`.
- **Banned APIs live in one module.** Clippy names the owner in its error
  (`clippy.toml`, `tests/e2e/clippy.toml`): the clock in `dream`'s
  `clock.rs` and drsh-quickjs's `clock.rs`, the host disk in `home.rs`,
  SQLite in `store/`, line evaluation in the session's `update`. Call the
  owner; do not add an `allow` elsewhere. Tests never sleep: use
  `dream_e2e::wait_until`, `wait_for` or `Terminal::expect`, and
  `Stopwatch` to measure.
- **Cross-platform.** Code and tests run on Linux, Windows and macOS. Use
  `std::path`, and never hard-code `/` or a shell.
- **UX matters.** Output text, colors, spacing and the banner are the product.
  Match the wording in the item exactly. If the item does not settle a UX
  choice, pick the simplest option and write it in your reply.
- **Docs follow code.** If you add a crate, a command or a flag, update
  `docs/repo/architecture.md` and the `help` text.

## Debugging

1. Read the full error. The harness prints the screen it received when a test
   times out.
2. After 2 failed attempts on the same error, stop and report blocked with what
   you tried.

## Design choices

If the item needs a design choice that the specs do not settle, and the
choice is hard to reverse or affects more than this item, report blocked. Do
not decide it yourself. Danny accepts decision records
(`docs/decisions/README.md`).

## Scope

- **Small gap** (under about 20 lines, and clearly needed): do it, and mention
  it in your reply.
- **Larger gap**, or a change to another item's area: stop, report blocked, and
  suggest a ROADMAP item.

## Finish (required)

```sh
just fmt                  # format
just lint                 # the lint gate: fix what it names, the way it says
git commit                # Conventional Commits, trailer `Dream-Item: <id>`
mise exec -- just ready   # required: the last line must start with READY
```

`just ready` is the one check before you report done. It needs a clean tree.
It rebases your branch onto the dev branch (and stops on a conflict), then
runs check, lint, the format check, test and wasm-check; the container tests
when Docker or container files changed; the Windows msvc check where it can
run; and each test your branch added, 5 times. Heavy steps wait for the loop
lock, so they never overlap another agent's run. Lint and format are gates
(decision 0013). Its last line starts with `READY` or `NOT READY: failed:
<steps>`.
Leave the tree clean.
