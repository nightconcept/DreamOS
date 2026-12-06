verdict: PASS
fix_class: none
item: F4-02  round: 1  subject: item/F4-02@a2a91cd  seat: sonnet (contract, bullet by bullet)

Method: cloned the head to `target/review/F4-02-r1-sonnet/repo` (own target dir), built `dream`, started instances with my own `DREAM_HOME` (`dream up --port 0 --no-open`) and drove them with curl, `dream run`, `dream mcp` and a real `claude -p` session. Evidence folder: `target/review/F4-02-r1-sonnet/` (`mut.sh`, `mut.out`). I did not use `just verify up`; I started `dream up` directly with a private DREAM_HOME (same port path) and stopped each instance by pid.
I did not run the full `just check test` suite (the Opus seat and CI do). I ran the whole `mcp` e2e file: 10 passed.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1a | `/mcp` on the instance port, Streamable HTTP, same bearer token as `/rpc` | `crates/dream/src/mcp.rs`, `rpc.rs` (`Rpc::admit`, shared with `/rpc`), route in `rpc::router` | `curl $U/mcp` no token -> `401 {"code":-32001,...}`; wrong token -> 401; `Origin: http://evil.example` -> 403; `Host: evil.example` -> 403; GET -> 405 `allow: POST`; notification -> 202; wrong Content-Type -> 415; `MCP-Protocol-Version: 1999-01-01` -> 400. Test `mcp_needs_the_token_and_refuses_web_pages` | OK |
| 1b | Tools `dream_run/read/write/list/info`, one-line description, JSON schema, same ops as RPC | `mcp.rs` `TOOLS` (maps to shell.run, fs.read, fs.write, fs.list, sys.info) | `tools/list` printed five tools each with description and `inputSchema` (`required` correct, `additionalProperties:false`). `dream_write /tmp/a.txt`, `dream_read` -> `"hi\n"`, `dream_list /tmp`, `dream_info` (version, uptime, sessions), `dream_run 1/0` -> `isError:true` with the drsh error text, missing arg -> `isError:true` "needs the param `line`", unknown tool -> `-32602`. Tests `an_mcp_client_initializes_lists...`, `the_tools_run_the_rpc_operations_in_the_same_agents_session` | OK |
| 2 | `dream mcp` stdio bridge, finds instance by run.json + token, holds no state | `client.rs` `bridge`/`forward` (finds instance and re-reads token per message) | `printf '<initialize>' '<notification>' '<tools/list>' '<tools/call dream_run cat /tmp/a.txt>' 'garbage' \| dream mcp` -> one reply line per request, none for the notification, `-32700` for garbage, `hi\n` from the call. No instance: `{"jsonrpc":"2.0","id":9,"error":{"code":-32603,"message":"no running Dream at /nowhere (it has no run.json); start one with `dream up`"}}`. Works with `--host 0.0.0.0`, `::1`, `::` (run.json gets a loopback URL). Tests `the_stdio_bridge_*` | OK |
| 3 | `.mcp.json` registers Dream; a session can list tools and call `dream_run` | `.mcp.json` (stdio, `mise exec -- cargo run --quiet --locked -p dream -- mcp`, no token) | Real session, see below | OK |
| 4 | `dream run "<line>" [--json]`; no instance says so, exit 1 | `client.rs::run`, `main.rs` | `dream run '"hello" \| save hi.txt; ls \| get name'` -> table, exit 0. `dream run 'sys \| get version' --json` -> `"0.1.0"`. `[1 2 3] \| math sum --json` -> `6`. `dream run '1 / 0'` -> error on stderr (`drsh::shell::division_by_zero`), exit 1. `cd /tmp` then `pwd` -> `/tmp` (session carries over). `DREAM_HOME=/nowhere dream run ls` -> `dream: no running Dream at /nowhere (it has no run.json); start one with \`dream up\``, exit 1. Stale run.json (dead pid) -> "which is gone (a crash leaves the file)", exit 1; live pid but closed port -> "nothing answers on that port", exit 1; junk file -> "is not a run file ... delete it", exit 1. Tests `dream_run_*`, `a_run_json_left_by_a_crash...` | OK |
| 5 | `dream-instance` SKILL.md: find, authenticate, pick a path, worked examples, error codes, act only through primitives | `.claude/skills/dream-instance/SKILL.md` | Followed it cold: the stdio example, the `/mcp` curl, the `/rpc` curl (`[1 2 3] \| math sum` -> `{"value":6,...}`) and the three `dream run` examples all work as written. `ps` shows the one `agent` session (kind `agent`, as the skill says). Error table matches observed codes/status (401/-32001, 403/-32002, 415, 400, 405, -32000 with name+text). `kill <id>` exists. Rule "never touch DREAM_HOME/computers" is stated | OK |
| 6 | `help agents` says the same in five lines | `drsh/src/builtins.rs::AGENTS`, `commands.rs` | `dream run 'help agents' \| wc -l` -> 5 (output quoted below); content matches the skill (run.json + token, MCP tools, RPC methods, `dream run`, "never through the host's files"). `help` lists it as a `topic` row. Test `help_agents_says_...` | OK |
| 7 | e2e: MCP client over HTTP with/without token; stdio bridge; `dream run` both modes and no instance | `tests/e2e/tests/mcp.rs` (10 tests) | `cargo test -p dream-e2e --test mcp` -> `10 passed; 0 failed`. Mutation table below: 9 reverts, 9 red | OK |

`help agents` output:
```
Agents act on Dream only through its port, never through the host's files.
find   DREAM_HOME/run.json has the url; send DREAM_HOME/token as `Authorization: Bearer <token>`
mcp    POST <url>/mcp, or `dream mcp` on stdio: dream_run, dream_read, dream_write, dream_list, dream_info
rpc    POST <url>/rpc, JSON-RPC 2.0: shell.run, fs.read, fs.write, fs.list, fs.remove, sys.info
cli    dream run "<line>" [--json] runs one line here, and prints its text or its value as JSON
```

### Real Claude Code session (bullet 3)
Command (cwd = the clone, `DREAM_HOME` pointing at a running instance, `CARGO_TARGET_DIR` at the prebuilt target):
```
claude -p --mcp-config .mcp.json --strict-mcp-config --allowedTools 'mcp__dream__*' --output-format json "Using only the dream MCP server: first list the names of the tools it provides (just the names), then call dream_run with the line 'ls /' and quote its output verbatim."
```
Result (`permission_denials: []`):
```
Tools the dream MCP server provides:
- dream_info
- dream_list
- dream_read
- dream_run
- dream_write

Output of `dream_run` with `ls /`, verbatim:
{"value":[{"name":"/apps","type":"dir",...},{"name":"/config",...},{"name":"/home",...},{"name":"/sys",...},{"name":"/tmp",...}],"text":"╭───┬─────────┬──────┬──────┬───────────────────────────╮\n│ # │  name   │ type │ size │         modified          │ ... │ 4 │ /tmp    │ dir  │  0 B │ ... │\n╰───...╯\n"}
```
The session finished in about 7 s. That is with a warm target dir (see P2 1).

### Revert test (in the scratch clone, each reverted by `git checkout` after; `mut.sh`/`mut.out`)
| Reverted piece | Test that went red |
|---|---|
| `/mcp` token check skipped (`if false && !authorized`) | `mcp_needs_the_token_and_refuses_web_pages` (mcp.rs:234) |
| `tools/list` returns no tools | `an_mcp_client_initializes_lists_the_tools_and_calls_dream_run` (:123) |
| `dream run --json` ignored | `dream_run_prints_the_rendered_text_or_the_json_value` (:473) |
| failed line exits 0 | same test (:489) |
| bridge drops every reply | `the_stdio_bridge_forwards_to_the_running_instance` (fails after 20 s timeout) |
| pid-alive check removed | `a_run_json_left_by_a_crash_is_reported_not_used_or_waited_on` (:546) |
| `help agents` topic unwired | `help_agents_says_how_an_agent_talks_into_dream_in_five_lines` (:571) |
| token added to `.mcp.json` | `the_repos_mcp_json_registers_the_bridge_without_the_token` (:437) |
| `dream_run` mapped to `sys.info` | `the_tools_run_the_rpc_operations_in_the_same_agents_session` (:165) |

## Findings
None at P0 or P1.

Hunts: no `todo!`/`TODO`/`stub`/`#[ignore]` in the diff; `docs/ROADMAP.md` and `docs/PRD.md` untouched; no test lines deleted or weakened (`git diff b4b7419..HEAD -- tests` has no removed lines). Threat model and `architecture.md` updated for `/mcp`. The new `unsafe` blocks in `client.rs` have SAFETY comments that state their invariants.

## UX notes
No page changes. Error wording is brief and says what to do (`start one with \`dream up\``, `delete it`). `dream run` prints no colour, so it is safe to pipe.

## P2 for the hardening backlog
1. `.mcp.json` runs `cargo run` through `mise exec`. In a fresh checkout or worktree with no `target/`, the first Claude Code start compiles Dream before the bridge answers. That can exceed the client's MCP startup timeout, so the server shows as failed until a second start. I did not run a cold start, so this is a note, not a finding. A `just` recipe or a prebuilt binary path would avoid it. The bullet allows the current form.
2. `dream mcp` on a closed stdin exits 0 silently, and `dream run` with a pid that was reused by another process on the same port would pass the liveness check. Both are edge cases that need no fix for this item.

## Suite output
Not run in full by this seat. `cargo test -p dream-e2e --locked --test mcp` at a2a91cd: `test result: ok. 10 passed; 0 failed; 0 ignored`.

## Earlier rounds
Round 1: none.
