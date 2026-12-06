verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F4-01  round: 1  subject: item/F4-01@f476d55

Seat: FABLE. Lens: adversarial. Built and run in a scratch clone of the
worktree at f476d55 (`mise exec -- just locked build`); the worktree was
not edited. Every finding below has the command and the output it printed.

## Repro setup (used by every command below)

```sh
export DREAM_HOME=$(mktemp -d)
target/debug/dream up --no-open --port 0 --ready-json >$DREAM_HOME/out.log 2>&1 &
until [ -s $DREAM_HOME/run.json ]; do sleep 0.1; done
URL=$(python3 -c "import json,os;print(json.load(open(os.environ['DREAM_HOME']+'/run.json'))['url'])")/rpc
A="Authorization: Bearer $(cat $DREAM_HOME/token)"; J='Content-Type: application/json'
rpc() { curl -s $URL -H "$A" -H "$J" --data-binary @- | cut -c1-230; echo; }
# when done: kill -INT %1
```

## Done-when proof

Adversarial seat: I proved the bullets by driving the binary, not by reading
the tests. The e2e file `tests/e2e/tests/rpc.rs` has a test for each bullet
(listed in the last column); the other seats check their depth.

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `POST /rpc` JSON-RPC 2.0: `shell.run {line}` gives `{value, text}` | `crates/dream/src/rpc.rs:57`, `crates/drsh/src/lib.rs` `State::request` | `{"method":"shell.run","params":["1 + 1"]}` → `{"value":2,"text":"2\n"}`; 60 hostile lines run (values, errors, `sleep`, `cd`, `let`) | proven |
| 1 | `fs.read`, `fs.write`, `fs.list`, `fs.remove` | same | 32 round trips, 37 hostile paths, 12 remove cases | proven, with one gap: finding 1 |
| 1 | `sys.info` | same | `{"method":"sys.info"}` → `{"value":{"version":"0.1.0",...}}` | proven |
| 2 | Bearer token from `DREAM_HOME/token`, 0600, 401 without it | `rpc.rs:374`, `home.rs:251` | 17 Authorization variants (below); `ls -l token` → `-rw-------`; a 0644 token file is set back to 0600 | proven |
| 3 | `run.json` with URL and pid, removed on a clean exit | `home.rs:316`, `main.rs:147,223` | `cat run.json` → `{"url":"http://127.0.0.1:53691","pid":39293}`; gone after SIGINT; kept after SIGKILL; a second `dream` on the same home leaves it alone | proven (SIGTERM: see P2-1) |
| 4 | Same shell actor and journal; changes persist and show in the terminal | `session.rs` `call`, `step`, `request_journal` | RPC write read back over the WebSocket terminal and the reverse; 80 RPC creates raced with 20 terminal creates → `ls /home/cc \| length` = 100; `kill -9` mid-batch → 28 whole 90000-byte files, `pragma integrity_check` = ok, all `inputs` rows `done` | proven |
| 5 | e2e tests cover every method, the 401, and an RPC change visible to the terminal | `tests/e2e/tests/rpc.rs` (20 tests) | suite run, see "Suite output" | proven |

## Findings

- [ ] P1 `crates/drsh/src/lib.rs` (`State::request`, `Request::Read` runs `cat $path`; `answer` takes the value only after the rendered output passed `MAX_OUTPUT`): `fs.read` fails on files that `fs.write` (and the terminal) accept. The reply's `value` is built only after `cat`'s *rendered* text passes the 1 MiB output limit, and rendering adds a final line break and turns each `\n` into `\r\n`. So a file of plain text reads only up to 1048574 bytes, and a file of short lines stops far lower (a file of `x\n` lines: 699048 bytes; a file of only `\n`: half the limit). The file limit is 1048576 bytes, and `rpc.rs:15` sizes the body limit for "a file at the filesystem's limit". The file itself is whole (`open … | str length` gives its size, below); only the read method fails. Ran:
  ```sh
  python3 -c 'import json;print(json.dumps({"jsonrpc":"2.0","id":1,"method":"fs.write","params":{"path":"/home/max.txt","text":"y"*1048576}}))' | rpc
  echo '{"jsonrpc":"2.0","id":2,"method":"fs.read","params":{"path":"/home/max.txt"}}' | rpc
  python3 -c 'import json;print(json.dumps({"jsonrpc":"2.0","id":3,"method":"fs.write","params":{"path":"/home/lines.txt","text":"x\n"*358400}}))' | rpc
  echo '{"jsonrpc":"2.0","id":4,"method":"fs.read","params":{"path":"/home/lines.txt"}}' | rpc
  echo '{"jsonrpc":"2.0","id":5,"method":"shell.run","params":{"line":"open /home/lines.txt | str length"}}' | rpc
  ```
  →
  ```text
  {"jsonrpc":"2.0","id":1,"result":{"value":null,"text":""}}
  {"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"the output is too big (the limit is 1048576 bytes)","data":{"name":"drsh::shell::output_too_big",...
  {"jsonrpc":"2.0","id":3,"result":{"value":null,"text":""}}
  {"jsonrpc":"2.0","id":4,"error":{"code":-32000,"message":"the output is too big (the limit is 1048576 bytes)","data":{"name":"drsh::shell::output_too_big",...
  {"jsonrpc":"2.0","id":5,"result":{"value":716800,"text":"716800\n"}}
  ```
  (want: `fs.read` of any file within the 1 MiB file limit gives its exact text as `value`; a round trip `fs.write` → `fs.read` holds for every text `fs.write` accepts). Measured edges by bisection: `x`×n ok to 1048574; `x\n`×n ok to 699048; `\u202e`×n ok to 1048572. Below the edge the round trip is exact for all 20 contents I tried (CRLF, lone CR, NUL, ANSI/OSC, BOM, `.json`/`.toml`/`.csv`/`.nuon` names, bidi, 500 KiB). Fix: for `Request::Read` take the value without the output cap (the file limit already bounds it), or cap `text` only; add an e2e round trip at exactly `MAX_FILE` bytes and one of `"\n" * MAX_FILE`.

- [ ] P1 `crates/drsh/src/lib.rs` (`State::run_request`: `self.history.push(&line)` runs before `eval::run` checks `MAX_INPUT`): a `shell.run` line over the line limit is refused, but it is first pushed to the session's history and journaled whole. A line over `MAX_HISTORY_BYTES` (1 MiB) makes `History::trim` drop every entry, itself too, so `history` in the agents' session then gives a wrong value until the session restarts. The refused line (up to the 6 MiB body limit) also stays in `inputs` in `dream.db` for each call. The threat model added here says "each call has the shell's line … limits". Ran:
  ```sh
  python3 -c 'import json;print(json.dumps([{"jsonrpc":"2.0","id":1,"method":"shell.run","params":["history | length"]},{"jsonrpc":"2.0","id":2,"method":"shell.run","params":["\""+"A"*1100000+"\""]},{"jsonrpc":"2.0","id":3,"method":"shell.run","params":["history | length"]}]))' \
    | curl -s $URL -H "$A" -H "$J" --data-binary @- | python3 -c 'import json,sys
  for r in json.load(sys.stdin): print(r["id"], json.dumps(r.get("result") or r["error"]["message"])[:90])'
  sqlite3 $DREAM_HOME/computers/default/dream.db "select kind, status, length(data) from inputs order by id desc limit 2"
  ```
  →
  ```text
  1 {"value": 166, "text": "166\n"}
  2 "the line is too long (the limit is 65536 bytes)"
  3 {"value": 1, "text": "1\n"}
  rpc|done|72
  rpc|done|1100060
  ```
  (want: call 3 gives 167 or 168; a refused line changes no history, and the journal holds at most a line of the limit). The shared history in the store is intact (a new terminal still lists the old lines), so no data is lost; this is a wrong value, not a loss. Fix: refuse a line longer than `MAX_INPUT` before `history.push` (and before the journal write, or journal it cut short); add the e2e case to `a_line_longer_than_the_shell_allows_is_refused_by_the_shell` (assert `history | length` after it).

## What held (attacks that found nothing)

All run against the binary; the scripts are in the evidence list at the end.

- **Token.** 401 for: no header, `Bearer`, `Bearer ` (empty), upper-cased token, token minus one char, token plus one char, `Basic <token>`, tab separator, comma-joined values, token in the query, a wrong value before the right one in two `Authorization` headers. 400 from hyper for NUL padding and obs-fold. Accepted, by design: trailing spaces/tab after the token, `BEARER` with two spaces, the right value first of two headers. The compare loops over the whole token (`same_bytes`). The token is in no reply, not in `out.log`/`err.log`, and not in `dream.db*` (`grep -c` → 0).
- **Rebinding and browser origin.** 403 for `Origin: null`, same-origin `Origin`, empty `Origin:`, `Sec-Fetch-Site: none`, and for Host `localhost.`, `localhost.:80`, `127.0.0.1.nip.io`, `localhost.evil.com`, `evil.localhost`, `127.1`, `0x7f.1`, `2130706433`, `0`, `::1` (no brackets), `[::1]x`, `[fe80::1%25en0]`, `localhost:99999`, `localhost:`, `localhost:80:80`, `127.0.0.1:80@evil.com`, `evil.com@127.0.0.1`, `127.0.0.1,evil.com`, `127.0.0.1 evil.com`, Arabic-digit IP, empty Host, no Host (HTTP/1.0 and 1.1), absolute-form URI with `Host: evil.example`, `Host: evil.example` before `Host: 127.0.0.1`. Accepted: `localhost`, `LOCALHOST:80`, `[::1]`, `[::1]:99`, any literal IP (`8.8.8.8`, `[::ffff:1.2.3.4]`; the threat model says so), and `Host: 127.0.0.1` before a second `Host: evil.example` (a browser cannot send two).
- **CORS.** `OPTIONS /rpc` → 405 with no `Access-Control-*` header. `text/plain`, no type, `application/jsonx`, two `Content-Type` headers, `application/json , text/plain` → 415.
- **HTTP.** HTTP/1.0 with Host works; chunked body works; chunked + `Content-Length` handled by hyper as chunked (no second request smuggled); two `Content-Length` → 400; declared 99999999999 → 413; `/rpc/`, `//rpc`, `/RPC`, `/%72pc` → 404; GET/PUT → 405.
- **JSON.** Nesting of 200 and of 100000 `[` → `-32700 recursion limit exceeded`, the server stays up. Empty batch, 65 calls, nested batch, scalars in a batch, BOM, bad UTF-8, lone surrogate, trailing bytes, two documents: each gets the spec's error. Duplicate `method` keys: the last wins (serde), nothing skipped the checks.
- **Type confusion.** Number/null/array for `line`, `"true"` and `1` for `recursive`, unknown params, too many positional params, string `params`, object `id` → `-32602`/`-32600`. A control character in an unknown method name is shown as `?`.
- **Paths.** `..`, `../../../../etc/passwd`, `/etc/passwd`, `C:\Windows`, `\\?\C:\`, `file:///etc/passwd`, NUL in a path, 5000-byte and 3000-part paths, `~`, bidi and combining characters: none leaves Dream's tree; each gets a named shell error. `/sys` is read-only for write and remove; `/`, `/config`, `/apps`, `..` cannot be removed.
- **Injection into the fixed lines.** The path and text go in as variables, never as source. `fs.write` text `x" | save --force /home/inj/keep.txt; rm --recursive /home; "` is saved as that text; path `p.txt; rm keep.txt` makes a file of that name; `*`, `/home/inj/*.txt`, `--recursive`, `--help`, `-h`, `$nu`, `(ls)`, `` `x` `` as a path are plain names (`does not exist`). `keep.txt` survived all of it.
- **Races.** A terminal `kill` of the agents' session during a parked line → `-32603 the agents' session was killed by session 1; its waiting line saved nothing`, and the file is absent. A terminal write to the same file during a parked RPC line → `-32000 drsh::shell::files_changed … nothing was saved`, and the terminal's text stays. A caller that times out during a parked line: the parked write is dropped, `ps` shows one agent session.
- **Crash.** `kill -9` during a 64-write batch (after the terminal saw 13 files): restart shows 28 files, each 90000 bytes, earlier files intact, `pragma integrity_check` → `ok`. `kill -9` during a parked line: its file is absent after restart.
- **Token and run files.** `token` is 0600 at first boot; a 0644 file is set back; a token with a space, or bytes that are not UTF-8, stops the boot with a clear error; an empty file gets a new token. A second `dream` on the same home fails on the lock and does not touch `run.json`. With `--host 0.0.0.0` the LAN address still needs the token (401 without, 200 with).

## P2 for the hardening backlog

- P2-1 `crates/dream/src/main.rs` (only Ctrl-C/Ctrl-Break is handled): `run.json` stays after SIGTERM, the signal `kill`, `docker stop` and service managers send for a normal stop. Ran: `kill -TERM <pid>; sleep 1; ls $DREAM_HOME/run.json` → `…/run.json` (still there; after `kill -INT` → `No such file or directory`). An agent that trusts the file then gets a dead URL. If "clean exit" in the contract is meant to cover SIGTERM, this is a P1; the orchestrator decides. Fix: stop on SIGTERM the way Ctrl-C does.
- P2-2 `crates/dream/src/rpc.rs:119` (batch): a 5.6 KB request gives a 448 MB reply and 605 MiB peak RSS, and holds the agents' session for 20 s. Ran: write `"\u0000"*1000000` to `/home/nul.txt`, then a batch of 64 `fs.read` of it with `curl -o resp.bin -w 'HTTP %{http_code} size=%{size_download} time=%{time_total}'` → `HTTP 200 size=448003831 time=20.168665`; peak RSS 605088 KiB (56 MiB before). The server stays up. Fix: cap the total reply size of a batch.
- P2-3 `crates/dream/src/session.rs` (`request_journal`): every `fs.write` and every refused oversized line is journaled whole, and nothing trims it. About 150 writes of 1 MiB grew `dream.db` to 485703680 bytes (`ls -l`). The user's own input, no data lost.
- P2-4 `crates/dream/src/session.rs` (`call`): one caller's `sleep` blocks every other caller (the slot is held for the wait; up to `1day`). Ran: `shell.run "sleep 3sec"` in one thread, `sys.info` in another → the second waited 2.5 s. A notification with a `sleep` does the same and nobody sees a reply. A caller's client-side timeout during a wait also restarts the session, so the folder and variables are lost without an error on the next call (ran: `cd /config; let keep = 7`, then a 5 s sleep with a 1 s client timeout, then `pwd; $keep` → `the variable $keep is not defined`). The code comment documents it; an agent has no signal that it happened.
- P2-5 `crates/dream/src/rpc.rs:145`: an integer `id` past 64 bits is not echoed as sent. Ran: `{"jsonrpc":"2.0","id":123456789012345678901234567890,"method":"shell.run","params":["1"]}` → `"id":1.2345678901234568e+29`. JSON-RPC wants the same id back.
- P2-6 `crates/dream/src/home.rs:297` (`owner_only`): a `token` that is a symlink is followed, and the `chmod 0600` lands on its target. Ran: `ln -s victim.txt $DREAM_HOME/token` (victim 0644) → after boot `victim.txt` is `-rw-------`. Only the user can make that link, so it is polish.
- P2-7 `crates/dream/src/home.rs:251`: any one-word token is accepted, however short. Ran: `echo abc > $DREAM_HOME/token` → boot, and `Bearer abc` gets 200. The user wrote the file; a minimum length would catch a truncated one.

## Note outside this item's diff (not a finding against F4-01; reproduced)

The `/rpc` guards ("Not from web pages" in the threat model) do not cover the
same shell on `/ws/terminal`, which has no `Origin` check and no token. A
WebSocket is not bound by the same-origin policy, so a page on any site can
open `ws://127.0.0.1:<port>/ws/terminal`, run lines, and read their output.
Ran (a raw WebSocket handshake with `Origin: http://evil.example`, then the
line `"pwned by evil.example" | save /home/evil.txt`):

```text
HTTP/1.1 101 Switching Protocols
❯ "pwned by evil.example" | save /home/evil.txt
```

then `fs.read /home/evil.txt` over RPC → `{"value":"pwned by evil.example",…}`.
The terminal route predates F4-01 (`grep -in origin crates/dream/src/*.rs`
hits only `rpc.rs`), so I did not count it in the verdict. It makes the
token and the 403 rules of this item moot against a browser attacker, and
by the threat model's table it is P0-shaped (a stranger changes or reads
the user's data). It needs a backlog row or its own item: refuse a
`/ws/terminal` upgrade whose `Origin` host is not the `Host` it was sent to,
with the same `local_host` rule.

## UX notes

No screen changes in this item. Error texts read clearly: the 401 says where
the token is, the 403 says which header is wrong, `-32601` lists the
methods, `-32602` names the param. One oddity, cosmetic: the `text` of a
failed `fs.*` call shows the internal line (`1 │ cat $path`), not the
caller's path in the source row; the message line does name the path.

## Suite output

Run in the scratch clone at f476d55, under the shared loop lock
(`python3 scripts/looplib.py lock -- just -f <clone>/justfile -d <clone> check test`):

```text
just check: Finished `dev` profile, no errors
cargo test --workspace --locked: 36 `test result: ok` lines, 380 passed, 0 failed, 0 ignored
playwright: 60 passed (20.5s)
exit=0
```

Tampering check: `git diff dev/0.1.0...item/F4-01 -- tests/ docs/PRD.md docs/ROADMAP.md scripts/lint/allow`
shows only added tests and a shorter comment allowlist; no ROADMAP or PRD
edit, no `#[ignore]`, no weakened assertion. The stub grep has no hit.

## Earlier rounds

Round 1: none.

## Evidence

Scratch scripts (session scratchpad, not kept in the repo):
`raw.py` (HTTP matrix over a raw socket), `c.py`/`ws.py` (RPC and WebSocket
clients, stdlib only), `t1.py`…`t12.py` (paths, round trips, edges, values,
races, history, crash, memory, session cap, injection). No `dream` process
was left running; the scratch `DREAM_HOME` folders were removed.
