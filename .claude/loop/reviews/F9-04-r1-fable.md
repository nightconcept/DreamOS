verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-04  round: 1  subject: item/F9-04@7f5788a

Seat: FABLE, lens: adversarial. Every probe starts the worktree's debug
`dream` on its own temp `DREAM_HOME` and talks only to `/rpc`, `/mcp` and
`/ws/terminal`. Scripts, outputs and `repro.sh` are in
`target/review/F9-04-r1-fable/` (main checkout). Rerun one finding with
`sh target/review/F9-04-r1-fable/repro.sh F1` (`F2`, `F3`, `F4`, `checks`). F5 is a gap in the tests.

## Done-when proof

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `kernel.stage` on RPC and MCP takes wasm + receipt; needs an administrator capability apart from the token; every attempt audited | `rpc.rs` `kernel_op`, `Rpc::admit`; `mcp.rs` `dream_kernel_stage`; `swap.rs` `Manager::stage`, `audit` | `probes/p3_checks.mjs` (token only, token as admin key, empty key, key off by one char, batch, MCP, no token: all refused; refused and activated attempts are in `kernel.status`); `probes/p10_unaudited.mjs` | Proven. Attempts refused for their params (`-32602`) are not audited (P2). Rollback needs no capability on `/ws/terminal` (F4). |
| 2 | `just kernel-release` builds, runs the full e2e suite, writes a receipt bound to the hash; no matching receipt, no kernel | `scripts/kernel_release.py`, `swap.rs` `check_receipt` | my own run of `just kernel-release` (see Suite output); `p3_checks.mjs` "what a receipt must say" | Proven: my run wrote `pass` receipts (497 passed, 0 failed, golden 1.0 and 1.1 pass), and Dream activated the recipe's `kernel.wasm` and `shell.wasm` with the recipe's own receipts (`p11_recipe_receipt.out`). The refusals hold: no receipt, other bytes, a shell's receipt, failed suite, failed or missing golden, other host calls. |
| 3 | Checks: ABI of the apps and the shell, host calls, golden tests per version, shadow replay with no real effects; override names the apps and is audited | `swap.rs` `stage_kernel`, `replay`, `compare`, `MemStore` | `p3_checks.mjs` (old-abi refused, not overridable; override refused unless it names exactly the apps; audited as `activated, with an override for the apps that stop working: future`; replay of `save`/`rm`/`kernel rollback` lines left files and history alone) | Proven by my runs. No e2e test covers the override or the host-call check (F5). I could not run the host-call check: no fixture changes `host::VERSION`. |
| 4 | Activation at an event boundary, `migrate`, atomic swap, old kernel fenced, sessions and state survive, no queued input lost | `kernel.rs` `reserve`, `swap`, `at_boundary`, `hand_over`, `migrate` | `p5_no_input_lost.mjs`: 3 terminals × 40 lines, a waiting line with type-ahead, 293 agent lines and 59 new sessions across 5 swaps and rollbacks: no line lost, no error, every `let` and `cd` kept | Proven. A failed `migrate` has no test and no fixture; I read the code only. |
| 5 | Watch window: a trap or failed health check rolls back automatically; `kernel status` and `kernel rollback` as builtins and port operations | `kernel.rs` `take_over`, `health`; `swap.rs` `watch_window`, `rolled_back`, `Supervisor for Manager` | `p4_hang_and_restart.mjs` (out of fuel in the window: rolled back, session state kept); branch test for the trap; `p7_ux.mjs` | The simple cases work. Three ways to end with the wrong kernel: F1, F2, F3. |
| 6 | `shell.wasm` swaps the same way, only with a release signature | `swap.rs` `stage_shell`, `signed_for_a_release`; `session.rs` `stored_shell`, `take_the_new_shell` | `p3_checks.mjs` "the sealed shell" (no signature, another key, a signature of other bytes, zero bytes, one byte appended, kernel bytes as a shell: all refused; valid signature without the admin key refused); `p9_boot_files.mjs` (an unsigned `shell.wasm` on disk does not boot); `p4b_shell_trap.mjs` (automatic shell rollback works) | Proven for a debug build. Release builds: `cfg!(debug_assertions)` gates the test key and `DREAM_TEST_KERNEL`, and no profile turns debug assertions on in release; I did not build a release binary. |
| 7 | e2e tests: good swap with live sessions, changed rule, refusals (receipt, ABI, replay), automatic rollback, signed shell swap, unsigned shell refused | `tests/e2e/tests/swap.rs` (15 tests) | Suite output | All named tests exist and pass. See F5 for what they leave out. |

## Findings

- [ ] P1 `crates/dream/src/swap.rs:652` (F1): a second stage inside the watch window makes the unproven candidate the "last known good" kernel, in memory and in `good/`. Staging the same kernel twice (a client retry is enough) leaves `known_good` = the candidate; when it then traps, Dream "rolls back" to the candidate itself and the real known good kernel is gone. Ran: `sh target/review/F9-04-r1-fable/repro.sh F1` →
  ```
  stage 1: activated the kernel f917ef33175c; ...
  stage 2: activated the kernel f917ef33175c; ...
  status: staged f917ef33175c known_good: f917ef33175c | files {"good/kernel.wasm":"f917ef33175c",...,"kernel.wasm":"f917ef33175c"}
  stderr: dream: the new DreamKernel stopped in its watch window; Dream went back to the last known good kernel
  last audit: supervisor rollback | rolled back to f917ef33175c: it stopped in its watch window
  a 2 kB file (the built-in kernel takes it): ERR ... the file is too big (the limit is 1024 bytes for one file)
  admin kernel.rollback: there is no known good kernel to go back to
  ```
  (want: after the trap the built-in kernel 60fd095ea8c8 runs.) The same holds for two different candidates: B's rollback target is A, which never finished its window. Fix: refuse `kernel.stage` (kernel and shell) while that module is in its watch window, or keep the proven good module as the rollback target until the window ends; refuse a candidate whose SHA-256 is the one that runs. Add an e2e test.

- [ ] P1 `crates/dream/src/swap.rs:672` and `:813` (F2): `stage_kernel` writes the candidate to `DREAM_HOME` (`keep`) after the swap, under `busy`; an automatic rollback runs `rolled_back` → `keep_rollback` on the trapping session's thread (the `on_rollback` hook, called under the kernel's slot lock) and takes no `busy`. When the candidate traps while `keep` still writes, the rollback's file moves finish first, then `keep` writes `kernel.wasm` = the candidate. Dream runs the good kernel and `kernel status` says `built-in`, but the next start boots the kernel that was rolled back, with no watch. The stage call also answers "activated" and its `activated` audit record lands after the rollback's. Ran: `sh target/review/F9-04-r1-fable/repro.sh F2` (one session saves a `zap` file every 40 ms under `DREAM_FAULT=kernel-trap:zap`, the fault the branch's own rollback test uses; `slowfsync.so` makes `fsync` of files under `computers/default/kernel/` take 150 ms longer) → 3 of 3 rounds:
  ```
  stage reply:    activated the kernel f917ef33175c; it is watched for 30 s, ...
  stderr:         dream: the new DreamKernel stopped in its watch window; Dream went back to the last known good kernel
  status says:    built-in 60fd095ea8c8 known_good: undefined watched: false
  audit log:      supervisor/rollback f917ef: rolled back to 60fd095ea8c8: ... || admin/stage f917ef: activated
  kernel/ files:  {"kernel.receipt.json":"0d6f5392b8a9","kernel.wasm":"f917ef33175c"}
  after restart:  status says stored f917ef33175c known_good: 60fd095ea8c8 | really runs: f917ef33175c
  ```
  (want: no `kernel.wasm`, and the built-in kernel after the restart.) With a 15 ms delay it is 5 of 5 (`p2c_trap_race_15ms.out`); on this machine's NVMe with no delay 0 of 6 (`p2c_trap_race_real_disk.out`), so it needs a disk whose `fsync` is slower than one line. The shell path has the same shape (`stage_shell` `keep` against `shell_trapped`, which does take `busy`, so only the kernel races). Fix: do the rollback's bookkeeping and file moves under the same lock as stage's (hand the hook's work to a thread that takes `busy`, or write the files before the swap ends and settle them after), and have `stage` report the rollback when the module it activated no longer runs. Add a test with the fault.

- [ ] P1 `crates/dream/src/swap.rs:672`, `crates/dream/src/session.rs:154` (F3): the candidate becomes the stored active kernel the moment it is activated, and the watch window lives only in memory. A crash or restart inside the 30 s (the case a bad kernel makes likely) boots the candidate as `stored`, unwatched; a trap one second later only restarts it. Ran: `sh target/review/F9-04-r1-fable/repro.sh F3` (third section: stage, `SIGKILL` after 2 s, start again with `DREAM_FAULT=kernel-trap:zap`, one `zap` line) →
  ```
  before: staged f917ef33175c good=60fd095ea8c8 watched=true
  after:  stored f917ef33175c good=60fd095ea8c8 watched=false
  a trap 1 s after the restart: Error: dream::kernel::trap ...
  stderr: dream: the DreamKernel stopped (...); it restarts          (no rollback message)
  really runs: CANDIDATE (not rolled back)
  ```
  (want, A28: a kernel that has not passed its watch window does not survive a crash as the active one: boot the known good kernel, or boot the candidate and go on watching.) Fix: mark the stored kernel as unproven until the window ends (a marker file next to it, or keep it in a `staged/` folder and move it when the window ends); at boot an unproven kernel either yields to `good/` or is watched again. The same for the shell.

- [ ] P1 `crates/dream/src/swap.rs:1220`, `docs/repo/threat-model.md:67`, `docs/repo/architecture.md:509` (F4): the docs say "Staging and rollback through the port need the header `Dream-Admin`" and "An agent's session cannot run `kernel rollback`". `/ws/terminal` takes no token and no key, and its sessions are `Client::Browser`, so any local program rolls the kernel and the signed shell back with no credential at all; the agent that was just refused on `/rpc` only has to open the socket. A rollback undoes a kernel an administrator staged (for example one that closes a hole), at any time after the window too, for as long as Dream runs. Ran: `sh target/review/F9-04-r1-fable/repro.sh F4` →
  ```
  agent shell.run `kernel rollback`: ERR ... an agent's session cannot roll back a module: an administrator does it through the port
  ws (no token, no admin) `kernel rollback`: the kernel rolls back to the last known good one when this line ends
  kernel now: built-in 60fd095ea8c8 candidate was f917ef33175c
  ws (no token, no admin) `kernel rollback --shell`: rolled the shell back to the last known good one, 9636ddff6a63
  last audit: {"by":"session 2","op":"rollback","part":"shell",...}
  ```
  The contract asks for the builtin, so a user at the page must be able to run it; the gap is that the refusal of agents and the two doc sentences promise more than the code gives (PRD S-10: a restore must not silently undo a security change). Fix, one of: (a) say in the threat model that rollback is open to every terminal session and drop the agent refusal, which protects nothing; (b) let the builtin roll back only inside the watch window, and ask for the administrator key after it. This is a product choice between (a) and (b); (a) is the smaller change and matches "a program that runs as the user has the user's trust".

- [ ] P1 `tests/e2e/tests/swap.rs`, `scripts/kernel_release.py` (F5): parts of the contract that no test proves. Ran: `grep -n "override\|host_calls\|host calls" tests/e2e/tests/*.rs` → no output. Missing: the administrator override (bullet 3; it works, `p3_checks.mjs`), the host-call version check (bullet 3; unproven, it needs a fixture kernel with another `host::VERSION`), a failed `migrate` that leaves the old kernel running (bullet 4), the automatic rollback of a shell (bullet 6; it works under `DREAM_FAULT=panic-in-line:boom`, `p4b_shell_trap.mjs`, so the test is cheap). The shell swap tests stage the built-in shell's own bytes (`built_shell()` has the SHA-256 of the shell that already runs, 9636ddff6a63), so `drsh::Handover` between two different builds and a shell replay that differs are never exercised. Also, no test stages a receipt that the recipe wrote: every test receipt is hand-made by `tests/e2e/src/swap.rs` `receipt()`, so a change to the recipe's receipt would turn no test red (today it is accepted: `p11_recipe_receipt.out`). Fix: add these tests; build one fixture shell with a visible difference; give `kernel_release.py` a way to write a receipt without the build and the suite, and stage that receipt in a test.

## P2 for the hardening backlog

- `swap.rs:266`: a receipt with `suite: {result: "pass", passed: 0, failed: 0}` is accepted (`p3_checks.out`, "no test ran"). Ask for `passed > 0`.
- `rpc.rs` `kernel_op`: a `kernel.stage` or `kernel.rollback` refused for its params (bad base64, receipt not JSON, unknown `module`) is not audited, also when it comes without the administrator key (`p10_unaudited.out`). The contract says every attempt.
- `store/sqlite.rs:491`: audit records are `inputs` rows with status `done` and no commit, so retention drops them after 10,000 newer inputs. Decide whether swap audits are kept longer.
- `swap.rs:605`: an installed app that already does not run (it declares ABI 2.0) blocks every stage with "would stop working", even of the kernel that runs now. Any agent can write such an app, so every later stage needs an override. Compare with what the running kernel serves.
- `session.rs:154`: a `kernel.wasm` copied into `computers/default/kernel/` boots with no receipt (`p9_boot_files.out`); only the port checks receipts. Host files are the user's trust, but the docs' "Tested modules only" should say so.
- `swap.rs:1256`: `kernel rollback` typed in a session reserves the swap (new input of every session waits) before its thread takes `busy`; if a stage is in its shadow replay, every session freezes for the rest of the replay, and the stage then fails with "another swap is under way". If the thread cannot start, `swapping` stays set for good.
- `swap.rs:977`: when the health check fails while another swap holds the reservation, `roll_back_kernel_now` gives `None` and the watcher returns: the unhealthy kernel stays and nobody checks again.
- `shell.rs` `ShellVm::export`: a session that took a broken shell moves back only if that shell's `Export` works; if it traps, the session keeps the rolled-back shell. Start a fresh instance of the good shell from the kernel's saved session state in that case.
- `kernel.rs` `hand_over`: the candidate's `Migrate` runs on the real store before anything is known about it. A candidate that commits and then fails leaves a change behind although the message says "nothing changed". Only an administrator's kernel can do it.
- `swap.rs:1015`: the shadow replay and `kernel::info` run candidate code for up to `KERNEL_FUEL` per call while holding `busy`; a candidate that answers `Busy` to `Begin` blocks the stage call and every later one for good (the replay waits on the shadow kernel's condvar with no deadline).
- The shell's signature covers only the bytes: any shell ever signed can be staged again (a downgrade). A version or a not-before in the signed message would stop that.
- `scripts/kernel_release.py`: it signs the shell (`DREAM_RELEASE_KEY`) even when the suite failed; the receipt is not signed, so an administrator can stage that release-signed shell with a hand-made receipt. Sign only on `pass`. Also "the full e2e suite" is the Rust suite; the Playwright tests of `just test` do not run. `docs/repo/architecture.md:531` says the swap waits for "no line" open; a waiting line (`sleep`) does not hold it back (it is handed over, and that works).
- `dream mcp` (stdio) has no way to send `Dream-Admin`, so the three kernel tools it lists (and that the chat box's Claude now sees, `tests/e2e/tests/chat.rs`) can only be refused there. Say so in the tool descriptions or leave them out of the stdio list.

## What held up

Tried and not broken: the token as the admin key, an empty key, a key off by one character, the key without the token (401 before the body is read), batch and MCP without the key; a receipt for other bytes, for a shell, with a failed suite, failed or missing golden versions, other host calls, an upper-case hash; garbage wasm, a shell staged as a kernel and a kernel as a shell; shell signatures by another key, of other bytes, of zeros, of the bytes plus one; escape sequences in a receipt (the audit log shows them as `?`); apps cannot reach `kernel rollback` (no syscall for it); lines replayed in the shadow (`save`, `rm`, `kernel rollback`, `sleep`, a bad command) changed no file and no history; input under load across five swaps.

## UX notes

Terminal output read from `p7_ux.out` (no page change in this item). `kernel status` gives a record of `kernel`, `shell` and `log`; `kernel status | get kernel` is a clear seven-row table; errors use the usual miette shape with a short help line. `help kernel rollback` is brief and right. The refusal texts say what to do next (`just kernel-release`, the header, `override`). One rough edge: after a rollback under F1 the log reads "rolled back to f917ef33175c" for a kernel that is the one it left.

## Suite output

All under the loop lock, in the worktree, at 7f5788a. Logs in `target/review/F9-04-r1-fable/`.

- `just kernel-release` (`kernel-release.log`): exit 0. `suite: pass (497 passed, 0 failed); golden: {'1.0': 'pass', '1.1': 'pass'}`. It ran `cargo test --workspace --locked --no-fail-fast` (no nextest on this machine) with `DREAM_TEST_KERNEL=target/kernel/kernel.wasm`; 50 `test result:` lines, none with a failure, the two known flaky tests passed. It wrote `kernel.receipt.json` (sha256 60fd095e…, `"result": "pass"`) and `shell.receipt.json`, and no `shell.wasm.sig` (no `DREAM_RELEASE_KEY`). Copies are in `kernel-out/`. This is the whole Rust suite of `just test`, so I did not run it a second time.
- Browser tests, the other half of `just test` (`browser.log`): `71 passed (2.0m)`, exit 0.
- `just check` (`check.log`): exit 0.
- Stub grep over the diff (`todo!|unimplemented!|dbg!|TODO|FIXME|…|#[ignore]`): no hit. Test diff: no assertion removed or weakened; `docs/PRD.md` and `docs/ROADMAP.md` untouched; the comment allowlist only shrinks by one line.

## Earlier rounds

Round 1: none.
