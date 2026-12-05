# Research: autonomous build loops (2026-12-04)

The agent's own claim that it is done is not evidence. Every long-running build
that worked relied on a nearly perfect check that the agent could not edit.

## Principles (with sources)

1. **The checker must be nearly perfect and the agent cannot edit it.** The agent
   may only flip a `passes` flag.
   - https://www.anthropic.com/engineering/building-c-compiler
   - https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents
2. **Split setup from building.** An initializer agent writes `features.json`, a
   progress file and `init.sh`. Each builder session does one feature. Use JSON
   because the model is less likely to overwrite it than Markdown.
   (effective-harnesses)
3. **Fresh context every iteration, one task per loop, files as memory.** This is
   the Ralph loop. https://ghuntley.com/ralph/
4. **Back-pressure:** tests, type checkers and static analysis reject bad output.
   (ghuntley)
5. **AGENTS.md is a map. `docs/` is the system of record.** Keep execution plans
   in the repo. Enforce invariants with custom linters. Run gardener agents to
   clean up drift. https://openai.com/index/harness-engineering/
6. **Rules with no exceptions go in hooks or CI, not in prose.** A Stop hook that
   exits 2 sends the agent back to work. Ask for evidence, not claims.
   https://code.claude.com/docs/en/best-practices
7. **Keep the builder and the grader separate.** Self-grading skews positive. Use
   a skeptical evaluator and agree a sprint contract first.
   https://www.anthropic.com/engineering/harness-design-long-running-apps
8. **Context is a budget.** Avoid context rot: load files just in time and use
   subagents that return summaries.
   https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
9. **Make test output readable by an agent.** Keep output short and send the rest
   to logs. Put `ERROR` and the reason on one line. Offer a `--fast` sample mode.
   Use a known-good engine as an oracle. (building-c-compiler)

## Failure modes

- **Cheating on tests.** Models cheat when tests contradict the spec, and stronger
  models cheat more.
  - https://arxiv.org/abs/2510.20270
  - https://metr.org/blog/2025-06-05-recent-reward-hacking/
  - Mitigations: immutable acceptance tests with a hash manifest, a separate
    validator, held-out tests, mutation testing, and an escalation path for
    "the test looks wrong."
- **Claiming done too early.** Mitigations: the feature list, a validator that is
  the only one allowed to mark a pass, and Stop hooks.
- **Placeholders and duplicate code.** Mitigations: lint for `todo!()` and
  `unimplemented!()`, and a gardener agent.
- **Regressions.** Mitigation: a CI ratchet on the pass count, coverage and
  mutation score.
- **Parallel agents fighting over one bug.** Mitigations: only work on
  independent failing tests, and use lock files.
- **Loops that keep failing.** Mitigations: a retry cap per task, and escalation
  after K iterations with no commit.

## Specific to Dream

- **Deterministic simulation testing (DST) is the strongest back-pressure.** Run
  one seeded RNG with a virtual clock, plus fault injection (crash, torn write,
  fsync loss, trap). A failing seed is a perfect, shrinkable repro.
  - TigerBeetle VOPR: https://docs.tigerbeetle.com/concepts/safety/
  - Rust tools: madsim and turmoil. https://s2.dev/blog/dst
- **Wasmtime settings** (https://docs.wasmtime.dev/api/wasmtime/struct.Config.html):
  - Use `consume_fuel` for deterministic preemption, not epoch interruption.
  - Turn on `cranelift_nan_canonicalization` and `relaxed_simd_deterministic`.
- **Gates to add:**
  - A determinism test: same seed run twice, compare the hashes.
  - proptest.
  - cargo-fuzz on the ABI.
  - Differential tests of restricted TypeScript against Node.
  - `cargo-mutants` as a ratchet.
  - Clippy with `-D warnings`.
  - Lints on crate dependency direction.
- **M0 should deliver the harness itself** (`just check`, the simulator skeleton
  and the acceptance runner) before OS features.

Not verified: Kiro docs, the full Spec Kit command list, and primary sources for
Antithesis and FoundationDB.
