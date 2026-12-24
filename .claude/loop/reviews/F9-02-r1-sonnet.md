verdict: PASS
fix_class: none
item: F9-02  round: 1  subject: item/F9-02@9e32af6

Seat: SONNET, lens: the contract. Evidence and reruns: target/review/F9-02-r1-sonnet/ (repro.sh, suite.log, boot.sh, run_keys.sh, rescue.sh, imports.py, rescue.out, verify-evidence/).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just kernel` builds kernel.wasm; supervisor runs it on Wasmtime with fuel; every syscall and host call crosses the boundary; native path gone | justfile `kernel`; crates/dream/build.rs; crates/dream/src/vm.rs (`consume_fuel(true)`); kernel.rs (`Shared::call` is the only way in, via `Guest::invoke`); shell.rs `syscall` import -> `Shared::syscall` -> `KernelCall::Syscall` | `just kernel` ran green (target/kernel/{kernel,shell}.wasm). grep for `Kernel::` outside dream-kernel finds no native use in crates/dream. imports.py: kernel.wasm imports only dream_host.{call,take,panicked}; shell.wasm only dream_shell.{syscall,app,take,panicked}. e2e `dream_up_boots_with_the_stored_active_kernel` runs the built wasm as the active kernel | proven |
| 2 | Every existing e2e passes with the kernel in WASM; fuel replaces wall-clock work budget where backlog calls for it | n/a (the backlog has no row asking for fuel on lines; architecture.md says apps keep wall-clock limits) | `cargo test --workspace --locked --no-fail-fast` in the worktree: 0 failed in every binary, incl. the_apps_of_one_line_share_a_time_limit (passed). No existing test file changed (git diff of tests/ only adds tests/e2e/tests/kernel.rs). Playwright was not run by me | proven for the Rust suite |
| 3 | Kernel trap or out of fuel fails only the current line; sessions and state survive | kernel.rs `call` -> `take_over` (new instance, `KernelCall::Recover`, sessions re-adopted); shell.rs `update` restores the snapshot and reruns as a failed line | kernel.rs e2e: `a_kernel_trap_fails_only_its_line_and_sessions_survive`, `a_kernel_out_of_fuel_...`, `a_shell_out_of_fuel_...`, `a_kernel_trap_is_logged_with_why`: all ok. They check the exact error name and message, a second session's variable, the files, and a restart | proven (faults are injected: a host-call trap and a 100-fuel call, debug builds only) |
| 4 | Supervisor embeds a known-good kernel; `dream rescue` boots with it when the stored kernel cannot start | build.rs + vm.rs `KERNEL`; session.rs `Boot::Rescue`; main.rs `Command::Rescue` | e2e `a_stored_kernel_that_cannot_start_fails_up_and_rescue_boots_the_built_in_one` ok. My rescue.sh: a valid but empty wasm module and a directory in place of kernel.wasm both fail `up` (exit 1, "cannot start the active kernel ... `dream rescue` starts Dream with the kernel built into this dream"); `rescue` boots (banner "Kernel:  built-in (rescue); the active kernel ... is not started") and leaves the stored file untouched | proven |
| 5 | drsh as shell.wasm under the supervisor; reaches the system only through syscalls; sealed; supervisor embeds known-good shell.wasm | drsh/src/wasm.rs, vm.rs; crates/dream/src/shell.rs; session.rs warns and ignores `kernel/shell.wasm` | imports.py (above); e2e `a_stored_shell_is_refused_as_the_shell_is_sealed` ok (warning on stderr, built-in shell still runs `1 + 1`). SHELL is embedded via include_bytes | proven. The shell also has an `app` import to the supervisor's QuickJS engine; that is the designed app path, not a system reach |

## Findings
No P0 or P1 found. The cases below were run and show nothing blocking.

- Fuel caps, measured against real use. The work-step limit (1,000,000 steps) trips long before fuel can. I ran, on a real dream, lines near that limit: a 256 KB string through `split chars | uniq` (3.3 s wall including client overhead), `str replace --all` chains (about 2.4 s), and `sort-by`/`group-by`/`to json` on 262k items (stopped by `too_much_work` in 1 to 2 s). None came near 200e9 fuel, which at the rate of Wasmtime (roughly 1e9 per second) would be minutes. A full filesystem (31 files of 512 KB, 15.5 MB of the 16 MB cap) committed each line in about 0.3 s, far under 20e9 for the kernel. I could not read an exact fuel count: the code exposes none, so the numbers are wall-clock bounds, not fuel. A hostile line cannot exhaust the shell's fuel through the step limit as I could reach it, but I found no builtin with super-linear work per step (I did not exhaust the list).
- Machine was heavily loaded (load average 31 to 47), so all timings are upper bounds.

## UX notes
No visible UI change except the banner line `Kernel:` (only for rescue or a stored kernel). Seen in the rescue.out output: reads clearly. Error messages for faults are long but state what happened and what survived. No screenshots needed; the page is unchanged.

## P2 for the hardening backlog
- Boot time in a dev build went from about 0.15 s to about 1.3 s (boot.sh, 5 runs each, new vs. the older dev binary in the main checkout: 1.26 1.45 1.33 1.33 1.28 s versus 0.16 0.15 0.15 0.20 0.20 s, under load). It is the compile of two wasm modules plus a shell probe at boot, as architecture.md says ("about a second"). The dev profile opt-level=3 for cranelift is already on. Not measured in release (no release binary; building one is heavy). Consider caching the compiled module (`Module::serialize`) or compiling lazily if release is also slow.
- Per-key latency: on a quiet session about 1.7 ms median versus 1.3 ms (run_keys.sh, new vs. old, both echo a key). With about 8 MB of session variables the numbers were 4 to 15 ms (new) versus 2 to 4 ms (old) under load: noisy, not conclusive. `Guest::save` copies the whole shell memory on every update, so a session with large variables pays a memcpy per key. A copy-on-fault or a snapshot only before a line runs (Enter) would remove it.
- Faults tested are injected (host-call trap, 100 fuel). No test makes real wasm code trap or burn fuel; `panic` inside the shell now traps (no unwinding on wasm32), which the shell path handles, but only the injected path is under test.
- Stored shell: refused with a warning and the built-in runs. There is no signature verification path yet, so "only a signed artifact can replace it" holds only because nothing can replace it.
- Unmeasured: Playwright browser tests (not in my run).

## Suite output
`just check`, `just kernel`, `cargo build -p dream --locked`, `cargo test --workspace --locked --no-fail-fast` in the worktree under the loop lock: exit 0; 453 tests ok; every "test result" line has 0 failed. Log: target/review/F9-02-r1-sonnet/suite.log.

## Earlier rounds
Round 1: none.
