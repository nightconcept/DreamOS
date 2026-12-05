---
name: dream-gate
description: Design, run and extend the DreamOS gate (just check / check-fast). The gate maps changed files to required steps, writes per-step logs, and turns repeated review findings into e2e tests. Lint and format are never gate steps. Use when a gate step fails, when adding a check, or when building ROADMAP item M0a-03. Adapted from the build-feedback-loop skill.
---

# Dream gate

The gate is the back-pressure for the loop. Agents iterate against it, and
reviewers re-run it. When a check is weak, the agents build the wrong thing.

## Entry points

```sh
just check-fast   # frozen-check + build + e2e tests. Use while iterating.
just check        # full: adds determinism and acceptance (active tests)
just gate-explain # shows which changed files triggered which steps
```

**Never add lint or format steps to the gate or to CI.** `just fmt` and
`just lint` exist only so that agents can tidy their work.

Keep the logic in `scripts/gate.py` (stdlib Python only), not in the justfile.
A starting template is [scripts/gate.template.py](scripts/gate.template.py).
Fill in its TODO sections: `LOG_ROOT`, `NOISE_PATTERNS`, the step order and
profiles, `build_step_catalog()` and `CHANGE_RULES`.

## Principles

1. **Adaptive.** Changed files decide which steps run. A file that matches no
   rule runs the full baseline. Changes that touch only docs skip the build
   steps, but frozen-check still runs.
2. **Fail fast and in order.** Stop at the first failing step. That keeps the
   diagnosis small.
3. **Logs for agents.** Each step writes `.gate-logs/<run>/<NN>-<step>.log`.
   The console prints one line per step. A failure prints one line in the form
   `ERROR <step>: <reason>` and the log path. Never print thousands of lines.
4. **The full profile runs at every exit point**: `just check`, the pre-commit
   hook and the reviewer.
5. **Promote findings into tests.** If a review finding appears twice, it
   becomes an e2e test, or an entry in the `dream-review` checklist.

## Planned steps

| Step | Profile | What it does |
|---|---|---|
| frozen-check | both | Hashes of frozen files match `loop/frozen.sha256` |
| build | both | `cargo build --workspace --all-targets` |
| test | both | `cargo nextest run` (or `cargo test`). All tests are e2e. |
| determinism | full | The same simulation seeds run twice. State and trace hashes must match. |
| acceptance | full | Acceptance tests of passed items and milestones, as a regression ratchet |

## Promote a finding into a test

1. Write an e2e test that fails on the bad behavior (see
   `docs/repo/testing.md`).
2. If the finding is about a pattern and not about behavior, add it to the
   checklist in `dream-review`, or to the non-gating `just audit` report. That
   needs a frozen-file change by Danny.
3. Tests only get added. Removing or weakening one is a frozen-file change for
   Danny.

## When a step fails

1. Read the `ERROR` line, then open the log it names.
2. Run that step alone to iterate.
3. If the gate itself looks broken, run `just doctor` first. A broken gate is a
   P0 above all other work.
