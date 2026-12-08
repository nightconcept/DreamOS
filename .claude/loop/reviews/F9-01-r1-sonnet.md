verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-01  round: 1  subject: item/F9-01@d9e1820

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | Syscall dispatch with a capability check on every call | `dream-kernel/src/session.rs` `Line::dispatch`; all 25 `Host` methods call it (counted against `Syscall::ALL`, 25 schemas) | none can observe a denial: every session holds `Caps::SESSION` | Wired, UNPROVEN (finding 1) |
| 1b | Process and session table | `dream-kernel/src/proc.rs`, `Kernel` in `session.rs`; `dream` keeps only `pub use` | whole e2e suite | Proven |
| 1c | Filesystem rules (paths, limits, F2-04) over storage host calls | `fs.rs`, `path.rs`, `host.rs` `Store` | mutation runs below went red | Proven |
| 1d | Work and time budgets | `budget.rs`, re-exported in drsh | e2e (app_hardening, shell_hardening) green | Proven |
| 1e | Audit records | `audit.rs` `record` is called in `session.rs:425`; `Denials`/`Kernel::denials` have no caller | store/journal e2e green | Records proven; denial log unreachable |
| 2 | `Host` trait = versioned ABI; drsh reaches system only through it; kernel implements it; kernel reaches supervisor via host calls | `abi.rs` `Host`; drsh `Host` is a blanket alias of `dream_kernel::Host`; `host.rs` `Store/Clock/Terminal/HostCalls`. `grep` of `crates/dream/src` shows store, clock and session table reached only via `dream_kernel` | suite green | Proven |
| 3 | MAJOR.MINOR versions on ABI and host calls; kernel declares range; schema per syscall per version | `version.rs`, `abi::SUPPORTED/schemas`, `host::SUPPORTED`, check in `Kernel::boot` (session.rs:207-210); const-assert that every syscall has a schema | no test refuses a bad version | Present, UNTESTED (finding 1) |
| 4 | Builds for wasm32, no host I/O | `just wasm-check` in the worktree: `Finished`, rc 0; grep of kernel for std fs/net/process/time/thread/env: only `std::time::Duration` | run | Proven |
| 5 | Every e2e test passes, no behavior change | `just check test`: all cargo test results ok, Playwright 70 passed; `just lint`: crate/comment/wait checks ok | run | Proven. Only test edit is `lint_gates.rs` (+2 lines copying the new crate into the gate's workspace fixture); no assertion weakened; ROADMAP/PRD untouched. Old behaviour of `running_apps` (0), `monotonic_ms` (uptime) matches dev. |

## Findings
- [ ] P1 `crates/dream-kernel/src/session.rs:494` (`Line::dispatch`) and `session.rs:207-210` (version refusal): the capability check and the version/host-call range refusal are the new contract, yet no test can turn red if they are broken. The kernel has no `#[test]`, and e2e sessions always hold `Caps::SESSION`. Ran: `repro.sh` mutation `denied_never` (`if self.caps.has(cap)` -> `if true`, `cargo build -p dream` first, then `cargo test -p dream-e2e --test files`) → `test result: ok. 29 passed` (want: a red test). Fix: add a kernel-level test (a `#[cfg(test)]` module in `dream-kernel`, or a seam to open a session with `Caps::NONE`) that every `Syscall` is denied with `Caps::NONE` and logged in `Kernel::denials()`, and that `Kernel::boot` refuses a `Shell::ABI` or host-call version outside `SUPPORTED`. This also gives `Denials`/`denials()`/`schemas()` a caller.

## Mutation evidence (scratch copy of the branch under target/review/F9-01-r1-sonnet/copy, dream rebuilt each time)
- `MAX_FILE` 1 MiB -> 8 MiB in kernel fs.rs: `files_and_the_filesystem_have_size_limits ... FAILED`
- host-path rejection removed in kernel path.rs: `paths_stay_inside_dreams_own_filesystem ... FAILED`
- F2-04 stale check disabled (`if false && stale`) in kernel fs.rs: 3 FAILED (`a_waiting_line_with_many_paths_fails_on_any_other_commit`, `a_line_that_changes_many_paths_conflicts_only_with_lines_in_its_folder`, `racing_copies_moves_and_removes_of_two_sessions_never_tear`)
- capability check always true: suite green (finding 1)
So the moved filesystem rules are covered by the existing suite; only the new ABI machinery is not.

## UX notes
No visible output change intended; Playwright 70 passed. No screenshots reviewed.

## Suite output
`just check test` in the worktree (log: target/review/F9-01-r1-sonnet/suite.log): all cargo test binaries "ok", no failures; "70 passed (31.0s)" Playwright. `apps::the_apps_of_one_line_share_a_time_limit` did not flake. `just wasm-check` and `just lint` ok.

## P2 for the hardening backlog
- `fs_end`, `running_apps` and `session_id` ignore the dispatch result (`let _ =`), so a denied call still acts for `fs_end`. Harmless while all sessions hold every capability; decide the denial semantics before a real restricted session exists.

## Earlier rounds
Round 1.
