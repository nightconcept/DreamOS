verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-04  round: 1  subject: item/F9-04@7f5788a

Seat: OPUS (lens: correctness and the threat model). Evidence folder:
`target/review/F9-04-r1-opus/` (every script, its `.out`, `suite.log`,
`kernel-release.log`; `repro.sh` reruns each finding).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `kernel.stage` on RPC and MCP, admin capability separate from the token, every attempt audited | `rpc.rs` `admit`/`kernel_op`/`Rpc::kernel`, `mcp.rs` TOOLS, `swap.rs` `Manager::stage`/`audit` | `staging_needs_the_administrator_capability_not_only_the_agent_token`, `the_mcp_tool_stages_a_kernel_with_the_administrator_capability`; `r_audit_erase.py` | Gate works: no `Dream-Admin` gives -32004, `dream mcp` and chat never send the key, an agent session's `kernel rollback` is refused. **Audit is not durable**, see P1-1 |
| 2 | `just kernel-release` builds, runs the full suite, writes a receipt bound to the hash; no matching receipt means refused | `scripts/kernel_release.py`, `check_receipt` | I ran `just kernel-release` (log): `suite: pass (497 passed, 0 failed); golden: {'1.0': 'pass', '1.1': 'pass'}`, exit 0. The receipt sha256 `60fd095e…` equals `sha256sum target/kernel/kernel.wasm`. `r_release_stage.py`: that kernel and receipt stage and activate. The receipt tests (none, wrong sha, failing suite, missing golden) pass | Proven |
| 3a | ABI of installed apps and `shell.wasm`; host-call version | `stage_kernel` | `a_kernel_that_does_not_serve_the_shells_abi_is_refused`; `r_override.py`, `r_hostcalls.py` (my runs) | Works, but neither the app-ABI/override path nor the host-call check has an e2e test, see P1-3 |
| 3b | golden tests per served version in the receipt | `swap::covered` loop | `a_kernel_without_a_matching_receipt…` (`no passing ABI golden tests for 1.1`) | Proven |
| 3c | shadow replay gives the same results with no real effects | `Manager::replay`, `MemStore`, `HostSide::shadow` | `a_kernel_whose_shadow_replay_differs…`; `r_replay_nondet.py` (8 common lines, no false refusal); `r_replay_poststate.py` | No real effects: every host call goes to MemStore, StillClock or NoTerminals, the probe is skipped, there is no supervisor and no console. **Same results is not checked for write lines**, see P1-2 |
| 3d | override names the apps that stop working, audited | `stage_kernel` `stopping` | `r_override.py`: refused without it, refused with a partial list, `activated` with `future,major`; log `activated, with an override for the apps that stop working: future, major` | Works, **no test** (P1-3) |
| 4 | activation at an event boundary, migrate, atomic swap, old kernel fenced, sessions, state and queued input survive | `Shared::reserve/swap/at_boundary/hand_over/migrate` | `a_good_kernel_swaps_live…`, `input_typed_while_a_kernel_swaps_is_queued…` | Proven. The bad-migrate fallback is untested (note) |
| 5 | watch window and automatic rollback; `kernel status`/`kernel rollback` as builtins and port ops | `watch_window`, `take_over` rollback, `Supervisor for Manager` | `a_kernel_that_traps_in_its_watch_window…`, `…fails_its_health_check…`, `kernel_rollback_goes_back…`; `r_hang.py`: an out-of-fuel hang in the window gives `supervisor rollback rolled back … it stopped in its watch window` | Proven |
| 6 | the shell swaps through the same path, only with a release signature | `stage_shell`, `signed_for_a_release`, boot `stored_shell` (also checks `good/`) | `a_signed_shell_swaps_live…`, `an_unsigned_shell_is_refused…`, `a_signed_shell_signed_by_the_release_script…`; `r_release_stage.py` (unsigned release shell refused) | Proven. The test key is trusted only under `cfg!(debug_assertions)`, the `DREAM_RELEASE_PUBLIC_KEY` option is read at compile time, there is no release-profile override, and Docker builds `--release`, so a release build cannot trust it. I checked this by reading the code; I did not build a release binary |
| 7 | the e2e tests the contract lists | `tests/e2e/tests/swap.rs`, `abi.rs` | all 14 swap tests and 3 abi tests pass in my suite run | Present |

## Findings

- [ ] P1 `crates/dream/src/swap.rs:451` (`audit`) + `store/sqlite.rs:618` + `store/sqlite.rs:491` (prune): a caller with **only the agent token** can make an administrator's audited stage disappear. The audit rows are `inputs` of kind `kernel`, so the normal input retention (10,000) prunes them. Each refused agent call adds a row, and `kernel status` shows only the newest 20. Ran: `mise exec -- python3 target/review/F9-04-r1-opus/r_audit_erase.py` →
  ```
  log after the admin stage: [('admin', 'stage', 'activated')]
  after 20 agent calls, admin events in kernel status: 0 of 20
  admin audit rows in the db before a restart: 1
  admin audit rows in the db after a restart (boot prunes): 0
  kernel.source after restart: stored
  ```
  The staged kernel is now stored and running, and nothing records who staged it. The contract wants "every attempt is audited" (PRD S-05), and the less trusted party is the one that erases the record. Fix: keep swap audits outside input retention (their own table, or exclude `kind = 'kernel'` from the prune), and stop refused agent attempts from evicting admin records (cap or coalesce agent refusals). Add a test that stages as admin, sends many refused agent stages, restarts, and still finds the admin event.

- [ ] P1 `crates/dream/src/swap.rs:1015` (`replay`) / `:604` (`snapshot`): the shadow replay runs the recent lines on the **current** files, the state after those lines ran. A non-forced write replays as "already exists" on both kernels. So a candidate that changes the very rule a recent line hit passes as "same results", which bullet 3c forbids. Ran: `mise exec -- python3 target/review/F9-04-r1-opus/r_replay_poststate.py` →
  ```
  --- recent line: save big.txt (2000 bytes)
  on the running kernel: ''
  stage the 1 KiB-limit kernel: OK: activated the kernel f917ef33175c; …
  the same line on the kernel that now runs: ERR: the file is too big (the limit is 1024 bytes for one file)
  --- recent line: save --force big.txt (2000 bytes)
  stage the 1 KiB-limit kernel: ERROR -32005: its shadow replay of recent lines differs …
  ```
  (want: both cases refused, since the candidate gives a different result for that journal entry.) `kernel_rollback_goes_back_to_the_last_known_good_kernel` passes only because of this: its recent `save big.txt` replays as "exists". Fix: start the replay from the state before the window. One way is to give the shadow store the snapshot minus the window's commits (the journal has the commit paths; keep the pre-images, or replay from an older checkpoint). If that is out of scope, say exactly what the replay compares, in the docs and the threat model, and send it to Danny. As written, `architecture.md` ("each line's output and the final files must be the same") claims more than the code checks.

- [ ] P1 `tests/e2e/tests/swap.rs`: there is no e2e test for the **administrator override** (bullet 3: "must name the apps that would stop working, and it is audited"), and none for the **host-call version check** (receipt mismatch or module mismatch). Ran: `grep -rn "override\|host_calls\|host calls" tests/e2e/tests/` → no output. Both paths work when I drive them: `r_override.py` (refusal lists `` `future` (needs 1.2), `major` (needs 2.0) ``, a partial list is refused, the full list gives `activated, with an override …`) and `r_hostcalls.py` (`its test receipt is for host calls 2.0, and it needs 1.0`). The implementer flagged both gaps. Fix: add these tests (apps written with `abi: "1.2"`/`"2.0"` reach the path with the built kernel, as my script does), plus a receipt host-call mismatch test.

## P2 for the hardening backlog
- `check_receipt`: a receipt without `host_calls` is accepted, and the check is skipped (`r_hostcalls.py`: `receipt with no host_calls: OK: activated`). Require the field.
- `stage_kernel` refuses because of apps that already do not run on the *current* kernel (an app of ABI 2.0 counts as one that "would stop working"). Say "do not run on this kernel", or skip apps the running kernel does not serve either.
- `stage_kernel:680`: if the health check fails and `roll_back_kernel_now` returns `None` (no event boundary within 10 s), the reply still says "so Dream rolled back", and no watcher is started, so the unhealthy kernel stays. I could not win this race in a run (`r_health_no_rollback.mjs` rolled back correctly), so it is a note. Check the result of `roll_back_kernel_now`.
- `watch_window`: one refused automatic rollback (a line ran past `BOUNDARY_WAIT`) ends the watcher for good; retry until the window ends.
- `roll_back_kernel_after_the_line`: if the thread spawn fails after `reserve()`, `swapping` stays true, and every session's next line waits forever. Release the reservation on that error.
- `keep()` (stage) and `keep_rollback()` (an automatic rollback from `take_over`, which does not hold `busy`) can run at the same time on `kernel/` files, so the file on disk may not match the kernel in memory after a restart. I could not reproduce it (`r_trap_race.mjs`); it is a note. Serialize the file writes.
- `shell_trapped` takes `busy` while the session's kernel line is still open. If a swap holds `busy` and waits for that boundary, both stall until the 10 s deadline. Call it after `fail()`.
- The candidate's `Migrate` runs on the real `HostSide`, so it can commit to the real store before it fails. The comment "nothing changed" holds only for a well-behaved migrate. No test covers a failing migrate.
- A release signature has no version binding, so an administrator can stage an older signed shell (a downgrade).
- `kernel status` in the terminal shows `{record 7 fields}` cells. That follows Nushell, but a summary line (as the RPC `text` has) would read better.
- An agent can still cause a rollback (not stage) by opening `/ws/terminal` (a Browser session, no token, as the threat model allows), or by making a newly staged shell trap in its window. The impact is low, since it only goes back to known good.

## UX notes
Refusal messages are clear and name the fix (`An administrator may go on anyway by naming each of them, and only them, in override`; `send the key in DREAM_HOME/admin as the header Dream-Admin`). `help kernel rollback` is good. Unknown flags are refused (`kernel rollback --foo` → `has no flag --foo`). This item adds no page change; I viewed no screenshots.

## Suite output
`mise exec -- python3 scripts/looplib.py lock -- just check test-full` (worktree) → exit 0; Rust: 48 binaries, 497 passed, 0 failed; Playwright: `71 passed (2.2m)`. swap.rs: 14/14 ok, abi.rs: 3/3 ok.
`just kernel-release` → exit 0, `suite: pass (497 passed, 0 failed); golden: {'1.0': 'pass', '1.1': 'pass'}`, receipt sha256 = kernel.wasm sha256.

## Earlier rounds
Round 1: none.
