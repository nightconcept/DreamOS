verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F5-01  round: 1  subject: item/F5-01@79ed71b

Seat: FABLE. Lens: adversarial (anything that can write `/apps`, and the
first-boot move of the old host folder). This file holds only what I ran. I
did not prove the done-when bullets and I did not run the suite: another
item's `just ready` held the loop lock while I worked.

Evidence: `target/review/F5-01-r1-fable/` in the main checkout.
- `repo/`: a clone of `item/F5-01@79ed71b`, built with
  `cargo build --locked -p dream` under the loop lock.
  `repo/target/debug/dream --version` prints `dream 0.1.0 (2026-12-06 79ed71b)`.
- `repro.sh`: reruns every finding below. Run
  `sh target/review/F5-01-r1-fable/repro.sh` from the main checkout (about
  90 s; it starts and stops its own Dreams, each on a new `DREAM_HOME` under
  `work/`).
- `transcript.txt`: its output from my run.
- `work/lib.sh`, `work/rpc.py`, `work/ws.mjs`: the helpers (`dream run`, one
  `/rpc` call, raw bytes from `/ws/terminal`).

## Summary

- **The name rules held.** No app I wrote ran in place of a builtin, a
  keyword or a topic.
- **The output held.** No escape from a `main.ts` reached the terminal.
- **Hot reload held.** A line always ran the `main.ts` that the filesystem
  had, also after a line that failed and rolled back.
- **One blocking finding.** `apps` reports a working tool as `does not load`
  when other tools use up the line's 10 s of app time.
- **Five P2s.** They are below, under the backlog heading. The symlink one is
  the closest to a blocker; I explain there why I rate it P2.

## Done-when proof

Not done by this seat (see the top). What I saw on the way:

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | Apps move from the host folder into `/apps` | `home.rs:238`, `boot.rs` `move_apps` | `repro.sh` steps 2 and 3 | moves, renames the folder to `apps.moved`; see P2-1 and P2-2 |
| 3 | An edit takes effect on the next call | `session.rs` `apps_changed` | `open /home/v2.ts \| save --force /apps/t1/main.ts; t1` gave `t1-v2` | works, in the same line too |
| 4 | `help`/`which` show description, params, source | | `repro.sh` step 1: `help wordcount` | works |
| 6 | `/apps/ls` does not load; `apps` and `help` show why | `commands.rs:1099` | `repro.sh` step 6; `help ls` adds the `Note:` | works; but see the P1 for a false "why" |

## Findings

- [ ] P1 `crates/drsh/src/commands.rs:1109` (`app_description`): `apps` gives
  a wrong value. It loads every tool to read its description, and all those
  loads share the line's 10 s app budget. Once the budget is spent, every
  later tool gets the budget error as its description. A tool that works is
  then listed as `does not load`, with a reason that is false: it was never
  started, so it was not "stopped".
  Ran: `sh target/review/F5-01-r1-fable/repro.sh`, step 1. `/apps` holds five
  tools `a1`..`a5` whose `main.ts` starts with `while (true) {}`, and a
  working `wordcount`:

  ```text
  ❯ "a b c" | wordcount
  3
  [exit 0]
  ❯ apps | where name == wordcount | to json
  [
    {
      "name": "wordcount",
      "description": "does not load: the app `wordcount` was stopped: the apps of this line ran past their time limit of 10 s together",
      "modified": "2026-12-06T15:25:22-08:00"
    }
  ]
  [exit 0]
  ❯ help wordcount
  wordcount: Count words
  ```

  Want: `Count words` as the description, or an error for the line. The item
  says `apps` shows why a tool does not load; here it shows a reason for a
  tool that loads. An agent that discovers tools with `apps` (the F5-02
  workflow) is told that a good tool is broken. The line exits 0, so nothing
  marks the table as incomplete.
  Fix: when the line budget is spent, end `apps` with the
  `drsh::app::time_limit` error, as it already does for Ctrl-C
  (`INTERRUPTED_NAME` at line 1108). Keep `does not load: …` for a tool's own
  2 s limit only. Add an e2e test with five spinning tools and one good one.

## P2 for the hardening backlog

- P2-1 `crates/dream/src/home.rs:246` (`old_apps`): the first-boot move
  follows symlinks. `path.is_file()` and `File::open` follow a symlinked
  `main.ts` and a symlinked app folder, so the boot copies a host file from
  outside `DREAM_HOME` into `/apps`. It is then in the journal, and any agent
  with the token reads it.
  Ran: `repro.sh`, step 2:

  ```text
  lrwxr-xr-x  … leak2 -> $S/work/outside/dir
  lrwxr-xr-x  … main.ts -> $S/work/outside/secret.txt
    ➜  Apps:    moved 2 apps into Dream's /apps: leak, leak2
  {"value": "SECRET-OUTSIDE-DREAM-HOME\n", "text": "SECRET-OUTSIDE-DREAM-HOME\n"}
  {"value": "SECRET-IN-OUTSIDE-DIR\n", "text": "SECRET-IN-OUTSIDE-DIR\n"}
  ```

  Why P2 and not P0: only something that already writes the host disk as the
  user can plant the link, and nothing inside Dream (a line, an app, `/rpc`,
  `/mcp`) can. The threat model gives that the user's own trust. The old code
  also followed these links on every call. The orchestrator may rate it
  higher: the result is a host file outside `DREAM_HOME` inside Dream.
  Fix: use `symlink_metadata` for the app folder and for `main.ts`, and keep a
  link out with `did not move … : it is a link`.

- P2-2 `crates/dream/src/session.rs:269` (`move_old_apps`): the boot reads
  every `main.ts` of the old folder into memory (up to 1 MiB each) before it
  moves any. It also fills Dream's filesystem to its limit, and prints one
  banner line for each app it left.
  Ran: `repro.sh`, step 3, with 600 apps of 1 MiB:

  ```text
  banner:      593 lines, 585 of them 'did not move'
    DREAM v0.1.0 (2026-12-06 79ed71b)  ready in 796 ms
  ❯ open /apps/big0000/main.ts | save /home/copy.ts
    × Dream's filesystem is full (the limit is 16 MiB)
             662978560  maximum resident set size
  ```

  Boot time is fine. Fix: read and move one app at a time, refuse a `main.ts`
  above `drsh::MAX_SOURCE` (64 KiB; a bigger one never loads anyway), and cut
  the banner list after a few lines.

- P2-3 `crates/drsh/src/commands.rs:1077` (`apps`): `apps` runs the top-level
  code of every tool, and it holds the machine for the whole time. Five
  spinning tools make each `apps` take 10 s, and every other session waits.
  Ran: `repro.sh`, step 1b:

  ```text
  ❯ apps | length
  6
  terminal session: `ls /apps | length`, typed 1 s after the agent ran `apps`, took 8.9 s (1.1 s of it are fixed waits of ws.mjs)
  ```

- P2-4 `crates/drsh/src/lib.rs:607`: each folder of `/apps` with a taken name
  gives one warning at every session start, and the case rule makes many
  such names (`HISTORy`, `HISTOrY`, …). An agent can fill every new terminal
  with warnings.
  Ran: `repro.sh`, step 4:

  ```text
  200 folders written over /rpc
  a new terminal session starts with 204 lines, 45753 bytes; 200 are warnings
  ```

  Fix: one line after the first few, such as `… and 197 more; run apps`.

- P2-5 (the store, not new in this item): each edit of a `main.ts` stays in
  the journal whole; the retention is 10,000 commits, not bytes.
  Ran: `repro.sh`, step 5: `100 edits in 6.2 s`, `dream.db: 107139072 bytes`
  for one 1 MiB file. Backlog row `f3-01-r1-01` may already cover it.

## What I tried that held

Each line is from a run (`repro.sh` step 6, or the command given).

- **Builtin, keyword and topic names.** Folders `ls`, `Ls`, `LS`, `apps`,
  `Apps`, `help`, `which`, `let`, `Let`, `true`, `each`, `str`, `date`,
  `agents`, `paths`: `apps` marks every one `does not load`, and `ls`, `apps`,
  `help` and `which` ran the builtin. Names are ASCII only (`is_app_name`), so
  Unicode look-alikes, dots and spaces are never apps.
- **A `name:` that differs from the folder.** `/apps/mism` with
  `name: "ls"` gives `drsh::app::bad_definition`, `the two names must be the
  same`.
- **Escapes.** A description, a param description and default, a thrown
  message, the return value and a raw ESC in the source of a syntax error:
  after `apps | get description`, `help esc`, `synt`, `thr` and `esc`, the
  terminal socket carried no `ESC ]`, `ESC [2J`, C1 CSI or BEL of mine (each
  became `?`).
- **Hot reload and rollback.** `open /home/v9.ts | save --force
  /apps/t1/main.ts; t1; open /nope` fails and rolls back; the next `t1` gave
  `t1-v2` and the file was v2. `mv /apps/shout /home/shout` made `shout`
  unknown at once, and moving it back made it run again.
- **Limits.** A `while (true) {}` tool stops at 2 s (`help spin1` took
  2.0 s). A 1 MiB `main.ts` gives `is too big … at most 65536 bytes`.

Notes, not run as findings:

- Words that are not taken yet load as apps: `in`, `it`, `if`, `else`,
  `exit`, `new`, `tool`, `def`, `do`. `in` is reserved after `let` and as a
  block parameter. F5-02 adds `new tool`; an app `/apps/new` made before then
  will stop loading.
- U+202E (right-to-left override) in a description reaches the terminal
  as is. Strings elsewhere do the same, so this is not specific to apps.

## UX notes

No screenshots viewed. In an 80-column session the `apps` table cuts the
reason (`does not load: \`ls\` is a builtin, an…`); `help ls` shows it whole.

## Suite output

Not run by this seat (see the top).

## Earlier rounds

Round 1.
