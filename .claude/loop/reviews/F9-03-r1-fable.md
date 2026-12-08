verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F9-03  round: 1  subject: item/F9-03@1c6937b

Seat: FABLE. Lens: adversarial. `v` below is the scratch folder's wrapper of the `verify-dream` helper (`target/review/F9-03-r1-fable/v`). Every finding below was run against the real
binary (`target/debug/dream` of the worktree at 1c6937b, kept as a copy in the
scratch folder). Rerun all of them with
`/home/danny/git/DreamOS/target/review/F9-03-r1-fable/repro.sh` (output:
`repro.out` next to it; the probe apps are in `apps/`; transcripts in
`verify/main/` and `verify/repro-<time>/`). Run it on an idle machine: F1 and F2 make
over 10,000 syscalls inside the 2 s app time limit.

## Done-when proof

Only what this lens pressed; the other seats prove the rest.

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `sys` API; each call checked against declared caps; clear error; every call limited and audited | `crates/dream-kernel/src/session/apps.rs`, `crates/dream/src/port.rs` | probe apps `leak`, `quiet`, `fan`, `wipe`, `hide` | **Not met**: `term.*` in an agent's session is not checked, counted or audited (F1); the limits are bypassed through child apps (F2); the audit can be emptied and its subject hidden (F3, F4). An app got no call or file it did not declare (see "What held"). |
| 2 | Documented versioned API, `/sys/apps.d.ts` | `docs/repo/syscalls.md` | `leak`, `rw` | Docs do not match the code for `/sys` paths (F5) |
| 3 | ABI declared; mismatch fails at load naming both versions | `crates/drsh/src/app.rs` `abi_error` | apps with `abi` 2.0, 1.2, 0.9, 99999.99999; `sys.app.run` of them | Met: ``the app `abia` needs the syscall ABI 2.0, but this kernel serves 1.0 to 1.1`` |
| 4 | Source readable, read-only | `crates/drsh/src/source.rs`, `sysfs.rs` | `save`, `rm`, `mv`, `cp`, `mkdir`, `touch` into `/sys/src`; RPC `fs.write`, `fs.remove`; `sys.fs.*` from an app | Met: every write path gave `read_only`; nothing changed |
| 5 | e2e tests; each hostile case ends with one error and a working session | `tests/e2e/tests/syscalls.rs` | suite (below) | Tests exist; none covers F1 to F4 |

## Findings

- [ ] P1 `crates/dream/src/port.rs:51` and `:57`: in a session with no terminal (an agent's: RPC, MCP, `dream run`), `term.write` and `term.read` return `no_terminal` before the kernel is asked (`self.console()?` runs before `self.ask(...)`). So the call is not checked against the app's capabilities, not counted against the 10,000 limit, and not audited. Ran (app `quiet`, `caps: []`, loops `sys.term.write("x")` and `sys.term.read()`): `v rpc shell.run '{"line":"quiet --n 6000"}'` → `value: {"no_terminal":12000}` (and `--n 20000` → `{"no_terminal":40000}` in `verify/main/`) (want: `denied` for each, since the app declares no `term`, and `limit` after 10,000). Then `open /sys/audit | where app == quiet | length` → `0` (want: one row per call; the contract says "Every call is limited and audited", and the docs say "The kernel audits every app syscall, allowed or not"). Fix: ask the kernel first (`self.ask(Call::TermWrite…)?`), then fail with `no_terminal` if there is no console, and audit that result; add an e2e case through RPC.

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:96-97,192`: the syscall count and the terminal output count are per process, and each child that `app.run` starts gets new ones (`calls: 0, output: 0`). One app call from the shell passes both limits by running children. Ran (app `fan`, `caps: ["term","app"]`, runs a child N times; `spew` writes 1,000,000 bytes with `term.write`; `busy` makes 5,500 syscalls): `v run 'fan --child spew --times 4'` → `one call of fan: 4000000 through spew`, `[ok]`, and the line's `raw` field in `verify/main/transcript.jsonl` is 4,000,142 bytes (want: `drsh::sys::limit` past 1,048,576 bytes; docs: "Terminal output: 1 MiB per app call"). `v run 'fan --child busy --times 2'` → `one call of fan: 11000 through busy`, `[ok]` (want: `limit` past 10,000; docs: "Syscalls: 10,000 per app call"). Only the time limit bounds the total. Fix: charge a child's calls and output to its ancestors too (or keep the counters on the root process of the line's app call), and add an e2e case with a parent that fans out.

- [ ] P1 `crates/dream-kernel/src/session/apps.rs:129-139` (`MAX_AUDIT` = 1000, `crates/dream-kernel/src/sys.rs:37`): an app erases its own record from the audit. The log keeps 1000 rows and one app call may make 10,000 calls; `proc.self` needs no capability. Ran (app `wipe`, `caps: ["fs.write"]`: one `fs.write`, then 1000 × `sys.proc.self()`): `v run wipe 'open /sys/audit | where call == "fs.write" and app == wipe | length' 'open /sys/audit | length' 'open /home/planted.txt'` → `done`, `0`, `1000`, `planted by wipe` (want: the write still in the audit). The same flood removes every other app's rows, denials too. Fix (one of): keep changes and denials in their own bounded log that reads and `proc.self` cannot push out; or fold repeats of the same (pid, call, subject, result) into one row with a count; or give each app call a share of the log. Add the e2e case.

- [ ] P1 `crates/dream-kernel/src/sys.rs:131-140`: the audit's subject is the path as the app typed it, cut at 40 characters, not the path the kernel used. An app picks a spelling that hides the file. Ran (app `hide`, `caps: ["fs.write"]`, from `/home`): `sys.fs.write("./././././././././././././././././././././../home/hidden.txt", "x")` and `sys.fs.remove("/tmp/../tmp/../tmp/../tmp/../tmp/../tmp/../tmp/../home/planted.txt")`, then `open /sys/audit | where app == hide | select call subject result` → `fs.write │ ././././././././././././././././././././… (1 bytes) │ ok` and `fs.remove │ /tmp/../tmp/../tmp/../tmp/../tmp/../tmp/… │ ok`; `ls /home` shows `hidden.txt` (want: `/home/hidden.txt`, `/home/planted.txt`). A relative path also has no folder in the row, so `notes.txt` names no file. Fix: audit the resolved absolute path (`path::resolve(cwd, …)`) when it resolves, cut from the left or not at all (a path is at most 4096 bytes); keep the typed text only for `bad_path`.

- [ ] P1 `docs/repo/syscalls.md:74,101,168` and `crates/dream-kernel/src/session/apps.rs:281,285`: the docs say paths are "as the shell takes them" and that `sys.fs` sees the line's files, but `sys.fs` does not see `/sys` at all, and two errors name the wrong path. Ran (app `leak`, `caps: ["fs.read"]`): `sys.fs.list("/")` → `["apps","config","home","tmp"]` (the shell's `ls /` has `/sys`); `sys.fs.stat("/sys")`, `sys.fs.read("/sys/apps.d.ts")`, `sys.fs.read("/sys/src/drsh/Cargo.toml")` → ``not_found `/sys/…`: it does not exist``. So an app cannot read the types file or the source tree that this item adds. Ran (app `rw`): `sys.fs.move("/home/a.txt", "/sys/a")` → ``read_only `/home/a.txt`: it is in /sys, which is read-only`` and `sys.fs.copy("/home/a.txt", "/sys/src/a")` → the same (want: the message names `/sys/a`, the path that is in `/sys`); `sys.fs.copy("/sys/src", "/home/srccopy")` → `read_only` (want: a copy, as `cp /sys/src ~/x` gives in the shell, or `not_found` to match `fs.read`). Fix: either serve `/sys` reads to apps (the views and `/sys/src`, with `audit` and `proc` still needed for `/sys/audit` and `/sys/procs`), or say in `syscalls.md` that `sys.fs` has no `/sys`; name `to` in the move and copy errors when `to` is the path at fault. Good news from the same run: `/sys/audit` and `/sys/procs` cannot be read with `fs.read` alone, so `audit` and `proc` are not bypassed through `/sys` paths.

## What held (tried and not broken)

- Capabilities: an app with `caps: ["fs.read"]` got `denied` for `audit.list`, `proc.list`, `clock.now`, `term.write`, `fs.write`, `app.run`, each audited. A child holds only what its parent holds. `login` and unknown names in `caps` fail the definition.
- Internal calls: I reached the glue's private `syscall` function from app code (see P2 below) and sent raw JSON to the host. `app.spawn` and `app.exit` were refused (`bad_argument`), so no process or capability was forged.
- `/sys` and the source tree: read-only through `sys.fs.write/mkdir/remove/move/copy` (also `/home/../sys/x`, `//sys//src/y`, `/sys/`), the shell (`save`, `rm`, `mv`, `cp`, `mkdir`, `touch`, relative paths from inside `/sys/src/drsh`), and RPC `fs.write` and `fs.remove`. MCP runs the same operations as RPC (`threat-model.md`); I did not drive it separately.
- After the call: a promise job that calls `sys.fs.write` after `run` returns never runs; no file, no row. A failed line undoes the app's writes (`halfway`: write, remove, throw → both undone).
- Nesting stops at 8: ``apps may run apps at most 8 deep``. `sys.app.run` of `ls`, `help`, `../leak`, `leak/main.ts`, `""` → `not_an_app`.
- ABI: 2.0, 1.2 and 0.9 fail at load and through `app.run`, both versions named. `abi: "1.0"` with a call fails with `drsh::sys::abi`.
- `proc.kill` of the app's own session ends it as `kill` does (`Session ended: killed by session 48.`); the next session works.
- A forged `throw new SysError("denied", "…\u001b[2J\n…")` prints one line with the control characters as `?`.

## P2 for the hardening backlog

- **Backlog f9-03-r1-01 is wider than its row says.** An app that made one file call and then waits in `term.read` blocks every other session's file lines, RPC `fs.*` calls, and the opening of any new terminal session, for as long as it waits; no time limit ends it, because waiting for keys is not app time. Ran (app `holder`: `sys.fs.list("/home")`, then `sys.term.readLine`): while it waited, `v rpc shell.run '{"line":"1 + 1"}'` took 0.1 s; `v rpc shell.run '{"line":"ls /home | length"}'` had no reply at 12 s; `v rpc fs.read '{"path":"/home/planted.txt"}'` took 10 s (it returned when `holder` was stopped); `v doctor` (opens a new terminal session) had no prompt at 10 s (0.5 s when no app waits). No data is lost, so P2 by the threat model, but a second browser tab or any agent hangs with no message while an interactive app is open. Suggest the row say so, and that the fix release the files while the app waits, or end the wait with `changed`.
- `crates/drsh-quickjs/src/glue.js`: app code reaches the glue's private functions through `Error.prepareStackTrace` and `CallSite.getFunction()`. Ran (app `stack`): frames `SysError, syscall, sysCall, …, run, apply, call`; the app then called `syscall('{"call":"app.exit","pid":1}')` itself. The host's parser refused every internal or malformed call, so nothing was gained, but these calls are neither counted nor audited, and the glue's header comment says the app cannot reach it. Delete or freeze `Error.prepareStackTrace` (and `Error.captureStackTrace`) before the app's code runs.
- `docs/repo/syscalls.md:173` and the error text "syscalls work only inside `run`, not while main.ts loads": `main.ts` runs again in the call's sandbox, with a port, so a top-level syscall that the app catches at load succeeds at call time. Ran (app `toplevel`: top-level `try { sys.fs.write("/home/toplevel.txt","x") } catch`): `toplevel` → `ok`, and the file is there. The load-time attempt (`ended`) is not audited. Either refuse syscalls until `run` starts, or fix the wording.
- `crates/dream/src/port.rs`: a syscall that fails before the kernel (`bad_argument` from the parser, `not_an_app` for a taken name after the kernel said `ok`) is not audited, or is audited as `ok`.
- The audit says `ok` for changes that the line later undid (`halfway`: `fs.write … ok`, `fs.remove … ok`, then the line failed and both were undone). A reader of `/sys/audit` cannot tell.
- `sys.proc.list()` lists app processes (`kind: app`) with ids, but `sys.proc.kill(<that id>)` gives `false`; `syscalls.md:90` says it "ends a process". Say that it ends sessions only.
- `crates/dream/src/console.rs:35` (not run; a race): a sandbox thread that outlives its call can pass `ask(TermWrite)` just before the call ends and reach `console.write` after `release()`. That sets `capturing` again, and the keys typed during the session's next line go to a buffer nobody reads, until the next app call ends. Check liveness under the console's lock, or do not set `capturing` in `write` for a process that has ended.
- The module doc of `crates/dream-kernel/src/sys.rs` ("For the terminal … it checks, counts and audits the call") is false for an agent's session until F1 is fixed.
- Capabilities are what `main.ts` declares, and an app with `fs.write` can rewrite any `/apps/*/main.ts`, its own too, to declare more for the next call. Nothing in this item promises consent, so this is a note for F6 or the PRD §11 work.

## UX notes

No screenshots viewed from this lens. Error texts read clearly; each hostile
case I ran ended with one `Error:` block and a working prompt (`1 + 1` → `2`).
The two wrong-path messages are in F5.

## Suite output

`mise exec -- just locked check test` in the worktree at 1c6937b, exit 0
(`/home/danny/git/DreamOS/target/review/F9-03-r1-fable/suite.log`):

- `just check`: finished, no errors.
- Rust (`cargo test --workspace`): 468 passed, 0 failed, 0 ignored. `tests/syscalls.rs`: 9 passed.
- Playwright: `70 passed (2.0m)`.
- The known flaky test `apps::the_apps_of_one_line_share_a_time_limit` passed.

No test tampering seen: the changes to `layout.rs`, `build_tools.rs` and
`system.rs` only add `/sys/audit`, `/sys/src` and `help [--source]` to the
expected lists. No stub markers in the diff.

## Earlier rounds

Round 1: none.
