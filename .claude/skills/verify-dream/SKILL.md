---
name: verify-dream
description: Launch the real Dream, drive it like a user (lines through the terminal socket, keys in the browser page), keep transcripts and screenshots under target/verify/, and clean up. Use it to prove a review finding with a run others can repeat, to check that a feature works in the real app, or to see what a command prints. Has a feature map that says, for each user-facing feature, how to reach it and what output proves it works.
---

# verify-dream

One way for any agent to run Dream and show what it does. The helper is
`.claude/skills/verify-dream/scripts/verify-dream.mjs` (Node 24, standard
library only; `shot` uses the repo's Playwright). It runs on macOS, Linux
and Windows. It reaches Dream only through its port, as decisions 0006 and
0008 ask: HTTP, the terminal WebSocket and `/rpc`. Of the files in
`DREAM_HOME` it reads only the RPC token, as every agent does.

```sh
just verify help            # all commands; just verify help <command> for one
```

`just verify <command> ...` is the one form used in this skill and its
feature files. It passes every argument through as written, so quotes and
pipes in a drsh line work (`just verify run "ls | length"`). The same thing
without `just`: `node .claude/skills/verify-dream/scripts/verify-dream.mjs <command> ...`.

Every command takes `--json` and then prints one JSON object. Exit code 0
means done, 1 failed (the message says what to do), 2 bad usage. If node is
not on your PATH, put `mise exec --` in front.

## 1. Launch

```sh
just build                      # the helper runs target/debug/dream (or DREAM_BIN)
just verify up --name <item>-r<round>    # for example F3-04-r1; default name: the UTC time
```

`up` starts `dream up --port 0 --no-open --ready-json` in the background with
a new temp `DREAM_HOME`. The OS picks a free port. The helper reads the URL
from dream's ready line (dream also writes `$DREAM_HOME/port`, but the
helper does not read it). `down` removes the whole home, port file included. It prints the URL, the
pid, the `DREAM_HOME` and the evidence folder, and saves them in
`target/verify/current.json`. Only one Dream is up at a time: a second `up`
fails and tells you to run `down`.

## 2. Doctor

```sh
just verify doctor
```

`healthy`: the process runs, `GET /` gives the Dream page, `GET /api/config`
gives JSON. `ready`: the terminal socket gives a session key and a prompt.
Exit 0 only when both are true. Doctor runs no line, so the history stays
the same. If it fails, read `dream.log` in the evidence folder.

## 3. Drive

**Terminal socket** (most checks). Each argument is one line, typed with
Enter, in one session:

```sh
just verify run "mkdir notes" "ls" --expect notes
```

```text
❯ mkdir notes
[ok]

❯ ls
╭───┬───────┬──────┬──────┬───────────────────────────╮
│ # │ name  │ type │ size │         modified          │
├───┼───────┼──────┼──────┼───────────────────────────┤
│ 0 │ notes │ dir  │  0 B │ 2026-12-05T15:35:52-08:00 │
╰───┴───────┴──────┴──────┴───────────────────────────╯
[ok]
```

- `run` waits for the next prompt after each line. It prints the line, the
  rendered output (no escapes) and a status: `[ok]` (green `❯`),
  `[error drsh::...]` (red `❯`, with the error name), `[timeout]` (no prompt
  in `--timeout` seconds, default 30; it sends Ctrl-C) or `[closed]` (the
  server ended the session). Paste this text as evidence.
- `--expect <text>` (repeatable) makes the run fail with exit 1 unless some
  output holds the text. A drsh error is still exit 0: check its name.
- The next `run` goes on in the same session: the same folder and the
  shared history, but **no variables**. Put `let` and its use in one run.
  `--new-session` starts a new one. `--file <path>` reads lines from a file.
  `--cols` and `--rows` set the size (default 120 x 40).
- Each line also goes to `transcript.jsonl` with the raw output (colors and
  all), for checks of the look.

**Browser page** (layout, colors, font, what a person sees):

```sh
just verify shot --type "ls /\n" --wait-for /config --name ls
```

It opens the page in headless Chromium, types, waits for the text, and saves
`shot-<n>-<name>.png` and the visible text as `.txt`. Read the PNG with the
Read tool. The page opens its own session (folder `~`), with the same files
and history. Needs Playwright:
`cd tests/browser && npm ci && npx playwright install chromium`.

**RPC** (what an agent does, F4-01): one JSON-RPC call to `/rpc`, with
the token. Calls run in the agents' session, on the same files and history:

```sh
just verify rpc shell.run '{"line": "ls | get name"}'
just verify rpc fs.write '{"path": "/home/a.txt", "text": "hi"}'
just verify rpc sys.info --no-token          # HTTP 401
```

It prints the reply's text, its `value:` and `[ok]`, or the error with its
code and name. Exit 1 for an error reply or a status other than 200.

**Restart** (persistence):

```sh
just verify restart          # Ctrl-C, then start again on the same DREAM_HOME and port
just verify restart --kill   # SIGKILL, as a crash would (Windows: always a kill)
```

**Two sessions at once** (sessions, `ps`, `kill`, concurrency): start one run
in the background, then drive another:

```sh
just verify run --new-session "sleep 20sec" > target/verify/bg.txt &
just verify run --new-session "ps" "kill (ps | first | get id)"
```

The `kill` ends the background run too. Expect it to finish with `[closed]`
and exit 1, and `just` to print `error: recipe verify failed ... exit code 1`.
That is the expected result, not a failure.

## 4. Evidence

Everything goes to `target/verify/<name>/` (set `DREAM_VERIFY_DIR` for
another folder). Never commit it.

| File | Holds |
|---|---|
| `transcript.txt` | Each run (`❯ line`, output, status), shot, restart and the cleanup checks, ready to paste |
| `transcript.jsonl` | One JSON object per line: `line`, `status`, `error`, `output`, `raw` (with escapes), `session` |
| `shot-<n>[-name].png`, `.txt` | Screenshots and their visible text |
| `dream.log` | dream's stdout and stderr: the ready line and the banner of each start |
| `summary.json` | Written by `down`: times, counts and the cleanup checks |

In a finding, give the commands you ran, the output from `transcript.txt`,
and the evidence path, so others can run the same commands again.

## 5. Cleanup

```sh
just verify down
```

It stops dream (Ctrl-C, then a kill after 5 s), removes the temp
`DREAM_HOME`, and checks that no process, port or folder is left. It prints
each check and exits 1 if one fails. It keeps the evidence folder. The state file holds the pid from the spawn on, so `down` also stops a
dream whose helper was killed before the ready line (for example by a
command timeout). With
nothing up it does nothing, so it is safe to run at any time. Always run it
before you finish, also after a failure.

## Feature map

`features/` has one file per user-facing feature. Each file has the same
four headings: What it is, How to drive it, What proves it works, Known
limits. Start from the feature that your item or finding touches.

| File | Feature |
|---|---|
| [launch.md](features/launch.md) | `dream up`, the banner and the page |
| [shell-language.md](features/shell-language.md) | Pipelines, literals, variables, blocks, `$in` |
| [files.md](features/files.md) | Files builtins, the layout, `/sys` |
| [filters.md](features/filters.md) | Filters builtins (`where`, `each`, `sort-by` ...) |
| [text.md](features/text.md) | Text builtins (`echo`, `split`, `str`, `grep` ...) |
| [formats.md](features/formats.md) | Formats builtins (`to json`, `from toml`, `table` ...) |
| [math.md](features/math.md) | Math builtins |
| [system.md](features/system.md) | System builtins (`help`, `ps`, `kill`, `which`, `sys` ...) |
| [apps.md](features/apps.md) | TypeScript apps in `/apps` |
| [syscalls.md](features/syscalls.md) | `sys` for apps, `/sys/audit`, `help --source`, `/sys/src` |
| [dream.md](features/dream.md) | Dream builtins: `new tool`, `/sys/apps.d.ts`, the build workflow in `help agents` |
| [processes.md](features/processes.md) | Apps with a state: `app({ init, update, view })`, `run`, `app send`, `app state`, `kill <app>` |
| [surfaces.md](features/surfaces.md) | `surface/1`: an app's view in the pane beside the terminal, UI events, `table --interactive` |
| [rpc.md](features/rpc.md) | `POST /rpc`: agents' calls, the token, `run.json` |
| [mcp.md](features/mcp.md) | `POST /mcp`, `dream mcp` (stdio bridge), `dream run`, `.mcp.json`, `help agents` |
| [chat.md](features/chat.md) | The chat box (Ctrl+`), `dream chat` (Claude Code on the host), `/ws/chat` |
| [persistence.md](features/persistence.md) | What survives a restart or a crash |
| [sessions-and-history.md](features/sessions-and-history.md) | Sessions, reconnects, shared history, concurrency |
| [look.md](features/look.md) | Greeting, prompt, colors, tables, the page |
| [limits-and-errors.md](features/limits-and-errors.md) | Error format and the limits |
| [kernel.md](features/kernel.md) | `kernel.wasm` and `shell.wasm` on Wasmtime, faults that fail one line, `dream rescue` |
| [upgrade.md](features/upgrade.md) | `dream upgrade` and `supervisor.upgrade`: a new supervisor binary takes over live, or rolls back |
| [browser-build.md](features/browser-build.md) | `just web-build`: the static site with no server, drsh in a Worker, IndexedDB |

**Keep the map current.** When an item adds or changes a user-facing feature
(a builtin, a family in `help`, a limit, an error), update its feature file
in the same branch. Each family in `help` (column `family`, except `topic`)
has a file named for it; the e2e test checks this. The source of truth for
behavior is `docs/repo/drsh.md` and `docs/repo/architecture.md`.

## Tests

`tests/browser/verify-dream.spec.mjs` runs every command of the helper
against the real binary (part of `just test`), so the skill cannot rot.
