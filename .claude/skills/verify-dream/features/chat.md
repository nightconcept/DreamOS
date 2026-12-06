# The chat box and `dream chat`: a window onto a Claude Code session

## What it is

The page has a chat box (F4-03, decision 0008). It is collapsed by default,
with a quiet 30 px icon button in the bottom-right corner (`#chat-open`,
named "Open the chat box (Ctrl+`)"; also the phone path) that opens it.
**Ctrl+`** opens and closes it (Escape in the box closes it too), and the
focus moves to the box's input and back to the terminal. When it is open it
is a panel on the right (440 px, or 42% of the width), and the terminal
refits to the space that is left; under 600 px wide it covers the terminal.

`dream chat [--claude <program>]` is the host bridge. It finds the running
Dream as `dream run` does (`run.json`, the pid, the `/hello` proof), opens
`/ws/chat/bridge` with the token, and starts Claude Code (`claude`) in
`DREAM_HOME/chat` (an empty folder) with stream-json in and out. Claude
Code gets no built-in tool (`--tools ""`, `--restricted`), only the `dream`
MCP server (`dream mcp`, `--strict-mcp-config`), and `--permission-mode
dontAsk` with `--allowedTools mcp__dream`, so any other tool is refused
without a prompt. What the page says goes to Claude Code; its text, tool
calls (`dream_run` and its line), tool results, errors and stderr lines
come back to every open page. Dream keeps the last 1000 events in memory
and replays them to a page that opens later.

The page socket `/ws/chat` has the terminal's guards (`guard::own_page`):
a local `Host`, and Dream's own `Origin` or none. The bridge socket has the
agent port's guards and the token: 403 for a web page, 401 without the
token, 409 when another `dream chat` is attached.

## How to drive it

```sh
just build
just verify up --name <item>-r<round>      # prints DREAM_HOME
export DREAM_HOME=<the DREAM_HOME it printed>
# a scripted stand-in for Claude Code (built by cargo test or just build):
target/debug/dream chat --claude target/debug/claude-stand-in &
just verify shot --key Control+Backquote --type 'run "hi" | save note.txt; ls | get name\n' --wait-for "Done: I ran" --name chat-open
just verify run "cat note.txt" --expect hi
just verify shot --key Control+Backquote --type "write /tmp/should-not-exist\n" --wait-for "No such tool" --name host-tool
kill %1                                    # dream chat; the box says "Claude Code left."
just verify down
```

The stand-in's script: `run <line>` calls `dream_run`; `write <path>` and
`bash <path>` try the host tools `Write` and `Bash`; `fail` ends the turn
with an error; `quit` exits with status 3; anything else gets `You said:
...`. With a real Claude Code (logged in), run `dream chat` with no flag
and ask in the box, for example "save 'hello' to hello.txt in Dream".

## What proves it works

```text
Claude Code ● ready · stand-in                         Ctrl+`
Claude Code joined.
stand-in · tools: dream_run, dream_read, dream_write, dream_list, dream_info
❯ run "hi" | save note.txt; ls | get name
▸ dream_run "hi" | save note.txt; ls | get name
  │ ╭───┬──────────╮
  │ │ 0 │ note.txt │
  │ ╰───┴──────────╯
Done: I ran `"hi" | save note.txt; ls | get name` in Dream.
```

`cat note.txt` in the terminal gives `hi`. `write /tmp/...` shows the
result `<tool_use_error>Error: No such tool available: Write</tool_use_error>`
in red, and no file appears on the host. With no `dream chat` running, the
status says `no session · run dream chat on the host`, and a message gets
`No Claude Code session is attached. Run `dream chat` on the host to start
one.` `dream chat` with no running Dream prints `dream: no running Dream at
...` and exits 1; a second `dream chat` prints `dream: another `dream chat`
is already attached to Dream at ...`. When Claude Code exits, the box shows
`Claude Code exited (exit status: N)` and `Claude Code left.`, and `dream
chat` exits 1. Ctrl-C ends `dream chat` with exit 0.

Tests: `tests/e2e/tests/chat.rs` and `tests/browser/chat.spec.mjs`
(screenshots `chat-closed-<scheme>.png`, `chat-closed-phone-<scheme>.png`,
`chat-open-<scheme>.png`, `chat-open-phone.png` in `target/browser/screenshots/`).

## Known limits

- One Claude Code session per Dream. Every open page shows it and can type
  into it.
- The transcript lives in memory: a Dream restart clears it (Claude Code
  keeps its own session; `dream chat` starts a new one each time).
- Text is shown as plain text: Markdown is not drawn (backlog
  `f4-03-r1-01`; the in-memory transcript is `f4-03-r1-02`). Each text is cut at
  64 KiB, with a note of how much was cut; a message is at most 64 KiB.
- No stop button: Ctrl-C on `dream chat` ends the session.
- Claude Code has no host tool at all, so it cannot work on the DreamOS repo
  from the box (decided with Danny; a repo mode comes with F9-07).
- On Windows, `--claude` must name an `.exe` (a `claude.cmd` shim is not
  found by name).
- No voice yet. `web/chat.js` (the channel: `say(text)`, `subscribe(fn)`)
  has no DOM, so voice input and speech output can plug in next to the
  typed box (`web/chat-box.js`).
