verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-03  round: 1  subject: item/F9-03@1c6937b

Seat: SONNET, lens: the contract. Scratch and repro: `target/review/F9-03-r1-sonnet/` (`repro.sh`, `builtins.txt`). Evidence run: `.claude/worktrees/F9-03/target/verify/F9-03-r1-sonnet/`.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `sys` API (fs, procs, term, app.run, clock), capability check, clear error, limited, audited | `drsh-quickjs/src/glue.js`, `dream-kernel/src/session/apps.rs`, `sys.rs` | e2e `an_app_lists_and_writes_files_through_sys`, `an_app_is_denied_a_capability...` pass; my own runs: denied, parent/child cap intersection (child `kidfs` run by `parent` with only `app` gets `drsh::sys::denied`), no `setTimeout`, async `run` rejected (`bad_value`), audit rows for ok and denied | proven |
| 2 | `docs/repo/syscalls.md` with examples and codes; `/sys/apps.d.ts` types | `docs/repo/syscalls.md`, `crates/drsh/src/apps.d.ts` (Sys, SysError, SysErrorCode, Cap) | read both; code table matches `Code` names | proven |
| 3 | ABI declared; mismatch fails at load naming both versions | `abi.rs`, `app.rs` | e2e `an_app_that_needs_another_abi_fails_at_load_naming_both_versions` pass | proven |
| 4 | drsh, builtins and source readable read-only: `help --source <cmd>` and read-only tree | `crates/drsh/src/source.rs`, `sysfs.rs`, `build.rs` | `/sys/src` read-only proven via shell, sys (7 write paths incl. `..`), RPC `fs.write`/`fs.remove` (all `read_only`). **`help --source` fails for 7 of 60 builtins** | NOT proven (F1) |
| 5a | app lists and writes files | | e2e pass | proven |
| 5b | denied capability | | e2e pass | proven |
| 5c | replacement shell | | e2e `a_small_replacement_shell...` pass | proven |
| 5d | `help --source ls` | | e2e pass (ls, where, pwd, str upcase only) | proven for those 4 |
| 5e | hostile syscall use | | `bad_paths...`, `a_syscall_after_the_apps_call_ended...` pass; `syscall_limits_stop_an_abusive_app_with_one_error` is load-sensitive (F2) | partly |

## Findings
- [ ] P1 `crates/drsh/src/source.rs` (`of_builtin`, `method_with_its_doc_in`): `help --source` fails with an internal error for `each`, `select`, `reject`, `first`, `last`, `insert`, `update` (7 of 60 builtins; the ones whose method signature spans several lines). Ran: `just verify run 'help --source each' 'help --source select' 'help --source first'` → `Error: drsh::shell::internal  × the source of the builtin `each` is not in /sys/src` (want: the file:line and the code, as for `ls`). A loop over all 60 names in `builtins.txt` found exactly these 7. The e2e test only checks ls, where, pwd, str upcase, so the bullet "the builtins and their source can be read" is unproven for them. Fix: find multi-line `fn name(` signatures; add an e2e test that runs `help --source` for every name in `BUILTINS` (system.rs) and asserts a `/sys/src/drsh/src/...:N` first line.
- [ ] P1 `tests/e2e/tests/syscalls.rs` `syscall_limits_stop_an_abusive_app_with_one_error`: the 10,000-call case races the 2 s app time limit. Ran: `mise exec -- cargo test -p dream-e2e --test syscalls` with machine load 16-36 (other seats running) → 3 of 5 runs failed: `the error of "chatty": Error: drsh::app::time_limit  × the app `chatty` was stopped: it ran past its time limit of 2 s` (want: `drsh::sys::limit ... more than 10000 syscalls`). It passes when load is lower. A real slow machine or CI runner gets `time_limit` and never reaches the call limit, so the limit is not reliably the one that fires. Not in the flaky backlog. Fix: make the test deterministic (a lower limit via env/Env for tests, or count calls against the limit before the time check), or move the call limit below what 2 s can reach.
- Not blocking, reproduced: `a_syscall_after_the_apps_call_ended_is_refused_and_audited` failed once under the same load (`the late write's audit record: not within 60s`), passed twice otherwise. Same class as F2; note for the flaky backlog.

## P2 for the hardening backlog
- Audit flood evicts evidence: the log keeps 1000 records and any app with `clock` can make 9,000 cheap calls per run. Ran: `just verify run deny flood 'open /sys/audit | where result == denied | length'` → `0` (want: 1; the denied call of `deny` was erased). `docs/repo/syscalls.md` says "last 1000", so it is as documented, but the audit is not tamper-resistant by design (a persistent or per-app-capped log would be).
- Interactive app holds the filesystem while it waits in `term.read` after a write (backlog f9-03-r1-01). Confirmed worse than "used files": a read-only `fs.list` does not block other sessions, but after `fs.write` another session's `ls` blocked until the app ended (12 s timeout of my probe, app waited 25 s); `echo` and `ps` do not block. The wait is not app time, so there is no bound except Ctrl-C. Update the backlog row to say "after a write".
- Denied-by-intersection message is misleading: `parent` (caps `app`) runs `kidfs` (declares fs.write); the error says "the app `parent` failed: `fs.write` needs the `fs.write` capability, which the app does not declare" though the child declares it and the parent does not hold it.
- Children get fresh 10,000-call and 1 MiB counters per process, so a parent can multiply them by running children; bounded only by the time limit (10 s per line).

## Checked and held
- Audit app name cannot be forged (`name` must equal the folder: `drsh::app::bad_definition`). Control characters and escape sequences in audited subjects are replaced by `?`.
- `/sys/src` writes refused through the shell, `sys.fs` (write, remove, mkdir, move, copy, `/sys/src/../sys/src/...`, `~/../sys/...`) and RPC.
- Child apps get declared caps intersected with the parent's; no host or symlink paths exist; `..` stops at `/`.
- Calls with no running call (main.ts load) fail `ended`; no timers; async `run` is rejected.

## UX notes
Errors are one line plus a source span; messages are clear. No screenshots needed (terminal output only).

## Suite output
Full `just check test` not run: the loop lock was held by another suite for over 30 minutes. Ran `cargo test -p dream-e2e --test syscalls` against the branch binary (built from 1c6937b): 9 tests; best runs 8 passed 1 failed (F2), one run 7 passed 2 failed (both load flakes), one run of the two timing tests passed 2/2.

## Earlier rounds
Round 1.
