verdict: PASS
fix_class: none
item: F4-03  round: 1  subject: item/F4-03@e879ee9

Seat: SONNET (contract lens). Evidence folder: target/review/F4-03-r1-sonnet/ (suite.txt, real-transcript.txt, repro.sh, repro-real.sh, ws.mjs).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | Host bridge `dream chat` streams session view/input/output into the chat box through Dream's port; no authority gained over Dream; Claude acts via MCP/RPC with the agent token | crates/dream/src/claude.rs (`chat`, `relay`), chat.rs (`/ws/chat/bridge`, token + agent guard, 409 on a second bridge, field whitelist); wired in main.rs (`Command::Chat`, `.merge(chat)`) | e2e chat.rs (10 pass), incl. `neither_the_page_nor_claude_code_ever_gets_the_token`, `only_the_token_holder_can_attach_and_only_one_at_a_time`. REAL Claude 2.1.336 run through `dream chat` (real-transcript.txt) | PROVEN. Real Claude ran `dream_run` ("hello" saved; `dream run 'cat real.txt'` printed `hello`). |
| 2 | Always-available chat box, collapsed by default, key opens it, renders session faithfully, sends typed input | web/chat-box.js, chat.js, index.html, style.css, terminal.js wiring (Ctrl+` capture handler, term key handler) | chat.spec.mjs: collapsed by default, Ctrl+` / Escape focus, message round trip, phone, axe checks. Screenshot chat-open-dark.png viewed | PROVEN. |
| 3 | STT/TTS out of scope; built so voice can be added | `ChatChannel` in web/chat.js has no DOM: `say(text)` in, `subscribe(fn)` out | read the code; box only talks to the channel | PROVEN (structure). |
| 4 | Collapsed: small corner button (bottom right, theme colors, no chrome), works on a phone | `#chat-open` in index.html/style.css | chat.spec.mjs corner test, 4 combos (desktop/phone x dark/light): asserts 12px from the corner, click/Enter opens, hidden while open. chat-closed-light.png viewed; look.spec updated only to list the new button in the "no chrome" layout (legit) | PROVEN. |
| 5 | Chat session acts only on Dream: Dream MCP tools, no host tools | claude.rs `arguments()`: `--tools ""`, `--restricted`, `--strict-mcp-config`, `--disallowedTools`, `--permission-mode dontAsk`, `--allowedTools mcp__dream`, cwd = empty DREAM_HOME/chat. All flags exist in `claude --help` | e2e `claude_code_gets_only_dreams_tools_and_no_host_tool_runs` (stand-in); plus REAL Claude: init tools = dream_info, dream_list, dream_read, dream_run, dream_write only; asked to Bash-touch /tmp/sonnet-host-proof, it declined, file absent | PROVEN against the real binary, not just the stand-in. |
| 6 | e2e with scripted stand-in: message asks for change, stand-in calls `dream_run` over MCP, change and reply appear in box; screenshots open and closed in both themes | tests/e2e/src/bin/claude-stand-in.rs (really starts `dream mcp` and calls the tool); e2e `a_message_asks_for_a_change_...` (checks tool event, result, reply, and `fs.read` of /home/note.txt); browser spec per scheme | Screenshots chat-open-{dark,light}.png, chat-closed-{dark,light}.png (+ phone variants) all produced; viewed dark-open and light-closed: legible, theme-colored | PROVEN. |

## Findings
None at P0 or P1.

Tamper and stub hunt: grep of the diff for todo!/unimplemented!/dbg!/FIXME/#[ignore]/skip found only `args().skip(1)` and the textarea `placeholder` attribute (benign). No edits to docs/ROADMAP.md or docs/PRD.md. The only existing-test edit (look.spec.mjs) adds `chat-open` to the visible list for the new corner button. No weakened assertions seen.

## UX notes
Viewed chat-open-dark.png (right panel, status dot, tool call in purple, result table, reply, input with placeholder; terminal keeps its width) and chat-closed-light.png (small bottom-right icon button, quiet, theme colors). Calm and legible. Markdown is drawn as plain text (already in backlog f4-03-r1-01, out of scope per Danny).

## Suite output
Rust: `cargo test --workspace --locked --no-fail-fast` in the worktree: 40 `test result: ok`, 0 not ok (chat.rs: 10 passed). Playwright: `70 passed (31.1s)`. I ran cargo build -p dream first (no stale binary). I did not run `just check`/lint separately; gates are the merge's and CI's.

## P2 for the hardening backlog
- The e2e stand-in re-implements Claude Code's tool rules; if Claude's flag semantics change, the e2e would not notice. A gated real-Claude smoke (like my repro-real.sh) is the only thing that proves the flags against the real program. Note only.

## Earlier rounds
Round 1: none.
