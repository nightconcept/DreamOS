# CI

The workflow is `.github/workflows/ci.yml`. It runs on a push to `main` or
`dev/**`, on pull requests, and when started by hand. It runs on
`ubuntu-latest` and `windows-latest`. macOS is skipped because runners are
limited.

## What it does

1. Install the pinned tools from `mise.toml`: rust, just and node.
2. Restore caches: mise tools, cargo (`Swatinem/rust-cache`) and the
   Playwright browsers.
3. Install `cargo-nextest`.
4. Run `just build`, then `just test` (protocol and browser e2e tests).

## Rules

- CI builds and runs e2e tests. Nothing else gates.
- **Never add lint or format steps.**
- Keep it fast: cache everything, and install only what the tests use.
