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
the built-in kernel and shell instead. A stored `shell.wasm` is refused:
the shell is sealed (decision 0009). Details: "WASM modules" in
`docs/repo/architecture.md`.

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
- A stored `shell.wasm` gives `dream: the shell is sealed: <path> is not a
  shell signed for a Dream release, so the built-in shell runs` on stderr.

## Known limits

- No signed shell or kernel swap yet: a stored shell is always refused,
  and a stored kernel is run as it is (signed swaps come later).
- A panic in the supervisor's own host calls (`panic-in-change`,
  `panic-in-commit`) still ends the session, as before.
