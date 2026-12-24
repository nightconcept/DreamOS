verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-03  round: 1  subject: item/F9-03@1c6937b853508fd8c48967eab6de12e0064ba636

Seat: OPUS. Lens: correctness and the threat model.
Evidence: `target/review/F9-03-r1-opus/` (`repro.sh up|f1|f2|f3|f5|f6|p2|down`, `apps/*.ts`,
`verify/F9-03-r1-opus/transcript.txt`, `help-source-all.txt`, `suite.log`).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `sys` API over the kernel's syscalls (fs, sessions/procs, term, running apps, clock), checked against declared caps, clear error, limited and audited | `crates/dream-kernel/src/sys.rs`, `session/apps.rs`, `crates/dream/src/port.rs`, `console.rs`, `drsh-quickjs/src/glue.js` | `an_app_lists_and_writes_files_through_sys`, `an_app_is_denied_a_capability_it_did_not_declare`, `syscall_limits_stop_an_abusive_app_with_one_error`; my `escape`, `parent`, `calls`, `hide`, `ia` apps | Mostly holds. Escape probes (`..`, `C:\`, `file://`, NUL, `/sys` writes, top-folder move) all refused with the right code. Gaps: F1, F3, F4, F5, F6 |
| 2 | `docs/repo/syscalls.md` versioned, examples, error codes; `/sys/apps.d.ts` types | `docs/repo/syscalls.md`, `crates/drsh/src/apps.d.ts` | read; `open /sys/apps.d.ts` | Present. Doc mismatches: F6 (`proc.kill` "as `kill` does"), F3 (`denied` wording) |
| 3 | ABI declared in `command({...})`; unservable ABI fails at load naming both versions | `sandbox.rs::abi`, `drsh/src/app.rs`, `spawn_app` | `an_app_that_needs_another_abi_fails_at_load_naming_both_versions`; my `abi20/abi15/abi09/olden` | Holds: ``the app `abi20` needs the syscall ABI 2.0, but this kernel serves 1.0 to 1.1`` |
| 4 | drsh, builtins and their source readable inside Dream, read-only (`help --source <cmd>`, `/sys/src`) | `crates/drsh/build.rs`, `crates/drsh/src/source.rs`, `sysfs.rs` | `help_source_shows_the_code_of_a_builtin`, `the_shell_source_is_a_read_only_tree_in_sys`; my `helpsrc.sh` over all 68 builtins; writes via shell, RPC `fs.write`, `sys.fs.*` | Read-only holds on every write path I tried. **Not met for 7 builtins (F2).** |
| 5 | e2e: list/write files; denied cap; replacement shell; `help --source ls`; hostile (bad paths, limit abuse, calls after the call ended), each one error line + working session | `tests/e2e/tests/syscalls.rs` | read all 9 tests | Present. Missing: a test that `app.run` cannot widen caps (F4). The replacement-shell case does not cover an interactive app that used files (F1) |

## Findings

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:179` + `crates/dream/src/kernel.rs:304`: an interactive app that touched a file, then waits in `term.read`, holds the filesystem with no time limit. The time in `term.read` is "not app time" (`Pause` moves every deadline). So every other session's file line, and opening a new browser session, waits on `Refused::Busy` → `turn.wait` for as long as the app waits for keys. Neither Ctrl-C nor the waiting line's own 10 s limit ends that wait. This is not crafted input. It is the first ordinary interactive app, an editor that reads a file and waits for keys. The implementer filed it as P2 (backlog f9-03-r1-01), but no hostile input is needed, and an agent's call hangs with no error line. Ran: `repro.sh up && repro.sh f1`. App `ia`: `sys.fs.list("/"); sys.term.read()`. In session A, `ia` waits. Then:
  `rpc shell.run {"line": "ls / | length"}` → `value: 5` after **22149 ms**. It returned only because the helper sent Ctrl-C to A at 25 s; without that it never returns.
  `run --new-session 'ls / | length' --timeout 5` → `verify-dream: the terminal is not ready (no prompt in 10 s)` (took 37180 ms).
  Want: other sessions are not held by a session that waits for keys, or at least they fail with one error line within their own limits. Fix: when a line holds the machine (or store) lock, make `term.read` refuse with one clear error (for example `busy`: "an app that used files cannot wait for keys in the same call"). Or make a Busy wait in `Shared::call` honour the waiting line's interrupt and time limit, and fail with `drsh::app::busy` or `shell::busy`. Session open must not wait on it either. Add an e2e test with two sessions.

- [ ] P1 `crates/drsh/src/source.rs:139` (`method_with_its_doc_in`): `help --source` fails for 7 of the 68 builtins: `each select reject first last insert update`. It looks for `fn {name}(&` on one line, and these functions have multi-line signatures (`filters.rs:176 fn select(`, `:333 first_or_last(`, `:609 insert_or_update(`, `eval.rs:463 fn each(`). `each` is even in `BUILTINS_OUTSIDE_THE_DISPATCH`. The contract says "the builtins and their source can be read". Ran: `repro.sh f2` (`helpsrc.sh`: `help --source <n> | lines | first` for every `help | where family != topic`) → `NO SOURCE: each -> the source of the builtin \`each\` is not in /sys/src` (and the same for the 6 others). `help --source first` → `Error: drsh::shell::internal  × the source of the builtin \`first\` is not in /sys/src`. Want: the file and line and the code, as for `ls`. Fix: match the head across lines (`fn name(` followed by `&mut self`/`&self` on the next non-empty line). Add a unit test in drsh that loops over every builtin name and asserts `of_builtin(name).is_some()`, so a new builtin cannot regress this.

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:225-234`: the `denied` message is wrong when the app *does* declare the cap but its caller (the parent app) does not hold it. Caps are `Caps::of(declared).and(held)`, but the message always says "which the app does not declare: add … to `caps`", and following that advice changes nothing. Ran: `repro.sh f3`. `parent` (caps `["app"]`) runs `child` (caps `["fs.read"]`) → `parent caught denied: \`fs.list\` needs the \`fs.read\` capability, which the app does not declare: add "fs.read" to \`caps\` in its command({ … })`. Want: a clear error, as the contract asks. For example ``… the app `child` declares it, but the app that ran it (`parent`) does not hold it``. Fix: keep the declared caps in `AppProc` next to the held caps, and choose the message by which side lacks the cap. Update the `denied` row in `syscalls.md`.

- [ ] P1 `tests/e2e/tests/syscalls.rs` (missing test): no test proves that `sys.app.run` cannot widen capabilities. This is the main sandbox property of running other apps (`spawn_app`'s `.and(held)`). The only `app.run` test (`mysh`) runs `hello`, which declares no caps. If `.and(held)` were removed, the suite would stay green. Ran: `repro.sh f4` (grep: every `app.run` use in the tests is `mysh` → `hello`). The property does hold today (F3's run shows the denial). Fix: add an e2e test. A parent with `caps: ["app"]` runs a child that declares `["fs.read","fs.write"]`. The child's write fails with `denied`, `~` is unchanged, the audit has the denied row for the child, and the session still works.

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:131-149` (audit ring): an app can erase the audit's evidence of its own denied calls in the same call. The log keeps the newest 1000 records in one ring, and one app call may make 10,000 calls (more through children). So "every call is audited, including denials" does not survive a hostile app, which is the case the audit is for. Ran: `repro.sh f5`. App `hide` makes one denied `fs.read` and then n `proc.self` calls:
  `hide 0` → `open /sys/audit | where app == hide and result == denied | length` → `1`
  `hide 1000` → same query → `0` (`open /sys/audit | length` → `1000`).
  Want: a denial stays visible after the app that made it floods the log. Fix (mechanical): keep failed calls (`result != ok`) in their own ring, so an app that floods with denials leaves denials attributed to itself. Or fold repeated identical records into one with a count. Or cap how many records one app call may add (for example 100), and then write one "… and N more calls" record. Document the rule in `syscalls.md`.

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:296` (`Call::ProcKill`) vs `docs/repo/syscalls.md` ("ends a process, as `kill` does"): the `kill` builtin refuses the caller's own session (`session N is your own session; you cannot kill it`), but `sys.proc.kill` kills it. The line then goes on and commits its writes in the killed session, and the user sees `Session ended: killed by session <its own id>`, so the user must reconnect. Ran: `repro.sh f6`. `kill (ps | where kind == browser | last | get id)` → `× session 118 is your own session; you cannot kill it`. App `selfkill` (`sys.proc.kill(sys.proc.self().session)` and then `sys.fs.write("~/after-kill.txt")`) → returns `[true, wrote]`, then `Session ended: killed by session 131. [closed]`, and RPC `ls ~` → `~/after-kill.txt`. Want: as `kill` does. Fix: refuse `id == session` in the kernel's `ProcKill` for apps, with `bad_argument` and the builtin's wording, and add it to the hostile e2e cases. Also say in the doc that app pids cannot be killed (`proc.kill(<app pid>)` gives `false`, although `proc.list` lists them).

## P2 for the hardening backlog
- The 1 MiB output limit and the 10,000-call limit are per process, and a parent can run children in a loop, each with fresh limits. One line wrote 6,291,557 bytes to the terminal (`flood 6`: 6 children × 1 MiB); `repro.sh p2`. Only the 2 s/10 s time limit bounds the tree. Either say "per app process" in `syscalls.md` or charge children to the root's budget.
- Nested apps each get a full memory limit (64 MiB) and a thread with the large stack, 8 deep: about 512 MiB from one line.
- `sys.fs.*` cannot see `/sys` (`sys.fs.list("/sys")` and `sys.fs.read("/sys/apps.d.ts")` → `not_found`, and `fs.list("/")` has no `sys`), while the doc says paths are taken "as the shell takes them". `fs.copy("/sys", …)` reports `read_only` for a read of the source. Document it or serve `/sys` read-only.
- Console capture starts at the first `term.write`, so an app that only prints progress swallows type-ahead keys, which `release()` then drops.
- `SysError` is a global, so an app can `throw new SysError("denied", …)` and fake a `drsh::sys::denied` line or a child's error code to its parent. This is cosmetic.

## UX notes
`shot-1-help-source.png`: `help --source ls` is clear. It shows the path and line, the doc comment and the code, in JetBrains Mono at good contrast. The interactive `ask` app (`readLine`) works in resumed sessions, also after the socket dropped mid-read. Error lines for denied, abi, limit and bad_path are one error each, and the session goes on.

## Suite output
`mise exec -- just locked check test` in the worktree, exit 0 (`target/review/F9-03-r1-opus/suite.log`):
- `just check`: clean.
- cargo tests: 468 `ok`, 0 `FAILED`. `tests/syscalls.rs`: `test result: ok. 9 passed; 0 failed` (49.90 s).
- Playwright: `70 passed (1.9m)`.
- The known flaky `apps::the_apps_of_one_line_share_a_time_limit` passed in this run.

## Earlier rounds
Round 1: none.
