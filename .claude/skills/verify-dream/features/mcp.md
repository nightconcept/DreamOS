# MCP, `dream mcp` and `dream run`: agents on the instance port

## What it is

`POST /mcp` serves MCP on Dream's own port (F4-02): the Streamable HTTP
transport, protocol 2025-11-25 (2025-06-18 is also accepted),
stateless (no `Mcp-Session-Id`, no GET stream; GET and DELETE get 405).
It has the same guards as `/rpc`, from the same code: the bearer token
(401), no `Origin` and a local `Host` (403), JSON (415), the size limit
(413). The tools `dream_run`, `dream_read`, `dream_write`, `dream_list`
and `dream_info` run `shell.run`, `fs.read`, `fs.write`, `fs.list` and
`sys.info` in the same agents' session as `/rpc`; `dream_app_send` and
`dream_app_state` run `app.send` and `app.state`. `dream_kernel_stage`,
`dream_kernel_status` and `dream_kernel_rollback` run the port's kernel
operations (see kernel.md); staging and rollback need `Dream-Admin`.

`dream mcp` is a stdio bridge: each stdin line goes to the running Dream's
`/mcp`, and each reply is one stdout line. `dream run "<line>" [--json]`
runs one line over `/rpc`. Both find Dream through `DREAM_HOME/run.json`
and the token, check that its pid is alive and its URL is on this
machine, and send the token only after the port proves that it holds it
(`POST /hello`, an HMAC of the client's nonce). The
repo's `.mcp.json` registers `dream` for Claude Code through the bridge.
`help agents` sums it up in five lines. The agent guide is
`.claude/skills/dream-instance/SKILL.md`.

## How to drive it

```sh
just build
just verify up --name <item>-r<round>      # prints DREAM_HOME
export DREAM_HOME=<the DREAM_HOME it printed>
target/debug/dream run '"hello from dream run" | save hi.txt; ls | get name'
target/debug/dream run 'sys | get version' --json
target/debug/dream run '1 / 0'; echo "exit $?"
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"sh","version":"1"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dream_run","arguments":{"line":"cat hi.txt"}}}' \
  | target/debug/dream mcp
just verify run 'help agents' 'ps'
just verify down
DREAM_HOME=/nowhere target/debug/dream run ls; echo "exit $?"
```

A real Claude Code session, with the repo's `.mcp.json` (it builds and
runs `dream mcp` through cargo):

```sh
claude -p "Call the dream_run tool with line 'cat hi.txt' and reply with its output." \
  --mcp-config .mcp.json --strict-mcp-config --allowedTools mcp__dream__dream_run
```

## What proves it works

```text
$ dream run '"hello from dream run" | save hi.txt; ls | get name'
╭───┬────────╮
│ 0 │ hi.txt │
╰───┴────────╯
$ dream run 'sys | get version' --json
"0.1.0"
$ dream run '1 / 0'; echo "exit $?"
Error: drsh::shell::division_by_zero
  × division by zero
...
exit 1
$ printf ... | dream mcp
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"dream",...},...}}
{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"hello from dream run\n"}],"structuredContent":{"value":"hello from dream run","text":"hello from dream run\n"},"isError":false}}
$ DREAM_HOME=/nowhere dream run ls; echo "exit $?"
dream: no running Dream at /nowhere (it has no run.json); start one with `dream up`
exit 1
```

The notification gets no line. `help agents` prints five lines (port,
`run.json` and the token, MCP, RPC, `dream run`), and `ps` lists one
`agent` session for all of these calls. Claude Code lists
`mcp__dream__dream_app_send`, `_app_state`, `_info`, `_kernel_rollback`, `_kernel_stage`,
`_kernel_status`, `_list`, `_read`, `_run` and `_write`, and
`dream_run` gives `hello from dream run`.

## Known limits

- One JSON-RPC message per POST (no batches on `/mcp`); replies are JSON,
  never SSE. No resources, prompts or list-change notifications.
- No `fs.remove` tool: use `dream_run` with `rm`, or `/rpc`'s `fs.remove`.
- `dream mcp` handles one message at a time; a long `dream_run` holds the
  next message until it ends (the agents' session runs calls in order
  anyway).
- A stale `run.json` (crash, SIGKILL) is reported, not used: `... names
  process <pid> at <url>, which is gone`, `but nothing answers on that
  port`, `but the program on that port does not answer` (5 s) or `does not
  prove that it is this Dream`. A program that is not Dream never gets the
  token. The connect waits at most 2 s; a call waits at most 10 min.
- `.mcp.json` runs `mise exec -- cargo run`, so the first start compiles
  Dream; it holds no token (the bridge reads `DREAM_HOME/token`).
- An MCP-only client of revision 2026-07-28 (no `initialize`) gets 400 for
  its version, the signal to fall back to `initialize`.
