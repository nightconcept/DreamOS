verdict: PASS
fix_class: none
item: F4-04  round: 1  subject: item/F4-04@c7c608d

Seat: OPUS. Lens: correctness and the threat model (`docs/repo/threat-model.md`,
"The terminal socket (F4-04)"). All runs below were in a scratch clone at c7c608d
(`$S/f404`), with heavy runs under the main checkout's loop lock. The worktree was
not changed, no `dream` process is left running, and the image `dream:f404-r1-opus`
was removed.

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `/ws/terminal` refuses a foreign `Origin` and a non-local `Host`, with the same rules and guard code as `/rpc` | `crates/dream/src/guard.rs` (`own_page`, and `local_host` shared with `agent`); `main.rs:181` calls it before the session is made | `terminal_origin.rs` (6 tests) passes. A mutant with the guard call removed: `cargo test -p dream-e2e --test terminal_origin` gives `0 passed; 6 failed` | proven |
| 1b | A page on another site cannot open a session from the user's browser | same | Real browsers: `real.mjs` serves a page on `http://127.0.0.1:18799` that opens `ws://127.0.0.1:<dream>/ws/terminal` and sends `"pwned" \| save /home/pwned.txt`. Output: `chromium/firefox/webkit evil page ... -> REFUSED` for all three. After that, `fs.list /home` gives `"value":[]` | proven |
| 2 | Own page connects from `localhost`, `127.0.0.1`, `[::1]`, and the `--host` banner address; reconnects after a restart | `own_page` (Origin == `http://<Host>`) | Real browsers against the binary: `chromium/firefox/webkit http://{localhost,127.0.0.1,[::1]}:<p>/ socket opened banner received` (9 of 9). With `--host 0.0.0.0`: `chromium http://192.168.1.162:60061/ socket opened banner received`. e2e `dreams_own_page_reconnects_to_its_session_after_a_restart` and `..._on_the_host_address_in_the_banner` pass | proven |
| 3 | e2e tests for a foreign Origin, a missing Origin with cross-site fetch metadata, a DNS-rebinding Host, and the own page, each red without the fix; the threat model records the rule | `tests/e2e/tests/terminal_origin.rs`, `docs/repo/threat-model.md` | Mutant run above: all 6 FAILED. The threat model has the new section | proven |

`/rpc` is unchanged. `guard::agent` has the same body and messages as the old
`rpc::same_machine`. Live check: `curl -X POST ... -H "Origin: http://127.0.0.1:$P" /rpc`
gives `{"code":-32002,"message":"forbidden: RPC takes no requests from web pages (this one has an Origin)"}`.
The same request with no Origin gives `"result":{"value":[]...}`.

## Lens: is "Origin equals Host" sound?

Handshake probe: `curl` with the upgrade headers against `dream up --port 0` at c7c608d. Status per case:

```
no headers (harness/curl)                                    101
own page 127.0.0.1                                           101
uppercase Host, lowercase Origin                             101
Host localhost. (trailing dot)                               403
default port: Host localhost, Origin http://localhost        101
Host localhost:80 vs Origin http://localhost                 403
IPv6 zone id                                                 403
https Origin                                                 403
ws:// Origin                                                 403
Origin uppercase scheme                                      403
rebound name                                                 403
*.localhost name                                             403
LAN page origin to loopback                                  403
same-site fetch metadata, own Origin                         403
Origin with trailing slash                                   403
Origin with userinfo                                         403
Host with + port                                             101
0.0.0.0 Host and Origin                                      101
public IP literal Host=Origin                                101
```

What each engine sends (a header-echo server on two ports, a page on each, Playwright):

- **Chromium:** `Origin: http://<host>`, with no `Sec-Fetch-Site` on a WebSocket at all.
- **Firefox and WebKit:** `Sec-Fetch-Site: same-origin` for the own page. A page on another
  port of 127.0.0.1 sends `Origin: http://127.0.0.1:18742` and `Sec-Fetch-Site: same-site`.

So the `same-origin`-only rule does not lock out any of the three engines, and the Origin
comparison is the gate that matters.

- **DNS rebinding:** sound. A rebound page that connects to its own name sends
  `Host: evil.example:<p>`, which `local_host` refuses. If it connects to the IP literal, it
  sends `Origin: http://evil.example...`, which does not match. To get a matching pair, a
  browser must load a page from that IP:port, and that is Dream itself.
- **Public IP literal and `0.0.0.0`:** let in only when Origin equals Host. A browser sends
  that only for a page that the same socket address serves, which is Dream. Not an attack.
- **`https://`, `ws://`, `null`, uppercase scheme:** refused. Dream serves no TLS. Behind a
  TLS proxy the Host is a name and is refused anyway, which is outside the model.
- **Uppercase hosts:** browsers lowercase them, and the comparison is case-insensitive.
- **Trailing dot (`localhost.`):** refused. This can only lock out the user's own page if
  they type that URL. It does not let anyone in.
- **IPv6 zone ids:** refused. Browsers do not accept them in URLs.
- **Default port:** Dream on port 80 gives `Host: localhost` and `Origin: http://localhost`,
  which match (101). Only a non-browser sends `localhost:80`.
- **Port mapping (container):** proven. `docker run -p 127.0.0.1::7777` mapped host port 32941
  to 7777, and Chromium at `http://localhost:32941/` and `http://127.0.0.1:32941/` got
  `socket opened banner received`.
- **`--host 0.0.0.0` on a LAN:** the own page at the Network URL connects. A page on another
  origin is refused: a page served from `http://192.168.1.162:18799` that targets
  `ws://192.168.1.162:<p>` gave `REFUSED`. A LAN client with no Origin (curl) still gets a
  terminal. That is the case before this item too. The threat model ("`--host` with a
  non-loopback address is outside this model") and the `--host` help text ("exposes Dream's
  terminal on the network with no authentication") both say so. So under the model it is
  acceptable, not a finding.

## Findings

None at P0 or P1.

## P2 for the hardening backlog
- [ ] P2 `crates/dream/src/guard.rs:50` (`is_local`): the port check uses `u16::from_str`,
  which accepts a leading `+`. Ran: `Host: 127.0.0.1:+$P` → 101. Only a non-browser can send
  this, so the harm is nil. Fix: require ASCII digits.
- [ ] P2 `crates/dream/src/guard.rs:50`: the name `is_local` suggests loopback, but the
  function accepts any IP literal (`203.0.113.5` → 101, which is correct under the rule).
  Rename it to `is_ip_or_localhost` or similar.
- [ ] P2 (note, not run as an attack): the page sends no `frame-ancestors` and no
  `X-Frame-Options`. Another site can frame Dream's page, and the framed page's socket has
  Dream's own Origin, so it passes the guard. The attacker cannot script into the frame;
  only a clickjacking or typing lure is left. Consider `Content-Security-Policy: frame-ancestors 'none'` on `/`.

## UX notes
No visible change. The refused handshake body reads clearly and briefly:
`forbidden: the terminal opens only from Dream's own page (this Origin is another site)`.

## Suite output
- **`just locked check test` (first run):** `cargo check` was ok. In `tests/store.rs` 5 of 18
  failed, with `WebSocket protocol error: Connection reset without closing handshake`.
- **`store.rs` reruns:** the first rerun had 8 failures, including
  `dream up: stdout closed before the ready line`. Dream processes died before boot. Other
  seats ran in parallel at that time.
- **Why I do not raise this against the branch:**
  - `store.rs` opens sockets with no Origin, and the guard lets those in (see `no headers → 101`).
  - The failure mode is a process death before the ready line, not a 403.
  - The next 4 runs of `cargo test -p dream-e2e --test store` all gave `18 passed; 0 failed`.
- **`just test-full` under the lock:** `EXIT 0`, Rust `390 passed, 0 failed`, Playwright `60 passed (31.9s)`.
- **Note for the orchestrator:** there is no flaky row for `store.rs` in `docs/repo/backlog/`.
  If CI shows it red, add one or investigate. I am not raising it as a P0 because these
  failures do not come from this branch.
- **`just docker dream:f404-r1-opus` + `DREAM_IMAGE=dream:f404-r1-opus just docker-test`:**
  `6 passed; 0 failed`. The image was removed afterwards (`Untagged: dream:f404-r1-opus`).

## Earlier rounds
Round 1, so there are none.
