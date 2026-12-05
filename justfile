# DreamOS. Keep recipes thin; logic lives in scripts/ (Python 3.13, stdlib only).
# All outputs go to target/. Lint and format are tidy tools, never gates.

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

# e2e suite against the real binary (the only gate; CI runs this)
test:
    cargo build -p dream --locked
    if command -v cargo-nextest >/dev/null; then cargo nextest run --workspace --locked --no-tests=pass; else cargo test --workspace --locked; fi
    if [ -f tests/browser/package.json ]; then cd tests/browser && npm ci --silent && npx playwright test --pass-with-no-tests --output ../../target/browser/test-results; fi

# screenshot a page so an agent can see it (prints the PNG path; see .claude/skills/dream-screenshot)
[positional-arguments]
screenshot url *args:
    @[ -d tests/browser/node_modules ] || (cd tests/browser && npm ci --silent >/dev/null 2>&1) || true
    @node tests/browser/screenshot.mjs "$@"

# format code (tidy only)
fmt:
    cargo fmt --all

# lint code (tidy only; fix warnings you introduced)
lint:
    cargo clippy --workspace --all-targets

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
