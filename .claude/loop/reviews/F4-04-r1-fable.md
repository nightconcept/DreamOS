verdict: PASS
fix_class: none
item: F4-04  round: 1  subject: item/F4-04@c7c608d

Seat: FABLE. Lens: adversarial (get a terminal session from a page that is
not Dream's own). Built and attacked in a scratch clone of the worktree at
c7c608d; the worktree was not edited. I could not get around the handshake
guard: no header variant and no real browser page on another origin got a
`101`. One related hole is left outside the handshake (P2-1, framing); the
orchestrator should read it before it merges the seats.

## Repro setup (used by the commands below)

```sh
export DREAM_HOME=$(mktemp -d)
target/debug/dream up --no-open --port 0 --ready-json >$DREAM_HOME/out.log 2>&1 &
until [ -s $DREAM_HOME/run.json ]; do sleep 0.1; done
PORT=$(python3 -c "import json,os;print(json.load(open(os.environ['DREAM_HOME']+'/run.json'))['url'].rsplit(':',1)[1])")
# raw handshake: python3 matrix.py $PORT <dir of hs.py>   (stdlib sockets; sends
#   GET /ws/terminal + the listed headers + Upgrade/Connection/Sec-WebSocket-*; prints the status line)
# real browsers: node real.mjs <chromium|firefox|webkit> $PORT <dir>   (Playwright 1.65.2:
#   Chromium 159, Firefox 159, WebKit 27.2; a logging TCP forwarder in front of
#   Dream prints the handshake headers each browser really sends and Dream's reply)
# when done: kill -INT %1
```

## Done-when proof

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `/ws/terminal` refuses a foreign `Origin` and a non-local `Host`, same rules and code as `/rpc` | `crates/dream/src/guard.rs` (`own_page`, `agent`, shared `local_host`), `main.rs:180`, `rpc.rs:58` | `matrix.py`: 84 handshakes; real pages in 3 browsers (below) | proven |
| 1 | A page on another site cannot open a terminal session | same | `real.mjs`: other local app on another port (`127.0.0.1` and `localhost`), sandboxed iframe, blob worker, `file://`, `data:`, a foreign site, DNS rebinding, each to `ws://127.0.0.1`, `ws://localhost`, `ws://[::1]` → every one `403`; `ls /home` after → `[]` | proven for the handshake; see P2-1 for framing |
| 2 | Own page connects from `localhost`, `127.0.0.1`, `[::1]` | same | `real.mjs` own page in Chromium, Firefox, WebKit → `101`, status badge empty, on all three names | proven |
| 2 | Own page on the `--host` address in the banner | same | `up --host 0.0.0.0`; `Host: 192.168.1.162:59896` + `Origin: http://192.168.1.162:59896` → `101`; evil Origin → `403` | proven (raw handshake) |
| 2 | Reconnect after a restart | `terminal_origin.rs` `dreams_own_page_reconnects_to_its_session_after_a_restart` | ran in the suite → ok; Playwright suite 60 passed | proven by the tests (I did not attack it further) |
| 3 | e2e tests: foreign Origin, missing Origin + fetch metadata, rebinding Host, own page; each fails without the fix | `tests/e2e/tests/terminal_origin.rs` (6 tests) | with the guard call disabled in `main.rs`: `cargo test -p dream-e2e --test terminal_origin` → `0 passed; 6 failed`; restored → 6 ok | proven |
| 3 | Threat model records the rule | `docs/repo/threat-model.md` "The terminal socket (F4-04)" | read; it matches what the binary does in every row below | proven |

## Findings

None at P0 or P1.

## What held (attacks that found nothing)

**Real browsers** (`node real.mjs <browser> $PORT <dir>`; "wire" lines are what the
browser sent, taken from the forwarder). Sample, Firefox:

```text
## OWN PAGE via forwarder http://localhost:54471
   wire: Host: localhost:54471 ; Origin: http://localhost:54471 ; Sec-Fetch-Mode: websocket ; Sec-Fetch-Site: same-origin  =>  HTTP/1.1 101 Switching Protocols
## ATTACK other local app http://localhost:54472
   wire: Host: localhost:54471 ; Origin: http://localhost:54472 ; Sec-Fetch-Site: same-site  =>  HTTP/1.1 403 Forbidden
   wire: Host: 127.0.0.1:54471 ; Origin: http://localhost:54472 ; Sec-Fetch-Site: cross-site  =>  HTTP/1.1 403 Forbidden
## ATTACK sandboxed iframe (Origin null)
   wire: Host: 127.0.0.1:54471 ; Origin: null ; Sec-Fetch-Site: cross-site  =>  HTTP/1.1 403 Forbidden
## ATTACK file:// page
   wire: Host: 127.0.0.1:54471 ; Origin: null ; Sec-Fetch-Site: cross-site  =>  HTTP/1.1 403 Forbidden
## REBIND Dream's page loaded under the attacker's name http://rebind.evil.example:54471/
status badge: "Disconnected. Reconnecting…"
   wire: Host: rebind.evil.example:54471 ; Origin: http://rebind.evil.example:54471  =>  HTTP/1.1 403 Forbidden
```

- What each browser really sends, which the e2e tests only assume: Chromium
  sends `Origin` and no `Sec-Fetch-*` on a WebSocket; Firefox and WebKit send
  `Origin` and `Sec-Fetch-Site`. On Dream's own page all three send
  `Origin: http://<Host>`, and Firefox and WebKit send
  `Sec-Fetch-Site: same-origin`, so the own page is not locked out. Every
  browser sent an `Origin` on every WebSocket (a `file://`, `data:` or
  sandboxed page sends `null`), so the "no `Origin`" door is not reachable
  from a page.
- Another local app on another port is `same-site` to Firefox and WebKit and
  has no fetch metadata in Chromium; the `Origin` compare (with the port) is
  what stops it, in all three.
- Rebinding (`evil.example` mapped to 127.0.0.1 with Chromium's
  `--host-resolver-rules` and Firefox's `network.dns.localDomains`): `403`
  from the `Host` rule, both for an attacker page and for Dream's page
  loaded under the attacker's name.

**Raw handshakes** (`python3 matrix.py $PORT <dir>`, 84 cases). All `403` unless listed:

- Origin forms: `null`, empty, `file://`, `chrome-extension://…`,
  `moz-extension://…`, other port, `localhost` against a `127.0.0.1` Host,
  `https`, `HTTP://` scheme, trailing `/`, trailing dot, `a@host`,
  `evil.example@host`, `host.evil.example`, two origins in one value, comma
  list, leading tab, elided `:80`, explicit `:80`.
- Host forms: `evil.example`, `localtest.me`, `127.0.0.1.nip.io`,
  `localhost.`, `evil.localhost`, `2130706433`, `0x7f000001`, `0177.0.0.1`,
  `127.1`, zone ids (`%25lo0`, `%lo0`), userinfo, `X-Forwarded-Host` and
  `Forwarded` with a foreign `Host`, empty, missing.
- `Sec-Fetch-Site` with no Origin: `cross-site`, `same-site`, `none`, empty,
  `Same-Origin` (wrong case); and `same-origin` with a foreign Origin.
- Request line and route: absolute-form with a foreign Origin; absolute-form
  with a foreign `Host`; `/ws/terminal/`, `//ws/terminal`, `/WS/TERMINAL`,
  `/ws/%74erminal`, `/ws/terminal;x`, `/./ws/terminal` → `404`; POST, PUT,
  HEAD, OPTIONS, CONNECT → `405`; HTTP/1.0 → `426`; obs-fold → `400`.
- `101`, all of them only for a client that is not a browser (it writes its
  own headers, and could send no `Origin` at all): no Origin; two `Origin`
  headers with Dream's first; two `Sec-Fetch-Site` with `same-origin` first;
  two `Host` headers with the local one first and no Origin; `Sec-Fetch-Mode`
  and `-Dest` without `-Site`; absolute-form with a local `Host` and no
  Origin. Also `101` for IP literals with a matching Origin
  (`[::ffff:127.0.0.1]`, `[0:0::1]`, `LOCALHOST`, any public IPv4): a
  browser sends those only for a page it loaded from that same address.

**`/rpc` still refuses what it did** (curl, with the right token unless said):
plain → 200; no token → 401; own `Origin`, `Origin: null`,
`Sec-Fetch-Site: same-origin`, `Sec-Fetch-Site: none`, Host
`127.0.0.1.nip.io`, `localhost.`, `2130706433` → 403; `text/plain` → 415;
`OPTIONS` → 405 with no `Access-Control-*`; a WebSocket upgrade on `/rpc` → 405.

**Other routes.** The router has `/ws/terminal`, `/api/config`, `/rpc` and the
static assets. `/api/config` is GET only (POST/PUT/DELETE/PATCH → 405) and
gives the theme and `screen_reader`; the assets answer any method with the
file. Nothing else changes state. The page reads nothing from its URL, hash
or `postMessage` (`grep -n 'location\.\|postMessage\|searchParams\|hash' web/terminal.js`
hits only `location.protocol` and `location.host`).

## P2 for the hardening backlog

- P2-1 `crates/dream/src/web.rs` (page responses carry no `X-Frame-Options`
  and no `Content-Security-Policy: frame-ancestors`): a page on another site
  can put Dream's own page in an invisible frame. The frame is Dream's page,
  so its handshake passes the guard and a live terminal opens inside the
  foreign page. The foreign page cannot read it or send lines by script, but
  it can give the frame focus, and then the keys the user types on the
  foreign page go to the terminal. Reproduced in Firefox with no click.
  Ran: `node frame.mjs firefox $PORT` (a page at `http://evil.example:<R>`
  with `<iframe src="http://localhost:$PORT/" style="opacity:0…">` and
  `setInterval(() => f.focus(), 200)`, then Playwright types
  `"typed on firefox at the evil page" | save /home/framed-firefox.txt` and
  Enter on the top page), then `shell.run "ls /home | get name"` over RPC →

  ```text
  firefox top page: http://evil.example:55559/ | frames: http://evil.example:55559/ , http://localhost:54109/
  {"value":["/home/framed-firefox.txt"], …}
  curl -s -D- -o /dev/null http://127.0.0.1:$PORT/ | grep -i -E 'x-frame|content-security'  → (nothing)
  ```

  The same run in Chromium and WebKit saved no file (the keys did not reach
  the frame without a click); I have no result for the variant with one
  click first. It needs the user to type the attacker's line and Enter, so I
  rated it P2. Bullet 1 says "a page on another site cannot open a terminal
  session": read by its handshake wording it is met; read broadly this is a
  P1, and the orchestrator decides. Fix: send
  `Content-Security-Policy: frame-ancestors 'none'` (and
  `X-Frame-Options: DENY`) on the page, with an e2e check of the header.
- P2-2 `crates/dream/src/guard.rs` (`is_local`): Dream's own page does not
  connect when the user opens it by a name other than `localhost`, such as
  `mymac.local` in `--host` mode or `localhost.`. Ran: `Host: mymac.local:59896`
  + `Origin: http://mymac.local:59896` → `403 forbidden: the Host header must
  be localhost or an IP address`. The page then only shows "Disconnected.
  Reconnecting…" and never says why. The contract asks only for the banner's
  address, so this is polish: show the 403's reason on the page, or note the
  limit in the `--host` docs.
- P2-3 threat model, "No `Origin`": with `--host 0.0.0.0` any machine on the
  LAN gets a terminal with a raw client and no token. Ran:
  `Host: 192.168.1.162:59896`, no Origin → `101`. The model already says
  `--host` is outside it; `/rpc` on the same listener does need the token, so
  the terminal is now the weaker door. On a shared machine the same holds for
  another OS user on localhost (not run: one user here).
- P2-4 `tests/e2e/tests/terminal_origin.rs`: the tests write the browser
  headers by hand (`Sec-Fetch-Site: same-origin` on the own page). No test
  drives a real Firefox or WebKit, the two browsers that send that header; if
  one changes what it sends for a WebSocket, the own page breaks with the
  suite green. The Playwright suite runs Chromium only, which sends no
  `Sec-Fetch-*` here.
- P2-5 flake: `apps::the_apps_of_one_line_share_a_time_limit` failed once in
  my first suite run, while three browsers and other seats loaded the
  machine (`the app work was stopped: it ran past its time limit of 2 s`). It
  has an open flaky row (`docs/repo/backlog/ci-2026-12-06-02.md`); alone it
  passed 3 of 3, and the branch touches no app code.

## UX notes

No screen changes. The three 403 texts read clearly and say which rule
failed. A refused page shows only "Disconnected. Reconnecting…" (P2-2).

## Suite output

Scratch clone at c7c608d. Note: `scripts/looplib.py lock` in a clone takes the
clone's own `heavy.lock`, not the main checkout's, so my runs were not
serialized with the other seats.

```text
run 1 (just check test): check ok; test stopped at apps: 23 passed; 1 failed (P2-5)
rerun of that test alone, 3 times: 1 passed; 0 failed (each)
run 2 (cargo test --workspace --locked --no-fail-fast): 37 "test result: ok" lines, 390 passed, 0 failed, cargo_exit=0
playwright: 60 passed (28.3s), pw_exit=0
```

Tampering check: `git diff dev/0.1.0...item/F4-04 -- tests/ docs/PRD.md docs/ROADMAP.md`
removes no line; no `#[ignore]`; the stub grep has no hit.

## Earlier rounds

Round 1: none. This item is the fix for the note in `reviews/F4-01-r1-fable.md`;
that exact repro (`Origin: http://evil.example`) now gets `403`.

## Evidence

Scratch scripts (session scratchpad, not in the repo): `hs.py` and
`matrix.py` (raw handshakes), `real.mjs` (three browsers, own page and
attacker pages, logging forwarder), `frame.mjs` (P2-1), and the browser
transcripts `real-chromium.txt`, `real-firefox.txt`, `real-webkit.txt`. No
`dream` process of mine is left running; my scratch `DREAM_HOME` folders are
removed. Twice a scratch `dream` of mine was stopped by SIGTERM from outside
(another session shares the scratchpad); I reran those steps with a renamed
copy of the binary.
