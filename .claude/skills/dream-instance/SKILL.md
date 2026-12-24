---
name: dream-instance
description: Talk into a running Dream instance as an agent. Find it (DREAM_HOME/run.json), authenticate (DREAM_HOME/token), then act through MCP tools (/mcp or `dream mcp`), JSON-RPC methods (/rpc) or `dream run`. Use when you must run a drsh line, read or write Dream's files, or check Dream's state from outside it, or when you build Dream from its chat box (self-hosting: install an app, change, release and stage a kernel). Agents act only through these primitives, never through the host filesystem.
---

# dream-instance

A running Dream is a computer of its own. You reach it only through its
port, as a terminal does (decision 0008). There are three paths, and they
all run in the same **agents' session**: one drsh session of kind `agent`
in `ps`. Its folder and variables carry over between calls, on the same
files, journal and shared history as the terminals.

**The rule:** act on Dream only through these primitives. Never read or
write `DREAM_HOME/computers/` (the SQLite store) or any other host file to
change or inspect Dream. The only files an agent reads are `run.json` and
`token`.

## 1. Find it

`DREAM_HOME` is `~/.config/dream` (Linux, macOS) or `%APPDATA%\dream`
(Windows) unless the `DREAM_HOME` variable is set.

- `DREAM_HOME/run.json`: `{"url": "http://127.0.0.1:<port>", "pid": <n>}`.
  `dream up` writes it once it listens and removes it on a clean exit.
- A crash or SIGKILL leaves the file. `dream run` and `dream mcp` use it
  only when the pid is alive, the URL is a loopback address or one of this
  machine's own, and the program on that port proves that it holds the
  token (below) before they send the token. Else they say
  `no running Dream at <home>: its run.json names process <pid> at <url>,
  which is gone (...)` (or `nothing answers`, `does not answer`, `does not
  prove that it is this Dream`). Start Dream with `dream up`.

## 2. Authenticate

Send `Authorization: Bearer <token>`, where the token is the text of
`DREAM_HOME/token` (64 hex digits, made at the first boot, mode 0600 on
Unix). Never put the token in a file you commit, such as `.mcp.json`.

To check that the port is Dream before you send the token, `POST
<url>/hello` with `{"nonce": "<64 lowercase hex digits>"}` and no token.
Dream answers `{"nonce": <its own>, "proof": <hex>}`, where the proof is
HMAC-SHA256 keyed by the token over `dream hello 1\n<your nonce>\n<its
nonce>`. A program without the token cannot make it. `dream run` and
`dream mcp` do this for each call.

The port also refuses web pages: a request with an `Origin` or
`Sec-Fetch-Site` header, or a `Host` that is not `localhost` or an IP
address, gets 403.

## 3. Pick a path

| Path | Use it when | Entry |
|---|---|---|
| MCP tools | your client speaks MCP (Claude Code) | `POST <url>/mcp`, or `dream mcp` on stdio |
| RPC methods | you write a script or use curl | `POST <url>/rpc`, JSON-RPC 2.0 |
| `dream run` | you have a shell on the same machine | `dream run "<line>" [--json]` |

### MCP

The Streamable HTTP transport, protocol 2025-11-25 (2025-06-18 is also
accepted; 2025-03-26 is not, since it needs batches). It is stateless: no `Mcp-Session-Id`, no GET
stream; each request gets one `application/json` reply, and a
notification gets 202. Tools:

| Tool | Arguments | RPC method |
|---|---|---|
| `dream_run` | `line` | `shell.run` |
| `dream_read` | `path` | `fs.read` |
| `dream_write` | `path`, `text` | `fs.write` |
| `dream_list` | `path` (optional) | `fs.list` |
| `dream_info` | none | `sys.info` |
| `dream_app_send` | `app`, `msg` (any JSON) | `app.send` |
| `dream_app_state` | `app` | `app.state` |
| `dream_kernel_stage` | `wasm`, `receipt`, `module`, `signature`, `override` | `kernel.stage` |
| `dream_kernel_status` | none | `kernel.status` |
| `dream_kernel_rollback` | `module` (optional) | `kernel.rollback` |

The kernel tools stage, show and roll back the kernel or the shell
(F9-04). Staging and rollback also need the administrator capability: the
key in `DREAM_HOME/admin` as the header `Dream-Admin: <key>`; without it
they fail (`-32004`). `dream mcp` does not send it.

A result has `content` (the rendered text) and `structuredContent`
(`{"value", "text"}`). A failed call has `isError: true` and the error's
text. In this repo, `.mcp.json` registers `dream` for Claude Code through
`dream mcp`, the stdio bridge. The bridge finds the instance and reads the
token again for each message, so it keeps working across restarts.

```sh
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"sh","version":"1"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dream_run","arguments":{"line":"ls | get name"}}}' \
  | dream mcp
```

```sh
curl -s "$URL/mcp" -H "Authorization: Bearer $(cat "$DREAM_HOME/token")" \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

### RPC

Methods: `shell.run {line}`, `fs.read {path}`, `fs.write {path, text}`,
`fs.list {path?}`, `fs.remove {path, recursive?}`, `sys.info`,
`app.send {app, msg}`, `app.state {app}`, and
`kernel.stage {wasm, receipt, module?, signature?, override?}`,
`kernel.status`, `kernel.rollback {module?}` (see MCP above). A result is
`{"value", "text"}`. Batches of up to 64 calls run in order.

```sh
curl -s "$URL/rpc" -H "Authorization: Bearer $(cat "$DREAM_HOME/token")" \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"shell.run","params":{"line":"[1 2 3] | math sum"}}'
# the result: {"value": 6, "text": "6\n"}
```

### dream run

```sh
dream run '"hello" | save hi.txt; ls | get name'   # the rendered table
dream run 'sys | get version' --json               # "0.1.0"
dream run '1 / 0'                                  # the error on stderr, exit 1
```

It prints the rendered text (no colors), or with `--json` the value as one
line of JSON. A drsh error goes to stderr with exit code 1. With no running
Dream it prints `dream: no running Dream at <home> ...` and exits 1.

## Self-hosting: build Dream from its chat box

In `dream chat --repo <checkout>` (repo mode, started by the person at the
host) you also edit the checkout and run its `just` recipes. The full loop
is in `docs/repo/self-hosting.md`; in short:

1. **An app:** `dream_run` `mkdir /apps/<name>`, `dream_write`
   `/apps/<name>/main.ts` (`command({ abi: "1.1", caps: [...], ... })`
   calling `sys`, see `docs/repo/syscalls.md`), then `dream_run` `<name>
   ...` and `help <name>`. Never write an app into the checkout.
2. **A kernel rule:** edit `crates/dream-kernel/src/` and the e2e tests
   that pin the old rule, `just kernel-release-start`, then `just
   kernel-release-wait` again and again until it exits 0 (2 means it
   still runs; the full suite can outlast one command), then `just
   kernel-stage`. It prints `activated the kernel <sha>` or why it was
   refused.
3. **Check it:** `dream_run` `kernel status` (`source: staged`, the new
   `sha256`, `watched_until`) and a line that uses the rule. Stage again
   only after `watched_until` is empty (30 s).
4. **A broken kernel** is refused (receipt, ABI, shadow replay) or rolled
   back in its watch window (trap, health check) to the last known good
   one; `kernel status | get log` shows each attempt.

Only the app's text, drsh lines and the kernel's bytes with its receipt
cross the port. Dream never sees the checkout, and drsh and its builtins
are sealed: no step changes them.

## Errors

| Code or status | Meaning |
|---|---|
| HTTP 401, `-32001` | no token or a wrong one; read `DREAM_HOME/token` |
| HTTP 403, `-32002` | a web page (`Origin`), or a `Host` that is not local |
| HTTP 413 | the body is over 6 MiB + 64 KiB |
| HTTP 415 | the body is not `Content-Type: application/json` |
| HTTP 400 on `/mcp` | not one JSON-RPC object, or an `MCP-Protocol-Version` Dream does not speak |
| HTTP 405 on `/mcp` | GET or DELETE: there is no stream and no session |
| `-32000` | the drsh line failed: `data` has its `name` (like `drsh::shell::not_found`) and `text` |
| `-32003` | Dream has the most sessions it allows; end one with `kill <id>` |
| `-32700`, `-32600`, `-32601`, `-32602`, `-32603` | JSON-RPC's own: parse, request, method, params, internal |
| MCP `isError: true` | the tool ran and failed (a shell error or a bad argument) |

Inside Dream, `help agents` says this in five lines.
