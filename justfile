# DreamOS. Keep recipes thin; logic lives in scripts/ (Python 3.13, stdlib only).
# All outputs go to target/. Lint and format are CI gates (docs/decisions/0013).

set shell := ["bash", "-euo", "pipefail", "-c"]
set windows-shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# build the dream binary (debug)
build:
    cargo build --workspace --locked

# run dream with live reload: web/ served from disk, rebuild + restart on Rust changes
dev:
    watchexec --restart --watch crates --exts rs,toml -- cargo run -p dream -- up --dev

# fast compile check
check:
    cargo check --workspace --all-targets --locked

# build kernel.wasm and shell.wasm (the DreamKernel and drsh, the modules the supervisor runs on Wasmtime) into target/kernel/
kernel:
    rustup target add wasm32-unknown-unknown
    cargo build -p dream --locked
    mkdir -p target/kernel
    cp target/wasm/wasm32-unknown-unknown/release/dream_kernel.wasm target/kernel/kernel.wasm
    cp target/wasm/wasm32-unknown-unknown/release/drsh.wasm target/kernel/shell.wasm
    ls -l target/kernel

# build kernel.wasm and shell.wasm, run the full e2e suite and the ABI golden tests against them, and write their test receipts into target/kernel/ (DREAM_RELEASE_KEY=<seed file> also signs the shell)
kernel-release:
    python3 scripts/kernel_release.py

# start `just kernel-release` in the background and return at once, for a tool call with a time limit (its log: target/kernel/release.log)
kernel-release-start:
    python3 scripts/kernel_release.py start

# wait up to 100 s (under the 2 min a tool call may take) for the release that kernel-release-start started: exit 0 if it passed, 1 if it failed or stopped, 2 if it still runs (run it again)
kernel-release-wait:
    python3 scripts/kernel_release.py wait

# stage target/kernel/kernel.wasm with its receipt into the running Dream (DREAM_HOME) through its port, as the administrator
kernel-stage:
    cargo run --quiet -p dream --locked -- stage target/kernel/kernel.wasm

# build dream, run the e2e suite on a copy of it, and write it with its test receipt to target/supervisor/ (for `dream upgrade`)
supervisor-release:
    python3 scripts/kernel_release.py supervisor

# check that drsh builds for wasm32-unknown-unknown (it must stay free of host I/O)
wasm-check:
    rustup target add wasm32-unknown-unknown
    cargo check -p dream-kernel -p drsh --target wasm32-unknown-unknown --locked
    cargo check -p dream-kernel -p drsh --target wasm32-unknown-unknown --locked --features module

# build Dream as a static site with no server into target/web/: the web/ page, and kernel.wasm, shell.wasm and engine.wasm for the browser (QuickJS needs wasi-sdk 24: WASI_SDK, or a pinned download into target/wasi-sdk/)
web-build:
    python3 scripts/web_build.py

# e2e suite against the real binary (the only gate; CI runs this)
test:
    cargo build -p dream --locked
    cargo test --workspace --locked --no-run --quiet
    if command -v sync >/dev/null; then sync; fi
    if command -v cargo-nextest >/dev/null; then cargo nextest run --workspace --locked --no-tests=pass; else cargo test --workspace --locked; fi
    if [ -f tests/browser/package.json ]; then cd tests/browser && npm ci --silent && npx playwright test --pass-with-no-tests --output ../../target/browser/test-results; fi

# the whole suite with no early stop: every Rust binary and the browser tests run, then it fails if any failed (loop.py merge runs this)
test-full:
    cargo build -p dream --locked
    cargo test --workspace --locked --no-run --quiet
    if command -v sync >/dev/null; then sync; fi
    rc=0; if command -v cargo-nextest >/dev/null; then cargo nextest run --workspace --locked --no-tests=pass --no-fail-fast || rc=1; else cargo test --workspace --locked --no-fail-fast || rc=1; fi; if [ -f tests/browser/package.json ]; then (cd tests/browser && npm ci --silent && npx playwright test --pass-with-no-tests --output ../../target/browser/test-results) || rc=1; fi; exit $rc

# build the container image (default dream:dev; docker/Dockerfile: static musl dream on Alpine), under the loop lock
docker tag="dream:dev":
    python3 scripts/looplib.py lock -- docker build -f docker/Dockerfile -t {{tag}} \
        --build-arg DREAM_BUILD_SHA="$(git rev-parse --short=7 HEAD)" \
        --build-arg DREAM_BUILD_DATE="$(TZ=UTC git log -1 --format=%cd --date=format-local:%Y-%m-%d)" \
        .

# container e2e tests against the dream:dev image (build it first with `just docker`)
docker-test:
    DREAM_CONTAINER_TESTS=1 cargo test -p dream-e2e --test container --locked -- --nocapture

# screenshot a page so an agent can see it (prints the PNG path; see .claude/skills/dream-screenshot)
[positional-arguments]
screenshot url *args:
    @[ -d tests/browser/node_modules ] || (cd tests/browser && npm ci --silent >/dev/null 2>&1) || true
    @node tests/browser/screenshot.mjs "$@"

# launch and drive Dream for evidence: up, doctor, run, shot, down (see .claude/skills/verify-dream)
[positional-arguments]
verify *args:
    @node .claude/skills/verify-dream/scripts/verify-dream.mjs "$@"

# the one check before an agent reports done: rebase onto dev, check, lint, fmt, test, wasm, container, msvc, repeat new tests
ready:
    python3 scripts/ready.py

# run just recipes under the loop lock, so heavy runs never overlap (e.g. `just locked check test`)
[positional-arguments]
locked *args:
    python3 scripts/looplib.py lock -- just "$@"

# format code (CI checks it with `cargo fmt --all --check`)
fmt:
    cargo fmt --all

# the lint gate: Clippy with warnings denied, then the crate-boundary, comment and wait checks (decision 0013)
lint:
    rc=0; cargo clippy --workspace --all-targets --locked -- -D warnings || rc=1; for check in crates comments waits; do python3 scripts/lint/$check.py || rc=1; done; exit $rc

# remove all outputs
clean:
    python3 scripts/clean.py all

# remove old outputs but keep the current dream binaries
clean-old:
    python3 scripts/clean.py old

# merge dev/<version> into main with a merge commit, tag v<version>, push, open the next dev branch
release version next="":
    python3 scripts/release.py {{version}} {{next}}

# build the latest-screens page (target/screens/index.html)
screens:
    python3 scripts/screens.py build

# build and publish the latest-screens page to Artifact Share (same link each time)
screens-publish:
    python3 scripts/screens.py publish

# build the latest-screens page as files for the Claude artifact (target/screens/site/)
screens-site:
    python3 scripts/screens.py site

# print the hardening backlog table from docs/repo/backlog/*.md (--check to check the files, --open to list open rows)
backlog *args:
    python3 scripts/backlog.py {{args}}
