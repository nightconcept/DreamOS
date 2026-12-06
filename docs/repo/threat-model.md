# MVP threat model

Severity rules for reviews of v0.1.0. They tell the reviewer what blocks an
item and what goes to the hardening backlog. PRD §11 covers the full security
model after the MVP.

## Who Dream trusts in the MVP

- One user runs `dream` on their own machine. The page and the agent port
  listen on localhost by default.
- The user, and agents the user connects, type lines and write apps. That
  code is untrusted: it can be wrong or hostile. It still comes from the
  user's own session, not from strangers on the network.
- drsh parses and runs shell lines natively in Rust, with limits on nesting
  and input size. App code (TypeScript in `/apps`) runs in the QuickJS
  sandbox, which is the boundary for untrusted code.
- `--host` with a non-loopback address is outside this model. The docs say
  that it exposes an unauthenticated terminal.

## Severity

| Level | Means | Examples |
|---|---|---|
| **P0, blocks** | Untrusted code gets more authority than a line has, or the user's data is corrupted or lost | Reaching host I/O, the host filesystem or the network; calling `sys` from app code; changing a sealed builtin; an app changing its caller's values; corrupting saved values; losing saved state or variables; a crash that loses data |
| **P1, blocks** | Wrong results, or a break in determinism | A command gives a wrong value; a value does not survive a round trip; app code reads the real clock or randomness; a spec bullet is not met; a session must reconnect to recover |
| **P2, does not block** | Denial of service from the user's own input or resources, and polish | A crafted line or many sessions slow or stop the server, if no data is lost; resource caps; host time zone leaks; cosmetic gaps |

Rules:

- A crash that only stops service (the process exits, and the data on disk is
  intact on restart) is P2. A crash that loses or corrupts data is P0.
- Every P2 a reviewer finds goes to "Hardening backlog" below, with the item
  and review that found it. The orchestrator adds it there when it merges the
  item.
- Items F3-03a to F3-03d clear the backlog before agents connect over the
  network port (F4), because F4 raises the exposure.

## Hardening backlog

| From | Finding | Closed by |
|---|---|---|
| F2-06-pre r2 | No cap on sessions; each session reserves a 256 MiB stack (908 of 1,000 sockets reached the prompt) | F3-03b · a_65th_session_is_refused_with_a_clear_message |
| F2-06-pre r2 | Local-time `Date` methods use the host time zone | F3-03c · local_time_in_an_app_uses_the_recorded_offset_not_the_host_time_zone |
| F2-06-pre r1 | A deterministic time budget: the app call time limit uses a real clock inside drsh |
| F2-06-pre r1 | Block `eval` and `Function` when apps get the PRD §5 safety profile | F3-03c · eval_and_function_constructors_are_blocked_in_an_app |
| F2-01 r2 | The prompt repaint moves up a fixed number of rows: it is wrong after a resize during a waiting wrapped line | F3-03d · the_green_mark_lands_on_the_right_row_after_a_resize_that_unwraps_the_line, the_green_mark_lands_on_the_right_row_after_a_resize_that_wraps_the_line, no_mark_is_repainted_when_the_line_has_scrolled_off_the_screen, the_green_mark_lands_on_the_right_row_when_the_new_width_divides_the_line, the_green_mark_lands_on_the_right_row_when_the_line_filled_its_last_row |
| F1-06 r2 | With `--host ::`, the banner shows `localhost`; a `port` in `config.toml` also needs `DREAM_PORT` for the healthcheck | F3-03d · host_double_colon_shows_the_ipv6_loopback_as_its_local_url, container_is_healthy_with_the_port_from_config_toml, dream_writes_the_port_it_listens_on_to_home_port |
| F1-09 r1 | WebGL-only browser tests skip silently if SwiftShader stops working on CI; skip only when `CI` is unset | F3-03d · requireWebgl in look.spec.mjs fails on CI instead of skipping (checked by running with `CI=1` and no WebGL) |
| F2-02 r2 | No cap on total session variable memory: a session can add about 16 MB per line without bound | F3-03b · the_session_variables_together_stay_under_16_mib |
| F2-02 r2 | Float arithmetic still yields `Infinity`/`NaN` (only literals are rejected); these have no JSON form and must be handled before the F2-06 app boundary | F2-06 · infinity_and_nan_cross_the_app_boundary |
| F2-02 r2 | `[1] == [1.0]` is false while `1 == 1.0` is true | F3-03a · an_int_equals_the_same_float_inside_lists_and_records |
| F2-02 r2 | The per-line panic guard has no test (no input reaches it); it cannot catch a stack overflow | F3-03b · a_panic_in_a_line_is_one_error_and_undoes_the_line |
| F2-02 r1 | `[1, , 2]` and `{a: 1,,}` are accepted (repeated commas skipped) | F3-03a · two_commas_in_a_row_are_an_error |
| F2-02 r1 | Evaluation runs synchronously on a tokio worker thread (bounded by the work limit: 13 ms release, 64 ms debug) | F3-03b · more_running_lines_than_cores_do_not_stop_the_server |
| F2-02 r1 | `1.`, `.5` and `1e3` give `unknown command`; a "not a number" hint would be clearer | F3-03a · floats_take_nushell_forms_and_a_bad_number_says_so |
| F2-03 r1 | Line breaks are converted after the 1 MiB output check: a table near the cap can exceed it by about 1 KB | F3-03a · text_with_many_line_breaks_counts_them_toward_the_output_limit |
| F2-03 r1 | Error text does not count toward the output cap (bounded to about 250 KB by the 64 KiB input limit) |
| F2-03 r1 | The `╰── label` row of an error is not cut to the terminal width, so it wraps on a phone | F3-03a · the_label_of_an_error_is_cut_to_a_narrow_terminal |
| F2-03 r1 | A list of records with different columns renders as record summaries, where Nushell draws one table with empty cells | F3-03a · records_with_different_columns_draw_one_table_with_empty_cells |
| F2-03 r1 | On a 6-column terminal the table is wider than the screen (documented minimum widths; no crash) |
| F2-03 r1 | Headless Chromium at device pixel ratio 2–3 draws the terminal about twice as large and cut off on the right. Verify on a real Retina screen and phone; add a DPR 2 browser test | F3-03d · pixel-ratio.spec.mjs: the terminal fits the viewport and draws every column (DPR 2 and 3, desktop and phone) |
| F2-04 r3 | A line that changes more than 256 paths fails every line waiting at that moment, even on unrelated paths (commit-side cap; counts touched-and-saved paths twice). Nothing is lost; document it in drsh.md and count each changed path once | F3-03b · a_line_that_changes_many_paths_conflicts_only_with_lines_in_its_folder |
| F2-04 r1 | `du /` and `cp --recursive` of a big folder can hit `too_much_work` on a full but legal filesystem (bytes charged 1 step per 16) | F3-03b · du_and_a_big_recursive_copy_work_on_a_full_filesystem |
| F2-04 r2 | The filesystem `Mutex` is a std lock held on a tokio worker for a whole update: a line at the work limit blocks other sessions' workers for its duration | F3-03b · a_line_without_files_does_not_wait_for_a_line_that_holds_them |
| F2-04 r2 | Typo hints use Levenshtein: transpositions (`mkdri`, `hepl`, `sl`) get no "did you mean"; use Damerau | F3-03a · a_swapped_pair_of_letters_gets_a_did_you_mean |
| F2-04 r2 | `rm -r x` says "`-r` does not exist"; add a hint toward `--recursive` for POSIX-style short flags | F3-03a · a_posix_short_flag_hints_at_the_long_flag |
| F2-04 r2 | `which ls date now` fails on `now`: subcommands only work quoted (`"date now"`) | F3-03a · which_reads_a_subcommand_from_two_words |
| F2-04 r2 | `open` turns a JSON integer above i64 into a float without notice; TOML datetimes open as strings |
| F2-05 r1 | After `==`, only the first term reads as a string: `where n == a + b` reads `a` as a string but `b` as a column; Nushell reads the whole right side as strings | F3-03a · the_whole_right_side_of_a_comparison_reads_bare_words_as_strings |
| F2-05 r1 | `to text` fails "output too big" when a list item exceeds 1 MiB even if piped on and never printed | F3-03a · to_text_of_a_list_with_a_big_string_is_bounded_by_the_text_cap |
| F2-05 r1 | drsh.md mentions Nushell's `$in` for `update`, but drsh has no `$in` (an LLM will write it and fail) | F3-03a · in_is_the_input_of_a_block |
| F2-05 r1 | `sort-by` help shows a required column; the code and drsh.md allow none | F3-03a · sort_by_help_shows_the_column_is_optional |
| F2-05 r1 | `get "a.b"` splits a quoted name on its dots; Nushell keeps it as one name | F3-03a · get_keeps_a_quoted_name_with_dots_as_one_name |
| F2-06 r2 | A stuck native app call keeps a core and up to 64 MiB until its built-in returns (possibly days); 4 of them make every app call fail with `drsh::app::busy` process-wide |
| F2-06 r2 | The stuck-call counter is checked then raised in two steps: concurrent sessions can exceed 4 |
| F2-06 r2 | The `busy` message says stuck calls "ran past their time limit", but Ctrl-C-abandoned calls count too | F3-03c · at_most_four_stuck_app_calls_run_at_once |
| F2-06 r2 | A Ctrl-C in the same message as Enter (a paste) does not stop the line | F3-03c · ctrl_c_in_the_same_message_as_enter_stops_the_app |
| F2-06 r2 | Keys typed during an app call run after the line, but keys typed during `sleep` are dropped (inconsistent) | F3-03c · keys_typed_while_sleep_waits_run_after_it_as_during_an_app_call |
| F2-06 r2 | A session does not see `kill` until its queued keys have run | F3-03d · a_killed_session_does_not_run_the_keys_it_had_queued |
| F2-06 r2 | `which and` says `keyword`; Nushell finds nothing | F3-03c · which_always_has_a_path_column_and_finds_no_word_operator |
| F2-06 r2 | The 10 s per-line app budget reads the wall clock, not a monotonic clock | F3-03c · a_jump_of_the_wall_clock_does_not_use_up_the_time_of_app_calls |
| F2-06 r1 | The engine panic guard has no test | F3-03c · a_panic_in_the_app_engine_fails_the_call_and_the_session_goes_on |
| F2-06 r1 | App text goes to the terminal raw (escape sequences pass through) | F3-03c · escape_sequences_in_app_text_do_not_reach_the_terminal |
| F2-06 r1 | TypeScript that oxc accepts but QuickJS rejects reports `failed`, not `syntax` | F3-03c · typescript_that_quickjs_cannot_parse_is_a_syntax_error |
| F2-06 r1 | `which` adds the `path` column only when an app is in the table; Nushell always shows it | F3-03c · which_always_has_a_path_column_and_finds_no_word_operator |
| F2-06 r1 | `--top=5` style flags are rejected | F3-03c · an_app_takes_a_flag_with_an_equals_sign |
| F2-06 r1 | `Ls`/`LS` load as their own command on case-insensitive host filesystems | F3-03c · an_app_may_not_take_a_builtins_name_in_another_letter_case |
| F3-01 r1 | `paths` is not a reserved name: an app named `paths` loads but `help paths` never shows its help, with no warning; the `help` table does not list the topic | F3-03a · an_app_may_not_take_a_help_topics_name |
| F3-01 r1 | Every line briefly takes the file lock to look in `/apps`, even `echo`; it can wait up to 10 s behind another session's line (same cause as the F2-04 r2 lock row) | F3-03b · a_line_without_files_does_not_wait_for_a_line_that_holds_them |
| F3-01 r1 | The `PATHS` constant sits between `help()`'s doc comment and the function, so the comment documents the wrong item | F3-03a · doc comment only, no behavior to test |
| F3-01 r1 | Two error messages show raw debug text (`{e:?}`); nothing reaches them today | F3-03b · a_stored_file_where_a_top_folder_must_be_is_a_one_line_boot_error |
| F3-02 r1 | The journal and history tables grow without bound (no cap or retention yet) | F3-03b · the_store_keeps_the_newest_10000_commits_and_history_lines |
| F3-02 r1 | A panic during a line reuses the shared state as it was left; the next commit could save that line half-applied (no input reaches a panic today) | F3-03b · a_panic_inside_a_file_change_saves_nothing_of_its_line, a_panic_while_a_line_commits_saves_nothing_of_it |
| F3-02 r1 | DREAM_FAULT cannot target the commit a waiting line makes when its timer fires; the conformance suite has no boundary kill there | F3-03b · a_kill_at_each_boundary_of_a_waiting_lines_commit_recovers |
| F3-02 r1 | Every line costs two full disk syncs, even a read-only line |
| F3-02 r1 | A line that changes more than 256 paths rewrites the whole file table | F3-03b · a_line_that_changes_many_paths_conflicts_only_with_lines_in_its_folder |
| F3-02 r1 | After a reconnect, the greeting prints on the same line as the old prompt (cosmetic) | F3-03d · the greeting after a reconnect starts on its own line, not after the old prompt |
| F3-02 r1 | History is per tab; Nushell shares history across sessions by default (decision 0006 says follow Nushell) | F3-03b · history_is_shared_and_a_reconnecting_tab_keeps_its_own_folder |
| F3-03a r1 | `0x10` and `1_000` (Nushell number forms) are rejected | |
| F3-03a r1 | `where { $in > 1 }`, `let x = { $in }` and `update a { { $in } }` fail with a confusing "record key" error | |
| F3-03a r1 | `[1] \| each {}` is an error; Nushell gives an empty result | |
| F3-03a r2 | `1e400` fails as `not_a_number` though its message says the number is too big | |
| F3-03a r2 | Deciding whether a call uses `$in` scans nested blocks too, so `each { $in * 2 }` charges one extra input copy (results correct) | |
| F3-03b r1 | The schema 2 migration orders old history lines by session key, not by time, so Up can recall the wrong line after migrating | |
| F3-03b r1 | The 16 MiB variable cap counts like the work limit, not real bytes; many small items use several times that | |
| F3-03b r1 | The "Dream is full" status box covers part of the refusal message's first line | |
| F3-03b r1 | If reloading the filesystem after a panic fails, the computer is not marked broken (no data lost) | |
| F3-03b r1 | Interrupted inputs are never pruned (bounded by crashes × open sessions) | |
| F3-03c r1 | A zone-less time inside the host's daylight-saving gap still depends on the host time zone | |
| F3-03c r1 | `--top= 5` (space after `=`) is read as `--top 5` | |
| F3-03c r1 | `--s=--top=4` is refused; Nushell gives the string | |
| F3-03c r2 | The app date parser does not know zone names such as `EST`/`PDT` | |
| F3-03c r2 | The stuck-call test keeps a theoretical slow-runner race (it can only fail, never pass a broken build) | |
| F3-03c r2 | Text with colors can end with two resets (harmless) | |
| F3-03c r2 | `;` is not a command separator in drsh, as it is in Nushell | moved to F3-06 |
| merge F3-03c | One test failed once in `just test` right after the merge while a docker build loaded the machine; three reruns passed; the test was not identified | |
| F3-03d r1 | `$DREAM_HOME/port` stays after Dream exits (a stale port makes the healthcheck unhealthy; harmless) | |
| F3-03d r1 | Wide (CJK) characters typed across a line wrap leave duplicated rows and throw off the repaint row count | |
| F3-03d r2 | `write_port` sits between `addresses`'s doc comment and its function (`main.rs:198`) | |
| F3-03d r2 | The atomic port-file write has no test that fails without it | |
