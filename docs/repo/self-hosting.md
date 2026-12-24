# Self-hosting: building Dream from its chat box

This is the loop by which an agent builds Dream from inside it (decisions
[0007](../decisions/0007-mvp-is-self-hosting.md) and
[0008](../decisions/0008-claude-code-outside-through-ports.md)). Claude
Code runs on the host, its session is shown in Dream's chat box, and it
acts on Dream only through Dream's port. It can:

1. build and install userland apps, in Dream, through the port
2. change the DreamKernel in a checkout, build and test it with the host
   toolchain, and stage it into the running Dream, which swaps it live
3. see a broken kernel refused or rolled back, with nothing lost

The F9-05 demo (`tests/e2e/tests/self_hosting.rs`) runs this whole loop.

## Who holds what

| Part | Where it lives | Who changes it |
|---|---|---|
| Dream's state: files, sessions, history, the journal, kernels | `DREAM_HOME` (`computers/default/dream.db`, `computers/default/kernel/`) | Dream only |
| Dream's filesystem (`/apps`, `/home`, `/config`, `/tmp`) | in the store | anyone, through the port or a terminal |
| The checkout: Dream's source | a folder on the host | Claude Code in repo mode, the host toolchain |
| drsh and its builtins (`shell.wasm`) | built into `dream`; sealed | only a signed Dream release (decision 0009) |

No host folder is mounted into Dream, and Dream never reads the checkout.
What crosses from the host into Dream is explicit messages on the port:
app source as `fs.write` text, drsh lines as `shell.run`, and a kernel as
its `.wasm` bytes with its receipt in `kernel.stage`.

## Start the loop

The person at the host starts it. Nothing in the page or the port can.

```sh
dream up                          # Dream, with its state in DREAM_HOME
dream chat --repo ~/git/DreamOS   # Claude Code in repo mode on that checkout
```

Open the page and press Ctrl+` to open the chat box. Its marker shows the
checkout while the session is in repo mode (F9-07). The session has:

- the `dream_*` MCP tools: the port, as the agent token (see the
  `dream-instance` skill)
- `Read`, `Edit`, `Write`, `Glob` and `Grep`, confined to the checkout
- `Bash` for exactly these commands, with no argument: `just build`,
  `check`, `test`, `fmt`, `lint`, `ready`, `kernel-release`,
  `kernel-release-start`, `kernel-release-wait` and `kernel-stage` (also
  as `mise exec -- just <recipe>`)

## Loop 1: a userland app

Apps are built inside Dream, not in the checkout (agent rule 14).

1. `dream_run` with `mkdir /apps/<name>`, then `dream_write`
   `/apps/<name>/main.ts`: a `command({ … })` that declares `abi: "1.1"`
   and the capabilities it needs (`caps`), and calls `sys`
   ([syscalls.md](syscalls.md)).
2. `dream_run` with `<name> --param value` to run it, and `help <name>` to
   see its ABI and capabilities. Each syscall is checked, limited and
   audited (`open /sys/audit`).
3. Fix and write it again. An app changes at its next call.

## Loop 2: a kernel rule

1. **Change it.** Edit the rule in `crates/dream-kernel/src/` (for example
   `MAX_FILE` in `fs.rs`). Update the e2e tests that pin the old rule:
   the receipt needs the full suite to pass.
2. **Build and test it.** `just kernel-release-start` builds `kernel.wasm`
   and starts the full e2e suite and the ABI golden tests against it in
   the background. `just kernel-release-wait` waits up to 100 s and says
   how it ended: exit 0 when it passed, 1 when it failed or stopped, 2
   while it still runs. Run it again until it ends. The log is
   `target/kernel/release.log`.
3. **Stage it.** `just kernel-stage` runs `dream stage
   target/kernel/kernel.wasm`: it sends the bytes and
   `kernel.receipt.json` through the port as the administrator. The
   supervisor checks the receipt, the ABI and a shadow replay, then swaps
   the kernel at the next event boundary. Every session and all state
   stay, and no queued input is lost.
4. **See it.** `dream_run` with `kernel status`: `source: staged`, the new
   `sha256` and `watched_until`. Run a line that uses the rule. After 30 s
   with no trap and a passing health check, the kernel is proven and
   becomes the last known good one.

Stage the next kernel only after the window ends: a stage in the window
is refused.

## The failure path

A broken kernel never stays:

- **Refused before it runs:** no receipt, a receipt for other bytes or a
  failed suite, a host-call or ABI mismatch, an app or the shell it would
  stop serving, or a shadow replay that gives other results. `just
  kernel-stage` fails with the reason, and the kernel that runs is
  unchanged.
- **Rolled back after it runs:** a failed health check or a trap in its
  watch window. Dream goes back to the last known good kernel by itself;
  `kernel status` logs it. A person in a terminal can also run `kernel
  rollback`.

Each attempt is audited in `kernel status | get log`, with who asked.

## Build, test and stage within a tool call's time limit

Claude Code's `Bash` tool stops a command after 2 minutes by default and
10 at most, and repo mode refuses the tools that read a background
command's output. `just kernel-release` runs the full e2e suite, which
can take longer than one command may run, so a session cannot run it in one call.

**The choice (F9-05):** `just kernel-release-start` runs the same release
(`scripts/kernel_release.py`, the full suite and the golden tests) as a
detached background process and returns at once, and `just
kernel-release-wait` waits for it in steps of at most 100 s, so each call
fits even the default limit and the box shows progress after each one.
The receipt is unchanged: it still records the full suite against the
artifact's hash, and the supervisor's checks are unchanged (F9-04).

A receipt from a smaller suite (the golden tests and the tests the rule
touches) would also fit in a call, but F9-04 binds a stageable receipt to
the full suite, so that was not chosen. On Linux and macOS the background
release runs to its end even if the chat session ends; on Windows it ends
with `dream chat`, whose job object ends every process it started.

## The demo and what a real run adds

`tests/e2e/tests/self_hosting.rs` is the scripted run. The test types the
script into the chat box (`/ws/chat`); `dream chat --repo` relays it to
`claude-stand-in` (`tests/e2e/src/bin/`), which speaks Claude Code's
stream-json, applies its tool rules, and calls Dream's MCP server
(`dream mcp`) and the host tools as told. In it the session:

1. makes `/apps/notes`, writes `main.ts` (an app with `fs.read` and
   `fs.write` that keeps notes with `sys.fs`), and runs it
2. edits `MAX_FILE` from 1 MiB to 64 KiB in a copy of the checkout, runs
   `just kernel-release`, then `just kernel-stage`, and the kernel swaps
   live
3. shows the new limit refusing a 128 KiB file in a terminal session that
   was open since the start, and in its own session
4. after the window, breaks the kernel's health check, builds and stages
   it, and Dream rolls it back to the 64 KiB kernel

Then the test proves:

- **No session or state lost:** the same sessions in `ps`, the terminal's
  variable and folder, its files and the app's notes are all there, and
  the app runs again.
- **No host file shared:** every tool call the box showed is a `dream_*`
  call that names only Dream paths, an `Edit` inside the checkout or one
  of the two recipes. Dream's filesystem holds no checkout file;
  `DREAM_HOME` holds no copy of one, and no link, except the staged
  kernel's bytes, which came through `kernel.stage`. The checkout holds no
  file from Dream, and only the two kernel files changed in it.
- **drsh and the builtins unchanged:** the shell's `sha256` in `kernel
  status` is the built-in one before and after, `help --source ls` is the
  same, and no log entry touched the shell.

The checkout in the test holds only the workspace's crates, and its
`kernel-release` is test-sized: it builds the edited kernel, runs the
kernel's own unit tests and the ABI golden tests (`abi.rs`) against it,
and writes the receipt with `kernel_release.py receipts`. The full suite
cannot run inside a test of that suite. `the_kernel_release_runs_in_the_
background_and_its_wait_fits_in_one_tool_call` tests the start and wait
pair.

A real Claude Code run adds what the stand-in cannot show: a model that
picks the steps and reads the errors, Claude Code's own permission engine
(the stand-in reimplements its rules), its real time limits, and the full
suite in the receipt. To run it, in a checkout:

```sh
DREAM_HOME=$(mktemp -d) dream up --no-open &
DREAM_HOME=... dream chat --repo .
```

then ask in the box, for example: "Make an app `notes` that keeps notes
with sys.fs. Then lower MAX_FILE in the kernel to 64 KiB, fix the tests
that pin it, release, stage, and show the new limit."
