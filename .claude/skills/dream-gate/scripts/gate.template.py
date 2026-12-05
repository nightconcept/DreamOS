#!/usr/bin/env python3
"""Compact gate runner — adaptive validation with per-step log files.

Usage:
  python3 scripts/gate.py            # full profile
  python3 scripts/gate.py --fast     # fast profile (fmt + lint + unit)
  python3 scripts/gate.py --verbose  # stream raw output
  python3 scripts/gate.py --explain  # show adaptive selection before running
  python3 scripts/gate.py --scope staged  # classify staged files only (pre-commit)

TODO: Copy to scripts/gate.py in your project, then:
  1. Set LOG_ROOT to your preferred log directory (gitignore it)
  2. Tune NOISE_PATTERNS for your toolchain
  3. Define STEP_ORDER, FAST_GATE_STEP_KEYS, FULL_GATE_STEP_KEYS
  4. Fill in build_step_catalog() with your actual commands
  5. Define CHANGE_RULES for your project's file categories
"""
from __future__ import annotations

import argparse
import os
import re
import shlex
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Iterable


ROOT = Path(__file__).resolve().parent.parent
LOG_ROOT = ROOT / "target" / "gate-logs"  # TODO: change to .gate-logs/ or build/gate-logs/

ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")

# TODO: add patterns that are noise for your toolchain (progress bars, lock messages, etc.)
NOISE_PATTERNS = (
    re.compile(r"^\s*Blocking waiting for file lock"),
    re.compile(r"^\s*Finished `"),
    re.compile(r"^\s*Running "),
)
TEST_SUCCESS_PATTERNS = (
    re.compile(r"^running \d+ tests?$"),
    re.compile(r"^\s*\d+/\d+\s*$"),
    re.compile(r"^\.+$"),
    re.compile(r"^test result: ok\."),
)
IMPORTANT_PATTERNS = (
    re.compile(r"error", re.IGNORECASE),
    re.compile(r"failed", re.IGNORECASE),
    re.compile(r"panic", re.IGNORECASE),
    re.compile(r"Traceback"),
    re.compile(r"violations?", re.IGNORECASE),
)

# TODO: define your step keys and profiles
FAST_GATE_STEP_KEYS = ("fmt", "lint", "unit")
FULL_GATE_STEP_KEYS = ("fmt", "lint", "unit", "e2e")
STEP_ORDER = ("fmt", "lint", "unit", "e2e")  # canonical execution order


@dataclass(frozen=True)
class CommandSpec:
    argv: tuple[str, ...]
    cwd: Path = ROOT
    env: tuple[tuple[str, str], ...] = ()


@dataclass(frozen=True)
class Step:
    key: str
    label: str
    kind: str  # "generic" | "test" | "bench"
    quiet_commands: tuple[CommandSpec, ...]
    verbose_commands: tuple[CommandSpec, ...] | None = None

    def commands(self, verbose: bool) -> tuple[CommandSpec, ...]:
        if verbose and self.verbose_commands is not None:
            return self.verbose_commands
        return self.quiet_commands


@dataclass
class StepResult:
    step: Step
    index: int
    total: int
    duration_s: float
    ok: bool
    log_path: Path
    output: str = ""
    command: str = ""


@dataclass(frozen=True)
class ChangeRule:
    name: str
    patterns: tuple[str, ...]
    step_keys: tuple[str, ...] = ()  # empty = docs-only (skip all steps)
    use_baseline: bool = False        # True = run entire profile baseline


@dataclass(frozen=True)
class FileClassification:
    path: str
    matched_rules: tuple[str, ...]


@dataclass(frozen=True)
class GateSelection:
    step_keys: tuple[str, ...]
    file_classifications: tuple[FileClassification, ...] = ()
    unmatched_files: tuple[str, ...] = ()
    docs_only: bool = False


# TODO: define rules for every file category in your project.
# Design order:
#   1. List every file category and what breaking it means
#   2. Map each to the minimum steps that catch breakage
#   3. Unmatched files fall back to the full baseline (never silent skip)
#   4. Docs-only rule last — empty step_keys means skip all steps
CHANGE_RULES = (
    ChangeRule(
        name="source",
        # TODO: replace with your source file patterns
        patterns=("src/**/*.py", "src/**/*.rs", "src/**/*.go", "lib/**/*"),
        use_baseline=True,  # source changes → run full profile
    ),
    ChangeRule(
        name="tests",
        patterns=("tests/**/*", "test/**/*", "spec/**/*"),
        step_keys=("fmt", "lint", "unit"),
    ),
    ChangeRule(
        name="tooling",
        # TODO: add your toolchain config files
        patterns=("scripts/*.py", "Makefile", "justfile", "pyproject.toml", "Cargo.toml"),
        step_keys=("fmt", "lint", "unit"),
    ),
    ChangeRule(
        name="ci-config",
        patterns=(".github/workflows/*.yml", ".forgejo/workflows/*.yml", ".gitlab-ci.yml"),
        step_keys=(),  # TODO: add a doctor/validate step if you have one
    ),
    ChangeRule(
        name="documentation",
        patterns=("*.md", "**/*.md", "docs/**/*"),
        # step_keys=() means docs-only: skip all gate steps — zero cost
    ),
)


def build_step_catalog() -> dict[str, Step]:
    # TODO: replace placeholder commands with your actual toolchain commands.
    # Each Step can have quiet_commands (default) and verbose_commands (--verbose).
    # A Step can have multiple CommandSpecs — they run sequentially; first failure stops the step.
    steps = [
        Step(
            key="fmt",
            label="Format check",
            kind="generic",
            # TODO: your format-check command (should exit non-zero if files need formatting)
            quiet_commands=(CommandSpec(("make", "fmt-check")),),
        ),
        Step(
            key="lint",
            label="Lint",
            kind="generic",
            # TODO: your lint command (should exit non-zero on warnings/errors)
            quiet_commands=(CommandSpec(("make", "lint")),),
            verbose_commands=(CommandSpec(("make", "lint", "VERBOSE=1")),),
        ),
        Step(
            key="unit",
            label="Unit tests",
            kind="test",
            # TODO: your unit test command
            quiet_commands=(CommandSpec(("make", "test")),),
            verbose_commands=(CommandSpec(("make", "test", "VERBOSE=1")),),
        ),
        Step(
            key="e2e",
            label="E2E tests",
            kind="test",
            # TODO: your E2E / integration test command
            quiet_commands=(CommandSpec(("make", "e2e")),),
            verbose_commands=(CommandSpec(("make", "e2e", "VERBOSE=1")),),
        ),
        # TODO: add more steps as your project grows:
        #   arch    — dependency boundary linter
        #   cov     — coverage gate (fail if coverage drops)
        #   bench-smoke — benchmark smoke run (1 iteration)
        #   secrets — grep for hardcoded secrets
    ]
    return {step.key: step for step in steps}


# ─── Internal machinery (no project-specific changes needed below this line) ───

def baseline_step_keys(*, fast: bool) -> tuple[str, ...]:
    return FAST_GATE_STEP_KEYS if fast else FULL_GATE_STEP_KEYS


def build_steps(step_keys: Iterable[str]) -> list[Step]:
    catalog = build_step_catalog()
    selected = set(step_keys)
    return [catalog[key] for key in STEP_ORDER if key in selected]


def normalize_repo_path(path: str) -> str:
    normalized = path.strip().replace("\\", "/")
    while normalized.startswith("./"):
        normalized = normalized[2:]
    return normalized


def normalize_changed_files(paths: Iterable[str]) -> tuple[str, ...]:
    return tuple(sorted({normalize_repo_path(p) for p in paths if normalize_repo_path(p)}))


def matches_rule(path: str, rule: ChangeRule) -> bool:
    pure_path = PurePosixPath(path)
    return any(pure_path.match(pattern) for pattern in rule.patterns)


def classify_changed_files(changed_files: Iterable[str], *, fast: bool) -> GateSelection:
    files = normalize_changed_files(changed_files)
    selected_step_keys: set[str] = set()
    file_classifications: list[FileClassification] = []
    unmatched_files: list[str] = []
    baseline = baseline_step_keys(fast=fast)

    for path in files:
        matched_rules: list[str] = []
        for rule in CHANGE_RULES:
            if not matches_rule(path, rule):
                continue
            matched_rules.append(rule.name)
            if rule.use_baseline:
                selected_step_keys.update(baseline)
            else:
                selected_step_keys.update(rule.step_keys)
        if not matched_rules:
            unmatched_files.append(path)
            selected_step_keys.update(baseline)
        file_classifications.append(FileClassification(path=path, matched_rules=tuple(matched_rules)))

    ordered_step_keys = tuple(key for key in STEP_ORDER if key in selected_step_keys)
    docs_only = bool(files) and not ordered_step_keys and not unmatched_files
    return GateSelection(
        step_keys=ordered_step_keys,
        file_classifications=tuple(file_classifications),
        unmatched_files=tuple(unmatched_files),
        docs_only=docs_only,
    )


def format_duration(seconds: float) -> str:
    if seconds < 60:
        return f"{seconds:.1f}s"
    minutes, secs = divmod(int(round(seconds)), 60)
    if minutes < 60:
        return f"{minutes}m{secs:02d}s"
    hours, mins = divmod(minutes, 60)
    return f"{hours}h{mins:02d}m{secs:02d}s"


def display_command(argv: Iterable[str]) -> str:
    return " ".join(shlex.quote(part) for part in argv)


def strip_ansi(text: str) -> str:
    return ANSI_RE.sub("", text)


def clean_lines(text: str) -> list[str]:
    lines = [strip_ansi(line.rstrip("\n")) for line in text.splitlines()]
    cleaned: list[str] = []
    previous_blank = False
    for line in lines:
        if re.match(r"^\.+\S", line):
            line = line.lstrip(".")
        if any(pattern.search(line) for pattern in NOISE_PATTERNS):
            continue
        blank = not line.strip()
        if blank and previous_blank:
            continue
        cleaned.append(line)
        previous_blank = blank
    while cleaned and not cleaned[0].strip():
        cleaned.pop(0)
    while cleaned and not cleaned[-1].strip():
        cleaned.pop()
    return cleaned


def excerpt_output(result: StepResult, max_lines: int = 120) -> str:
    lines = clean_lines(result.output)
    if result.step.kind == "test":
        filtered = [ln for ln in lines if not any(p.search(ln) for p in TEST_SUCCESS_PATTERNS)]
        if filtered:
            lines = [ln for ln in filtered if ln.strip()]
    if not lines:
        return "(no command output captured)"
    if len(lines) <= max_lines:
        return "\n".join(lines)
    interesting = [i for i, ln in enumerate(lines) if any(p.search(ln) for p in IMPORTANT_PATTERNS)]
    if interesting:
        selected: set[int] = set()
        for idx in interesting:
            selected.update(range(max(0, idx - 2), min(len(lines), idx + 3)))
        focused = [lines[i] for i in sorted(selected)]
        if len(focused) <= max_lines:
            return "\n".join(focused)
    return "\n".join(lines[:40] + ["", "... output truncated ...", ""] + lines[-70:])


def run_command(spec: CommandSpec, *, verbose: bool, log_file) -> tuple[int, str]:
    env = os.environ.copy()
    env.update({"NO_COLOR": "1"})
    env.update(dict(spec.env))
    log_file.write(f"$ {display_command(spec.argv)}\n")
    log_file.flush()
    if verbose:
        process = subprocess.Popen(
            spec.argv, cwd=spec.cwd, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace",
        )
        assert process.stdout is not None
        chunks: list[str] = []
        for line in process.stdout:
            chunks.append(line)
            log_file.write(line)
            sys.stdout.write(line)
        return process.wait(), "".join(chunks)
    completed = subprocess.run(
        spec.argv, cwd=spec.cwd, env=env,
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
    )
    output = (completed.stdout or "") + (completed.stderr or "")
    if output:
        log_file.write(output)
    log_file.write("\n")
    log_file.flush()
    return completed.returncode, output


def run_step(step: Step, *, index: int, total: int, verbose: bool, log_dir: Path) -> StepResult:
    log_path = log_dir / f"{index:02d}-{step.key}.log"
    start = time.monotonic()
    combined_output: list[str] = []
    last_command = ""
    ok = True
    if verbose:
        print(f"[{index}/{total}] {step.label}")
    with log_path.open("w", encoding="utf-8") as log_file:
        log_file.write(f"# Gate step: {step.label}\n# Started: {time.strftime('%Y-%m-%d %H:%M:%S')}\n\n")
        for spec in step.commands(verbose):
            last_command = display_command(spec.argv)
            returncode, output = run_command(spec, verbose=verbose, log_file=log_file)
            combined_output.append(output)
            if returncode != 0:
                ok = False
                break
    return StepResult(
        step=step, index=index, total=total,
        duration_s=time.monotonic() - start, ok=ok,
        log_path=log_path, output="".join(combined_output), command=last_command,
    )


def print_success_line(result: StepResult) -> None:
    print(f"[{result.index}/{result.total}] ok   {result.step.label} ({format_duration(result.duration_s)})")


def print_failure(result: StepResult, *, verbose: bool) -> None:
    print(f"[{result.index}/{result.total}] fail {result.step.label} ({format_duration(result.duration_s)})")
    relative_log = result.log_path.relative_to(ROOT)
    if verbose:
        print(f"Raw log: {relative_log}")
        return
    print("")
    print(excerpt_output(result))
    print("")
    print(f"Raw log: {relative_log}")


def run_capture(argv: Iterable[str]) -> subprocess.CompletedProcess[str] | None:
    try:
        return subprocess.run(tuple(argv), cwd=ROOT, capture_output=True, text=True,
                              encoding="utf-8", errors="replace", check=False)
    except OSError:
        return None


def git_has_head() -> bool:
    completed = run_capture(("git", "rev-parse", "--verify", "HEAD"))
    return completed is not None and completed.returncode == 0


def git_output_lines(argv: Iterable[str]) -> tuple[str, ...]:
    completed = run_capture(argv)
    if completed is None or completed.returncode != 0:
        return ()
    return tuple(normalize_repo_path(ln) for ln in completed.stdout.splitlines() if normalize_repo_path(ln))


def staged_changed_files() -> tuple[str, ...]:
    return normalize_changed_files(git_output_lines(("git", "diff", "--cached", "--name-only", "--")))


def worktree_changed_files() -> tuple[str, ...]:
    if git_has_head():
        tracked = git_output_lines(("git", "diff", "--name-only", "HEAD", "--"))
    else:
        tracked = git_output_lines(("git", "diff", "--cached", "--name-only", "--"))
    untracked = git_output_lines(("git", "ls-files", "--others", "--exclude-standard"))
    return normalize_changed_files((*tracked, *untracked))


def detect_changed_files(*, scope: str, explicit_files: Iterable[str]) -> tuple[str, tuple[str, ...]]:
    explicit = normalize_changed_files(explicit_files)
    if explicit:
        return "explicit", explicit
    if scope == "all":
        return "all", ()
    if scope == "staged":
        return "staged", staged_changed_files()
    if scope == "worktree":
        return "worktree", worktree_changed_files()
    worktree = worktree_changed_files()
    if worktree:
        return "worktree", worktree
    staged = staged_changed_files()
    if staged:
        return "staged", staged
    return "all", ()


def resolve_gate_selection(
    *, fast: bool, scope: str, changed_files: Iterable[str]
) -> tuple[str, tuple[str, ...], GateSelection]:
    detected_scope, detected_files = detect_changed_files(scope=scope, explicit_files=changed_files)
    if detected_scope == "all":
        return detected_scope, detected_files, GateSelection(step_keys=baseline_step_keys(fast=fast))
    return detected_scope, detected_files, classify_changed_files(detected_files, fast=fast)


def print_gate_scope_summary(
    *, scope: str, changed_files: tuple[str, ...], selection: GateSelection, fast: bool
) -> None:
    if scope == "all":
        print(f"Gate scope: all files -> {', '.join(selection.step_keys)}")
    elif not changed_files:
        print(f"Gate scope: {scope} -> no changed files detected")
    elif selection.docs_only:
        print(f"Gate scope: {scope} ({len(changed_files)} files) -> docs-only, skipping all steps")
    elif selection.unmatched_files:
        mode = "fast" if fast else "full"
        print(f"Gate scope: {scope} ({len(changed_files)} files) -> unmatched paths, using {mode} baseline")
    else:
        print(f"Gate scope: {scope} ({len(changed_files)} files) -> {', '.join(selection.step_keys)}")


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Run the local gate.")
    parser.add_argument("--fast", action="store_true", help="Run fast profile (fmt + lint + unit).")
    parser.add_argument(
        "--scope", choices=("auto", "staged", "worktree", "all"),
        default=os.environ.get("GATE_SCOPE", "auto").lower(),
        help="Which diff to classify. auto: worktree if dirty, else staged, else all.",
    )
    parser.add_argument("--changed-file", action="append", default=[],
                        help="Treat this path as changed (bypasses git diff detection).")
    parser.add_argument("--explain", action="store_true",
                        help="Print file→rule classification before running steps.")
    parser.add_argument(
        "--verbose", action="store_true",
        default=os.environ.get("GATE_VERBOSE", "").lower() in {"1", "true", "yes", "on"},
        help="Stream raw subcommand output instead of compact summaries.",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    scope, changed_files, selection = resolve_gate_selection(
        fast=args.fast, scope=args.scope, changed_files=args.changed_file,
    )
    gate_name = "fast gate" if args.fast else "full gate"
    print_gate_scope_summary(scope=scope, changed_files=changed_files, selection=selection, fast=args.fast)

    if args.explain:
        for fc in selection.file_classifications:
            label = ", ".join(fc.matched_rules) if fc.matched_rules else "unmatched -> baseline"
            print(f"  {fc.path}: {label}")

    steps = build_steps(selection.step_keys)
    if not steps:
        print(f"{gate_name.capitalize()} passed in 0.0s")
        return 0

    timestamp = time.strftime("%Y%m%d-%H%M%S")
    log_dir = LOG_ROOT / f"{timestamp}-{'fast' if args.fast else 'full'}"
    log_dir.mkdir(parents=True, exist_ok=True)

    print(f"Running {gate_name} ({len(steps)} steps)")
    overall_start = time.monotonic()

    for index, step in enumerate(steps, start=1):
        result = run_step(step, index=index, total=len(steps), verbose=args.verbose, log_dir=log_dir)
        if result.ok:
            print_success_line(result)
            continue
        print_failure(result, verbose=args.verbose)
        print(f"{gate_name.capitalize()} failed in {format_duration(time.monotonic() - overall_start)}")
        return 1

    print(f"{gate_name.capitalize()} passed in {format_duration(time.monotonic() - overall_start)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
