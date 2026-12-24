verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-01  round: 1  subject: item/F9-01@d9e18202caacb1dcf67aa1e393734fd42b2a4e66

Seat: OPUS. Lens: correctness and the threat model.
Evidence folder: `target/review/F9-01-r1-opus/`. `repro.sh` there reruns every result
(`bash repro.sh suite|mutations|version`).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | Syscall dispatch with a capability check on every call | `crates/dream-kernel/src/session.rs` `impl Host for Line`: `dispatch` / `dispatch_fs` / `dispatch_text` | I paired each `Host` method with the `Syscall` it dispatches: 25 of 25, each its own call. A mutation that takes `FsWrite` out of `Caps::SESSION` turns `files::files_and_the_filesystem_have_size_limits` red with `Error: drsh::shell::denied × cannot reach \`one-mib.txt\`: this process does not hold the \`fs.write\` capability` (`capfswrite.out`) | Wired; the denied path works end to end. A removed check is never caught (P2-1) |
| 1b | Process and session table | `dream-kernel/src/proc.rs` | mutation `hangup` (no `hang_up` on kill) makes `system` kill tests red; mutation `maxsess` (64 to 65) makes the full-session test red | Proven |
| 1c | FS rules: paths, limits, F2-04 concurrency, over narrow storage host calls | `dream-kernel/src/{fs,path}.rs`, `host.rs` `Store` | mutation `filesize` red, `dotdot` red, `hostpath` red; `conflict` (`(false,false)` arm of `Mark::hits` returns false) turns 4 tests red: `files::a_line_that_changes_many_paths_conflicts_only_with_lines_in_its_folder`, `files::racing_copies_moves_and_removes_of_two_sessions_never_tear`, `store::the_concurrency_rule_holds_in_the_store`, `store::the_store_keeps_the_newest_10000_commits_and_history_lines` (`conflict-wide.out`) | Proven |
| 1d | Work and time budgets | `dream-kernel/src/budget.rs`, used by `drsh/src/{eval,app}.rs` | mutation `steps` (limit x4) red; `linetime` (10 s to 1000 s) makes `apps::the_apps_of_one_line_share_a_time_limit` red | Proven |
| 1e | Audit records | `dream-kernel/src/audit.rs` `record` (the journal), `Denials` | mutation `audit` (empty `keys` data) makes 5 `store` fault-injection tests red | Journal proven. Denials have no reader (P2-2) |
| 2 | `Host` is the versioned syscall ABI; drsh reaches the system only through it; the kernel implements it; the kernel reaches the supervisor only through host calls | `abi.rs` `Host`; drsh `lib.rs` `trait Host: dream_kernel::Host<Engine = dyn Engine>`; `host.rs` `HostCalls`, `Store`, `Clock`, `Terminal` | `grep` finds one `impl Host` (the kernel's `Line`). drsh has no `Instant`, `SystemTime`, `std::fs`, `std::env` or `thread`. In `crates/dream`, only `session.rs` (to build the `HostCalls`) uses the store, and the clock is used only by the clock host call, key salting, `main.rs` start timing and SQLite timestamps. The kernel has no `std::fs`, `net`, `env`, `process`, `thread`, `io`, `Instant` or `SystemTime` | Proven |
| 3 | `MAJOR.MINOR` on both interfaces; the kernel declares its range; one schema per syscall per version | `version.rs`, `abi::{VERSION,SUPPORTED,schemas,V1_0}` with a const assert, `host::{VERSION,SUPPORTED}`, `Kernel::boot` checks | mutation `abiver` (drsh needs ABI 2.0) refuses the boot, and every `shell` test goes red. **The host-call check runs the wrong way** (Finding 1) | Not proven for host calls |
| 4 | Builds for wasm32, no host I/O | `justfile` `wasm-check` covers `-p dream-kernel` | `just locked check test wasm-check`: exit 0. `crates.py` forbids every I/O crate for `dream-kernel` | Proven |
| 5 | Every e2e passes, no behavior change | n/a | suite: 435 Rust tests passed, 0 failed; Playwright 70 passed | Proven |

I compared the old and new supervisor code side by side:
- `Line::finish`, `update`, `fs_resume`, `lock_machine` and `lock_store` are the old code with `clock::` replaced by the `Clock` host call and `fault::hit` replaced by `Probe`.
- The probe points map one to one: `Accept`, `PanicInLine` at `Write`, `PanicInChange`, then `PanicInCommit` and `BeforeCommit`, then `AfterCommit`, then `disarm`.
- The lock order holds: machine, then store. `procs` and `denials` are leaf locks. `kill` holds `procs` across `hang_up`, which is only a `Notify::notify_one`, so it cannot deadlock.
- In `fs.rs`, the arithmetic now saturates and `parent_of` replaced the slicing, with the same bounds. `path::join` and `path::of` match the old inline code.

## Findings
- [ ] P1 `crates/dream-kernel/src/session.rs:207` (`Kernel::boot`), with `host.rs:38`: the host-call version check runs the wrong way.
  - For the host calls, the supervisor serves and the kernel needs. The code treats the supervisor's version as the need and the kernel as the server: `host::SUPPORTED.refusal("host calls", calls.version)`.
  - Under decision 0011 ("a minor version only adds", and point 7: "the same rules" for host calls), the code then:
    - refuses a supervisor that implements host calls 1.1 to a kernel built against 1.0, though 1.1 serves everything 1.0 has;
    - accepts a supervisor that implements only 1.0 under a kernel that needs 1.1, which would then make host calls the supervisor lacks.
  - The message also has the roles backwards ("host calls 1.1 is needed, but this kernel serves…").
  - Nothing tests either refusal. The syscall-ABI check (`abi::SUPPORTED.refusal("syscall ABI", S::ABI)`) is the right way round.
  - Ran `bash target/review/F9-01-r1-opus/repro.sh version`. It calls the same `Supported::refusal` that `Kernel::boot` uses:
    ```
    kernel knows 1.0, supervisor implements 1.1 -> refusal = Some("host calls 1.1 is needed, but this kernel serves 1.0 to 1.0")
    kernel needs 1.1, supervisor implements only 1.0 -> refusal = None
    ```
    Want: `None` for the first case, and `Some(..)` naming both versions for the second.
  - Fix:
    - Check that the supervisor serves the kernel's need: the supervisor declares the host-call versions it implements (a `Supported` in `HostCalls`), and boot refuses unless that set `serves(host::VERSION)`. Or, keeping one version, accept when `calls.version.major == host::VERSION.major && calls.version.minor >= host::VERSION.minor`.
    - Word the error "this kernel needs host calls X, the supervisor serves Y".
    - Fix the doc on `host::SUPPORTED` ("the versions of the host calls that this kernel can run on").

## UX notes
No visible change; this is a refactor. The only new user-facing text is the denied-capability error. Today it can appear only under a mutation. It reads cleanly and in the house style:
`Error: drsh::shell::denied × cannot reach \`one-mib.txt\`: this process does not hold the \`fs.write\` capability`, with the label `denied` (`capfswrite.out`).

## Suite output
`mise exec -- just locked check test wasm-check` in the worktree at d9e1820: exit 0.
- Rust: 44 test binaries, 435 passed, 0 failed. Playwright: `70 passed (34.5s)`.
- wasm-check: `cargo check -p dream-kernel -p drsh --target wasm32-unknown-unknown --locked` finished.
- The known flaky `apps::the_apps_of_one_line_share_a_time_limit` passed.

Mutation results (`mutations.log`). Each mutation was built with `cargo build -p dream` first, in a scratch worktree, under the loop lock:
- conflict: red (wide set, see 1c)
- filesize: red
- dotdot: red
- hostpath: red
- steps: red
- linetime: red
- hangup: red
- maxsess: red
- audit: red
- capfswrite: red
- abiver: red
- retention: red
- nodispatch: **green** (see P2-1)

## P2 for the hardening backlog
- P2-1: The suite cannot see a dropped capability check. Mutation `nodispatch` deletes `self.dispatch_fs(Syscall::FsWrite)?` from `fs_write`, and `--test files` stays green. This is expected while every session holds every capability, but nothing guards the "check on every call" rule from regressing. Add a guard that fails if a `Host` method stops dispatching. One option is a debug-build knob that opens a session without a named capability (as `fault.rs` does for crashes), with an e2e test that each syscall group is then denied.
- P2-2: `Kernel::denials()` (`session.rs`) has no caller anywhere. Denied syscalls are recorded and nothing reads them: no `/sys` view and no journal row. Today no call can be denied, so this is latent. Wire it to `/sys` or the journal when capabilities differ per process.
- P2-3: `fs_resume` checks `FsResume` before it takes `session.parked`. A process that lost `fs.write` while a line waited keeps its parked changes forever: they are never dropped, and a later `fs_end(Park)` replaces them silently. To fix, take `parked` first and drop it on denial. Latent: capabilities never change today.
- P2-4: The move deleted many invariant comments from `fs.rs`: the cases of `Mark::hits`, the `Undo` variants, `LineLog` fields, "Nothing between the change and its undo record can panic", "An error here would have lost the node", and the `Node` clone bound. The moved file counts as new to the comment gate, so these went rather than being re-allowed. The module doc keeps a summary, but the per-case reasoning of the concurrency rule is gone. Not a gate issue; a loss of reasoning a later fixer needs.
