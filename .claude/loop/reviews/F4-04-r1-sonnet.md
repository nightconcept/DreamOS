verdict: PASS
fix_class: none
item: F4-04  round: 1  subject: item/F4-04@c7c608d

Seat: Sonnet. Lens: the contract, bullet by bullet. Scratch clone of the
worktree at c7c608d (the worktree was not touched).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `/ws/terminal` refuses a foreign `Origin` and a non-local `Host`, same rules and guard code as `/rpc` | `crates/dream/src/guard.rs` (`own_page`, shared `local_host`/`is_local` with `agent`); `main.rs` terminal handler calls `guard::own_page` before the upgrade; `rpc.rs` calls `guard::agent` | e2e `terminal_origin.rs`; raw handshake script `hs.py` against `just verify up` | proven. `Origin: http://evil.example` gets 403 `forbidden: the terminal opens only from Dream's own page (this Origin is another site)`. `null`, other port, `https`, trailing slash and userinfo Origins all 403. Host `evil.example:<port>` gets 403 `the Host header must be localhost or an IP address`. |
| 2 | Own page still connects from `localhost`, `127.0.0.1`, `[::1]`, and the banner's `--host` address; reconnect after a restart works | same | e2e `dreams_own_page_opens_a_terminal_from_each_local_address`, `..._on_the_host_address_in_the_banner`, `..._reconnects_to_its_session_after_a_restart`; real Chromium (Playwright) loaded the page from each address; browser spec `terminal.spec.mjs` "reconnects after a server restart" | proven (see below) |
| 3 | e2e tests: foreign Origin, missing Origin with cross-site fetch metadata, rebinding Host, own page; each fails without the fix; threat model records the rule | `tests/e2e/tests/terminal_origin.rs` (6 tests), `docs/repo/threat-model.md` "The terminal socket (F4-04)" | mutation runs below | proven |

### Raw handshake through the real binary
`just verify up --name F4-04-r1-sonnet`, then `python3 hs.py <port>` (a plain socket, hand-written upgrade request):
```
evil origin                      HTTP/1.1 403 Forbidden | forbidden: the terminal opens only from Dream's own page (this Origin is another
evil+cross-site                  HTTP/1.1 403 Forbidden | ... (this request came from
null origin                      HTTP/1.1 403 Forbidden
no origin, cross-site            HTTP/1.1 403 Forbidden | ... (this request came from
rebind host                      HTTP/1.1 403 Forbidden | forbidden: the Host header must be localhost or an IP address
port mismatch Origin             HTTP/1.1 403 Forbidden
own 127.0.0.1                    HTTP/1.1 101 Switching Protocols
own localhost                    HTTP/1.1 101 Switching Protocols
own [::1]                        HTTP/1.1 101 Switching Protocols
no origin                        HTTP/1.1 101 Switching Protocols
origin trailing slash / userinfo HTTP/1.1 403 Forbidden
uppercase LOCALHOST / LocalHost  HTTP/1.1 101 Switching Protocols
```
Evidence folder: `target/verify/F4-04-r1-sonnet/` (in the scratch clone).

### Browser page
Playwright Chromium, `dream up --host 0.0.0.0`: page at `localhost`, `127.0.0.1` and the banner `Network:` address (192.168.1.162) each opened `ws://<that host>:<port>/ws/terminal` and the socket stayed open (no close). With `--host ::`: `localhost`, `[::1]` and `[::]` opened it (127.0.0.1 refused at TCP, as that listener is v6 only; not a guard matter).

### Mutation: guard reverted in the scratch clone
Removed the `guard::own_page` call in `main.rs`, rebuilt `dream` (the e2e tests use the built binary; a plain `cargo test` without `cargo build -p dream` ran the old binary and stayed green, which is how `just test` already works), reran `cargo test -p dream-e2e --test terminal_origin`: all 6 FAILED (`the terminal opened`, and `a foreign page reopened the session`), 0 passed.
Narrower mutations: drop the `Host` check from `own_page` only: `a_rebound_host_name_cannot_open_a_terminal` goes red. Drop the `Sec-Fetch-Site` check only: `a_missing_origin_with_fetch_metadata_from_another_site_is_refused` goes red.

## Findings
None at P0 or P1.

## UX notes
No visible UI change. The 403 bodies are one line, start with `forbidden: `, and say what to do or why. The page itself still renders (60 browser tests, including screenshots, pass).

## P2 for the hardening backlog
- A client with no `Origin` and no `Sec-Fetch-Site` (any local program) is let in by design; the threat model says so. Nothing to do now.
- `terminal_origin.rs` tests that only differ by Host (`localhost`, `127.0.0.1`, `[::1]`) assert the same thing; fine, not a problem.

## Suite output
`just locked check lint test-full` in the scratch clone: exit 0. Clippy `-D warnings`, crates, comments and waits lint clean. Every Rust test binary `ok` (0 failed, including `terminal_origin` 6 passed). Browser: `60 passed (36.2s)`.

## Docs vs behavior
- threat-model "The terminal socket (F4-04)": Host rule, `http://<Host>` Origin rule, no-Origin rule and `Sec-Fetch-Site` rule all match what the raw script showed; "`/rpc` stays stricter" matches `guard::agent`.
- architecture.md (terminal paragraph), testing.md (`socket_with`), verify-dream `features/launch.md`: match the code. `docs/ROADMAP.md` and `docs/PRD.md` untouched by the commit; no test weakened (only a new test file and a harness helper added).

## Earlier rounds
First round.

Housekeeping: other seats shared the scratch directory name `scratchpad/f404` early on, so my first build hit a cc error and the dir briefly vanished; my results above come from reruns on a clean `git status`. A leftover `dream` process seen at the end belongs to another seat's clone (`scratchpad/clone`), not mine; mine are all down.
