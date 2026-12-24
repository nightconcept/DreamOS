# 0013 · Lint and architecture checks are CI gates

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny ("It's time to add lint gates if that's what we need to get dune and pstack into it")
- Supersedes: the standing rule "lint and format are never gates" (AGENTS.md, docs/repo/ci.md, agent-rules.md, the review skill)
- Related: [0006](0006-least-surprise-for-llms.md), [0009](0009-sealed-source-available-primitives.md); docs/VISION.md (principles 1, 2, 4); research: `~/git/home/docs/research/poteto-agent-method.md`

## Context

Agents copy the nearest pattern. A workaround that a comment justifies spreads, and a rule that only a reviewer enforces is broken again by the next agent. Lauren Tan's Dune architecture and pstack fix each repeated agent mistake at the strongest level that works: make it impossible in the code's structure, else fail the build with a lint or CI check, else a reviewer rule, and prose last. DreamOS had ruled out lint gates, so lessons could only become tests or prose.

## Decision

1. **Lint is a CI gate.** `just lint` runs Clippy on the whole workspace with warnings denied, and CI fails when it fails. Its error tells the agent what to do instead.
2. **Architecture is a CI gate.** Crate boundaries are checked by a script (for example, only the `dream` crate may use SQLite or the disk; `drsh` stays pure). A forbidden dependency fails the build.
3. **Comments are banned, with a keep list.** A check fails on code comments other than: license headers; doc comments that define a public API; `SAFETY:` comments on `unsafe`; links to an issue, RFC or decision record that explains a constraint code cannot express. A surprise in our own code is fixed by renaming, typing or reshaping the code, not by a comment. Existing comments are ratcheted: an allowlist may only shrink.
4. **Suppressions need a reason.** An `#[allow(...)]` without a reason on the same line fails the check.
5. **Each check proves itself.** A new check ships with an e2e test that shows it failing on a real past mistake from this repo.
6. **Formatting stays a tidy step** (`just fmt`), not a gate, unless Danny decides otherwise.

## Consequences

- Item F3-09 builds these gates before F4 opens the port to agents.
- AGENTS.md, ci.md, agent-rules.md, the implement and review skills and the agent files change from "never a gate" to this decision.
- The reviewer stops checking what a gate already checks, and gains a comment pass (after pstack's Comment Sicko) for what no check can judge.
- agent-rules.md keeps a table that pairs each rule with what enforces it.

## Amendment, 2026-12-05 (Danny)

"Lint and format issues should be fixed by haiku agents." Point 6 changes:
formatting is also a CI gate (`cargo fmt --check`). A failure that is only lint
or format goes to a Haiku fixer, not to a full fix round, and does not need a
new review when the fix changes only formatting or the lint's suggestion.

Dune's main lesson, from Lauren Tan's talk "All Code Is Slop (Except Mine)":
ban the APIs that need nuance to use well, except inside the one module that
owns them, and put context in the directory structure. In Rust this is Clippy's
`disallowed-methods` and `disallowed-types` with a reason that names the
allowed path, plus the crate-boundary check.
