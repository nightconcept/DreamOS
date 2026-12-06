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
