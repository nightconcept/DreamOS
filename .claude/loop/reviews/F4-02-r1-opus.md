verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F4-02  round: 1  subject: item/F4-02@a2a91cd

Seat: OPUS. Lens: correctness, the MCP spec (2025-11-25, 2025-06-18, 2025-03-26) and the threat model.
Evidence folder: `target/review/F4-02-r1-opus/` (clone at `repo/`, binary copy `dream`, scripts in `scripts/`, suite log `suite.log`).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `/mcp` on the instance port, Streamable HTTP, same bearer token, 5 tools with one-line description and JSON schema, same operations as RPC | `crates/dream/src/mcp.rs`, `rpc.rs` (`Rpc::admit`, `rpc::request`, `Rpc::run`) | `mcp.rs` e2e: `an_mcp_client_initializes_lists_the_tools_and_calls_dream_run`, `the_tools_run_the_rpc_operations_in_the_same_agents_session`, `mcp_needs_the_token_and_refuses_web_pages`; my `scripts/probe.sh` | Proven, with one spec gap (P1 below). One implementation: `/mcp` goes through the same `Rpc::admit` guards, `rpc::request` param parsing and `Rpc::run` as `/rpc`; no duplicate operation code. |
| 2 | `dream mcp` stdio bridge, finds instance via run.json + token, no state | `client.rs` `bridge`/`forward`/`Instance::find` | e2e bridge tests; my `scripts/restart.py` (restart on a new port mid-session) | Proven. Newline framing, compact JSON out, id patched onto HTTP-level refusals, notifications give no line. Re-reads run.json and token per message: after a restart on port 17912 the next call worked (see below). |
| 3 | `.mcp.json` registers Dream, no token; a session lists tools and calls `dream_run` | `.mcp.json` | e2e `the_repos_mcp_json_registers_the_bridge_without_the_token`; I drove a real Claude Code session (below) | Proven. |
| 4 | `dream run "<line>" [--json]`, exit 1 with no instance | `client.rs` `run`, `main.rs` | e2e `dream_run_*`, `a_run_json_left_by_a_crash_*` | Proven. |
| 5 | `.claude/skills/dream-instance/SKILL.md` | file | read | Proven: find/auth/paths, worked examples, error table, the host-filesystem rule. Matches the code I ran. |
| 6 | `help agents` in five lines | `drsh/src/builtins.rs` `AGENTS` | e2e `help_agents_says_how_an_agent_talks_into_dream_in_five_lines` | Proven. |
| 7 | e2e: MCP over HTTP with/without token; stdio bridge; `dream run` both modes and no instance | `tests/e2e/tests/mcp.rs` | 10 tests, all pass | Proven. |

Real Claude Code session through the repo's `.mcp.json` (dream up on port 17931, `DREAM_HOME=target/review/F4-02-r1-opus/home4`):

```
$ claude -p --model haiku --mcp-config .mcp.json --strict-mcp-config --allowedTools mcp__dream__dream_run -- "List the names of your mcp__dream tools, then call mcp__dream__dream_run with line '[1 2 3] | math sum' ..."
The five `mcp__dream` tools are: mcp__dream__dream_info, mcp__dream__dream_list, mcp__dream__dream_read, mcp__dream__dream_run, mcp__dream__dream_write
I called `mcp__dream__dream_run` with `[1 2 3] | math sum`. The exact result text is: 6
```

Bridge across a restart (`python3 -I scripts/restart.py dream home2`):

```
dream up pid 83895 run.json {"url":"http://127.0.0.1:17911","pid":83895}
-> initialize id=1: {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25",...
dream stopped, exit 0 run.json exists: False
-> tools/call id=3: {"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"no running Dream at ~/.../home2 (it has no run.json); start one with `dream up`"}}
dream up pid 83896 run.json {"url":"http://127.0.0.1:17912","pid":83896}
-> tools/call id=4: {"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"2\n"}],"structuredContent":{"value":2,"text":"2\n"},"isError":false}}
dream SIGKILLed; run.json exists: True
-> tools/call id=6: {..."error":{"code":-32603,"message":"no running Dream at ...: its run.json names process 83896 at http://127.0.0.1:17912, which is gone (a cra...
bridge exit 0
```

Spec checks that pass (from the probe and the e2e tests): `initialize` echoes a supported version and answers the newest for an unknown one; `tools/list` schemas are `type: object` with `required` and `additionalProperties: false`; unknown tool → JSON-RPC `-32602`, bad arguments and shell errors → `isError: true` (the 2025-11-25 rule for input validation); a notification or a response → 202 with an empty body; GET and DELETE → 405 with `Allow: POST`; an unsupported `MCP-Protocol-Version` → 400; any `Origin` → 403 (spec: MUST 403 an invalid Origin); non-local `Host` → 403; binds localhost by default. The stateless design (no `Mcp-Session-Id`) is allowed: the spec says a server MAY assign a session ID. The shared agents' session across clients is the item's design, and the skill documents it.

Windows pid check (`client.rs` `alive`, `#[cfg(windows)]`): I cross-checked it against windows-sys 0.101.0 for `x86_64-pc-windows-msvc` in a stand-alone crate (`target/review/F4-02-r1-opus/wincheck`, `cargo check --offline --target x86_64-pc-windows-msvc` → `Finished`, `#![deny(warnings)]`). Signatures match: `OpenProcess(u32, BOOL, u32) -> HANDLE (*mut c_void)`, `GetExitCodeProcess(HANDLE, *mut u32)`, `STILL_ACTIVE: NTSTATUS (i32)`, so `.cast_unsigned()` is right. The handle is closed on every path after a non-null open. Access denied gives "gone" (Unix gives "alive" on EPERM); that is a harmless asymmetry.

## Findings
- [ ] P1 `crates/dream/src/mcp.rs:16` and `:131-137`: `/mcp` says it speaks protocol `2025-03-26` (it is in `VERSIONS`, `initialize` echoes it, and a request with no `MCP-Protocol-Version` header is treated as 2025-03-26 by the spec), but it refuses JSON-RPC batches. The 2025-03-26 base protocol says implementations "MUST support receiving JSON-RPC batches", and its Streamable HTTP transport lists an array of requests/notifications as a valid POST body. So a server that negotiates 2025-03-26 then rejects a message that version requires. Ran: `scripts/probe.sh dream` →
  ```
  == batch, protocol 2025-03-26 (MUST accept batches in that version)
  {"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"send one JSON-RPC message, an object, in each request (no batches)"}} [HTTP 400]
  == initialize 2025-03-26
  {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26",...}} [HTTP 200]
  ```
  (want: an array of replies for the requests, or not to claim 2025-03-26). The e2e test `mcp_needs_the_token_and_refuses_web_pages` asserts the 400 for a batch without a version header, and the skill, architecture.md and threat-model docs all say 2025-03-26 is accepted. Fix: either drop `2025-03-26` from `VERSIONS` and the docs (an `initialize` that asks for it then gets `2025-11-25`, and the client decides), or accept a batch on `/mcp` and answer it with an array (reuse `/rpc`'s batch path and `MAX_BATCH`), with an e2e test either way.

## P2 for the hardening backlog
- `client.rs` `Instance::find`: the stale check does not prove the pid or the port is Dream's. A pid that the OS reused (or any pid that gives EPERM, such as another user's) counts as alive, and whatever program listens on the port gets `Authorization: Bearer <token>`. Ran: a Python listener on 127.0.0.1:17921, `run.json` = `{"url":"http://127.0.0.1:17921","pid":1}`, `DREAM_HOME=home3 dream run ls` → listener printed `other program got Authorization: Bearer bbbb…`; `dream` then said `Dream answered HTTP 404, not JSON-RPC`. Inside the single-user threat model (same-user processes are trusted), so not blocking; another OS user binding the freed loopback port is the gap. Fix idea: write an instance nonce in run.json and have Dream echo it on an unauthenticated probe before the token is sent, or compare the pid's executable.
- `mcp.rs` `call`: `content` holds the rendered text, not the serialized `structuredContent`. 2025-06-18+ says a tool that returns structured content SHOULD also return the serialized JSON in a text block. The rendered text is the better choice for an LLM; record the deviation in the skill or architecture doc.
- `mcp.rs` `call`: positional `arguments` (`"arguments": ["1 + 1"]`) are accepted (probe: `"text":"2\n"`), outside the advertised object schema, because `rpc::request` accepts JSON-RPC positional params.
- `client.rs` `bridge`: messages are handled one at a time, so a long `dream_run` holds up a `ping` or `notifications/cancelled` behind it. Not run; a note.
- `.mcp.json` runs `cargo run`: on a cold or stale `target/` the first MCP start waits for a compile and the cargo build lock, which can exceed the client's MCP start timeout. Not run; a note.
- `mcp.rs:1`: a bare spec link with no stated constraint (comment pass, decision 0013 keep list): say what the link constrains (the transport rules this file follows) or drop it.

## UX notes
No new screen. `help agents` output is five lines and fits the help table (commit a2a91cd keeps the table width). Error wording from `dream run`/`dream mcp` is clear and names the next step (`start Dream with \`dream up\``).

## Suite output
`python3 scripts/looplib.py lock -- bash -c 'cd target/review/F4-02-r1-opus/repo && mise exec -- just check test'` → exit 0. All cargo `test result:` lines `ok` with 0 failed (e2e `tests/mcp.rs`: 10 passed); Playwright `61 passed (21.0s)`. No tampering: `tests/` only adds `tests/e2e/tests/mcp.rs`; `docs/ROADMAP.md` and `docs/PRD.md` unchanged. The incompleteness grep on the diff finds nothing.

## Earlier rounds
Round 1; none.
