#!/usr/bin/env python3
"""Build a kernel release: kernel.wasm and shell.wasm with their test receipts.

  just kernel-release            build, test and write target/kernel/

It builds the DreamKernel and drsh as wasm, runs the full e2e suite with
the candidate kernel as the built-in one (DREAM_TEST_KERNEL, read by a
debug dream only), runs the ABI golden tests of each syscall ABI version
(tests/e2e/tests/abi.rs, `abi_<major>_<minor>_*`), and writes a test
receipt for each module, bound to its SHA-256:

  target/kernel/kernel.wasm  kernel.receipt.json
  target/kernel/shell.wasm   shell.receipt.json   shell.wasm.sig

The supervisor refuses a staged module with no matching receipt (F9-04).
shell.wasm.sig, the Dream release signature of the shell, is written only
when DREAM_RELEASE_KEY names a seed file of the release key (see
scripts/ed25519.py); without it the shell cannot be staged. The receipt
says `pass` only if every test passed; the script then exits 0.
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "kernel"
BUILT = ROOT / "target" / "wasm" / "wasm32-unknown-unknown" / "release"
FORMAT = "dream-receipt/1"


def run(args, env=None):
    print("+", " ".join(str(a) for a in args), flush=True)
    return subprocess.run(args, cwd=ROOT, env=env, check=False)


def run_tests(args, env):
    """Run a test command; give (passed, failed, exit code)."""
    print("+", " ".join(args), flush=True)
    proc = subprocess.Popen(
        args,
        cwd=ROOT,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    passed = failed = 0
    assert proc.stdout is not None
    for line in proc.stdout:
        sys.stdout.write(line)
        result = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", line)
        if result:
            passed += int(result.group(1))
            failed += int(result.group(2))
        summary = re.search(r"Summary \[.*\] +\d+ tests? run: (\d+) passed(?:.*?(\d+) failed)?", line)
        if summary:
            passed = int(summary.group(1))
            failed = int(summary.group(2) or 0)
    code = proc.wait()
    if code != 0 and failed == 0:
        failed = 1
    return passed, failed, code


def version_of(path, name):
    text = (ROOT / path).read_text(encoding="utf-8")
    found = re.search(rf"pub const {name}: Version = Version::new\((\d+), (\d+)\);", text)
    if not found:
        raise SystemExit(f"cannot find {name} in {path}")
    return f"{found.group(1)}.{found.group(2)}"


def golden_versions():
    text = (ROOT / "tests" / "e2e" / "tests" / "abi.rs").read_text(encoding="utf-8")
    found = sorted(set(re.findall(r"fn abi_(\d+)_(\d+)_", text)), key=lambda v: (int(v[0]), int(v[1])))
    return [f"{major}.{minor}" for major, minor in found]


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    if run(["rustup", "target", "add", "wasm32-unknown-unknown"]).returncode != 0:
        return 1
    if run(["cargo", "build", "--workspace", "--locked"]).returncode != 0:
        return 1
    OUT.mkdir(parents=True, exist_ok=True)
    kernel = OUT / "kernel.wasm"
    shell = OUT / "shell.wasm"
    shutil.copyfile(BUILT / "dream_kernel.wasm", kernel)
    shutil.copyfile(BUILT / "drsh.wasm", shell)
    env = dict(os.environ, DREAM_TEST_KERNEL=str(kernel))

    if shutil.which("cargo-nextest"):
        suite = ["cargo", "nextest", "run", "--workspace", "--locked", "--no-fail-fast", "--no-tests=pass"]
    else:
        suite = ["cargo", "test", "--workspace", "--locked", "--no-fail-fast"]
    passed, failed, _ = run_tests(suite, env)

    golden = {}
    for version in golden_versions():
        prefix = "abi_" + version.replace(".", "_") + "_"
        ran, broke, code = run_tests(
            ["cargo", "test", "--locked", "-p", "dream-e2e", "--test", "abi", "--", prefix],
            env,
        )
        golden[version] = "pass" if code == 0 and broke == 0 and ran > 0 else "fail"

    host_calls = version_of("crates/dream-kernel/src/host.rs", "VERSION")
    abi = version_of("crates/dream-kernel/src/abi.rs", "VERSION")
    result = "pass" if failed == 0 and all(v == "pass" for v in golden.values()) else "fail"
    for module, path in (("kernel", kernel), ("shell", shell)):
        receipt = {
            "format": FORMAT,
            "module": module,
            "sha256": sha256(path),
            "host_calls": host_calls,
            "abi": abi,
            "golden": golden,
            "suite": {"result": result, "passed": passed, "failed": failed},
        }
        out = OUT / f"{module}.receipt.json"
        out.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        print(f"wrote {out.relative_to(ROOT)}")

    seed = os.environ.get("DREAM_RELEASE_KEY")
    signature = OUT / "shell.wasm.sig"
    if seed:
        signer = subprocess.run(
            [sys.executable, str(ROOT / "scripts" / "ed25519.py"), "sign", seed, str(shell)],
            check=False,
            capture_output=True,
            text=True,
        )
        if signer.returncode != 0:
            print(signer.stderr, file=sys.stderr)
            return 1
        signature.write_bytes(bytes.fromhex(signer.stdout.strip()))
        print(f"wrote {signature.relative_to(ROOT)}")
    else:
        signature.unlink(missing_ok=True)
        print("DREAM_RELEASE_KEY is not set: shell.wasm is not signed, so it cannot be staged")

    print(f"suite: {result} ({passed} passed, {failed} failed); golden: {golden}")
    return 0 if result == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
