# CI

The workflow is `.github/workflows/ci.yml`. It runs on a push to `main` or
`dev/**`, on pull requests, and when started by hand. Item branches get CI
from the orchestrator's `loop.py start <id> reviewer`, which pushes `item/<id>` and runs
`gh workflow run ci.yml --ref item/<id>`, so CI runs during the review.
`loop.py merge` refuses until a run on the exact commit it merges is green. It runs on
`ubuntu-latest` and `windows-latest`. macOS is skipped because runners are
limited.

## What it does

The `lint` job runs on `ubuntu-latest` (decision 0013):

1. Check out the full history: the allowlists in `scripts/lint/allow/` may
   only shrink against the dev branch at the merge base.
2. Install rust, just and python from `mise.toml`, and add the `clippy` and
   `rustfmt` components.
3. Run `cargo fmt --all --check`, then `just lint`: Clippy on every crate and
   target with warnings denied, the crate-boundary check
   (`scripts/lint/crates.py`), the comment check (`scripts/lint/comments.py`)
   and the Playwright wait check (`scripts/lint/waits.py`). Either failure
   fails the build. Each error names the rule and what to do instead.

The `test` job:

1. Install the pinned tools from `mise.toml`: rust, just and node.
2. Restore caches: mise tools, cargo (`Swatinem/rust-cache`) and the
   Playwright browsers.
3. Install `cargo-nextest` and the `clippy` component (the lint-gate tests
   run Clippy on fixture crates).
4. Run `just build`, then `just test` (protocol and browser e2e tests). On
   Linux, `just test` also builds the static site (`just web-build`) and runs
   its tests in Chromium and Firefox; Linux installs both browsers, Windows
   only Chromium. The wasi-sdk archive the web build downloads is cached
   (`DREAM_WASI_SDK_DIR`, `.wasi-sdk/`).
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

## Pages

`.github/workflows/pages.yml` publishes the static site (`just web-build`,
decision 0014) to GitHub Pages at <https://nightconcept.github.io/DreamOS/>.
It runs on a push to `dev/0.1.0` or `main` (main gets merges only at
releases), and by hand. The site is served under a project path, which works
because its asset URLs are relative and its IndexedDB and lock names are
scoped to the path (F7-02). Pages serves https, which the site requires.

1. `build` (`contents: read`, `pages: read`): installs rust, just and python,
   restores the cargo cache and the wasi-sdk archive (same key as `ci.yml`),
   runs `just web-build`, then `configure-pages` and `upload-pages-artifact`
   on `target/web/`.
2. `deploy` (`pages: write`, `id-token: write`, environment `github-pages`):
   `deploy-pages`; its `page_url` output goes to the next job.
3. `smoke`: Playwright (Chromium) runs `tests/browser/pages.spec.mjs` in the
   `pages` project against `DREAM_PAGES_URL`. That project exists only when
   the variable is set, so `just test` never runs it. Locally: serve
   `target/web/` and run `DREAM_PAGES_URL=<url> npx playwright test
   --project=pages` in `tests/browser/`.

The `pages` concurrency group queues deploys and never cancels one midway.

One-time repository settings (not done by the workflow): Settings > Pages >
Source = GitHub Actions; and Settings > Environments > github-pages >
Deployment branches must allow `dev/0.1.0` and `main`.

## Rules

- CI builds, runs the e2e tests, and runs the lint and format gates
  (decision 0013). Add a check to `just lint`, not a new CI step, so agents
  run the same check locally.
- A new check ships with an e2e test that shows it failing on a real past
  mistake (`tests/e2e/tests/lint_gates.rs`).
- Keep it fast: cache everything, and install only what the tests use.
