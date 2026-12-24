verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F5-01  round: 1  subject: item/F5-01@79ed71b

Seat: SONNET. Lens: the contract. Evidence: `target/review/F5-01-r1-sonnet/`
(`repro.sh`, `run1.txt`, `run2.txt`). I did not run `just check`.

## Suite
Under the loop lock, in the worktree, after `cargo build -p dream`:
- `--test tools`: 7 passed.
- `--test apps`: 24 passed. `--test app_hardening`: 13 passed.
  `--test system`: 13 passed.

## Done-when proof
| # | Bullet | Evidence |
|---|--------|----------|
| 1 | Apps move to `/apps`; `main.ts` default `command(...)`; F2-06 sandbox | The host reader is gone (`session.rs` `app_names` and `app_source` read only `/apps`). The boot move is `boot.rs` `move_apps` and `home.rs` `old_apps`. Tests `the_boot_moves_...once` and `a_first_boot_moves_...too` pass. `app_hardening` (limits) passes with apps installed in `/apps`. |
| 2 | `ls \| my-tool --top 3`, args and flags | `a_tool_in_apps_runs_in_a_pipeline_with_args_and_flags` checks the table, `--top 3`, positional `2 --shout`, `--top=1`, a type error and an unknown flag. |
| 3 | Edit takes effect on the next call | `an_edit_to_main_ts_takes_effect_on_the_next_call`: an edit over `/rpc` and an edit with `save --force`, seen in another session too. |
| 4 | `help` and `which` show description, params, source; builtin vs app | `help_and_which_...`: exact `help` text, `which` gives `type` builtin or app and the path. |
| 5 | Syntax error points at the line | `a_syntax_error_points_at_its_line_in_main_ts`: `╭─[/apps/typo/main.ts:4:` and the source line, in drsh's error style. |
| 6 | No app takes a builtin's name; `apps` and `help` show why | `a_tool_at_apps_ls_does_not_load_while_ls_into_exa_works`: warning at session start, `apps` description, `help ls`, and `ls \| exa` works. Holds, except the false reason in the P1 below. |
| 7 | e2e coverage | All five named cases are in `tools.rs`. |

## Stubs and tampering
- The grep for todo, stub, ignore and similar found nothing in the diff.
- `docs/ROADMAP.md` and `docs/PRD.md` are untouched.
- Older e2e tests changed only in how they install apps (now through `/apps`).
  The one changed expected value is the `history | length` count in
  `apps.rs` (+1, for the `mkdir` that the install now runs in a session). That
  is explained and not a weakened assertion. No `#[ignore]` and no longer
  timeouts.

## Findings
- [ ] P1 `crates/drsh/src/commands.rs:1109` (`app_description`): I confirm the
  Fable P1. `apps` loads every tool under the line's shared 10 s app budget.
  When it is spent, a working tool is listed as
  `does not load: ... stopped ... time limit of 10 s together`, and the line
  exits 0. The code path is plain (`load_app` per name; only the interrupted
  name is returned as an error). Fix as Fable proposes: end `apps` with the
  time-limit error, and add the e2e test (five spinning tools plus one good
  one).

## P2 for the backlog
- P2-1 `crates/dream/src/home.rs:246` (`old_apps`): the first-boot move
  follows symlinks, as asked. `path.is_file()` follows a symlinked `main.ts`
  or app folder, and `File::open` reads it, so a host file outside
  `DREAM_HOME` is copied into `/apps` and then into the journal. I confirmed
  it by reading the code and by Fable's repro (`repro.sh` step 2). I rate it
  P2: only something that already writes the user's disk can plant the link,
  and the old per-call reader followed links too. The fix is
  `symlink_metadata` on the folder and on `main.ts`, with
  `did not move ...: it is a link`. It is cheap, so fix it with the P1.
- P2-2 The move reads every `main.ts` into memory before it moves any, with a
  limit of `fs::MAX_FILE`, not `drsh::MAX_SOURCE` (64 KiB). A file between
  the two moves in and then never loads. See Fable's P2-2.
- Fable's P2-3, P2-4 and P2-5 stand; I did not rerun them.

## UX
No screenshots (terminal-only item). The banner `Apps:` lines read clearly.
