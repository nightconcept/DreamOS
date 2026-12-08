# Agent rules

Every agent in this repo obeys these rules.

1. Work on one ROADMAP item per branch: `item/<id>`, cut from the dev branch
   named in `AGENTS.md`. Never commit to `main`.
2. Write e2e tests only. They drive the real binary. See
   [testing.md](testing.md).
3. Finish with `just fmt` and `just lint`. Both are CI gates (decision
   0013): fix what `just lint` names, the way its message says.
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
12. Write no code comments outside decision 0013's keep list: license
    headers, doc comments on public API (`pub`), `// SAFETY:` before
    `unsafe`, and links to an issue, RFC or `docs/decisions/` record. Say it
    in the code instead. Every `#[allow(...)]` has a `reason = "..."`.
13. Use a banned API only in the module that owns it (the Clippy reasons in
    `clippy.toml` and `tests/e2e/clippy.toml` name it). Tests wait on an
    observable condition (`wait_until`, `wait_for`, `Terminal::expect`),
    never on a fixed sleep.
14. From F5-02 on, new userland tools are built inside Dream through MCP,
    not in Rust: write `/apps/<name>/main.ts` with `dream_write`, run it
    with `dream_run`, then fix and repeat (`help agents`). Rust changes are
    for the system itself: the kernel, drsh and its sealed builtins, and
    the host.

## What enforces each rule

Decision 0013: a rule is enforced at the strongest level that works, and
prose is the last resort. `just lint` and `cargo fmt --check` run in CI.

| Rule | Enforced by |
|---|---|
| 1. One item per branch | `loop.py start` cuts the branch and worktree |
| 2. e2e tests only | review |
| 3. Format and lint | CI `lint` job: `cargo fmt --all --check`, `just lint` |
| 4. `just ready` before done | the loop reads its last line |
| 5. No weakened tests | review (test tampering pass); `just ready` reruns new tests 5 times |
| 6. No ROADMAP or PRD edits | review |
| 7. No placeholders | review |
| 8. drsh is pure; only dream does I/O | `scripts/lint/crates.py` (crate boundaries); Clippy `disallowed-methods` in `clippy.toml`; `just wasm-check` |
| 9. Sealed builtins | review; `tests/e2e/tests/hostile.rs` runs every builtin |
| 10. Conventional Commits | review |
| 11. Do not push | `loop.py` pushes |
| 12. Comments and allow reasons | `scripts/lint/comments.py`, allowlists in `scripts/lint/allow/` that only shrink |
| 13. Banned APIs and fixed sleeps | Clippy `disallowed-methods` (`clippy.toml`, `tests/e2e/clippy.toml`); `scripts/lint/waits.py` for Playwright's `waitForTimeout` |
| 14. Userland tools are built in Dream | review |
| drsh: no `unwrap`, unchecked arithmetic, lossy casts or indexing | Clippy lints in `crates/drsh/Cargo.toml`; `dream` denies `unwrap_used` |

**Open choices:** when the specs do not settle a behavior, pick the option an
LLM agent would most likely predict: Nushell first, then common POSIX and CLI
conventions (decision 0006). State the choice in your report. The threat
model and Danny's decision records always win.

- Never run `docker image prune`, `docker system prune` or `docker rmi` on images you did not build. Only `just clean-old` prunes, from the orchestrator. Tag review and fix images uniquely (not `dream:dev`), point tests at them with `DREAM_IMAGE`, and remove only those tags.

## The hardening backlog

Each row of the hardening backlog in [threat-model.md](threat-model.md) is one
file, `docs/repo/backlog/<from>-<n>.md` (for example `f2-02-r1-01.md`: the
item and review that found it, lowercase, then a two-digit number). The files
are the only copy: no table is committed. `just backlog` prints the table.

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
- Commit the row files. `just backlog --open` lists rows with no `closed-by`
  and no decision. `just backlog --check` (and `just test`) fails on a
  malformed row file.
