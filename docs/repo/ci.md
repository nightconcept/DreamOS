# CI

⚠ This spoke is frozen. Only Danny changes it.

The workflow is in `.github/workflows/ci.yml`. It runs on a push to `main` or
`dev/**`, on pull requests, and when started by hand.

## What it does

1. Check out the repo.
2. Install the pinned toolchain from `mise.toml` (only `rust` and `just`).
3. Restore caches: mise tools (`mise-action`), and cargo registry and target
   (`Swatinem/rust-cache`, kept even on failure).
4. Install `cargo-nextest` from a prebuilt binary.
5. `just build`, then `just test`.

It runs on `ubuntu-latest` and `windows-latest`. macOS is skipped because
runners are limited. The local loop runs on macOS, which covers it.

## Rules

- CI builds and runs e2e tests. Nothing else gates a merge.
- **Never add lint or format steps.** This applies to the workflow, the gate and
  the pre-commit hook.
- New jobs must keep CI fast. Use caching, and do not install tools that the
  tests do not use.
- The workflow is frozen. Agents that need a CI change write to
  `loop/escalations.md`.
