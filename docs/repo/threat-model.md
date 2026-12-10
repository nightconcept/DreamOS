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

## The agent port (F4-01, F4-02)

`POST /rpc` and `POST /mcp` let an agent run lines and change files, so
they have more guards than the page. `/mcp` runs the same guards as
`/rpc`, from the same code (`Rpc::admit` in `rpc.rs`), and its tools run
`/rpc`'s operations. `dream run` and `dream mcp` read the token from
`DREAM_HOME/token` for each call; `.mcp.json` holds no token. They take
from `run.json` only a live pid and a loopback address or one of this
machine's own. Before they send the token, the program on that port must
prove that it holds it: `POST /hello` with a fresh client nonce gets a
server nonce and HMAC-SHA256 over both, keyed by the token, which the
client checks in constant time. A program that is not Dream (a reused
pid, pid 1 from the container's `run.json`, another program on the port)
cannot answer, so it never gets the token, a line or file text. They use
no proxy and no redirects, wait at most 2 s to connect and 5 s for the
proof, and print a reply's control characters as `?`. `dream mcp` passes
on only the response to the id it sent.

- **The token.** Every call needs `Authorization: Bearer <token>` from
  `DREAM_HOME/token`, compared in constant time. No reply or log holds
  it. On Unix the file is mode 0600. On Windows Dream sets no ACL: the
  file has the access rules of `DREAM_HOME` (`%APPDATA%` is the user's
  own folder). A process that runs as the user can read it; that is the
  same trust as the user's own session.
- **Not from web pages.** A request with an `Origin` or `Sec-Fetch-Site`
  header (a browser always sends one with a POST) gets 403, and so does a
  `Host` that is not `localhost` or an IP address (a page that rebinds
  its own name to 127.0.0.1). It must also be `application/json`, which a
  page cannot send to another origin without a CORS preflight, which
  `/rpc` does not answer.
- **Same binding and limits.** `/rpc` is on the same listeners as the
  page (localhost unless `--host`). A body is at most 6 MiB + 64 KiB, a
  batch at most 64 calls, and each call has the shell's line, work,
  output and filesystem limits.
- **Same rules.** A call runs as a line of the agents' session: Dream's
  own filesystem only, `/sys` read-only, journaled before it runs with the
  principal (`agent`), committed before the reply.
- **Same input.** A `shell.run` line must be one typed keys could make: no
  control character (so no escape sequence) and at most 64 KiB. Else it
  is refused before the journal and the shared history, so it never
  reaches a terminal on Up.

## Kernel and shell swaps (F9-04)

`kernel.stage` replaces the system's rules, so the agent token is not
enough.

- **The administrator capability.** Staging through the port, and
  rollback through the port (`kernel.rollback`), need the header
  `Dream-Admin: <key>` with the key in `DREAM_HOME/admin` (64 hex digits
  from the OS random source, made at the first boot like the token, mode
  0600 on Unix), compared in constant time (PRD S-05). Every attempt,
  refused or not, is audited with who made it (`admin`, `agent`, `session
  <id>` or `supervisor`); no audit holds a key. The audit log has its own
  table outside the journal's retention, and refused attempts that are
  alike merge into one counted record, so an agent's refused calls
  cannot push the administrator's records out of it. A process that runs
  as the user can read both files: the same trust as the user.
- **Rollback from a terminal.** The builtin `kernel rollback [--shell]`
  needs no credential in a terminal session. `/ws/terminal` is local
  (loopback, an allowed `Origin`) and takes no token, so any program
  that runs as the user, an agent included, can open a terminal and roll
  back: the person at their own terminal is in charge (VISION). A
  rollback only goes to the last known good build, never to a module of
  the caller's choosing, and it is audited as `session <id>`. An agent's
  own session (`shell.run`, `dream run`) is refused, so a rollback is
  never a side effect of the agent port.
- **Tested modules only.** A kernel or shell needs a test receipt bound
  to its SHA-256 that shows a passing suite and the golden tests of each
  ABI version it serves. The receipt is not signed: it stops a mistake,
  not an administrator. It must also match the host calls and serve the
  ABI of the shell and the installed apps, and a shadow replay of recent
  lines, from a copy in memory of the files as they were before those
  lines ran, must give the same results.
- **The sealed shell.** A shell runs only with an ed25519 signature by a
  Dream release key (decision 0009): the key the build was given
  (`DREAM_RELEASE_PUBLIC_KEY`) and, in debug builds only, the test
  suite's key, whose secret half is public in `tests/e2e/src/swap.rs`. A
  release build never trusts it, and never reads `DREAM_TEST_KERNEL`.
- **Rollback.** A module that traps or fails its health check in its
  30 s watch window goes back to the last known good one at once. Only a
  module that finished its window becomes a known good one: a second
  stage in the window is refused, and the module stays in `staged/`
  until its window ends, so a crash in the window boots it watched
  again, not as a proven module.
- **Host files.** A `kernel.wasm` that the user copies into
  `computers/default/kernel/` boots without a receipt: only the port
  checks receipts, and host files are the user's trust. A shell still
  needs its release signature there.

## Supervisor upgrades (F9-06)

`supervisor.upgrade` runs a host binary of the caller's choosing as the
supervisor, so it is the strongest call on the port.

- **Administrator only.** It needs the `Dream-Admin` header, like
  `kernel.stage`; the agent token alone is refused (-32004) and logged.
  `dream upgrade` reads the key from `DREAM_HOME/admin`, the same trust as
  the user.
- **Tested binaries only.** The binary needs a test receipt bound to its
  SHA-256 with a passing suite. Like a kernel receipt it is not signed: it
  stops a mistake, not an administrator. Dream copies the binary into
  `computers/default/supervisor/<sha12>/` and checks that copy, so a
  later change to the given path cannot swap what runs.
- **Sockets stay private.** The listening sockets go only to the
  launcher's own child (fds kept across exec on Unix; a duplicate for that
  child's pid on Windows); nothing else inherits them.
- **The log stays the administrator's.** Refusals of callers without the
  administrator key are one counted record per reason, so they cannot push
  the administrator's records out of the newest 20, and the `binary` and
  `outcome` text of a record is cut to 256 characters without control
  characters.

## The terminal socket (F4-04)

`/ws/terminal` runs lines like the agent port, with no token, and a
WebSocket is not bound by the same-origin policy. So its handshake has the
same `Host` rule as `/rpc`, from the same code (`crates/dream/src/guard.rs`),
and a rule for `Origin` that lets Dream's own page in:

- **The `Host`** is `localhost` or an IP address, with any port. A page that
  rebinds its own name to 127.0.0.1 sends its name, and gets 403.
- **An `Origin`** must be exactly `http://<Host>`: the page the browser
  loaded from the address it now connects to. That is Dream's own page on
  `localhost`, `127.0.0.1`, `[::1]` or the `--host` address in the banner,
  and also behind a port mapping (a container), where the browser's port is
  not Dream's. Any other origin (another site, another port, `https`,
  `null`) gets 403.
- **Framing.** Dream sends `Content-Security-Policy: frame-ancestors 'none'`
  and `X-Frame-Options: DENY` on every response. The `Origin` rule is only
  safe if no other site can frame Dream's own page: a framed page sends
  Dream's own `Origin`, and could receive the user's keys. The tests are
  `the_page_and_every_asset_refuse_to_be_framed`
  (`tests/e2e/tests/terminal_origin.rs`) and `tests/browser/framing.spec.mjs`.
- **No `Origin`.** A browser always sends one on a WebSocket handshake, so a
  handshake without one is not from a web page (the e2e harness, `curl`).
  It is let in, unless it has `Sec-Fetch-Site` with any value other than
  `same-origin`: that is browser fetch metadata from another site (or none),
  and it gets 403. A program that runs as the user can open the socket; that
  is the same trust as the user's own session.

`/rpc` stays stricter: any `Origin` or `Sec-Fetch-Site` gets 403 there.

## The chat box (F4-03)

The chat box types into a Claude Code session that runs **on the host**
(`dream chat`, decision 0008). Whoever can reach the chat channel can
therefore drive a host process, so the boundary is in four places:

- **The page socket.** `/ws/chat` has the terminal's guards, from the same
  code (`guard::own_page`): a local `Host`, and Dream's own `Origin` or none.
  The framing headers keep other sites from framing the page that holds it.
  A page can only send `{"type": "say", "text"}` (at most 64 KiB). The
  bridge builds the stream-json line itself, so a page cannot forge a
  control message to Claude Code. The page draws every event as text
  (`textContent`), never as HTML.
- **The bridge socket.** `/ws/chat/bridge` has the agent port's guards: no
  `Origin` or `Sec-Fetch-Site` and a local `Host` (403), and the token (401),
  compared in constant time. One bridge at a time (409). Dream keeps only the
  event types and fields it knows, and cuts each text at 64 KiB. Neither
  socket runs a line or touches Dream's files: the chat gives no authority
  over Dream.
- **Claude Code's authority.** `dream chat` starts Claude Code with no
  built-in tool (`--tools ""`, `--restricted`, and `--disallowedTools` for
  every host tool), only the `dream` MCP server (`--strict-mcp-config`), and
  `--permission-mode dontAsk --permission-prompts none --allowedTools
  mcp__dream`: a tool that is not a `dream` tool is refused, and nobody is
  asked. `--restricted` also ignores the user, project and local settings
  files (their hooks), and `--disable-slash-commands` turns off skills. It
  runs in the empty `DREAM_HOME/chat`. So Claude Code acts only on Dream,
  through MCP with the agent token, like any agent. The tests are
  `claude_code_gets_only_dreams_tools_and_no_host_tool_runs`
  (`tests/e2e/tests/chat.rs`; the stand-in applies Claude Code's tool rules
  and really writes the host file if they let a host tool through).
- **The token.** `dream chat` sends the token only in its own handshake.
  Claude Code gets no token in its arguments or environment: its `dream mcp`
  reads `DREAM_HOME/token` itself. No chat event holds it
  (`neither_the_page_nor_claude_code_ever_gets_the_token`).

Claude Code still runs as the user, with the user's Claude login and
network. A prompt that reaches the box can spend the user's Claude usage and
make Claude Code change Dream, as the user could from the terminal. Managed
(policy) settings of Claude Code still apply.

## Chat repo mode (F9-07)

`dream chat --repo <path>` gives the chat box's Claude Code session tools
on the host, so it can change Dream's source, build it, test it and stage
it (decision 0007). That is a different trust level from the Dream-only
session, so it is set where the person sits, not where the page is.

- **What it grants.** Claude Code runs in the checkout, with the file
  tools (`Read`, `Edit`, `Write`, `Glob`, `Grep`) that `--restricted`
  confines to it, and `Bash` allowed only for these exact commands:
  `just build`, `just check`, `just test`, `just fmt`, `just lint`, `just
  ready`, `just kernel-release`, `just kernel-release-start`, `just
  kernel-release-wait` and `just kernel-stage`, and each as
  `mise exec -- just <recipe>`. `kernel-release-start` runs the release
  as a detached process that outlives the call (on Linux and macOS, also
  the session), so the full suite fits a session whose calls stop after
  10 minutes ([self-hosting.md](self-hosting.md)); it runs only the
  fixed release and adds no authority. A rule names the whole command, with no
  wildcard, so no argument or option can follow it: `just`'s own
  options run any program (`just --command <program>`) or another
  justfile (`just --justfile <file>`), so `--disallowedTools` also
  refuses `Bash(just -*)`, `Bash(just --*)` and their `mise exec --`
  forms as a second wall. Claude Code itself also runs, with no rule,
  commands it judges read-only (version 2.1.336 ran `ps -ef`, `id -un`,
  `uname -a` and `echo $HOME` in repo mode), and some of those read the
  host outside the checkout: the process list, the user and host names,
  and any variable of the inherited environment. Claude Code has no
  switch that turns this off, so `--disallowedTools` also refuses, by
  name, each read-only command that version auto-allows (`ps`, `id`,
  `uname`, `echo`, `printf`, `hostname`, `date`, `git`, `gh`, `cat`,
  `ls`, `find`, wrappers such as `timeout` and `command`, and the rest
  of `HOST_READERS` in `claude.rs`), and any command with `$` or a
  backtick in it. A real Claude Code 2.1.336 run refused all of these
  and still ran `just build`. That list is all that closes it: a
  read-only command it misses, or one a later Claude Code adds, still
  runs, and it can read the process list, user and host names, or
  environment variables. That gap is accepted as part of the user's own
  authority below. `PowerShell`, web and agent tools are refused with
  no prompt. `--restricted` also
  ignores the checkout's own Claude Code settings, and lets only a
  person approve writes to git and tool settings files. `just
  kernel-stage` runs `dream stage`, which reads `DREAM_HOME/admin` and
  stages through the port as `admin`, audited like any stage. The scope
  is a convenience, not a sandbox: the session can edit the justfile and
  the code its recipes build and run. Config files in the checkout run
  code before any recipe does: `mise.toml` and `mise.local.toml` (`[env]`
  with `{{exec()}}` templates or `_.source`, and `JUST_*` or `MISE_*`
  variables set there, all read by `mise exec -- just`),
  `.cargo/config.toml` (`rustc-wrapper`, runners), and `build.rs` and
  proc macros. An edited recipe or config still runs as
  the user, with the user's network, the inherited environment and every
  file the user can read, `DREAM_HOME/admin` and the token included. So
  repo mode is the user's own authority on the host, and is treated as
  such: only the user starts it, the box always says so, and the person
  watching sees each edit before the recipe that runs it.
- **Who can start it.** Only a person who runs `dream chat --repo` on the
  host, as the user. Dream never starts Claude Code: the `dream chat`
  process does, and repo mode is in that process's arguments alone. The
  bridge socket needs the token and no browser headers, and takes one
  bridge at a time (409), so a second bridge cannot take over a running
  session.
- **Why the page cannot escalate.** The page sends only `{"type":
  "say", "text"}`; other types and fields are refused or dropped, and
  `dream chat` turns a `say` into a stream-json user line itself. No RPC
  method, MCP tool or drsh line starts, stops or changes a session. A
  token holder can open the bridge socket and send `Dream-Chat-Repo`, but
  that only labels the transcript: it starts no Claude Code and grants
  no tool. The tests try each way in:
  `a_page_or_the_port_cannot_start_a_session_and_dream_never_starts_claude_code`
  (with a `claude` on Dream's `PATH` that would log a start) and
  `a_dream_only_session_keeps_no_host_tools_whatever_the_page_or_the_port_sends`
  (`tests/e2e/tests/chat_repo.rs`).
- **The marker.** While a bridge in repo mode is attached, `status` and
  `joined` carry `repo` (the checkout), and the box shows `repo mode
  <path>` above its log, where it never scrolls away; the corner button
  has a warning border and dot and names the checkout. It goes when the
  bridge leaves.
- **What is left.** Whoever can type into the box drives a session with
  host authority: that is Dream's own page on a local `Host` (the
  `/ws/chat` guards), and any program that runs as the user. Text that
  the session reads from Dream (files, app output) can steer it, as any
  agent's input can; Claude Code's tool rules are the limit, and the
  person watches every tool call in the box. A Dream-only session keeps
  no host tool, whatever the page sends.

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
  item, as one new file in `docs/repo/backlog/`.
- Items F3-03a to F3-03d clear the backlog before agents connect over the
  network port (F4), because F4 raises the exposure.

## Hardening backlog

Each row is one file in [`backlog/`](backlog/) (`<from>-<n>.md`: `from`,
`finding`, `severity`, `closed-by`, `decision`). The files are the only copy;
no table is committed. `just backlog` prints the table, and
`just backlog --open` lists the rows that are not closed and have no
decision. See [agent-rules.md](agent-rules.md#the-hardening-backlog).
