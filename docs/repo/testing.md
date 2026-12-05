# Testing

⚠ This spoke is frozen. Only Danny changes it.

## Policy

- All tests are e2e. A test drives the system through its outermost public
  interface and checks observable behavior.
- Do not write unit tests of private functions or internal modules.
- Do not use `#[cfg(test)] mod tests` blocks inside `src/`. Put tests in
  `tests/` directories or in `acceptance/`.
- Lint and format are not tests and are never gates.

## What "outermost interface" means at each stage

| Stage | The test drives |
|---|---|
| Harness crates (M0a: `dream-sim`, gate scripts) | The crate's public API from `crates/<crate>/tests/`, or the script as a subprocess |
| Platform (M1 and later) | The built `dream` binary: boot it, then use its CLI, RPC or MCP endpoint |
| PRD acceptance (A01–A32) | `acceptance/`, against the booted system, as the PRD describes |

When a binary or endpoint exists for a behavior, test through it. Do not
test through a library call below it.

## Rules for a good e2e test

- Use one behavior per test, with a name that says what the user sees.
- Expected values are independent literals or recorded fixtures. Never
  compute them the same way that the code does.
- Use the deterministic sim (`dream-sim`) for time, randomness and faults. Never
  sleep and never use wall-clock timeouts in assertions.
- Generated inputs (proptest, seeds) are allowed. A failing case must print its
  seed so that `just determinism-seed <seed>` reproduces it.
- Tests run on Linux and Windows in CI. Use temp dirs and `std::path`. Never
  hard-code `/`-separated paths or shell built-ins.
- A test that cannot pass yet is `pending` in the acceptance registry. Never
  mark it `#[ignore]`.

## Commands

- `just test`: all e2e tests (nextest if installed).
- `just check`: the full gate (frozen-check, build, test, determinism, active
  acceptance).
- `just acceptance [milestone|id]`: PRD acceptance tests (from M0a-08).
