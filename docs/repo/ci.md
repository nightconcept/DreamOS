# CI

The workflow is `.github/workflows/ci.yml`. It runs on a push to `main` or
`dev/**`, on pull requests, and when started by hand. Item branches get CI
from the orchestrator's `loop.py start <id> reviewer`, which pushes `item/<id>` and runs
`gh workflow run ci.yml --ref item/<id>`, so CI runs during the review.
`loop.py merge` refuses until a run on the exact commit it merges is green. It runs on
`ubuntu-latest` and `windows-latest`. macOS is skipped because runners are
limited.

## What it does

1. Install the pinned tools from `mise.toml`: rust, just and node.
2. Restore caches: mise tools, cargo (`Swatinem/rust-cache`) and the
   Playwright browsers.
3. Install `cargo-nextest`.
4. Run `just build`, then `just test` (protocol and browser e2e tests).
5. On Linux only, run `just wasm-check`: drsh must build for
   `wasm32-unknown-unknown`, so it stays free of host I/O.

The `container` job runs on `ubuntu-latest` only:

1. Install rust and just from `mise.toml`, and restore the cargo cache.
2. Build `dream:dev` from `docker/Dockerfile` with
   `docker/build-push-action`. Layers cache in GitHub Actions
   (`type=gha`). It passes `DREAM_BUILD_SHA` (short commit hash) and
   `DREAM_BUILD_DATE` (commit date, UTC) as build args.
3. Write the image size to the job summary. The target is under 30 MB.
4. Run `just docker-test` (the container e2e tests).

## Rules

- CI builds and runs e2e tests. Nothing else gates.
- **Never add lint or format steps.**
- Keep it fast: cache everything, and install only what the tests use.
