#!/usr/bin/env python3
"""Build a kernel release: kernel.wasm and shell.wasm with their test receipts.

  just kernel-release            build, test and write target/kernel/
  kernel_release.py receipts --kernel K --shell S --suite OUT
      [--golden 1.0=OUT ...] [--out DIR]
      write the receipts from saved test output, with no build and no run
  just supervisor-release        (kernel_release.py supervisor)
      build dream, run the e2e suite on a copy of it, and write
      target/supervisor/dream[.exe] and dream[.exe].receipt.json
  kernel_release.py supervisor-receipt --binary B --suite OUT
      write the receipt of the dream binary B from saved test output
  just kernel-release-start      (kernel_release.py start [--out DIR])
      start `just kernel-release` in the background and return at once;
      its output goes to target/kernel/release.log
  just kernel-release-wait       (kernel_release.py wait [--out DIR] [--for S])
      wait up to 100 s for the release that kernel-release-start started:
      exit 0 if it passed, 1 if it failed or stopped, 2 if it still runs
      (then run it again)

The start and wait pair is the same release, the full e2e suite and all,
in steps short enough for a tool call with a time limit: Claude Code's
Bash tool stops a command after 10 minutes, and the suite can take longer
(docs/repo/self-hosting.md).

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
scripts/ed25519.py), and only when the receipt says `pass`; without it the
shell cannot be staged. The receipt says `pass` only if at least one test
ran and every test passed, and every golden version ran a test and
passed; the script then exits 0.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "kernel"
BUILT = ROOT / "target" / "wasm" / "wasm32-unknown-unknown" / "release"
FORMAT = "dream-receipt/1"


def run(args, env=None):
    print("+", " ".join(str(a) for a in args), flush=True)
    return subprocess.run(args, cwd=ROOT, env=env, check=False)


def counts(lines):
    """The (passed, failed) counts of cargo test or nextest output lines."""
    passed = failed = 0
    for line in lines:
        result = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", line)
        if result:
            passed += int(result.group(1))
            failed += int(result.group(2))
        summary = re.search(r"Summary \[.*\] +\d+ tests? run: (\d+) passed(?:.*?(\d+) failed)?", line)
        if summary:
            passed = int(summary.group(1))
            failed = int(summary.group(2) or 0)
    return passed, failed


def run_tests(args, env, log):
    """Run a test command, keep its output in `log`; give (passed, failed, exit code)."""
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
    assert proc.stdout is not None
    with log.open("w", encoding="utf-8") as kept:
        for line in proc.stdout:
            sys.stdout.write(line)
            kept.write(line)
    code = proc.wait()
    passed, failed = counts(log.read_text(encoding="utf-8").splitlines())
    if code != 0 and failed == 0:
        failed = 1
    return passed, failed, code


def run_suite(env, log):
    """Run the full e2e suite as `just test` does: build everything it runs
    with `env`, sync the disk so the build's writeback does not stall the
    timed tests, then run it. Give (passed, failed, exit code)."""
    if run(["cargo", "build", "-p", "dream", "--locked"], env).returncode != 0:
        return 0, 1, 1
    if run(["cargo", "test", "--workspace", "--locked", "--no-run", "--quiet"], env).returncode != 0:
        return 0, 1, 1
    if shutil.which("sync"):
        run(["sync"])
    if shutil.which("cargo-nextest"):
        suite = ["cargo", "nextest", "run", "--workspace", "--locked", "--no-fail-fast", "--no-tests=pass"]
    else:
        suite = ["cargo", "test", "--workspace", "--locked", "--no-fail-fast"]
    return run_tests(suite, env, log)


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


def outcome(passed, failed):
    return "pass" if passed > 0 and failed == 0 else "fail"


def write_receipts(kernel, shell, suite, golden, out, seed):
    """Write the receipts of `kernel` and `shell` into `out` from the suite's
    (passed, failed) and each golden version's (passed, failed), and sign
    the shell with `seed` if it passed. Give the result, `pass` or `fail`."""
    passed, failed = suite
    graded = {version: outcome(*result) for version, result in golden.items()}
    result = outcome(passed, failed)
    if not graded or any(v != "pass" for v in graded.values()):
        result = "fail"
    host_calls = version_of("crates/dream-kernel/src/host.rs", "VERSION")
    abi = version_of("crates/dream-kernel/src/abi.rs", "VERSION")
    out.mkdir(parents=True, exist_ok=True)
    for module, path in (("kernel", kernel), ("shell", shell)):
        receipt = {
            "format": FORMAT,
            "module": module,
            "sha256": sha256(path),
            "host_calls": host_calls,
            "abi": abi,
            "golden": graded,
            "suite": {"result": result, "passed": passed, "failed": failed},
        }
        written = out / f"{module}.receipt.json"
        written.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        print(f"wrote {written}")
    signature = out / "shell.wasm.sig"
    signature.unlink(missing_ok=True)
    if not seed:
        print("DREAM_RELEASE_KEY is not set: shell.wasm is not signed, so it cannot be staged")
    elif result != "pass":
        print("the suite did not pass: shell.wasm is not signed")
    else:
        signer = subprocess.run(
            [sys.executable, str(ROOT / "scripts" / "ed25519.py"), "sign", seed, str(shell)],
            check=False,
            capture_output=True,
            text=True,
        )
        if signer.returncode != 0:
            print(signer.stderr, file=sys.stderr)
            return "fail"
        signature.write_bytes(bytes.fromhex(signer.stdout.strip()))
        print(f"wrote {signature}")
    print(f"suite: {result} ({passed} passed, {failed} failed); golden: {graded}")
    return result


def receipts(args):
    """`receipts`: write the receipts from saved test output."""
    parser = argparse.ArgumentParser(prog="kernel_release.py receipts")
    parser.add_argument("--kernel", required=True, type=Path)
    parser.add_argument("--shell", required=True, type=Path)
    parser.add_argument("--suite", required=True, type=Path, help="the output of the e2e suite")
    parser.add_argument("--golden", action="append", default=[], help="<version>=<output file>")
    parser.add_argument("--out", type=Path, default=OUT)
    given = parser.parse_args(args)
    read = lambda path: path.read_text(encoding="utf-8").splitlines()
    golden = {}
    for item in given.golden:
        version, _, path = item.partition("=")
        golden[version] = counts(read(Path(path)))
    result = write_receipts(
        given.kernel,
        given.shell,
        counts(read(given.suite)),
        golden,
        given.out,
        os.environ.get("DREAM_RELEASE_KEY"),
    )
    return 0 if result == "pass" else 1


SUPERVISOR = ROOT / "target" / "supervisor"


def write_supervisor_receipt(binary, suite):
    """Write `<binary>.receipt.json`, the receipt of a dream binary that a
    supervisor upgrade (F9-06, `dream upgrade`) checks; give `pass` or `fail`."""
    passed, failed = suite
    result = outcome(passed, failed)
    receipt = {
        "format": FORMAT,
        "module": "supervisor",
        "sha256": sha256(binary),
        "suite": {"result": result, "passed": passed, "failed": failed},
    }
    written = binary.with_name(binary.name + ".receipt.json")
    written.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {written}; suite: {result} ({passed} passed, {failed} failed)")
    return result


def supervisor(args):
    """`supervisor`: build dream, run the suite on a copy of it, and write its receipt."""
    if args:
        raise SystemExit("kernel_release.py supervisor takes no arguments")
    if run(["cargo", "build", "--workspace", "--locked"]).returncode != 0:
        return 1
    SUPERVISOR.mkdir(parents=True, exist_ok=True)
    name = "dream.exe" if os.name == "nt" else "dream"
    binary = SUPERVISOR / name
    shutil.copy2(ROOT / "target" / "debug" / name, binary)
    env = dict(os.environ, DREAM_BIN=str(binary))
    passed, failed, _ = run_suite(env, SUPERVISOR / "suite.log")
    return 0 if write_supervisor_receipt(binary, (passed, failed)) == "pass" else 1


def supervisor_receipt(args):
    """`supervisor-receipt`: the receipt of a dream binary from saved test output."""
    parser = argparse.ArgumentParser(prog="kernel_release.py supervisor-receipt")
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--suite", required=True, type=Path, help="the output of the e2e suite")
    given = parser.parse_args(args)
    suite = counts(given.suite.read_text(encoding="utf-8").splitlines())
    return 0 if write_supervisor_receipt(given.binary, suite) == "pass" else 1


def release(out):
    """Build kernel.wasm and shell.wasm, run the full e2e suite and the ABI
    golden tests against them, and write their receipts into `out`; give
    the exit code, 0 if the suite passed."""
    if run(["rustup", "target", "add", "wasm32-unknown-unknown"]).returncode != 0:
        return 1
    if run(["cargo", "build", "--workspace", "--locked"]).returncode != 0:
        return 1
    out.mkdir(parents=True, exist_ok=True)
    kernel = out / "kernel.wasm"
    shell = out / "shell.wasm"
    shutil.copyfile(BUILT / "dream_kernel.wasm", kernel)
    shutil.copyfile(BUILT / "drsh.wasm", shell)
    env = dict(os.environ, DREAM_TEST_KERNEL=str(kernel))

    passed, failed, _ = run_suite(env, out / "suite.log")

    golden = {}
    for version in golden_versions():
        prefix = "abi_" + version.replace(".", "_") + "_"
        ran, broke, code = run_tests(
            ["cargo", "test", "--locked", "-p", "dream-e2e", "--test", "abi", "--", prefix],
            env,
            out / f"golden-{version}.log",
        )
        golden[version] = (ran, broke if code == 0 else max(broke, 1))

    result = write_receipts(kernel, shell, (passed, failed), golden, out, os.environ.get("DREAM_RELEASE_KEY"))
    return 0 if result == "pass" else 1


WAIT = 100
STARTED = "release.started.json"
FINISHED = "release.finished.json"
LOG = "release.log"


def alive(pid):
    """True while the process `pid` runs."""
    if os.name == "nt":
        import ctypes

        kernel32 = ctypes.windll.kernel32
        handle = kernel32.OpenProcess(0x00100000 | 0x1000, False, pid)
        if not handle:
            return False
        try:
            return kernel32.WaitForSingleObject(handle, 0) == 0x102
        finally:
            kernel32.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_name(path.name + ".partial")
    partial.write_text(json.dumps(value) + "\n", encoding="utf-8")
    os.replace(partial, path)


def out_option(prog, args, more=None):
    parser = argparse.ArgumentParser(prog=f"kernel_release.py {prog}")
    parser.add_argument("--out", type=Path, default=OUT)
    if more:
        more(parser)
    return parser.parse_args(args)


def start(args):
    """`start`: run the release in the background, detached, and return."""
    given = out_option("start", args)
    out = given.out.resolve()
    started = read_json(out / STARTED)
    finished = read_json(out / FINISHED)
    running = started and not (finished and finished.get("run") == started.get("run"))
    if running and alive(started.get("pid", 0)):
        print(
            f"a kernel release is already running (process {started['pid']}, started {started['at']}); "
            "`just kernel-release-wait` waits for it"
        )
        return 0
    out.mkdir(parents=True, exist_ok=True)
    (out / FINISHED).unlink(missing_ok=True)
    run_id = uuid.uuid4().hex
    detached = (
        {"creationflags": 0x00000008 | 0x00000200}
        if os.name == "nt"
        else {"start_new_session": True}
    )
    with (out / LOG).open("w", encoding="utf-8") as log:
        proc = subprocess.Popen(
            [sys.executable, str(Path(__file__).resolve()), "background", "--out", str(out), "--run", run_id],
            cwd=ROOT,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            **detached,
        )
    at = time.strftime("%Y-%m-%d %H:%M:%S")
    write_json(out / STARTED, {"run": run_id, "pid": proc.pid, "at": at, "since": time.time()})
    print(
        f"started the kernel release in the background (process {proc.pid}): it builds the kernel, "
        f"runs the full e2e suite and the ABI golden tests against it, and writes the receipts; "
        f"its output goes to {out / LOG}. `just kernel-release-wait` waits for it."
    )
    return 0


def background(args):
    """`background`: the release that `start` runs; record how it ended."""
    given = out_option("background", args, lambda p: p.add_argument("--run", required=True))
    code = 1
    try:
        code = release(given.out)
    finally:
        result = "pass" if code == 0 else "fail"
        write_json(given.out / FINISHED, {"run": given.run, "result": result, "code": code})
    return code


def tail(path, lines=12):
    try:
        text = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return ""
    return "\n".join(text[-lines:])


def wait(args):
    """`wait`: wait for the background release; 0 passed, 1 failed, 2 runs."""
    given = out_option("wait", args, lambda p: p.add_argument("--for", dest="seconds", type=float, default=WAIT))
    out = given.out.resolve()
    deadline = time.monotonic() + given.seconds
    while True:
        started = read_json(out / STARTED)
        if not started:
            print("no kernel release was started; `just kernel-release-start` starts one")
            return 1

        def outcome():
            finished = read_json(out / FINISHED)
            if not finished or finished.get("run") != started.get("run"):
                return None
            print(tail(out / LOG))
            if finished.get("result") == "pass":
                print(
                    f"the kernel release passed: {out / 'kernel.wasm'} and its receipt are ready; "
                    "`just kernel-stage` stages it"
                )
                return 0
            print(f"the kernel release failed (exit code {finished.get('code')}); its log is {out / LOG}")
            return 1

        done = outcome()
        if done is not None:
            return done
        if not alive(started.get("pid", 0)):
            done = outcome()
            if done is not None:
                return done
            print(
                f"the kernel release stopped without a result (process {started.get('pid')} is gone); "
                f"its log is {out / LOG}; `just kernel-release-start` starts it again"
            )
            return 1
        if time.monotonic() >= deadline:
            minutes = int((time.time() - started.get("since", time.time())) // 60)
            print(tail(out / LOG, 3))
            print(
                f"the kernel release is still running ({minutes} min so far; the full suite can "
                "outlast one command); run `just kernel-release-wait` again"
            )
            return 2
        time.sleep(min(2.0, max(0.0, deadline - time.monotonic())))


def main():
    commands = {
        "receipts": receipts,
        "supervisor": supervisor,
        "supervisor-receipt": supervisor_receipt,
        "start": start,
        "background": background,
        "wait": wait,
    }
    if len(sys.argv) > 1 and sys.argv[1] in commands:
        return commands[sys.argv[1]](sys.argv[2:])
    if len(sys.argv) > 1:
        raise SystemExit(f"kernel_release.py: unknown command {sys.argv[1]!r}")
    return release(OUT)


if __name__ == "__main__":
    sys.exit(main())
