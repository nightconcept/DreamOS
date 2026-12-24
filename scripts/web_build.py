#!/usr/bin/env python3
"""`just web-build`: Dream as a static site with no server, in target/web/.

  web_build.py [--out DIR]

The site is the same web/ page, plus the three WebAssembly modules the page
runs in a Worker when it finds no server ("Browser build" in
docs/repo/architecture.md):

  wasm/kernel.wasm  the DreamKernel (wasm32-unknown-unknown, as `just kernel`)
  wasm/shell.wasm   drsh and its builtins (the same)
  wasm/engine.wasm  the app engine, drsh-quickjs on wasm32-wasip1
                    (docs/decisions/0014-typescript-apps-in-the-browser.md)
  build.json        the version and build stamp the shell greets with

QuickJS's C code needs wasi-sdk 24 to build for wasm32-wasip1. WASI_SDK names
an install; else the pinned release archive for this host is downloaded once
into DREAM_WASI_SDK_DIR (default target/wasi-sdk/), checked against its
SHA-256, and unpacked there.

QuickJS's C code is built with crates/drsh-quickjs/wasm/stack.h included first,
the stack protector on every function and an entry hook, so that every C frame
counts in QuickJS's stack check, and its check ends any deep C recursion before
the browser's own stack ends ("Browser build" in docs/repo/architecture.md).
The build fails if a function the header names is not in the QuickJS source.
Python stdlib only.
"""
import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STACK_H = ROOT / "crates" / "drsh-quickjs" / "wasm" / "stack.h"
WASI_SDK = "24.0"
WASI_SDK_URL = "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-24/wasi-sdk-24.0-{suffix}.tar.gz"
WASI_SDK_SHA256 = {
    "x86_64-linux": "c6c38aab56e5de88adf6c1ebc9c3ae8da72f88ec2b656fb024eda8d4167a0bc5",
    "arm64-linux": "ae6c1417ea161e54bc54c0a168976af57a0c6e53078857886057a71a0d928646",
    "x86_64-macos": "4bfc274ae8b68c771dd93e32ad4bd695336ca46b585beb3b1260e5602dbc11a2",
    "arm64-macos": "aeae999396d5f5caa5ce419f52e83c35869d5fd21d40af80acba2c80f51b0b3a",
}
MODULES = [
    ("dream-kernel", "kernel.wasm", "wasm32-unknown-unknown", ["-Clink-arg=--export=__stack_pointer"]),
    (
        "drsh",
        "shell.wasm",
        "wasm32-unknown-unknown",
        ["-Clink-arg=--export=__stack_pointer", "-Clink-arg=-zstack-size=8388608"],
    ),
    ("drsh-quickjs", "engine.wasm", "wasm32-wasip1", ["-Clink-arg=-zstack-size=33554432"]),
]
ENGINE_PROFILE = {
    "profile.release.opt-level": '"s"',
    "profile.release.lto": "true",
    "profile.release.codegen-units": "1",
    "profile.release.panic": '"abort"',
    "profile.release.strip": "true",
}
CLEAN_ENV = ("RUSTFLAGS", "RUSTC_WORKSPACE_WRAPPER", "RUSTC_WRAPPER", "CLIPPY_ARGS", "CARGO_BUILD_TARGET")


def fail(message):
    print(f"web-build: {message}", file=sys.stderr)
    sys.exit(1)


def host_suffix():
    system, machine = platform.system(), platform.machine().lower()
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "arm64", "arm64": "arm64"}.get(machine)
    os_name = {"Linux": "linux", "Darwin": "macos"}.get(system)
    suffix = f"{arch}-{os_name}"
    if arch is None or os_name is None or suffix not in WASI_SDK_SHA256:
        fail(
            f"no pinned wasi-sdk {WASI_SDK} for {system} {machine}; "
            f"set WASI_SDK to a wasi-sdk {WASI_SDK} install (https://github.com/WebAssembly/wasi-sdk/releases)"
        )
    return suffix


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def wasi_sdk(target):
    given = os.environ.get("WASI_SDK")
    if given:
        if not (Path(given) / "bin").is_dir():
            fail(f"WASI_SDK={given} is not a wasi-sdk install (it has no bin/)")
        return Path(given)
    suffix = host_suffix()
    home = Path(os.environ.get("DREAM_WASI_SDK_DIR") or target / "wasi-sdk")
    sdk = home / f"wasi-sdk-{WASI_SDK}-{suffix}"
    if (sdk / "bin").is_dir():
        return sdk
    home.mkdir(parents=True, exist_ok=True)
    archive = home / f"wasi-sdk-{WASI_SDK}-{suffix}.tar.gz"
    want = WASI_SDK_SHA256[suffix]
    if not archive.is_file() or sha256(archive) != want:
        url = WASI_SDK_URL.format(suffix=suffix)
        print(f"web-build: downloading {url}", flush=True)
        part = archive.with_suffix(".part")
        with urllib.request.urlopen(url, timeout=60) as response, open(part, "wb") as out:
            shutil.copyfileobj(response, out, 1 << 20)
        got = sha256(part)
        if got != want:
            part.unlink()
            fail(f"{url} has SHA-256 {got}, not the pinned {want}; nothing was unpacked")
        part.replace(archive)
    unpacking = home / f"unpacking-{suffix}"
    shutil.rmtree(unpacking, ignore_errors=True)
    with tarfile.open(archive) as tar:
        tar.extractall(unpacking, filter="data")
    (unpacking / sdk.name).replace(sdk)
    shutil.rmtree(unpacking, ignore_errors=True)
    return sdk


def cargo_env(flags, extra=None):
    env = {k: v for k, v in os.environ.items() if k not in CLEAN_ENV}
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    env.update(extra or {})
    return env


def quickjs_cflags():
    """The header, the flags it needs, and its hash so that cargo rebuilds QuickJS when it changes."""
    digest = hashlib.sha256(STACK_H.read_bytes()).hexdigest()[:16]
    return f"-include {STACK_H} -DDREAM_STACK_H={digest} -fstack-protector-all -finstrument-function-entry-bare"


def quickjs_source():
    """quickjs.c of the rquickjs-sys that Cargo.lock pins."""
    argv = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "wasm32-wasip1"]
    proc = subprocess.run(argv, cwd=ROOT, capture_output=True, text=True, env=cargo_env([]))
    if proc.returncode != 0:
        fail(f"cargo metadata failed: {proc.stderr.strip()}")
    for package in json.loads(proc.stdout)["packages"]:
        if package["name"] == "rquickjs-sys":
            return Path(package["manifest_path"]).parent / "quickjs" / "quickjs.c"
    fail("Cargo.lock has no rquickjs-sys")


def check_stack_h(source):
    """Every function stack.h hooks or pads by name is in `source`, so none drops silently."""
    header = STACK_H.read_text(encoding="utf-8")
    names = re.findall(r'DREAM_PAD\("(\w+)", \d+\);', header)
    names += re.findall(r"^#define (\w+)\(first, \.\.\.\)", header, re.MULTILINE)
    text = source.read_text(encoding="utf-8", errors="replace")
    missing = [name for name in names if not re.search(rf"^static \w[\w ]*\*?\s*{name}\(", text, re.MULTILINE)]
    if not names or missing:
        fail(
            f"{STACK_H.relative_to(ROOT)} names {', '.join(missing) or 'no function'}, "
            f"which {source} does not define: update the header for this QuickJS"
        )
    return names


def build(target, sdk):
    subprocess.run(["rustup", "target", "add", "wasm32-unknown-unknown", "wasm32-wasip1"], cwd=ROOT, check=True)
    built = {}
    for krate, file, triple, flags in MODULES:
        engine = triple == "wasm32-wasip1"
        target_dir = target / ("web-engine" if engine else "wasm")
        argv = ["cargo", "rustc", "--quiet", "--locked", "--release", "--lib", "--features", "module"]
        argv += ["--target", triple, "--crate-type", "cdylib", "-p", krate, "--target-dir", str(target_dir)]
        extra = {"WASI_SDK": str(sdk), "CFLAGS_wasm32_wasip1": quickjs_cflags()} if engine else {}
        if engine:
            for key, value in ENGINE_PROFILE.items():
                argv += ["--config", f"{key}={value}"]
        print(f"web-build: {file} from {krate} ({triple})", flush=True)
        proc = subprocess.run(argv, cwd=ROOT, env=cargo_env(flags, extra))
        if proc.returncode != 0:
            fail(f"cannot build {file} from {krate}")
        built[file] = target_dir / triple / "release" / f"{krate.replace('-', '_')}.wasm"
    return built


def git(*args):
    proc = subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, env=dict(os.environ, TZ="UTC"))
    text = proc.stdout.strip()
    return text if proc.returncode == 0 and text else None


def version():
    for line in (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines():
        if line.startswith("version = "):
            return line.split('"')[1]
    fail("no workspace version in Cargo.toml")


def stamp(release):
    """The build stamp, as crates/dream/build.rs makes it: empty for a release tag."""
    sha = (os.environ.get("DREAM_BUILD_SHA") or "").strip()[:7] or None
    date = (os.environ.get("DREAM_BUILD_DATE") or "").strip() or None
    if sha is None and date is None and release in (git("tag", "--points-at", "HEAD") or "").split():
        return ""
    sha = sha or git("rev-parse", "--short=7", "HEAD")
    date = date or git("log", "-1", "--format=%cd", "--date=format-local:%Y-%m-%d", "HEAD")
    return " ".join(part for part in (date, sha) if part) or "unknown"


def assemble(out, built):
    shutil.rmtree(out, ignore_errors=True)
    shutil.copytree(ROOT / "web", out)
    (out / "wasm").mkdir()
    for file, path in built.items():
        shutil.copyfile(path, out / "wasm" / file)
    v = version()
    info = {"version": v, "stamp": stamp(f"v{v}") or None}
    (out / "build.json").write_text(json.dumps(info) + "\n", encoding="utf-8")
    for file in sorted((out / "wasm").iterdir()):
        print(f"web-build: {file.relative_to(ROOT) if file.is_relative_to(ROOT) else file} {file.stat().st_size:,} bytes")
    print(f"web-build: the static site is in {out}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, help="where to write the site (default target/web)")
    args = parser.parse_args()
    target = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    if not target.is_absolute():
        target = ROOT / target
    out = args.out or target / "web"
    sdk = wasi_sdk(target)
    check_stack_h(quickjs_source())
    assemble(out.resolve(), build(target, sdk))


if __name__ == "__main__":
    main()
