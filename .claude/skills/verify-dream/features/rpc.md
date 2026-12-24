# RPC: agents call Dream through its port

## What it is

`POST /rpc` speaks JSON-RPC 2.0 (F4-01, decision 0008). Every call needs
the bearer token in `DREAM_HOME/token` (made at first boot, mode 0600 on
Unix). Calls run in one agents' session (kind `agent` in `ps`), on the same
files, journal and shared history as the terminal. The methods:

| Method | Params | Runs as |
|---|---|---|
| `shell.run` | `line` | the line, as if typed (it goes in the history) |
| `fs.read` | `path` | `cat <path>` |
| `fs.write` | `path`, `text` | `<text> \| save --force <path>` |
| `fs.list` | `path` (default: the session's folder) | `ls [path]` |
| `fs.remove` | `path`, `recursive` (default `false`) | `rm [--recursive] <path>` |
| `sys.info` | none | `sys` |
| `app.send` | `app`, `msg` (any JSON) | `app send <app> <msg>` |
| `app.state` | `app` | `app state <app>` |
| `kernel.stage` | `wasm`, `receipt`, `module`, `signature`, `override` | the supervisor (needs `Dream-Admin`; see kernel.md) |
| `kernel.status` | none | the supervisor, as `kernel status` |
| `kernel.rollback` | `module` (default `kernel`) | the supervisor (needs `Dream-Admin`) |

A result is `{"value": <plain JSON, as to json writes it>, "text": <the
output, no colors>}`. A shell error is error `-32000` with
`data: {"name", "text"}`. `dream up` also writes `DREAM_HOME/run.json`
(`{"url", "pid"}`), removed on a clean exit. See `/rpc` in
`docs/repo/architecture.md` and "The agent port" in
`docs/repo/threat-model.md`.

## How to drive it

```sh
just verify run 'mkdir notes' '"from the terminal" | save notes/t.txt'
just verify rpc shell.run '{"line": "ls | get name"}'
just verify rpc fs.read '{"path": "notes/t.txt"}'
just verify rpc fs.write '{"path": "/home/notes/agent.txt", "text": "from the agent\n"}'
just verify rpc fs.write '{"path": "/sys/info", "text": "x"}'
just verify rpc sys.info --no-token
just verify run 'cat notes/agent.txt' 'ps'
```

Without the helper, read the token and post with any HTTP client:

```sh
curl -s http://127.0.0.1:<port>/rpc -H "Authorization: Bearer $(cat <DREAM_HOME>/token)" \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"shell.run","params":{"line":"ls"}}'
```

## What proves it works

```text
❯ rpc shell.run {"line": "ls | get name"}
HTTP 200
╭───┬───────╮
│ 0 │ notes │
╰───┴───────╯
value: ["notes"]
[ok]
❯ rpc fs.read {"path": "notes/t.txt"}
HTTP 200
from the terminal
value: "from the terminal"
[ok]
❯ rpc fs.write {"path": "/sys/info", "text": "x"}
HTTP 200
Error: drsh::shell::read_only
  × `/sys/info` is in /sys, which is read-only: its files are live views of the system
...
[error -32000 drsh::shell::read_only] `/sys/info` is in /sys, which is read-only: ...
❯ rpc sys.info (no token)
HTTP 401
[error -32001] unauthorized: send the token in DREAM_HOME/token as `Authorization: Bearer <token>`
```

Then in the terminal, `cat notes/agent.txt` prints `from the agent`, and
`ps` lists one `agent` and one `browser` session. A new terminal's
`history` holds `ls | get name`. A call that fails or is refused exits 1,
and `just` prints `error: recipe verify failed`: expected, not a failure.

## Known limits

- `shell.run` refuses a line with a control character (`\t`, `\n`, ESC,
  ...) or past 64 KiB, as typed keys could never make it
  (`drsh::parser::control_character`, `drsh::parser::line_too_long`). It is
  not journaled and does not enter the history.
- `fs.read` gives files up to the 1 MiB file limit. `fs.write` to a folder
  that does not exist fails (`does not exist`); make it first.
- `sys.info`'s `uptime` value is in nanoseconds (the text shows `3sec`).
- `run.json` is removed on Ctrl-C and SIGTERM (Ctrl-Break or console close
  on Windows); a SIGKILL or crash leaves it.

- One agents' session runs the calls, one at a time, in order. Its folder
  and variables carry over between calls, but not across a restart.
- `kill <id>` of the agents' session drops its folder and variables; the
  next call starts a new one.
- The token file is 0600 only on Unix. On Windows it keeps the access
  rules of `DREAM_HOME` (in `%APPDATA%`, the user's own).
- A request with an `Origin` or `Sec-Fetch-Site` header, or a `Host` that
  is not `localhost` or an IP address, gets 403: web pages cannot call it.
