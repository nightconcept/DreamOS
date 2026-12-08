# F9-04 round 1, SONNET seat (lens: the contract)

Verdict: CHANGES_REQUESTED
Fix class: sonnet (add tests, small docs/script fixes; no redesign)

Limit of this review: I could not run the swap/abi e2e tests. Every run waited on the
loop lock (held by `just check test-full`) for about an hour, so I stopped my waiter. All
findings below come from reading the diff and the code. `target/review/F9-04-r1-sonnet/repro.sh`
reruns the tests and the greps. Another seat, or the merge's suite, should supply the run.

## Bullets

1. Port takes the module plus a receipt; admin capability; audited. Code: `rpc.rs`
   (`kernel_op`, `ADMIN_HEADER`), `mcp.rs` (`dream_kernel_stage`), `swap.rs::stage`.
   The token guard runs first, then the `Dream-Admin` header is compared in constant
   time against `DREAM_HOME/admin` (own file, 0600 via `owner_only`). Refusals (no admin,
   bad receipt) are audited before and after the checks. Tests exist for RPC and MCP
   (`staging_needs_the_administrator_capability...`, `the_mcp_tool_stages...`). Looks done.
2. `just kernel-release`. `scripts/kernel_release.py` builds, runs the full suite with
   `DREAM_TEST_KERNEL`, runs the golden tests per version, writes receipts bound to the
   SHA-256. The supervisor checks format, module, sha256, suite pass and golden per served
   version (`check_receipt`). No test drives the recipe (the implementer says so);
   see finding F2.
3. Checks: host-call version (`dream_kernel::host::refusal`), ABI vs the shell and vs
   installed apps, golden per version, shadow replay with `MemStore`, `StillClock`,
   `NoTerminals`, no `Probe` faults, no session store. The replay has no real effects by
   construction (own in-memory store; supervisor `None`). Override must name exactly the
   stopping apps and is audited in the outcome. Wrong ABI and replay mismatch have tests.
   Override and host-call mismatch have none (F1).
4. Activation: `Shared::reserve` holds new `Begin`/`Open`, `at_boundary` waits for `Export`
   to succeed, `hand_over` drops the old instance (fence), migrates, falls back to the old
   module if migrate fails. Test `input_typed_while_a_kernel_swaps...` queues 20 lines.
   Sound by reading.
5. Watch and rollback: `take_over` rolls back to `good` during the window, health check in
   `stage_kernel` and a watcher thread, builtins `kernel status|rollback`, port ops. Tests
   for health-check failure, trap in the window and manual rollback. A hang (fuel) and a
   bad migrate share the same code paths but have no test.
6. Shell swap: signature checked first (`stage_shell`), receipt, ABI, shadow replay, swap,
   watch, rollback. The release key is `DREAM_RELEASE_PUBLIC_KEY` (build time) plus the
   public test key only under `cfg!(debug_assertions)`. Tests: signed swap, unsigned and
   forged-signature refusals. See F3, F4.
7. e2e list in the contract: good swap with live sessions, rule change, no receipt, wrong
   ABI, replay mismatch, automatic rollback, signed shell, unsigned shell: all present, none
   ignored, nothing tampered (no ROADMAP/PRD edit, no `#[ignore]`, no TODO/stub hits in
   the diff).

## Findings

- F1 (P1) The administrator override and the host-call-version check have no test, and
  neither has a bad-migrate rollback or a fuel-hang rollback. The contract says "An
  administrator override must name the apps that would stop working, and it is audited"
  and "rolls back if the new kernel traps". If `stage_kernel`'s override branch were
  deleted, no test goes red. Add e2e tests: (a) a candidate that drops an ABI that an
  installed app needs (a fixture that serves only a major the shell also needs, or an app
  declaring that ABI), refused without `override`, refused with a wrong list, accepted
  with the exact list, outcome in `kernel status | get log`; (b) a fixture whose host-call
  version differs; (c) a fixture whose `migrate` fails (the old kernel must keep running,
  sessions kept). Note that with the current ABIs (shell needs 1.1, `serves` accepts any
  lower minor of the same major) I could not find a candidate that reaches the override
  branch without a new fixture, so check that it is reachable at all.
- F2 (P1) `just kernel-release` was run once, wrote `fail` receipts, and no test or CI step
  runs it again. The receipt is the root of the "no matching receipt" rule, so a
  regression in the script (the regex that counts `test result`, the nextest `Summary`
  pattern, the `abi_<maj>_<min>_` filter) silently yields wrong receipts. Run it for the
  panel, and add a cheap test (for example a Python test of `run_tests` parsing and
  `golden_versions`, or a recipe check in `just lint`).
- F3 (P2) The shell receipt claims "suite pass" for a shell that the suite never ran:
  `kernel_release.py` sets only `DREAM_TEST_KERNEL`; the built-in shell runs in the
  suite. The same suite result is written into `shell.receipt.json`. Either run the suite
  with the candidate shell (a `DREAM_TEST_SHELL`) or say in the receipt/docs that it
  covers the kernel only.
- F4 (P2) The swap tests stage the shell and the kernel built from the same source as the
  built-in ones (`built_shell()`, `built_kernel()`). The signed-shell test therefore
  proves the path but not that a different shell takes over (only `source: staged`). Add
  a differing shell fixture (like the kernel fixtures) and assert a visible change, and
  test the shell paths that have none: shell auto-rollback on trap/health failure,
  shell ABI refusal, shell shadow-replay refusal.
- F5 (P2) Debug builds trust a test release key whose secret is in the repo
  (`tests/e2e/src/swap.rs`), and `just build`/`just dev` make debug builds. In those, an
  administrator holding `DREAM_HOME/admin` can sign and stage any shell. Gated by
  `cfg!(debug_assertions)`, documented in the threat model, and a release build is
  clean (`option_env!` only), but the "admin alone is not enough" promise does not hold
  for debug builds. Accept it in a decision record, or make the test key opt-in by an
  env var that only the e2e harness sets.
- F6 (P2) Receipts are unsigned JSON: an administrator can write a receipt by hand
  (matching sha256, `golden` all `pass`). That fits the "administrator" trust level, but
  the contract line "refuses a kernel that has no matching receipt" then guards only
  against mistakes. State it in the threat model.
- F7 (P2) A user's own terminal line (`kernel rollback`, `--shell`) can roll back the
  kernel or the shell without the administrator capability (agent clients are refused;
  browser clients are not). It only returns to a build that was already admitted, and it
  is audited as `session N`, but it lets any user undo a security-relevant swap. Confirm
  this is intended; the contract says "builtins and port operations", so it may be.
- F8 (P2) `Manager::keep` failing (disk write) after activation only prints to stderr;
  the audit still says `activated`, and the module is lost at the next restart. Put the
  failure in the outcome.

## Comment pass

No stale or misleading comments found in `swap.rs`, `kernel.rs` or `rpc.rs`.
