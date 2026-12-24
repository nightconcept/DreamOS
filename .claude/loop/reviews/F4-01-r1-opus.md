verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F4-01  round: 1  subject: item/F4-01@f476d55

Seat: OPUS. Lens: correctness and the threat model (threat-model.md, 0007, 0008, 0010, PRD §13).

## Done-when proof

| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `POST /rpc` JSON-RPC 2.0; `shell.run {line}` → `{value, text}` | `rpc.rs` `handle`/`one`/`run`; drsh `State::run_request` | `shell_run_returns_the_value_as_json_and_the_rendered_text`; curl `shell.run {"line":"mkdir notes; ls \| get name"}` → `{"value":["notes"],"text":"╭───┬───────╮…"}` | holds |
| 1b | `fs.read`, `fs.write`, `fs.list`, `fs.remove` | drsh `State::request` (fixed `cat`/`save --force`/`ls`/`rm` lines with `$path`/`$text` vars) | `fs_write_read_list_and_remove_work_on_dreams_own_files`, `fs_remove_of_a_folder_needs_recursive`, `fs_calls_keep_dreams_rules_…`; curl each method; `/sys/info` write → `-32000 drsh::shell::read_only`; `../../etc/passwd` → not_found; `notes/*.txt` is taken literally (no glob: `rm` removed only the file named `*.txt`) | holds |
| 1c | `sys.info` | `Request::Info` → `sys` | `sys_info_gives_the_sys_record`; curl → `{"version":"0.1.0","build":…,"sessions":1,…}` | holds |
| 2 | Bearer token from `DREAM_HOME/token`, made at first boot, 0600; else 401 | `home::token`, `rpc::authorized` | `a_call_without_the_token_gets_401`, `the_token_is_made_at_first_boot_owner_only_and_kept`, `a_token_file_others_can_read_is_set_back_to_0600`; curl: no header 401, `x<tok>` 401, 63-char prefix 401, `bearer` 200; `ls -l token` → `-rw-------`; token in no log/transcript (`grep -c` 0) | holds |
| 3 | `run.json` with URL and pid; removed on clean exit | `home::write_run`/`remove_run`, `main.rs serve` | `run_json_has_the_url_and_the_process_id`, `run_json_is_removed_on_a_clean_exit`; manual: `{"url":"http://127.0.0.1:53477","pid":38131}`, gone after SIGINT | holds |
| 4 | Same shell actor and journal; changes persist and show in the web terminal | `session::call`/`Agent`/`step` (same `DreamHost::update`), `journal_form` → `rpc` | `a_change_over_rpc_shows_up_in_the_web_terminal`, `agent_calls_are_journaled_and_persist_across_a_crash`; manual: `ps` shows `agent` + `browser`; terminal `cat notes/agent.txt` → `from the agent`; `history` holds the agent's lines; journal rows `rpc {"by":"agent","method":…}`; file survives `verify restart` | holds, with the gap in Finding 1 |
| 5 | e2e covers every method, 401, change visible to the terminal | `tests/e2e/tests/rpc.rs` (21 tests) | suite below | holds |

Threat-model checks that held under my own runs:

- Origin / Sec-Fetch-Site / Host: `Origin: null` → 403; `Host: evil.example:80` → 403; `Host: 127.0.0.1.nip.io` → 403; `text/plain` → 415; GET → 405; CORS preflight `OPTIONS` → 405 with no `Access-Control-*` header.
- Optimistic concurrency, both directions, through the real binary:
  - agent `"A" | save --force /home/c.txt; sleep 4sec` while the terminal saves `T` → agent gets `-32000 drsh::shell::files_changed … nothing was saved`; file stays `T`.
  - terminal `"T2" | save --force /home/c.txt; sleep 4sec` while `fs.write` writes `A2` → terminal line fails `files_changed`; `fs.read` → `A2`.
- `kill <agent id>` from the terminal during a waiting call → `[error -32603] the agents' session was killed by session 11; its waiting line saved nothing`, file not written; next call starts a new session.
- Caller disconnect (`curl --max-time 2` on `sleep 20sec`) → session dropped, nothing saved, next call answers in 0.02 s.
- Agent cannot kill itself (`session 2 is your own session`).

## Findings

- [ ] P1 `crates/drsh/src/lib.rs` `State::run_request` (`self.history.push(&line)` before any check): `shell.run` puts lines into the **shared** history that the terminal can never produce: raw control/escape bytes and lines over the 64 KiB input limit. Typed keys are filtered (escapes stripped, `MAX_TYPED` cap), so the "same actor, same rules" bullet does not hold for history. When the user presses Up in the web terminal, the editor writes the agent's bytes raw to xterm, so an agent (untrusted per the threat model) can set the title, clear the screen and recolor/spoof what the recalled line looks like before the user presses Enter. The table views (`history`, error carets) do sanitize; only the line editor recall does not.
  Ran (isolated instance, `DREAM_VERIFY_DIR`/`DREAM_BIN` set to a scratch copy of `target/debug/dream`):
  ```
  just verify rpc shell.run '{"line": "echo hi\u001b]0;PWNED\u0007\u001b[2J\u001b[31mRED"}'
  → [error -32000 drsh::parser::unexpected_token] expected a value, found `]`   (the line still goes in history)
  node keys.mjs <url> '["\u001b[A"]' 500        # one WebSocket session; sends Up, prints the raw text received
  → "…\u001b[32m❯\u001b[0m echo hi\u001b]0;PWNED\u0007\u001b[2J\u001b[31mRED"
  ```
  Same test with typed keys `echo typed\x1b]0;X\x07\x1b[2Jz\r` stores `echo typed0;Xz` (store `lines` row `X'6563686F207479706564303B587A'`), while the RPC row is `X'…1B5D303B50574E4544071B5B324A1B5B33316D524544'`.
  Over-limit line: `shell.run` with `"echo " + "x"*200000` → `drsh::parser::line_too_long`, yet `select length(line) from lines order by id desc limit 1` → `200005` (a terminal line is capped at 65536).
  Want: an agent's line is held to the terminal's input rules before it reaches history, or history recall renders safely.
  Fix: in `run_request` (or in `rpc::request`, as `-32602`), refuse a `line` longer than `eval::MAX_INPUT` or holding control characters other than those a typed line can hold, before `history.push`; add an e2e test that a refused line is not in `history` and that an escape in `line` never reaches the socket on Up. Mechanical.
  `keys.mjs` (Node 24, to rerun):
  ```js
  const [url, keysJson, waitMs] = process.argv.slice(2); const keys = JSON.parse(keysJson);
  const ws = new WebSocket(url.replace(/^http/, "ws") + "/ws/terminal?cols=100&rows=30"); let out = "";
  ws.onmessage = (m) => { if (typeof m.data === "string") out += m.data; };
  ws.onopen = async () => { await new Promise(r => setTimeout(r, 600));
    for (const k of keys) { ws.send(k); await new Promise(r => setTimeout(r, 400)); }
    await new Promise(r => setTimeout(r, Number(waitMs || 500))); console.log(JSON.stringify(out)); process.exit(0); };
  ```

- [ ] P1 stale docs (doc comments that no longer match the code; review skill 7b). The journal now has a fifth input kind, `rpc`, and a second kind of session, but:
  Ran: `grep -rn "keys with Enter, a timer\|One terminal session\|boot, start, keys or timer\|\`boot\`, \`start\`, \`keys\` or \`timer\`\|session start, keystrokes, timers" crates/`
  ```
  crates/drsh/src/lib.rs:14://! The `dream` crate feeds it [`Input`]s (session start, keystrokes, timers)
  crates/dream/src/store/sqlite.rs:52:    kind   TEXT NOT NULL,         -- boot, start, keys or timer
  crates/dream/src/session.rs:1://! One terminal session: the `/ws/terminal` socket driven through drsh.
  crates/dream/src/session.rs:17://! 1. An input that can run a line (keys with Enter, a timer, a session
  crates/dream/src/store/mod.rs:117:    /// `boot`, `start`, `keys` or `timer`.
  ```
  Want: they name the `rpc` input / `Input::Request` and the agents' session. Fix: update those three doc comments (`Accepted::kind` is `pub`). The SQL comment in the `inputs` migration (`store/sqlite.rs:52`) is stale too; leave it if migrations are frozen. Mechanical.

## Judgement of the implementer's choices (threat-model lens)

- **One shared agents' session.** It fits the contract ("the same shell actor") and 0008 (one path, one principal `agent`), and the journal records `by: agent` (0010). Costs, all P2: every connected agent shares one folder and one set of variables, and one waiting line holds every other agent's call (below). OK for the MVP; per-token or per-client sessions belong with S-04 capabilities.
- **fs methods as fixed builtin lines.** Sound: params are bound as string variables, so there is no injection and no glob (proved with `notes/*.txt`), and every filesystem rule (`/sys` read-only, limits, root confinement, optimistic concurrency) is inherited, not reimplemented. The leak of the internal line (`$text | save --force $path`) into `error.data.text` is cosmetic: P2.
- **Any Origin → 403.** Right for this threat model: native agents (curl, Node fetch, the F4-03 host bridge) send no Origin, and a browser cannot omit it on a POST. Together with the Host allowlist and the required `application/json`, this closes CSRF and DNS rebinding. No objection.
- **Windows token inherits DREAM_HOME's ACL.** Acceptable for the default `%APPDATA%\dream` (owner-only). A custom `DREAM_HOME` under, for example, `C:\dream` inherits `Authenticated Users: Modify`, so other local accounts could read the token. The threat model is single-user (0010), and the doc says so plainly; P2 (not provable on this host).
- **`getrandom` dependency.** Already in `Cargo.lock` transitively (the lock diff is one line), the OS CSPRNG, and used only in `home.rs` on the host side, never in drsh's deterministic path. No objection.

## UX notes

No new screen. I read the transcripts in `/private/tmp/claude-501/-Users-danny-Documents-GitHub-home/26f97146-1db5-4d83-a7fd-2144c8515746/scratchpad/verify/F4-01-r1-opus/transcript.txt`. RPC errors are short and say what to do (`unauthorized: send the token in DREAM_HOME/token as …`, `files changed by another session while this line waited; nothing was saved — run it again`). `ps` shows `agent` beside `browser`. No screenshots taken (no page change in this item).

## P2 for the hardening backlog

- One waiting `shell.run` (`sleep 5sec`) holds the `AgentSlot` mutex, so every other agent's call waits: `sys.info` sent 0.5 s after took `4.49s` (`curl -w %{time_total}`). DoS from the user's own agent.
- `error.data.text` of `fs.*` shows Dream's internal line (`1 │ cat $path`, `1 │ $text | save --force $path`), not the method the agent called.
- `rpc::Answer`'s value silently becomes `null` when `to json` fails with `TooBig` (16 MiB cap), not only for a non-finite float as the docs say. Not reproduced (the shell's limits make it hard to reach).
- Windows: a custom `DREAM_HOME` outside the profile gives the token its parent's ACL (often `Authenticated Users`).
- `run.json` stays if `dream` gets SIGTERM (only Ctrl-C is a clean exit), and also if writing the ready line or banner fails after it was written (early `?` return in `serve`).
- `fs.write` journals the full text (up to 6 MiB) per call, up to 64 calls a batch; the journal grows faster than typed input can grow it.
- The `inputs` table comment (`-- boot, start, keys or timer`) in the migration omits `rpc`.
- No e2e test pins the agent-vs-terminal optimistic-concurrency case; it holds today (proved above).

## Suite output

`mise exec -- just locked check test` → exit 0. Every `test result:` line `ok` (e.g. `29 passed; 0 failed`, `32 passed; 0 failed`, `24 passed; 0 failed`), Playwright `60 passed (23.7s)`.

## Earlier rounds

Round 1: none.
