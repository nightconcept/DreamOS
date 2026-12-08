# Syscalls: `sys` for apps, and the shell's source

## What it is

An app that declares `abi: "1.1"` and `caps` calls the DreamKernel through
`sys`: `sys.fs.*`, `sys.proc.*`, `sys.term.*` (interactive apps),
`sys.app.list/run`, `sys.clock.*`, `sys.audit.list`. Each call is checked
against `caps`, limited and audited in `/sys/audit`. An app whose `abi` the
kernel cannot serve does not load. `help --source <cmd>` and the read-only
tree `/sys/src/drsh` show the shell's own source (decision 0009). See
`docs/repo/syscalls.md`.

## How to drive it

```sh
just verify run 'mkdir /apps/notes' \
  "'export default command({ name: \"notes\", description: \"Write a note\", abi: \"1.1\", caps: [\"fs.read\", \"fs.write\"], params: { text: { type: \"string\" } }, run(args) { sys.fs.write(\"~/note.txt\", args.text); return sys.fs.list(\"~\").map((e) => e.name); } });' | save /apps/notes/main.ts" \
  'notes hello' 'open ~/note.txt' 'help notes' 'open /sys/audit' \
  'help --source ls' 'ls /sys/src/drsh'
```

Then save a copy without `"fs.write"` in `caps` and run it again: it fails
with `drsh::sys::denied`. With `abi: "2.0"` it fails at load with
`drsh::app::abi`. An interactive app (`caps: ["term"]`,
`sys.term.readLine("> ")`) needs the browser page: drive it with
`just verify shot` and keys, not `run` (an agent's session has no
terminal: `drsh::sys::no_terminal`).

## What proves it works

```text
❯ notes hello
╭───┬──────────╮
│ 0 │ note.txt │
╰───┴──────────╯

❯ help notes
…
Syscalls:
  ABI 1.1, capabilities: fs.read, fs.write
```

`open /sys/audit` lists `fs.write` and `fs.list` rows for `notes` with
result `ok`. `help --source ls` starts with
`/sys/src/drsh/src/commands.rs:<line>` and shows `fn ls(&mut self`. A
denied call reads ``the app `x` failed: `fs.write` needs the `fs.write`
capability, which the app does not declare: add "fs.write" to `caps` …``.

## Known limits

- 1,000 syscalls, 1 MiB of terminal output and 2 s per turn of an app
  call, with the apps it runs (a turn ends at each `term.read` that got
  typed keys); apps run apps 8 deep; the audit keeps the last 1000 records, at
  most 200 ok and 200 failed of one app call (the rest in one `more` row).
- An interactive app that used files lets go of them while it waits for
  keys: another session's `ls` and a new session go on. If that session
  changed a file the app used, the app's read fails with
  `drsh::sys::changed`.
- `term.write` drops the control sequences a terminal would answer
  (`ESC[6n`, `ESC[c`, OSC 11 `?`, DCS, C1 …): an app that writes `ESC[6n`
  and reads gets only the keys typed after it
  (`tests/browser/syscalls.spec.mjs`).
- `sys.fs` has no `/sys`: `sys.fs.read("/sys/apps.d.ts")` is `not_found`.
- `app({ … })` (F6) is not there yet; only `command({ … })` declares
  `abi` and `caps`.
