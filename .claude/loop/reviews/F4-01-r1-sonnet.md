verdict: PASS
fix_class: none
item: F4-01  round: 1  subject: item/F4-01@f476d55
seat: sonnet (lens: the contract, bullet by bullet)

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `POST /rpc`, JSON-RPC 2.0, `shell.run {line}` -> `{value, text}` | `crates/dream/src/rpc.rs` (`request`, `Rpc::run`), merged in `main.rs` | e2e `shell_run_returns_the_value_as_json_and_the_rendered_text`; real binary: `just verify rpc shell.run '{"line": "ls \| get name"}'` -> `HTTP 200`, `value: ["notes"]`, table text; raw curl `[1 2] \| each {$x * 2}` -> `{"value":[2,4],"text":"╭───┬───╮..."}` | proven |
| 1 | `fs.read/write/list/remove`, `sys.info` | `rpc.rs` METHODS table, mapped to `cat`, `save --force`, `ls`, `rm [--recursive]`, `sys` | e2e `fs_write_read_list_and_remove...`, `fs_remove_of_a_folder_needs_recursive`, `fs_calls_keep_dreams_rules...`, `sys_info_gives_the_sys_record`; verify: fs.read -> `"from the terminal"`, fs.write -> `null [ok]`, fs.list -> array of `{name,type,size,modified}`, fs.remove ok, sys.info -> `{version,build,uptime,sessions,cols,rows}` | proven. Path/text with spaces, quotes, `$`, `$(x)`, NUL, CRLF, unicode round-trip through curl; no shell injection (params are passed as variables, `cat $path`) |
| 2 | Bearer token in `DREAM_HOME/token`, made at first boot, 0600; else 401 | `home.rs::token` (getrandom, `create_new` + mode 0600, temp+rename, re-chmod on boot), `rpc.rs::authorized` | e2e `a_call_without_the_token_gets_401` (none, wrong, short, long, Basic, bare, "Bearer "), `the_token_is_made_at_first_boot_owner_only_and_kept`, `a_token_file_others_can_read_is_set_back_to_0600`; `ls -l token` -> `-rw-------`, 65 bytes (64 hex + newline); curl without token -> `HTTP/1.1 401 Unauthorized`, `www-authenticate: Bearer realm="dream"`, error -32001; wrong token -> 401; Origin header -> 403; GET -> 405 | proven |
| 3 | `run.json` with URL and pid on start; removed on clean exit | `home.rs::write_run/remove_run`, `main.rs` (after `try_join!`) | e2e `run_json_has_the_url_and_the_process_id`, `run_json_is_removed_on_a_clean_exit` (Unix only, SIGINT, exit 0); real: `{"url":"http://127.0.0.1:55232","pid":44120}`; after `kill -INT` the file is gone, exit 0 | proven on Unix; see P2-1 (SIGTERM) and P2-2 (Windows) |
| 4 | Same shell actor/journal as terminal; changes persist and show in the web terminal | `session.rs::call`, `Agent::start` on the shared `Computer`; `drsh` `Input::Request`/`Effect::Reply` | e2e `a_change_over_rpc_shows_up_in_the_web_terminal`, `agent_calls_are_journaled_and_persist_across_a_crash`; real: `rpc fs.write /home/notes/agent.txt` then terminal `cat notes/agent.txt` -> `from the agent`; `ps` shows `agent` and `browser`; terminal `ls notes` after `rpc fs.remove` shows only `t.txt` | proven |
| 5 | e2e covers every method, the 401, and RPC change visible to terminal | `tests/e2e/tests/rpc.rs` (20 tests) | `cargo test -p dream-e2e --test rpc --locked` in a scratch clone of f476d55 -> `20 passed; 0 failed; 0 ignored` | proven |

Docs checked against behavior: `docs/repo/architecture.md` (method names, `-32000..-32003`, 403/401/415/413 order, batch of 64, 204 on notifications, run.json and token notes), `docs/repo/threat-model.md` ("The agent port"), `.claude/skills/verify-dream/features/rpc.md` (the transcript there matches what I got; `just verify rpc ...` works as written). All match the code and my runs.

## Mutations (scratch clone /tmp/f401s/c, each reverted after; each target test went red)
| Revert | Command (run in the clone, edit by perl) | Test | Result |
|---|---|---|---|
| token check -> `true` (`same_bytes(...)` replaced) | `cargo test -p dream-e2e --test rpc --locked a_call_without` | `a_call_without_the_token_gets_401` | FAILED: `left: 200 right: 401` for a wrong bearer, body `{"result":{"value":null,...}}` |
| 401 status -> 200 | same | same | FAILED: `left: 200 right: 401` (error body still -32001) |
| `run.json` removal skipped | `... run_json_is_removed` | `run_json_is_removed_on_a_clean_exit` | FAILED at rpc.rs:371 ("run.json is removed on a clean exit") |
| run.json never written | `... run_json_has` | `run_json_has_the_url_and_the_process_id` | FAILED |
| token file mode 0644 | `... the_token_is_made` | `the_token_is_made_at_first_boot_owner_only_and_kept` | FAILED: `mode 100644 left: 420 right: 384` |
| RPC runs on its own `Computer` (separate dir) | `... a_change_over` | `a_change_over_rpc_shows_up_in_the_web_terminal` | FAILED |
| `fs.write` does not write (mapped to read) | same | same | FAILED |

## Findings
None at P0 or P1.

## UX notes
No visible UI in this item (no screenshots needed). Error messages are short and name the fix (`unauthorized: send the token in DREAM_HOME/token as ...`, `no method \`nope\`; the methods are ...`, `use \`rm --recursive\` ...`).

## P2 for the hardening backlog
- P2-1 SIGTERM leaves a stale `run.json`. Ran: start `dream up --port 0 --no-open` with a temp `DREAM_HOME`, `kill -TERM <pid>`, `ls $DREAM_HOME` -> `computers config.toml port run.json token`, exit 143. Only Ctrl-C/SIGINT is a "clean exit" (`ctrl_c()` is the only watcher in `main.rs`). The architecture doc says "A crash leaves it; the next start replaces it", so it is documented for crashes, but `docker stop`/systemd use SIGTERM. F4-02's `dream run` must check that the pid is alive.
- P2-2 The run.json-removal test is `#[cfg(unix)]` (uses `libc::kill(SIGINT)`), so nothing proves removal on Windows. The code path (tokio `ctrl_c`, then `remove_run`) is not Unix-specific, and the token-mode assertions are `cfg(unix)` too, with the Windows behavior stated honestly in the threat model. Not verified here (macOS host).
- P2-3 `sys.info` `value.uptime` is a raw nanosecond count (`3000000000` after 3 s) while `text` shows `3sec`; the unit is not stated in the docs.
- P2-4 An empty `Content-Length`-less/streamed oversize body is capped by `to_bytes(MAX_BODY)` (fine), but `fs.write` to a missing parent folder gives `a/b/c.txt does not exist` (not found, no auto-mkdir); matches `save` semantics, just worth a line in `features/rpc.md`.

## Suite output
I ran only the `rpc` e2e file (20 passed) and `cargo build -p dream`, not `just locked check test` in full (other seats and CI cover it; the lens here is the contract). Evidence: `/tmp/f401s/c/target/verify/F4-01-r1-sonnet/` (transcript.txt). `just verify down` run; no dream process left (checked with pgrep).

## Earlier rounds
Round 1: none.
