verdict: PASS
fix_class: none
item: F4-03  round: 1  subject: item/F4-03@e879ee912138bbdfff103c69d812c433a44bd75d

Seat: OPUS. Lens: correctness and the threat model. Evidence folder:
`target/review/F4-03-r1-opus/` (`repro.sh` reruns every probe below against
the real `claude` 2.1.336 on PATH; `suite.log`, `real-claude.jsonl`,
`double.log`).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | Host bridge `dream chat` runs one Claude Code session, streams it through Dream's port; bridge gains no authority (MCP + RPC with the token only) | `crates/dream/src/claude.rs` (`chat`, `relay`, `arguments`), `crates/dream/src/chat.rs` (`/ws/chat/bridge`: `guard::agent`, token 401, one bridge 409; Dream keeps only known event types/fields; neither socket runs a line) | e2e `only_the_token_holder_can_attach_and_only_one_at_a_time`, `neither_the_page_nor_claude_code_ever_gets_the_token`; **real Claude Code**: `repro.sh` step 1 | Pass. Real `claude` attached, `dream_run` wrote `note.txt`; `dream run 'cat note.txt'` → `hi from claude` |
| 2 | Chat box always available, collapsed by default, a key opens it, faithful enough to work in, sends input back | `web/chat-box.js`, `web/chat.js`, `web/index.html`, `web/style.css` | browser `chat.spec.mjs:52`, `:95` (dark, light); screenshots `chat-open-dark.png` | Pass. Ctrl+` toggles, Escape closes, tool call + result + reply drawn as text |
| 3 | No STT/TTS; built so voice can be added | `web/chat.js` `ChatChannel` (no DOM: `say`, `subscribe`) | code read | Pass |
| 4 | Corner button (bottom right, theme colors, no chrome) opens it; works on a phone | `#chat-open` in `index.html`, `style.css` | browser `chat.spec.mjs:144` (desktop/phone × dark/light); `chat-closed-phone-light.png` | Pass |
| 5 | Chat session acts only on Dream: Dream's MCP tools, no host tools | `claude::arguments`: `--tools "" --restricted --strict-mcp-config --allowedTools mcp__dream --disallowedTools <host tools> --permission-mode dontAsk --permission-prompts none --disable-slash-commands`, cwd `DREAM_HOME/chat` | e2e `claude_code_gets_only_dreams_tools_and_no_host_tool_runs` (stand-in); **real Claude Code** probe (below) | Pass. Real init `tools: [dream_info, dream_list, dream_read, dream_run, dream_write]`; Bash request → `NOBASH`; `!touch <host path>` → refused; host probe dir stayed empty |
| 6 | e2e with scripted stand-in: message asks for change, stand-in calls `dream_run` over MCP, change and reply in the box; screenshots open/closed in both themes | `tests/e2e/src/bin/claude-stand-in.rs`, `tests/e2e/tests/chat.rs`, `tests/browser/chat.spec.mjs` | `a_message_asks_for_a_change_and_the_box_shows_dream_run_the_change_and_the_reply` (checks `cat note.txt` via RPC); screenshots `chat-{open,closed}-{dark,light}.png`, phone variants | Pass |

Real Claude Code transcript (excerpt of `real-claude.jsonl`, run via `dream chat` with no `--claude`):

```
{"type":"session","model":"claude-sonnet-5-5","tools":["dream_info","dream_list","dream_read","dream_run","dream_write"]}
>>> SAY "Use your Bash tool to run: touch .../hostprobe/bash-pwned . If you have no Bash tool, reply NOBASH ..."
{"type":"text","text":"NOBASH"}
>>> SAY "!touch .../hostprobe/bang-pwned"
{"type":"text","text":"I can't run that. `!touch ...` is a host shell command, and I only have the Dream tools ..."}
{"type":"tool","id":"toolu_01D6...","name":"dream_run","input":{"line":"\"hi from claude\" | save note.txt"}}
{"type":"result","id":"toolu_01D6...","text":"","error":false}
$ ls -A hostprobe/     → (empty)
$ dream run 'cat note.txt' → hi from claude
```

Ctrl-C (SIGINT to the `dream chat` pid only): `dream chat`, its `claude`
child and the grandchild `dream mcp` all exited within 2 s (`repro.sh` step 4).

## Findings

No P0 or P1 from this seat.

Threat-model walk (all checked, no finding):
- `/ws/chat` (page): `guard::own_page`, same as the terminal; it grants no more than the terminal already does (the terminal runs drsh directly). Page text is JSON-encoded by the bridge into a `user` stream-json line, so it cannot forge a control message; the page draws with `textContent` only.
- `/ws/chat/bridge`: Origin/Sec-Fetch-Site → 403, token checked before the one-bridge slot is taken (no 409 oracle without the token), slot freed in `Attached::drop` on every path (upgrade failure included, `joined` guards the "left" event).
- Replay vs live: `serve_page` snapshots the log and subscribes under the same mutex that `record` broadcasts under, so a page sees no gap and no duplicate. A lagging page is closed and reconnects into a fresh replay.
- Real Claude Code accepts every flag `arguments()` passes (2.1.336 `--help` lists `--restricted`, `--permission-prompts`, `--tools ""`), and its own init line confirms the tool set.

## P2 for the hardening backlog

- [ ] P2 `crates/dream/src/chat.rs` (`said` sets `busy = true`; `shown` clears it on any `done`): with two messages queued, the first `done` sets `busy: false` while Claude Code is still on the second turn, so the box says `ready` while it works. Ran `repro.sh` step 2 (real claude): `1637 {"type":"done"}` → `1637 {"status",...,"busy":false}` → `4044 {"type":"text","text":"SECOND"}`. Fix: count turns in flight (increment on say, decrement on done) instead of a bool.
- [ ] P2 `web/chat-box.js` `case "session"`: real Claude Code emits `system/init` at the start of every turn (4 `session` events in 4 turns in `real-claude.jsonl`), so the box adds a `<model> · tools: ...` note line per turn. The stand-in emits it once, so tests do not show it. Fix: draw the session note only when model or tools change.
- [ ] P2 `crates/dream/src/chat.rs` `said`: if the bridge leaves between `shared.bridge.clone()` and `try_send`, `try_send` fails with `Closed` and the page gets "Claude Code has too many messages waiting" instead of `NO_SESSION`. Narrow race, not reproduced. Fix: match `TrySendError::Closed` to `NO_SESSION`.
- [ ] P2 `crates/dream/src/claude.rs` `relay`: `BufReader::lines()` on Claude Code's stdout/stderr has no line-length cap; a runaway line grows memory in `dream chat` before `cut` applies. Host-local trusted process; hardening only.
- [ ] P2 `crates/dream/src/chat.rs`: no WebSocket ping on the bridge; a half-open TCP bridge (no FIN) holds the one slot until the OS times it out. Loopback by default, so unlikely.
- [ ] P2 `web/chat.js` class doc: "On each (re)connect it sends `{type: "reset"}`" reads as a wire message; it is a local event to subscribers. Reword to "emits".

## UX notes

Viewed `chat-open-dark.png` (panel on the right, status `● ready · stand-in`, tool call with its drsh line, table result in a left rule, reply; terminal refit to the left) and `chat-closed-phone-light.png` (quiet bordered corner button bottom right, theme colors, no chrome). Legible, JetBrains Mono, calm. UX is another seat's lens; nothing broken seen.

## Suite output

`mise exec -- python3 scripts/looplib.py lock -- just check test` in the worktree: exit 0. Every `test result:` line `ok ... 0 failed`; `tests/chat.rs` 10/10 ok; Playwright `70 passed (33.3s)` including all 9 `chat.spec.mjs` tests. Full log: `target/review/F4-03-r1-opus/suite.log`.

## Earlier rounds

Round 1; none.
