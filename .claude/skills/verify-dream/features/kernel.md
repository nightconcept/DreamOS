# Kernel: kernel.wasm, shell.wasm, faults and `dream rescue`

## What it is

The DreamKernel (`kernel.wasm`) and drsh (`shell.wasm`, one instance per
session) run on Wasmtime under the supervisor, with fuel metering. `just
kernel` builds both into `target/kernel/`; the binary embeds a known-good
copy of each. If the shell or the kernel traps or runs out of fuel in a
line, only that line fails, with one error; session variables, other
sessions and saved files survive. `dream up` runs the stored active kernel
`DREAM_HOME/computers/default/kernel/kernel.wasm` if there is one, and
fails if it cannot start; `dream rescue` (same flags as `up`) boots with
the built-in kernel and shell instead. A stored `shell.wasm` runs only
with its Dream release signature (`shell.wasm.sig`): the shell is sealed
(decision 0009). An administrator swaps the kernel or the shell live
through the port (F9-04): `kernel.stage` with the module and its test
receipt from `just kernel-release`; `kernel status` and `kernel
rollback` show and undo it. Details: "WASM modules" and "Kernel and
shell swaps" in `docs/repo/architecture.md`.

## How to drive it

```sh
just kernel
```

Faults need a debug build and `DREAM_FAULT` (see `fault.rs`), so run the
binary yourself with a temp `DREAM_HOME` and `--no-open --ready-json`:
`DREAM_FAULT=kernel-trap:boom`, `kernel-fuel:boom` or `shell-fuel:boom`,
then in a session `let x = 5`, `"x" | save boom.txt`, `$x`. For rescue,
write any bytes to `$DREAM_HOME/computers/default/kernel/kernel.wasm`, run
`dream up` (it fails), then `dream rescue`. Stop each process when you are
done.

## What proves it works

- `just kernel` ends with `target/kernel/kernel.wasm` and
  `target/kernel/shell.wasm` listed.
- The faulted line prints one error, then the session goes on:

  ```text
  ❯ "x" | save boom.txt
  Error: dream::kernel::trap
    × the DreamKernel stopped with an error in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved
  ❯ $x
  5
  ```

  (`dream::kernel::out_of_fuel` and `drsh::shell::out_of_fuel` for the
  fuel faults.) stderr has `the DreamKernel stopped (...); it restarts`.
- `dream up` with a broken stored kernel exits with `cannot start the
  active kernel <path>: ...` and `` `dream rescue` starts Dream with the
  kernel built into this dream``. `dream rescue` boots, and its banner has
  `➜  Kernel:  built-in (rescue); the active kernel <path> is not started`.
- A stored kernel that is not a regular file (a folder, a pipe, a link)
  or is larger than 32 MiB is never read: `dream up` fails at once with
  `it is not a regular file` or `it is larger than 32 MiB, the most a
  kernel may be`, and `dream rescue` boots without opening it.
- Three lines pasted at once, with a fault in the third: only the third
  fails; the first two keep their variables and files.
- A line waiting in `sleep` in one session while another session's line
  traps the kernel still saves its files when its wait ends.
- A stored `shell.wasm` without its signature gives `dream: the shell is
  sealed: <path> is not a shell signed for a Dream release, so the
  built-in shell runs` on stderr.

### Swaps

Build the candidate and its receipt with `just kernel-release` (the full
suite runs; `DREAM_RELEASE_KEY=<seed file>` also signs the shell), or with
`just kernel-release-start` and then `just kernel-release-wait` until it
exits 0 (it prints `the kernel release passed`; 2 means it still runs),
then,
with the token and the key in `$DREAM_HOME/admin`:

```sh
curl -s localhost:<port>/rpc -H "Authorization: Bearer $(cat $DREAM_HOME/token)" \
  -H "Dream-Admin: $(cat $DREAM_HOME/admin)" -H 'Content-Type: application/json' \
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"kernel.stage\",\"params\":{\"wasm\":\"$(base64 -w0 target/kernel/kernel.wasm)\",\"receipt\":$(cat target/kernel/kernel.receipt.json)}}"
```

What proves it: the reply's `text` is `activated the kernel <sha>…`, and
in a session that was open before, its variables still hold and `kernel
status | get kernel.source` is `staged`. Without `Dream-Admin` the error
is `-32004` (`it needs the administrator capability`); a missing or
mismatched receipt, a wrong ABI or a shadow-replay difference is `-32005`
with the reason, and `kernel status | get log` shows each attempt. `kernel
rollback` gives `rolls back to the last known good one`, and `kernel
status | get kernel.source` is then `built-in`. A second stage within the
30 s watch window is refused (`still in its watch window`). While it is
watched the candidate is in `kernel/staged/`; it becomes `kernel/kernel.wasm`
only when the window ends, and a restart in the window prints `it is
watched again`. Refused agent calls show as one `log` row with a count in
`times`. `scripts/kernel_release.py receipts --kernel K --shell S --suite
<output> --golden 1.0=<output> ...` writes receipts from saved test
output. Tests: `tests/e2e/tests/swap.rs`, `tests/e2e/tests/abi.rs`.

## Known limits

- The test suite's release key is trusted by debug builds only; a release
  build trusts only `DREAM_RELEASE_PUBLIC_KEY`, given when it is built.
- `kernel rollback` in a terminal needs no credential (`/ws/terminal` is
  local and has no token); the port's `kernel.rollback` needs
  `Dream-Admin`, and an agent's `shell.run` session is refused.
- A panic in the supervisor's own host calls (`panic-in-change`,
  `panic-in-commit`) still ends the session, as before.
