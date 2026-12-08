verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-02  round: 1  subject: item/F9-02@9e32af6

Seat: FABLE, lens: adversarial. Scratch folder: `target/review/F9-02-r1-fable/` (main checkout). Rerun every finding with
`mise exec -- bash target/review/F9-02-r1-fable/repro.sh [1|2|3|fuel|bench|floats]`. `dream-head` there is a copy of the worktree's
`target/debug/dream` at 9e32af6; "dev" is the main checkout's `target/debug/dream` (f3fd31e, F9-01 merged).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `just kernel` builds `kernel.wasm`; Wasmtime with fuel; every syscall and host call crosses the boundary; no native kernel path | `justfile` `kernel`, `crates/dream/build.rs`, `crates/dream/src/{vm,kernel,shell}.rs` | `just kernel` under the lock: lists `target/kernel/kernel.wasm` (852717 B) and `shell.wasm` (1322668 B). `grep -rn "Kernel::boot\|Kernel::recover\|impl.*Host for" crates/`: only `dream-kernel/src/vm.rs` (`serve`, reached only from `wasm.rs`) and the kernel's own `Syscalls`/`Remote`; `crates/dream` calls only `serve_host`. My fuel log (below) shows every `begin`, `syscall`, `finish` as a metered call into the module. | proven |
| 2 | Every e2e test passes with the kernel in WASM; fuel replaces the wall-clock budget where the backlog asks | whole suite | `just check test` under the lock | proven: 453 Rust tests passed, 0 failed; Playwright 70 passed. The only backlog row on a wall-clock budget (f2-06-r2-08) is about apps, which stay native on QuickJS (documented in architecture.md). |
| 3 | A kernel trap or out-of-fuel fails only the current line, with a clear error; sessions and state survive | `kernel.rs` `call`/`take_over`, `session.rs` `update`/`fail`, kernel `recover` | `tests/e2e/tests/kernel.rs` (3 fault tests, pass); my runs: `repro.sh 1`, `repro.sh 2` | **not proven**: findings 1 and 2. One line typed alone fails alone (the e2e case). Lines pasted together, and a line that waits in another session, do not. |
| 4 | Embedded known-good kernel; `dream rescue` boots even if the stored kernel cannot start | `session.rs` `Computer::boot`, `home.rs` `active_kernel` | `kern.sh k-garbage.wasm rescue` boots (banner `Kernel:  built-in (rescue); the active kernel … is not started`); garbage, empty, a folder, a dangling link, a trapping module, an out-of-bounds `dream_alloc`, a looping start function, a 4 GiB memory: `dream up` exits 1 each time with `cannot start the active kernel …` and the rescue hint | **partly**: finding 3 (rescue still reads the stored file) |
| 5 | drsh runs as `shell.wasm`, reaches the system only through syscalls, sealed, embedded for rescue | `shell.rs`, `drsh/src/wasm.rs`, `session.rs:139` | `SHELLWASM=k-garbage.wasm LINE='"hi" \| str upcase' ./kern.sh none up` → boots, `HI`, stderr `dream: the shell is sealed: …/kernel/shell.wasm is not a shell signed for a Dream release, so the built-in shell runs` | proven. Note: `drsh::refusal` (the pre-check of a `shell.run` line) and `drsh::is_app_name` still run natively in the supervisor; they are pure checks and touch no system state. Apps run on native QuickJS through the `dream_shell.app` import, as documented. |

## Findings

- [ ] P1 `crates/dream/src/session.rs:359-407` (`update`/`fail`), `crates/drsh/src/lib.rs` `update_failed`: a fault fails every line of the socket message, not only the current line. A paste arrives as one message, so one update. A fault in its third line fails the first two with the same error, and their work is lost (the variable and the folder), although they ran without a fault. On dev the same paste with `panic-in-line` failed only the third line.
  Ran: `./paste.sh` (= `repro.sh 1`; `DREAM_FAULT=kernel-trap:boom`, one message `let w = 2\rmkdir kept\r"x" | save boom.txt\r`) →
  ```text
  --- item/F9-02
  ❯ let w = 2
  Error: dream::kernel::trap
    × the DreamKernel stopped with an error in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved
  ❯ mkdir kept
  Error: dream::kernel::trap
    × the DreamKernel stopped with an error in a system call of this line; …
  ❯ "x" | save boom.txt
  Error: dream::kernel::trap
  ❯ ls | get name      → empty list
  ❯ $w                 → Error: drsh::shell::variable_not_found
  --- dev/0.1.0 (panic-in-line:boom)
  ❯ let w = 2          (no error)
  ❯ mkdir kept         (no error)
  ❯ "x" | save boom.txt → Error: drsh::shell::internal
  ❯ ls | get name      → kept
  ❯ $w                 → 2
  ```
  (want: only `"x" | save boom.txt` fails; `$w` is 2 and `kept` exists. The message "in a system call of this line" is false for `let w = 2`, which makes no such call.) Evidence: `paste-trap.txt`, `paste-panic-dev.txt`.
  Fix: in the supervisor, split a `Keys` input at each line end and run one update (begin, shell update, finish) per line, so the snapshot and the commit are per line; or have the shell snapshot per line. Add an e2e test that pastes three lines and faults the third (all three fault kinds).

- [ ] P1 `crates/dream-kernel/src/session.rs:578-580` (`begin` clears `lost_park` on any input that is not a timer) with `:980-986` (`fs_resume`): after a kernel restart, a line that waits (`sleep`) in another session ends as a success with nothing saved, if any key was typed in that session during the wait. The prompt mark is green, there is no error, and the file the line saved is not there. This is a silent loss, the case `recover`'s own doc says must fail ("A line that waited in one of them was lost, and fails when its wait ends").
  Ran: `./sleeper3.sh trap` (= `repro.sh 2`; session A: `"slept" | save slept.txt; sleep 4sec`, then the keys `typed` during the wait; session B meanwhile: `"x" | save boom.txt` with `DREAM_FAULT=kernel-trap:boom`), 4 runs, the same each time →
  ```text
  --- session A
  ❯ "slept" | save slept.txt; sleep 4sec
    02:57    ~    took 4.0s          (no error; raw: \u001b[32m❯ = the success mark)
  ❯ typed^C
  ❯ ls | get name
  │ empty list │
  ```
  (want: an error for the lost line, as without the typed keys.) Control `./sleeper3.sh notrap`: `ls` gives `other.txt`, `slept.txt`. Evidence: `sleeper3-trap.txt`, `sleeper3-trap-raw.txt`, `sleeper3-trap-run1.out`, `sleeper3-trap-run2.out`, `sleeper3-notrap.txt`.
  Second part, same cause area: with no key typed (`./sleeper.sh trap`) the waiting line does fail, but with
  `Error: drsh::shell::files_changed × files changed by another session while this line waited; nothing was saved — run it again`.
  No session changed a file (B's line saved nothing). architecture.md names `dream::kernel::restarted` as the error for a line of another session hit by a restart. So the bullet "fails only the current line" also does not hold for a waiting line of another session, and the reason it gives is wrong.
  Fix: clear `lost_park` only in `fs_resume` (it already does), not in `begin`; return a distinct error for a lost park so the shell prints `dream::kernel::restarted`. Better: keep each parked line's changes where a new kernel can adopt them (in `Adopted`), so a waiting line survives the restart as the bullet asks. Add an e2e test: a waiting line in session A, keys typed, a kernel trap in session B.

- [ ] P1 `crates/dream/src/session.rs:170` with `crates/dream/src/home.rs:234-241` (`active_kernel`): `dream rescue` reads the whole stored kernel file, only to print the banner line. So a stored `kernel.wasm` that cannot be read to its end stops the rescue too, which is the one case rescue exists for. A FIFO there hangs `dream rescue` for ever; a link to `/dev/zero` (or a very large file) makes `dream up` and `dream rescue` read without a limit: my `dream up` run took 12 GB and the kernel's OOM killer ended it (`journalctl -k`: `Out of memory: Killed process 2877352 (dream-head) … anon-rss:12264400kB`). Do not rerun that one on a shared machine.
  Ran: `mkfifo fifo-kernel; TMO=20 ./kern.sh symlink:$PWD/fifo-kernel rescue` (= `repro.sh 3`) → `[… rescue] EXIT 124 after 20.04 s` (no ready line; `timeout` ended it). Want: `BOOTED`, as `./kern.sh k-garbage.wasm rescue` → `BOOTED in 2.49 s`, `Kernel:  built-in (rescue); the active kernel … is not started`.
  Fix: in rescue, only test that the path exists (`symlink_metadata`, as `stored_shell` does); never open it. In `up`, refuse a path that is not a regular file and cap its size (the built-in kernel is 0.85 MB) before `fs::read`. Add the FIFO case (Unix) to the rescue e2e test.

- [ ] P1 (docs that do not match the code) `docs/repo/testing.md:71`: still says `panic-in-line` panics "as a bug would"; `fault.rs:63-65` now makes it fail a host call (`Probe::FailLine`). `docs/repo/architecture.md:409` and `:474` point to `"Panics" in session.rs`; this branch deleted that section (`git show dev/0.1.0:crates/dream-kernel/src/session.rs | grep -n Panics` → `31://! # Panics`; `grep -rn "Panics" crates/` on the branch → nothing). `kernel.md` says "`DREAM_FAULT` (see `fault.rs`)", but the module doc of `fault.rs` lost the three panic points and does not name `kernel-trap`, `kernel-fuel` or `shell-fuel`. Fix: update testing.md, restore or redirect the "Panics" reference, list all the points in `fault.rs`.

## Fuel: what I measured

Build: the branch plus `fuel-log.patch` (7 lines in `Guest::invoke` that print the fuel each call used), binary `dream-fuel`; `repro.sh fuel`. Files: `fuel-lines.txt`, `fuel-fs.txt`.

| Line | Shell update fuel | Largest kernel call |
|---|---|---|
| `1 + 1` | 6.5e4 | 6.5e4 |
| `open big.txt \| lines \| uniq \| length` (131000 lines, 1 MiB) | 5.3e8 (0.27% of 200e9) | 3.0e7 (0.15% of 20e9) |
| `open big.txt \| lines \| wrap a` (the heaviest line I found that stays under the 1,000,000 step limit) | 1.59e9 (0.79%) | 3.0e7 |
| `… \| wrap a \| to json \| str length` (stopped by the step limit) | 7.3e8 | 3.0e7 |
| `fs.write` of a 1 MiB file | 6.4e7 | 1.48e8 in `begin` (0.74%) |
| `ls /home/many` with 9000 folders | 1.1e8 | 1.13e8 (0.57%) |
| `mkdir` of 1000 folders (4008 kernel calls) | 3.9e7 | 4.9e7 at 9000 entries (0.25%) |

- No normal heavy line comes near a cap: the step limit stops a line at under 1% of the shell cap, and no kernel call passed 0.75% of its cap. I could not exhaust fuel with any hostile line (deep nesting is stopped at 128 levels by the parser and by `value_too_deep`; long lines at 64 KiB).
- The caps do not bound time. A module that loops in `dream_alloc` burns 20e9 fuel in 34 s on this (loaded) machine; one that loops on `memory.grow` had not run out after 300 s (`kern.sh k-loop.wasm`, `kern.sh k-grow.wasm`). So the shell cap of 200e9 is minutes of wall time. Only a bug or a hostile stored kernel gets there, so this is P2 below.
- The fuel is per update, not per line: about 125 pasted lines at 1.6e9 each would pass 200e9, and then finding 1 fails them all. The fix for finding 1 (one update per line) also fixes this.

## Boot time and key latency (measured under the loop lock, load about 6; `keybench-locked.txt`, `repro.sh bench`)

| | dev/0.1.0 | item/F9-02 |
|---|---|---|
| banner `ready in` (debug build, 3 rounds) | 44, 49 ms (one outlier 3433 ms) | 926, 913, 919 ms |
| key echo p50, fresh session | 1.28, 1.30, 1.23 ms | 2.71, 1.73, 1.63 ms |
| key echo p50 after two heavy lines | 1.27 to 1.31 ms | 3.29 to 3.86 ms (p95 up to 10.7 ms) |
| `dream` RSS after boot | 26 to 29 MiB | 128 to 131 MiB |

Both regressed. Boot is about 20 times slower (Wasmtime compiles both modules at every start; there is no cache), which matches the "about a second" the docs now claim. A key costs 1.3 to 3 times more, and the cost grows with the shell's memory: each update copies the whole memory of `shell.wasm` for the snapshot (`shell.rs:213`), and WASM memory never shrinks, so one heavy line makes every later key in that session slower. Under load (load average 40+, other seats' suites) the item's boot took 6 to 8 s where dev took 0.1 s, because the compile is parallel. The contract has no number for either, so I list them as P2, but they are real and measured.

## P2 for the hardening backlog

- Boot: 44 ms → 920 ms, and RSS 27 → 130 MiB (table above). Fix idea: precompile at build (`Engine::precompile_module` in `build.rs`, `Module::deserialize` at boot) or Wasmtime's cache.
- Key latency: the per-update snapshot copies all of the shell's memory (`Guest::save`). Fix idea: snapshot only for inputs that can run a line (an Enter, a timer, a request), or use copy-on-write memory.
- `crates/dream/src/vm.rs:15,18`: the fuel caps bound work, not time (34 s for 20e9 in a tight loop, more than 300 s with `memory.grow`). One kernel call holds the kernel lock all that time, so every session waits. Consider epoch interruption next to fuel.
- `home.rs:234`: `dream up` reads a stored kernel of any size (see finding 3 for the rescue side).
- `kernel.rs:232` `take_over`: if the new instance cannot recover (store error, trap), the slot stays empty, every later call gives `Stop::Lost`, every session ends and new ones are refused, while `dream` keeps serving the page. Not run; a note. It should exit or say so in the page.
- Not run, a note: if the kernel stops after the store's `Commit` host call returned but before `finish` returns, the supervisor reports "nothing of the line was saved" for a line whose commit is durable.
- Not from this branch, found on the way (`floats.sh`, `repro.sh floats`): `result.value` of `shell.run` is not the float the shell holds for about 30% of floats with large exponents, and for some ordinary ones (`970034019735371.5` → `970034019735371.6`), on dev and on the branch alike (dev 875 of 2922 wrong, branch 788; no value that dev gets right is wrong on the branch; `text` is right on both). Worth its own backlog row.
- `crates/dream/src/vm.rs:205-211`: `Stopped::after` is a public wrapper that only calls the private `Stopped::of`; keep one. `shell.rs:195`: "A update" → "An update".

## UX notes

No page change in this item; I looked at terminal output only. The three fault errors read clearly when one line is typed alone (`dream::kernel::trap`, `dream::kernel::out_of_fuel`, `drsh::shell::out_of_fuel` with its help line), over the socket and through `dream run` (exit 1). The rescue banner line and the sealed-shell warning are clear. The wrong texts are in findings 1 and 2.

## Suite output

`mise exec -- python3 scripts/looplib.py lock -- bash -c 'cd .claude/worktrees/F9-02 && just check test'` (log: `suite.log`): exit 0. Rust: 45 test binaries, 453 passed, 0 failed, 0 ignored. Playwright: `70 passed (1.7m)`. The known flaky test did not fail. Test diff: only `tests/e2e/tests/kernel.rs` added; no assertion removed, no `#[ignore]`, no edit to `docs/PRD.md` or `docs/ROADMAP.md`.

## Earlier rounds

None (round 1).
