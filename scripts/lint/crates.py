#!/usr/bin/env python3
"""The crate-boundary check (docs/decisions/0013-lint-gates-for-architecture.md).

  crates.py [--manifest-path Cargo.toml]

Reads `cargo metadata` and fails when a product crate takes a dependency
that its place in the architecture forbids (docs/repo/architecture.md):

  - only `dream` may use SQLite, a network server or the disk;
  - `dream-kernel` takes no I/O crate, no async runtime, no clock and no
    workspace crate: it is pure, and reaches the supervisor only through
    its host calls;
  - `drsh` takes the same, and no workspace crate but `dream-kernel`;
  - `drsh-quickjs` reaches the world only through drsh's `Host`, so it takes
    the same as drsh, and no workspace crate but drsh.

Normal dependencies count, also through other crates; dev and build
dependencies do not. The test harness (tests/) is not a product crate.
Python stdlib only.
"""
import json
import subprocess
import sys
from pathlib import Path

CATEGORIES = {
    "SQLite": {"rusqlite", "libsqlite3-sys", "sqlx", "sqlite", "diesel", "sea-orm", "limbo"},
    "a network server or client": {
        "axum", "hyper", "tungstenite", "tokio-tungstenite", "actix-web", "warp", "tower-http",
        "socket2", "mio", "ureq", "reqwest", "rocket", "poem", "tiny_http",
    },
    "the disk": {
        "tempfile", "walkdir", "notify", "fs_extra", "dirs", "directories", "glob", "ignore",
        "memmap2", "fs2", "fs4", "open",
    },
    "an async runtime": {"tokio", "async-std", "smol", "async-io", "futures-executor"},
    "a clock": {"chrono", "time", "instant", "web-time", "coarsetime", "jiff"},
}
OS_DIRECT = {"libc", "windows-sys", "windows", "nix", "rustix", "winapi"}
HOST = "crates/dream-kernel/src/abi.rs (`Host`)"
HOST_CALLS = "crates/dream-kernel/src/host.rs"
RULES = {
    "dream-kernel": {
        "forbid": set(CATEGORIES),
        "rule": "dream-kernel is pure: it takes no I/O crate, no async runtime, no clock and no workspace crate",
        "path": f"add a host call in {HOST_CALLS} and do the I/O in crates/dream",
        "workspace": set(),
    },
    "drsh": {
        "forbid": set(CATEGORIES),
        "rule": "drsh is pure: it takes no I/O crate, no async runtime and no clock",
        "path": f"add a method to drsh's Host, the kernel's syscall ABI in {HOST}, and do the I/O in crates/dream",
        "workspace": {"dream-kernel"},
    },
    "drsh-quickjs": {
        "forbid": set(CATEGORIES),
        "rule": "drsh-quickjs reaches the world only through drsh's Host",
        "path": f"take what the app needs from drsh's Host ({HOST}); dream gives it",
        "workspace": {"drsh"},
    },
}
DEFAULT = {
    "forbid": {"SQLite", "a network server or client", "the disk"},
    "rule": "only dream may use SQLite, a network server or the disk",
    "path": "do it in crates/dream (SQLite in src/store/, the disk in src/home.rs) and pass the result in",
    "workspace": None,
}


def category(name):
    for what, names in CATEGORIES.items():
        if name in names:
            return what
    return None


def metadata(manifest):
    argv = ["cargo", "metadata", "--format-version", "1", "--offline"]
    if manifest:
        argv += ["--manifest-path", str(manifest)]
    proc = subprocess.run(argv, capture_output=True, text=True, encoding="utf-8")
    if proc.returncode != 0:
        sys.exit(f"crate check: cargo metadata failed:\n{proc.stderr.strip()}")
    return json.loads(proc.stdout)


def normal_deps(node):
    for dep in node["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            yield dep["pkg"]


def check(meta):
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = Path(meta["workspace_root"]).resolve()
    members = set(meta["workspace_members"])
    errors = []
    for pid in sorted(members, key=lambda i: packages[i]["name"]):
        pkg = packages[pid]
        manifest = Path(pkg["manifest_path"]).resolve()
        rel = manifest.relative_to(root).as_posix()
        if rel.startswith("tests/"):
            continue
        name = pkg["name"]
        if name == "dream":
            continue
        rule = RULES.get(name, DEFAULT)
        for dep in normal_deps(nodes[pid]):
            dep_name = packages[dep]["name"]
            if dep in members and rule["workspace"] is not None and dep_name not in rule["workspace"]:
                errors.append(
                    f"{rel}: {name} depends on the workspace crate {dep_name}. Rule: {rule['rule']}. "
                    f"Allowed path: {rule['path']}."
                )
            if dep_name in OS_DIRECT and name in RULES:
                errors.append(
                    f"{rel}: {name} depends on {dep_name} (the operating system). Rule: {rule['rule']}. "
                    f"Allowed path: {rule['path']}."
                )
        seen, queue = {pid: [name]}, [pid]
        while queue:
            cur = queue.pop(0)
            for dep in normal_deps(nodes[cur]):
                if dep in seen:
                    continue
                dep_name = packages[dep]["name"]
                seen[dep] = seen[cur] + [dep_name]
                what = category(dep_name)
                if what in rule["forbid"]:
                    errors.append(
                        f"{rel}: {name} depends on {dep_name} ({what}) through {' -> '.join(seen[dep])}. "
                        f"Rule: {rule['rule']}. Allowed path: {rule['path']}."
                    )
                    continue
                queue.append(dep)
    return errors


def main(argv):
    sys.stdout.reconfigure(encoding="utf-8")
    manifest = Path(argv[argv.index("--manifest-path") + 1]) if "--manifest-path" in argv else None
    errors = check(metadata(manifest))
    if errors:
        print("\n".join(errors))
        print(f"crate check: {len(errors)} forbidden dependenc{'y' if len(errors) == 1 else 'ies'}")
        return 1
    print("crate check ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
