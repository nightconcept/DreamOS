# DreamOS task runner. Keep recipes thin; logic lives in scripts/.
# Several recipes fall back to direct commands until their ROADMAP item lands
# (gate.py: M0a-03, doctor.py: M0a-09, container: M0a-02).

set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# ---- tidy (agents run these before they finish; NEVER a gate, here or in CI)

fmt:
    if [ -f Cargo.toml ]; then cargo fmt --all; fi

lint:
    if [ -f Cargo.toml ]; then cargo clippy --workspace --all-targets; fi

# ---- gate: build + e2e tests (+ frozen-check, determinism, acceptance)

build:
    if [ -f Cargo.toml ]; then cargo build --workspace --all-targets --locked; fi

test:
    if [ -f Cargo.toml ]; then if command -v cargo-nextest >/dev/null; then cargo nextest run --workspace --locked --no-tests=pass; else cargo test --workspace --locked; fi; fi

# full gate
check:
    if [ -f scripts/gate.py ]; then python3 scripts/gate.py; else just frozen-check build test; fi

# fast gate for iteration
check-fast:
    if [ -f scripts/gate.py ]; then python3 scripts/gate.py --fast; else just frozen-check build test; fi

frozen-check:
    python3 scripts/frozen.py check

doctor:
    if [ -f scripts/doctor.py ]; then python3 scripts/doctor.py; else just frozen-check && python3 scripts/milestone.py show && mise ls --current; fi

# ---- human gates (Danny only)

# re-hash frozen files; promotes the active milestone review -> build
freeze:
    python3 scripts/frozen.py update
    python3 scripts/milestone.py show | grep -q ': review' && python3 scripts/milestone.py freeze || true
    git add loop/frozen.sha256 ROADMAP.md && git commit -m "chore(loop): freeze" -m "Dream-Role: human" || true

# accept a milestone at its gate; next milestone moves to spec
approve:
    python3 scripts/milestone.py approve
    git add ROADMAP.md && git commit -m "chore(loop): approve milestone gate" -m "Dream-Role: human"

pause:
    python3 scripts/milestone.py pause

resume:
    python3 scripts/milestone.py resume

status:
    python3 scripts/milestone.py show
    @grep -nE '^### |^- status: (implementing|reviewing|fixing|blocked|escalated)' ROADMAP.md | grep -B1 -E 'status: ' || true
    @tail -n 10 loop/runs.md 2>/dev/null || true
