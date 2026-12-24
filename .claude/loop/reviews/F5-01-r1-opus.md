verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F5-01  round: 1  subject: item/F5-01@79ed71b

Seat: OPUS. Lens: correctness and the threat model. This file holds only
what I ran or read. I did not run the suite (the loop lock was held by
`just check test` for nine minutes; the Sonnet seat runs the e2e tests),
and I did not prove the done-when bullets one by one.

Evidence: `target/review/F5-01-r1-opus/` in the main checkout.
- `repro.sh`: reruns every finding below with the worktree's debug build
  (`dream 0.1.0 (2026-12-06 79ed71b)`, built with
  `cargo build --locked -p dream` under the loop lock). Run
  `sh target/review/F5-01-r1-opus/repro.sh` (about 40 s). It starts and
  stops its own Dreams by pid, each on a fresh `DREAM_HOME` under `work/`,
  and seeds them through the old host folder, so it tests the move too.
- `transcript.txt`: its output from my run.

## Summary

- **Fable's P1 is real, and it is wider than the line budget.** `apps`
  turns every error from `load_app` except Ctrl-C into a `does not load`
  description. Errors that are about the line or the process, not the
  tool, also land there. I show the `drsh::app::busy` case in a fresh line
  that has its full 10 s left. One P1, which absorbs Fable's.
- **Symlinks in the old host folder (home.rs:246): confirmed.** I rate it
  P2, like Fable did.
- **New P2: a failed rename brings deleted apps back.** If the old folder
  cannot be renamed, every boot moves its apps again, so an app the user
  deleted in Dream comes back.
- **What held:** the move is one transition after the boot transition. A
  crash between the commit and the rename gives `Already` on the next boot,
  with no duplicate and no loss. A name taken in `/apps` keeps Dream's own
  copy. A store error fails the boot before anything is renamed. Apps
  cannot import modules (`compile.rs:210`), so moving only `main.ts` loses
  nothing. Every writer goes through `Line::finish` (lines, `/rpc`, `/mcp`),
  and after its commit `finish` takes a new apps snapshot whenever a path
  under `/apps`, `/apps` itself or `/` changed. On a failure or a reload it
  keeps the last committed snapshot or takes a new one
  (`session.rs:707-775`). So a line that does not hold the machine never
  runs an uncommitted `main.ts`.

## Done-when proof

Not done by this seat, apart from what my repro touched:

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | Apps move into `/apps`, run under the sandbox | `session.rs` `move_old_apps`, `boot.rs` `move_apps` | `repro.sh` steps 1 to 3: the banner says `moved 5 apps into Dream's /apps`, and `"a b c" \| wordcount` gives `3` | works; see the two P2s |
| 4 | `help <tool>` shows the description and source | | `help wordcount` gives `wordcount: Count words … Source: /apps/wordcount/main.ts` | works |

## Findings

- [ ] P1 `crates/drsh/src/commands.rs:1099` (`app_description`, the catch-all at line 1109): `apps`
  says that a working tool `does not load` whenever `load_app` fails for a
  reason outside the tool. The only error it lets through is Ctrl-C
  (`INTERRUPTED_NAME`). It also turns these errors into descriptions:
  `drsh::app::time_limit` when the line's budget is spent (Fable's case),
  `drsh::app::busy` when `MAX_STUCK` (4) stopped calls of any session are
  still in a native built-in, `drsh::app::no_engine`, and `Crashed`. The
  line then exits 0 with a false table, while `help` and a call of the
  same tool give the error itself.
  Ran: `sh target/review/F5-01-r1-opus/repro.sh`, step 1. `/apps` holds
  `wordcount` and four tools `s1`..`s4`, whose top level is
  `"a".repeat(1.6e7).indexOf("a".repeat(5e4) + "b")`:

  ```text
  ❯ "a b c" | wordcount
  3
  ❯ apps | where name != wordcount | length       (10024 ms; leaves 4 stuck threads)
  4
  ❯ apps | where name == wordcount | to json      (a new line, with its full 10 s)
  [ { "name": "wordcount",
      "description": "does not load: the app `wordcount` did not start: 4 app calls that were stopped (at their time limit or with Ctrl-C) are still stuck in a long built-in function, and no more may run until one ends", … } ]
  [exit 0]
  ❯ help wordcount
  Error: drsh::app::busy
  ❯ "a b c" | wordcount
  Error: drsh::app::busy   help: try again in a while
  ```

  Want: the contract says that `apps` shows why a tool does not load.
  `wordcount` loads, and `help` says so once the stuck threads end. Here
  `apps` answers `does not load` with exit 0. An agent (F5-02's workflow)
  that trusts it would rewrite a good tool. Any session can cause this
  for every other session, with four tools that are slow at the top
  level.
  Fix: in `app_description`, keep `does not load: …` only for errors about
  the tool itself: `syntax`, `bad_definition`, `failed` (thrown), the
  tool's own `memory_limit`, and `time_limit` when `by_line` is false. For
  every other error (`time_limit` by the line, `busy`, `no_engine`,
  `interrupted`), return `Err(e)` so the whole `apps` line fails. The
  error tells the user to try again. An allowlist of the tool's own
  errors, not a denylist, keeps later error kinds out of the table. Add an
  e2e test for each case: the line budget (five spinning tools and one
  good one, as Fable proposes) and `busy`.

## P2 for the hardening backlog

- P2-1 `crates/dream/src/home.rs:246` (`old_apps`): the first-boot move
  follows symlinks. I confirm Fable's P2-1 and rate it P2 too.
  Ran: `repro.sh`, step 2. `leak/main.ts -> $WORK/outside/secret.txt` and
  `leak2 -> $WORK/outside/dir`:

  ```text
    ➜  Apps:    moved 2 apps into Dream's /apps: leak, leak2
  ❯ open /apps/leak/main.ts
  SECRET-OUTSIDE-DREAM-HOME
  ❯ open /apps/leak2/main.ts
  SECRET-IN-OUTSIDE-DIR
  ```

  Only a process that writes the host disk as the user can plant the link,
  and nothing inside Dream (a line, an app, `/rpc`, `/mcp`) can write the
  old folder. Dream also never recreates the folder after it renames it.
  So this is the user's own trust, and it happens once. Following a link
  is also what a user who symlinked a tool from a checkout expects; the
  move freezes a copy. Fix: check `symlink_metadata` on the folder and on
  `main.ts`, and refuse a link with `did not move \`x\`: its main.ts is a
  link; copy the file in`. Then the boot names every host file it copies
  in. Opening with `O_NOFOLLOW` also closes the gap between `is_file` and
  `open`: a `main.ts` swapped for a FIFO in that gap blocks the boot in
  `File::open`.

- P2-2 `crates/dream/src/session.rs:269` (`move_old_apps`) and
  `home.rs:270` (`retire_old_apps`): if the rename fails, every boot runs
  the move again. An app the user deleted in Dream then comes back. The
  banner says `the next boot tries again`, but a retry is only safe for the
  rename, not for the move.
  Ran: `repro.sh`, step 3. The rename fails because `apps.moved` through
  `apps.moved-1000` all exist. Real causes are a read-only or bind-mounted
  `computers/default`, or, on Windows, another process with its working
  folder inside `apps`:

  ```text
    ➜  Apps:    moved 1 app into Dream's /apps: gone
                the old folder …/apps keeps its name (… has no free name of apps.moved); the next boot tries again
  ❯ rm --recursive /apps/gone; ls /apps | get name
  empty list
  (restart)
    ➜  Apps:    moved 1 app into Dream's /apps: gone
  ❯ ls /apps | get name
  │ 0 │ /apps/gone │
  ```

  No data is lost: the move never overwrites, because a changed copy in
  `/apps` stays as it is. Fix: if the journal already has a `move-apps`
  input, a later boot only retries the rename and moves nothing. Or the
  first move writes a marker. Also, `apps.moved-1000` is a strange limit
  for a rename that happens once.

- P2-3 (Fable's P2-3, seen again): in step 1, the first `apps` took
  10,024 ms and held the machine for the whole time. `apps` loads every
  tool to read its description. A cache of descriptions by `main.ts` text
  would make both this and the P1 rarer, but the P1 fix above is still
  needed.

## UX notes

No screenshots viewed (correctness seat). The banner's `Apps:` lines read
clearly. The `keeps its name (…)` line prints the full host path without
`~`, while the line before it uses `~` (`home.rs:278` and `:281` format with
`display()`, not `banner::tilde`).

## Suite output

Not run by this seat. The loop lock was held by another `just check test`
for about nine minutes before my build could start. CI runs on the branch.

## Earlier rounds

Round 1.
