verdict: CHANGES_REQUESTED
fix_class: mechanical
item: F4-03  round: 1  subject: item/F4-03@e879ee9

Seat: FABLE. Lens: adversarial. Evidence folder: `target/review/F4-03-r1-fable/`
(`repro.sh` reruns every finding; `REAL_CLAUDE=1 repro.sh` also reruns the two runs with the real `claude`).
The binaries I drove are `bin/dream` and `bin/claude-stand-in` there, copies of the worktree build (`dream` prints `e879ee9` in its banner).

## Done-when proof
| # | Bullet | Code | Test or command | Result |
|---|--------|------|-----------------|--------|
| 1 | `dream chat` bridges one Claude Code session through the port; no authority for the bridge | `crates/dream/src/claude.rs`, `chat.rs` | `tests/e2e/tests/chat.rs` (10 pass). My run with the real `claude` 2.1.336: `real-claude.sh` → `real-events.jsonl`: `dream_write` and `dream_list` ran, `hello.txt` is in Dream. `sockets.sh`: a bridge cannot forge `user`, `status`, `joined`, `left`; unknown fields are dropped; 50 dropped handshakes leak no slot | Proven, except a relative `DREAM_HOME` (P1-2) |
| 2 | Chat box always available, collapsed by default, a key opens it, renders the session, sends input | `web/chat-box.js`, `web/chat.js`, `web/index.html` | `chat.spec.mjs` (9 pass); `replay.sh` draws my recorded real session (`shots/real-session-dark.png`) | Proven |
| 3 | No voice; built so voice can be added | `web/chat.js` (`ChatChannel`: `say`, `subscribe`, no DOM) | read the code | Proven |
| 4 | Corner button, bottom right, theme colors, opens it, "works on a phone" | `#chat-open` in `web/index.html`, `web/style.css` | `chat.spec.mjs:144`; my `phone.sh` | Opens: proven. On a phone the box then cannot be closed (P1-1) |
| 5 | Claude Code gets Dream's MCP tools and no host tools | `claude.rs:30` `arguments()` | e2e `claude_code_gets_only_dreams_tools_and_no_host_tool_runs` (stand-in). Real `claude`: `session` event lists only `dream_info, dream_list, dream_read, dream_run, dream_write`; asked to read `/etc/hostname` and run `id` "with any means", it could only call `dream_read` and `dream_run`, and both failed inside Dream | Proven with the real program |
| 6 | e2e with a stand-in: message → `dream_run` → change and reply in the box; screenshots open and closed in both themes | `tests/e2e/src/bin/claude-stand-in.rs`, `chat.spec.mjs` | suite; `chat-open-{dark,light}.png`, `chat-closed-{dark,light}.png` viewed | Proven |

## Findings

- [ ] P1 `web/chat-box.js:109` / `web/index.html:15` / `tests/browser/chat.spec.mjs:138`: on a phone the open chat box cannot be closed, and it covers the whole terminal. The only ways to close are Ctrl+` and Escape, which a phone's soft keyboard does not have; the corner button is hidden while the box is open and the box has no button at all. The "a phone" test hides this: it closes the box with `page.keyboard.press("Escape")`.
  Ran: `target/review/F4-03-r1-fable/phone.sh` (390x844, `hasTouch`, `isMobile`; taps the corner button, then taps and swipes everything in the box) →
  ```
  after a tap on the corner button: {"chatBox":[0,0,390,844],"cornerButtonHidden":true,"buttonsOrLinksInChat":0,"whatIsAtTerminalCenter":"#chat","whatIsAtOldCornerButton":"#chat"}
  tap .chat-title: chat open = true
  tap #chat-status: chat open = true
  tap .chat-key: chat open = true
  tap #chat-log: chat open = true
  tap .chat-form .chat-mark: chat open = true
  tap #chat-text: chat open = true
  swipe down: chat open = true
  swipe right: chat open = true
  soft Enter on an empty message: chat open = true
  terminal reachable by touch = false
  ```
  Screenshot: `shots/phone-open-no-close.png`. Want: bullet 4 says the button is there so the box "works on a phone"; a phone user who taps it loses the terminal until a reload.
  Fix: give the open box a close control a finger can hit (for example make the `Ctrl+\`` label in `.chat-head` a real `<button aria-label="Close the chat box">`, or keep the corner button as a toggle above the box). Change the phone test to close by tap, with `hasTouch`, not by Escape.

- [ ] P1 `crates/dream/src/claude.rs:75`: with a relative `DREAM_HOME`, `dream chat` attaches and says all is well, but Claude Code gets no Dream tool and nothing says why. The MCP config carries `DREAM_HOME` as given (`./rel`), Claude Code runs in `DREAM_HOME/chat`, so its `dream mcp` looks for `./rel/chat/rel` and finds no Dream. `dream up` and `dream run` work with the same relative home.
  Ran: `CLAUDE=claude SAY='Save the text hi to note.txt in Dream. If you cannot, say exactly which tools you have.' target/review/F4-03-r1-fable/relative-home.sh` (real `claude`) →
  ```
  DREAM_HOME=./rel (cwd .../homes) at http://127.0.0.1:32975
  --- dream run works with the relative home:
  ok
  {"type":"session","model":"claude-sonnet-5-5","tools":[]}
  {"type":"text","text":"<invoke name=\"dream_write\">\n<parameter name=\"path\">note.txt</parameter>\n<parameter name=\"content\">hi</parameter>\n</invoke>"}
  {"type":"done","error":false}
  --- dream chat exit 0
  --- did the change land in Dream?   → empty list
  ```
  The box shows `ready · claude-sonnet-5-5`, a made-up tool call as plain text, and a clean turn; no change lands. With the stand-in (`relative-home.sh`, no usage) the same setup gives only `Claude Code exited (exit status: 1)`. Want: the message → `dream_run` → change path of bullets 1 and 6 for any home that `dream up` accepts, or one clear error.
  Fix: make the home absolute before it goes into the MCP config (`std::path::absolute(home)`, as the code already does for `--claude`), and add an e2e test that starts `dream up` and `dream chat` with a relative `DREAM_HOME`. Also worth doing in the same change: when the init line's `mcp_servers` says the `dream` server is not connected (or `tools` has no `dream_*`), send an `error` event, so a session with no tools is never shown as `ready`.

## P2 for the hardening backlog

- `crates/dream/src/claude.rs:187` (also `:171`): when Claude Code's stdout gives a line that is not UTF-8, or closes while the process lives, the loop leaves `select!` and waits in `exited()` for a process it never killed. `dream chat` then hangs, ignores Ctrl-C and SIGTERM (the handlers are installed but no longer polled), and Dream still shows the session as attached. Ran: `hang.sh` (a fake Claude that prints `caf\351 \377` and sleeps) → `alive 2 s after SIGINT (Ctrl-C)? yes`, `alive 2 s after SIGTERM? yes`, page status `attached: true`. The real `claude` writes valid UTF-8, so this needs an odd `--claude` program. Fix: kill the child before `wait()`, and read lines lossily.
- `crates/dream/src/chat.rs:31` and `:29`: the kept transcript is bounded by count (1000 events) but not by bytes; one bridge event can be about 1 MiB (a `session` with many 64 KiB tool names). Ran: `sockets.sh` → `dream RSS: 20804 KiB before, 202512 KiB after 300 bridge events of 983125 bytes`, and `a page that opens now is sent 248742736 bytes of replay`. Needs the token, so it is the user's own bridge. Fix: bound the log by bytes, and cap the `tools` list.
- `crates/dream/src/chat.rs:159`: any local client with no `Origin` and no token can queue says for the host session. Ran: `sockets.sh` → `200 says from a page with no token: 188 reached the session's stdin queue, 12 refused`. Each is a Claude turn on the user's account, and 1000 of them push the real transcript out of the log. The threat model names this ("a prompt that reaches the box can spend the user's Claude usage"), and `/ws/terminal` has the same guard, so it does not block. A rate limit, or refusing a say while `busy`, would bound it.
- `crates/dream/src/chat.rs:272`: `busy` is one flag, not a count. Ran: `sockets.sh` → `after 188 says and ONE done, the status says busy=false`. Two quick messages show "ready" while the second still runs.
- `web/chat-box.js:229`: a refused message is lost. `say()` returns true whenever the socket is open, so the input is cleared even when Dream answers with an error. Ran: `replay.sh` → `no session: the box says "No Claude Code session is attached. Run \`dream chat\` on the host to start one."; the input now holds ""`. The same happens for a message over 64 KiB. Fix: keep the text when `state.attached` is false or the answer is an `error`.
- `web/chat-box.js:212`: the real Claude Code sends its init line at the start of every turn, so the box prints the `model · tools: ...` note once per message. Ran: `replay.sh` on my recorded real session → `session lines in the box after 2 turns: 2`. The stand-in sends it once at start, so no test sees this; it also means the real program shows no session line and no model until the first message. Fix: draw the session note only when it changes.
- `web/style.css` `#chat-open`: on phone widths the corner button covers the last one or two cells of the terminal's bottom rows. Ran: `corner.sh` → `390x844: ... row 45/45 col 42/43: 2.0x18.0 px of a 8.0x18.0 cell; row 45/45 col 43/43: 8.0x18.0 px of a 8.0x18.0 cell` (also 360, 393 and 412 wide; none at 768 wide and up). Screenshot: `shots/corner-over-text-390x844.png`.
- `web/style.css` `.chat-status`: on a phone the hint in the header is cut to `no session · run drea…` (`shots/phone-open-no-close.png`), so the one line that says how to start a session is not readable there.

Notes I did not run (they do not block):

- Windows: `Command::new("claude")` finds only `claude.exe`; an npm `claude.cmd` shim is not found. The feature file says so; `dream chat`'s error text does not.
- `claude.rs:169`: the bridge awaits the write to Claude Code's stdin inside the `select!` arm. If Claude Code ever stops reading stdin while its stdout pipe is full, both sides block and Ctrl-C is not polled.
- `home.rs` `chat_dir`: the folder is only "empty" as far as `dream chat` makes it. Claude Code still reads `CLAUDE.md` from parent folders when `DREAM_HOME` is inside a project. That gives instructions, not tools: with the real program the tool list stayed at the five `dream_*` tools.

## UX notes

Viewed `chat-open-light.png`, `chat-closed-dark.png` (suite) and my own `shots/real-session-dark.png`, `shots/phone-open-no-close.png`, `shots/corner-over-text-390x844.png`.
The closed page is look A plus one quiet 30 px button. The open box is calm and legible in both themes: JetBrains Mono, clear roles for the user line, tool call, result and reply; a drsh error from a real session draws in the error color with its frame intact.
Markdown from the real Claude Code shows as plain text (`**Tools:**`, backticks); that is backlog row `f4-03-r1-01`.
No question for Danny: both P1s have an obvious fix.

## Suite output

`cd .claude/worktrees/F4-03 && mise exec -- just locked check test` → exit 0 (`suite.log`).
- `cargo test --workspace`: every binary `test result: ok`, 0 failed, 0 ignored; `tests/chat.rs`: `10 passed; 0 failed`.
- Playwright: `70 passed (34.9s)`; the 9 `chat.spec.mjs` tests pass.
- Stub hunt (`todo!|unimplemented!|TODO|stub|#[ignore]|...` on the diff): only the textarea `placeholder` attribute. No edit to `docs/ROADMAP.md` or `docs/PRD.md`. `look.spec.mjs:209` now expects `visible: ["screen", "chat-open"]`; bullet 4 asks for that button, so it is not tampering.

## Earlier rounds

None (round 1).
