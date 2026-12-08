verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-01  round: 1  subject: item/F9-01@d9e1820

Seat: FABLE. Lens: adversarial. Evidence folder: `target/review/F9-01-r1-fable/`
(`repro.sh` reruns each finding; `src/` is a detached clone of the branch at
d9e1820, so my mutations never touched the shared worktree).

The move itself holds up. I found no behavior change in the product: the
diff of the moved code is the same rules with checked arithmetic, 15 of 31
mutations turn a test red (the 16 others are listed below: 5 in the new
checks, 10 old gaps in the suite, 1 not run alone), and a harness that calls the
kernel directly with hostile paths, a hostile store, odd call orders and
20,000 random updates found no panic and no difference between memory and
the store. The two blocking findings are in the code this item adds: the
version check and the capability check.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | syscall dispatch, capability check on every call | `crates/dream-kernel/src/session.rs:494` `dispatch`; all 25 `Host` methods call it with their own `Syscall` (read each one) | `capnone.sh`: sessions get `Caps::NONE`, then `ls`, `save`, `mkdir`, `touch`, `cat`, `cd`, `rm` all fail with `drsh::shell::denied`, `ps` is empty, `date now` is 1970 | Wired. No test covers it (finding 2) |
| 1b | process and session table | `proc.rs` | mutations `sessfull`, `usekey`, `killedby` each turn tests red (`a_65th_session_is_refused…`, `a_key_that_an_open_tab_uses…`, `kill_ends_another_session…`) | proven |
| 1c | filesystem rules over a storage host interface | `fs.rs`, `path.rs`, `boot.rs`, `host.rs` `Store` | mutations `protected`, `tmp`, `maxused`, `waitdata`, `drive`, `appsnap` red (`usedall` ran only together with `maxused`); harness fuzz: memory equals the store after a reboot | proven |
| 1d | work and time budgets | `budget.rs` | mutations `vars`, `mono` red | proven (`callleft` survives, P2) |
| 1e | audit records | `audit.rs` | mutation `rpcaudit` red (`agent_calls_are_journaled_and_persist_across_a_crash`) | proven for inputs; the denial records have no reader (P2) |
| 2 | `Host` is the syscall ABI; drsh reaches the system only through it; the kernel reaches the supervisor only through host calls | `abi.rs` `Host`, `drsh/src/lib.rs:60`, `host.rs` `HostCalls`, `Terminal` | `grep -rn 'store::' crates/dream/src` outside `store/`: only `session.rs:134` (`store::open`, handed to `Kernel::boot`). `grep 'Instant\|SystemTime\|std::fs\|std::env\|std::net' crates/dream-kernel/src`: nothing | proven |
| 3 | both interfaces carry `MAJOR.MINOR`; the kernel declares its range; a schema per syscall per version | `version.rs`, `abi.rs:14-17`, `host.rs:35-38`, `abi.rs` `V1_0` with a compile-time completeness check | harness `versions` section | Present, but the host-call check is inverted (finding 1) and nothing tests either check (finding 2) |
| 4 | builds for wasm32, no host I/O | `justfile` `wasm-check` | `just wasm-check` in the clone: `Finished` | proven |
| 5 | every e2e test passes, no behavior change | | `just test-full`: Rust 434 passed, 1 failed (the known flaky test, see P2); Playwright 70 passed | proven, with the flaky caveat |

## Findings

- [ ] P1 `crates/dream-kernel/src/session.rs:207` (with `version.rs:54`): the host-call version check runs the wrong way. `HostCalls.version` is the version the supervisor **implements**, and the kernel is the caller. The code treats it as a version that is **needed** and asks whether the kernel "serves" it. So a supervisor that implements host calls 1.1 (a minor version only adds, decision 0011 points 1 and 7, and `version.rs` says "a side that serves 1.3 also serves a caller that needs 1.0") cannot boot a kernel built for 1.0, and the message describes the wrong side. By the same logic a kernel that needs host calls 1.3 would accept a supervisor that only implements 1.0. Ran: `cd target/review/F9-01-r1-fable/harness && cargo run --offline -q` (under the lock; `repro.sh versions`) →
  ```
  supervisor implements host calls 1.0: boots
  supervisor implements host calls 1.1: Version("host calls 1.1 is needed, but this kernel serves 1.0 to 1.0")
  supervisor implements host calls 1.7: Version("host calls 1.7 is needed, but this kernel serves 1.0 to 1.0")
  ```
  (want: 1.1 and 1.7 boot; 0.9 and 2.0 are refused with a sentence like "this kernel needs host calls 1.0, but the supervisor implements 2.0"). Fix: for host calls the kernel states the version it needs and the supervisor states the range it serves; boot checks `supervisor_serves.serves(kernel_needs)` (or, with one number from the supervisor, same major and `implemented.minor >= needed.minor`), with its own message. Keep `Supported::refusal` for the syscall ABI, where the kernel is the serving side.

- [ ] P1 `crates/dream-kernel/src/session.rs:494,207,210`: no test covers the capability check or either version check, so the contract's "capability check on every call" and "the kernel declares the range it supports" can be deleted with a green suite. Ran: `python3 target/review/F9-01-r1-fable/mutate.py inert nocaps hostver abiver kparts validkey` (under the lock; `repro.sh untested`). It makes `dispatch` allow every call, turns both version refusals off, drops the kernel's second path check in `path::parts`, and loosens `valid_key`, all at once (`mut-inert.diff`) →
  ```
  [inert] nocaps hostver abiver kparts validkey: 1 failed, 434 passed, exit 101
     FAILED the_apps_of_one_line_share_a_time_limit
  ```
  The one failure is the known flaky test (it fails the same way on dev, see P2). Want: at least one red test for each. The cause is that the deny path cannot be reached at all: `Session::open` hardcodes `caps: Caps::SESSION` (`session.rs:362`), and the versions are constants on both sides. Fix: let the supervisor pass the capabilities to `Session::open`, and add a debug-build knob next to `DREAM_FAULT` (for example `DREAM_FAULT=caps:<names>` and `host-calls:<M.m>`) so e2e tests can assert that each syscall group is denied with `drsh::shell::denied`, that a denial is recorded, and that a boot with a wrong version is refused with both versions named. The kernel's own path check (`kparts`) needs a test that does not go through drsh's `resolve`, since drsh normalizes first.

## P2 for the hardening backlog

- `crates/dream-kernel/src/session.rs:766` and `crates/drsh/src/commands.rs:192`: on the deny path, a line that only waits fails with a false reason. `fs_resume` asks for `fs.write` before it looks whether anything is parked, and drsh's `resume_error` words every other error as a conflict. Ran `capnone.sh` (sessions with `Caps::NONE`; transcript in `capnone-transcript.txt`):
  ```
  ❯ sleep 100ms
  Error: drsh::shell::files_changed
    × files changed by another session while this line waited; nothing was saved — run it again
  ```
  Not reachable today (every session holds every capability), so it does not block. It will be wrong the day a process gets fewer capabilities. Fix: check the capability only when there is a parked line to commit, and give `FsError::Denied` its own wording in `resume_error`. `fs_resume(false)` ("dropping cannot fail") should drop the parked line without a capability.
- `session.rs:301`: `Kernel::denials()` has no caller. The denial records are written and never read, shown or stored.
- `session.rs:495`: `dispatch` allows a call that has no schema (`else { return Ok(()) }`). The compile-time check keeps `V1_0` complete, but a second version table could miss a call and fail open. Deny instead.
- `session.rs:210`: the shell's ABI is checked once at boot. `Session::update::<S>` then runs any shell. Harness: `booted for ABI 1.0, then a session runs a shell that needs ABI 9.9: Ok([Output("\"stat\\t/home\" -> Ok(Dir)\n")])`. Record the ABI on the process when apps and `shell.wasm` declare theirs (later F9 items).
- Moved rules that no test covers. Ran `mutate.py rest callleft sysro appname64 idle entries uptime noprune logmore mono maxused pathlen depth` → `6 failed, 429 passed`; all six failures come from `maxused` and `mono`. The other ten change nothing a test sees: `budget::call_left` (the load time taken off a call's time), the 64-byte limit in `is_app_name`, `ProcTable::touch` (idle time), `MAX_ENTRIES`, the `uptime_ms` value, the periodic prune, `recent.more` (more than `MAX_LOG` changed paths), and the kernel-side `/sys` read-only, path-length and depth checks (drsh refuses these first). I compared each of these with dev by reading the diff: the rule is unchanged, so this is an old gap in the suite, not a regression.
- `tests/e2e/tests/apps.rs:553` `the_apps_of_one_line_share_a_time_limit` (backlog ci-2026-12-06-02) failed in my first `just test` and in two mutation runs. `flaky.sh`: on the branch it passes alone 3 of 3 and fails 1 of 2 with its whole binary; on dev (2913d1a) it passes alone and also fails 1 of 2 with its whole binary. Same rate on dev, so the branch is not the cause, although the branch does move the budget code the test covers. It fails on Linux under parallel load, not only on Windows: the backlog row should say so.
- A store that a host process edited (`harness.out`, "a store that a host process edited"): a stored `/sys` folder loads, and the kernel's `fs_list("/")` then gives `sys`; a stored 3 MiB file loads past the 1 MiB limit. Both are as on dev (the load code moved unchanged). No panic in any of the twelve cases.

## Checked and found sound

- Hostile paths straight to the syscalls (no drsh in between): `""`, `home`, `/home/../apps/x`, `//`, `/home//x`, `/home/`, `a\b`, a control character, `C:/x`, `file:///x`, a 256-byte name, 70 levels, 4,200 bytes, and moves of `/`, `/home`, `/apps`: each gives an `FsError`, none reaches the tree, the store holds only the layout afterwards.
- Odd call orders from a hostile shell: `fs_resume(true)` with nothing parked, two parks, a write with no `fs_end`, a parked line whose path another session changed (`Err(Changed)`), a second line while one is parked. No panic, the store's commit sequence has no gap.
- 20,000 random updates from two sessions: `panics: 0, store errors: 0, memory == store after a reboot (outside /tmp): true`.
- Locks: the new process table, denial list and app snapshot locks are each held for one statement and never across the machine or store lock. `kill` calls `Terminal::hang_up` under the process table's lock; the supervisor's implementation is `Notify::notify_one`, which does not block.
- Terminal size: the size is now shared (`PageTerminal`), but a resize is still applied only between updates (`next` needs `&mut DreamHost`, which the update's thread owns), so a line cannot see the size change halfway.
- Test tampering: the only test change is two lines in `lint_gates.rs` that add the new crate to the workspace copy. No edit to ROADMAP or PRD. The stub grep finds nothing.
- Comment pass: the new doc comments match the code, except the refusal sentence in finding 1.

## UX notes

A refactor with no visible change. No screenshot needed; the 70 Playwright tests pass. The new `drsh::shell::denied` error (seen only in `capnone.sh`) reads clearly: "cannot reach `/home`: this process does not hold the `fs.read` capability".

## Suite output

- `just check test wasm-check` in the clone: `check` clean; `test` stopped at the `apps` binary: `test result: FAILED. 23 passed; 1 failed` (`the_apps_of_one_line_share_a_time_limit`, the known flaky test).
- `just test-full` (no early stop): Rust `434 passed, 1 failed` (the same test), Playwright `70 passed (31.7s)`.
- `just wasm-check`: `Finished dev profile`.
- Logs: `suite.log`, `suite-full.log`, `flaky.out`.

## Earlier rounds

None: this is round 1.
