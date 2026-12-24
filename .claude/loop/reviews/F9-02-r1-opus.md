verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-02  round: 1  subject: item/F9-02@9e32af6

Seat: OPUS. Lens: correctness and the threat model.
Evidence folder: `target/review/F9-02-r1-opus/` (`repro.sh` reruns every finding; `bench.mjs`, `collateral.mjs`, the line files, and the logs are there too).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just kernel` builds `kernel.wasm`; Wasmtime with fuel; every syscall and host call crosses the boundary; the native kernel path is gone | `justfile` `kernel`, `crates/dream/build.rs`, `crates/dream/src/{vm,kernel,shell}.rs`, `crates/dream-kernel/src/wasm.rs`, `crates/drsh/src/wasm.rs` | `mise exec -- just locked kernel` → `kernel.wasm 852717`, `shell.wasm 1322668`, EXIT 0 (`just-kernel.log`). `grep` in `crates/dream/src` finds no `Kernel::`/`Drsh::` call: `dream` uses only the types and the wire formats. A patched copy that logs every `Guest::invoke` recorded 3,945 calls in one run, each with fuel set (`tmp/patched-dream.log`) | PASS |
| 2 | Every existing e2e test passes with the kernel in WASM; fuel where the backlog asks for it | the whole suite | `just locked check test`: 453 Rust tests passed, 0 failed; 70 Playwright tests passed. `docs/repo/backlog/` has no row that asks for fuel (grep `fuel` finds none), so keeping the step and app wall-clock budgets holds | PASS |
| 3 | A trap or out-of-fuel fails only the current line with a clear error; sessions and state survive | `kernel.rs` `Shared::call`/`take_over`, `session.rs` `DreamHost::update`/`fail`, `shell.rs` snapshot and restore | `tests/e2e/tests/kernel.rs` (3 fault tests, all ok) | **Partly.** The faulted session is fine. A waiting line in another session fails too, with a wrong reason (P1 below) |
| 4 | An embedded known-good kernel; `dream rescue` boots with it when the stored one cannot start | `session.rs` `Computer::boot`, `Boot::Rescue`, `home::active_kernel` | e2e `a_stored_kernel_that_cannot_start_fails_up_and_rescue_boots_the_built_in_one` ok. I also ran it by hand with a stored kernel that is a real WASM module that cannot start (drsh.wasm copied as kernel.wasm): `up` exits 1 with `cannot start the active kernel …: it does not start: unknown import: dream_shell::panicked …` and the line `` `dream rescue` starts Dream with the kernel built into this dream``; `rescue` boots, and the banner says `➜  Kernel:  built-in (rescue); the active kernel … is not started` | PASS |
| 5 | drsh runs as a separate `shell.wasm` and reaches the system only through syscalls; it is sealed; an embedded rescue shell | `shell.rs` (imports: `syscall`, `app`, `take`, `panicked` only), `vm::SHELL`, `Computer::boot` | e2e `a_stored_shell_is_refused_as_the_shell_is_sealed` ok. The code ignores any `kernel/shell.wasm`, signed or not, and always runs `vm::SHELL`. With no signing mechanism yet, that is the safe reading of decision 0009 | PASS |

## Findings

- [ ] P1 `crates/dream-kernel/src/session.rs:303-347` (`Kernel::recover`, `lost_park: true`) and `crates/dream/src/kernel.rs` `take_over`: a kernel trap in one session's line also fails a **waiting line in another session**, and that session is told that **another session changed files**, which did not happen. The contract says a trap "fails only the current line".
  Ran: `DREAM_FAULT=kernel-trap:boom node target/review/F9-02-r1-opus/collateral.mjs <branch dream>` (session B: `"from b" | save b.txt; sleep 3sec`; while B waits, session A runs `"x" | save boom.txt`):
  ```text
  A> "x" | save boom.txt ->
  Error: dream::kernel::trap
    × the DreamKernel stopped with an error in a system call of this line; ...
  B's waiting line, when its wait ended ->
  ❯ "from b" | save b.txt; sleep 3sec
  ❯Error: drsh::shell::files_changed
    × files changed by another session while this line waited; nothing was saved — run it again
  A> ls -> []
  ```
  (want: B's line commits `b.txt`, because nothing else committed. At the very least B should get `dream::kernel::restarted`, not `files_changed`.) The parked staged changes (`Session::parked`) live only in the kernel instance, and `Adopted` does not carry them, so the new kernel drops them and reports them as `FsError::Changed`. The same applies to a non-waiting line that is mid-update in another session (it gets `dream::kernel::restarted`). The docs describe that case, but it also breaks the "only the current line" wording.
  Fix: carry each session's parked line through the takeover (put the parked `Fs` changes in `Adopted`, or keep them supervisor-side, as `sessions` is), so `recover` restores them. If that cannot be done in this item, return a distinct error for a park lost to a restart (`dream::kernel::restarted`, "the DreamKernel restarted while this line waited; nothing of it was saved"), and add an e2e test with two sessions where one waits.

## P2 for the hardening backlog

- P2 boot cost: every `dream up` and `dream rescue` compiles both modules with Cranelift. Ran: `node bench.mjs` on base (f3fd31e) and on the branch, twice each: base `boot_ms 190/199, boot_cpu_ms 10/10`; branch `boot_ms 8608/1595, boot_cpu_ms 8020/7340` (`bench-boot.out`). The machine was loaded (load ~38) while I measured, so the wall times are noisy, but the CPU time is not: about 7 to 8 CPU-seconds per boot, against 10 ms before. Every e2e test pays this. Fix: precompile in `build.rs` (`Engine::precompile_module`) and embed the result. Load it with `Module::deserialize` at boot, falling back to compiling if the engine config differs. Also precompile a stored kernel once and cache it.
- P2 (note, no repro): if the kernel traps or runs out of fuel in `finish` **after** `store.commit` succeeds (prune, `apps_in`, the `Finished` answer), the supervisor restores the shell and reruns the line as failed with "nothing of the line was saved", but the commit is in the store. No `DREAM_FAULT` point reaches that window, and real fuel use is far below the cap (next note), so I could not trigger it. Consider a probe after commit, or have `recover` report the last committed input id so the supervisor can tell.
- Note, fuel caps (measured, no finding): a patched copy (`src/`, `vm.rs` logs fuel used per call) ran `lines-all.txt`. That file has normal heavy lines and lines meant to be hostile: lines at the 1,000,000-step limit, `uniq`, `group-by` and `sort-by` on 10,000 rows, `str replace --all` on 490 KB, `find` with a block over 8,000 entries, 5 MB of saves, and `cp -r` of 5 MB. Highest shell update: 280,247,891 fuel, the line that hits `too_much_work`; that is 0.14% of 200e9. Highest kernel call: 106,567,447 fuel (a `finish` that commits 5 MB); that is 0.5% of 20e9. Boot: 197,844. So no normal heavy line comes near a cap, and I found no line that can spend fuel without being charged steps: the step limit always tripped first. The caps work only as a backstop. At the measured rates, 200e9 fuel is roughly 20 s of shell CPU and 20e9 roughly 2 s of kernel CPU while it holds the kernel lock. That is acceptable under the threat model (own-input DoS); the `KERNEL_FUEL` doc claim ("about 1%") holds.
- Note, per-key latency (no finding): base p50 1.25–3.9 ms, branch p50 1.9–7 ms under the same load (`bench-light.out`, `bench-boot.out`). Within noise. The shell snapshot copies 17 MB per update in 0.57–0.89 ms (`SNAP` lines). The copy grows with shell memory (the cap is 1 GiB), so a session that once held 16 MiB of variables pays about 2x on every key from then on.

## UX notes
No visible UI change beyond the banner line `➜  Kernel:  …` and the new error names. The rescue banner and the `up` failure text read clearly. The `dream: the DreamKernel stopped (...)` stderr line holds a multi-line Wasmtime backtrace; that is fine for a log.

## Suite output
`mise exec -- just locked check test` (worktree, item/F9-02@9e32af6): check clean; Rust `test result` lines sum to 453 passed, 0 failed (kernel.rs: 7 passed); Playwright `70 passed (1.9m)`; EXIT 0. `just locked kernel`: EXIT 0.

## Earlier rounds
Round 1: none.
