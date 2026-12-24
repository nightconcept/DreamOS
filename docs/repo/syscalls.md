# Syscalls for apps: the `sys` API

A TypeScript app reaches the system only through `sys`, a global of its
sandbox. Each `sys` call is a syscall of the DreamKernel, made as the app's
process. The kernel checks it against the capabilities the app declares,
counts it against the app's limits, and audits it. This page is the public,
versioned API (F9-03). Its types are in `/sys/apps.d.ts`.

## Versions

The API is versioned with the kernel's syscall ABI, `MAJOR.MINOR`
([decision 0011](../decisions/0011-versioned-syscall-abi.md)). This page is
**ABI 1.2**. Every call below is `since 1.1`.

| ABI | What it has |
|---|---|
| 1.0 | The shell's syscalls. An app had no `sys` (a pure transform). |
| 1.1 | `sys` for apps: everything on this page. |
| 1.2 | The shell's calls for apps with a state (F6-01): `app.state`, `app.save` and `app.running`, each needing the `app` capability. They read and write the kernel's record of an app, `/apps/<name>/state.json`, and list the running apps. An app has no `sys` call for them: it gets its state as `update`'s argument. |

An app declares the ABI it needs in `command({ … })`: `abi: "1.1"`. With no
`abi`, it needs 1.0, so it may define a pure transform but make no syscall.

- A kernel serves an app when their majors match and the app's minor is at
  most the kernel's. This kernel serves 1.0 to 1.2.
- An app that needs an ABI the kernel cannot serve fails at load, before it
  runs, with `drsh::app::abi`, naming both versions:
  ``the app `future` needs the syscall ABI 2.0, but this kernel serves 1.0 to 1.2``.
- A call that is newer than the ABI the app declares fails with `abi`:
  ``the app `olden` failed: `fs.list` is in the syscall ABI 1.1, and the app declares 1.0: declare `abi: "1.1"` in its command({ … })``.
- A minor bump only adds calls, params and error codes. A major bump may
  change or remove them.

## Capabilities

An app declares the capabilities it needs in `caps`. A call whose
capability the app does not declare fails with `denied`, and the app's
code can catch it.

| Capability | Calls |
|---|---|
| `fs.read` | `fs.stat`, `fs.list`, `fs.read` |
| `fs.write` | `fs.write`, `fs.mkdir`, `fs.remove`, `fs.move`, `fs.copy` |
| `proc` | `proc.list`, `proc.kill` |
| `term` | `term.size`, `term.write`, `term.read`, `term.readLine` |
| `app` | `app.list`, `app.run` |
| `clock` | `clock.now`, `clock.monotonic` |
| `audit` | `audit.list` |
| (none) | `proc.self` |

An app holds only the capabilities it declares, and only those its caller
holds too: the shell's line, or the app that ran it with `app.run`. A child
that declares a capability its parent does not hold is denied it, and the
error says so:
``the app `kid` declares it, but the app that ran it (`parent`) does not hold it``. `login`
is the shell's and no app may declare it. An unknown name in `caps` is a
definition error, so the app does not load. `help <app>` shows the ABI and
the capabilities, and `sys.proc.self()` gives them at run time.

```ts
export default command({
  name: "notes",
  description: "Write a note and list the notes",
  abi: "1.1",
  caps: ["fs.read", "fs.write"],
  params: { text: { type: "string" } },
  run(args: { text: string }) {
    if (sys.fs.list("~").every((e) => e.name !== "notes")) sys.fs.mkdir("~/notes");
    const count = sys.fs.list("~/notes").length;
    sys.fs.write(`~/notes/${count + 1}.txt`, args.text);
    return sys.fs.list("~/notes").map((e) => e.name);
  },
});
```

## Calls

Paths are Dream paths, as the shell takes them: absolute (`/home/x`),
from home (`~/x`) or relative to the line's folder (`x`), with `/` only.
`..` stops at `/`. A path is never a host path.

`sys.fs` sees Dream's stored files only: `/sys`, the shell's live views
(`/sys/procs`, `/sys/audit`, `/sys/apps.d.ts`, `/sys/src`), is not in it.
`sys.fs.list("/")` has no `sys`, a read in `/sys` fails with `not_found`,
and a change there with `read_only`. The views have their own calls:
`sys.proc.list()` and `sys.audit.list()`. `help --source <cmd>` and
`open /sys/src/...` in the shell show the source.

| Call | Gives | Notes |
|---|---|---|
| `sys.fs.stat(path)` | `Entry` | `{ name, type, size, modified }`; `name` is the last part of the path |
| `sys.fs.list(path = ".")` | `Entry[]` | a folder's entries, sorted by name |
| `sys.fs.read(path)` | `string` | a file's text |
| `sys.fs.write(path, text)` | `null` | makes or replaces a file |
| `sys.fs.mkdir(path)` | `null` | makes one folder; its parent must exist |
| `sys.fs.remove(path)` | `null` | a file, or a folder with all it holds |
| `sys.fs.move(from, to)` | `null` | |
| `sys.fs.copy(from, to)` | `null` | a folder is copied with all it holds; `to` must not exist |
| `sys.proc.self()` | `{ pid, session, app, caps, abi }` | the app's own process |
| `sys.proc.list()` | `Proc[]` | the sessions and the running apps: `{ id, kind, app, session, started }` |
| `sys.proc.kill(id)` | `boolean` | ends a session, as `kill` does; `false` if there is none (an app's pid too). The app's own session is refused with `bad_argument` |
| `sys.term.size()` | `{ cols, rows }` | |
| `sys.term.write(text)` | `null` | written to the terminal at once, without the control sequences a terminal would answer (see "The terminal") |
| `sys.term.read()` | `string` | the next keys typed; it waits for them |
| `sys.term.readLine(prompt?)` | `string` | one line, echoed; Backspace deletes, Enter ends it |
| `sys.app.list()` | `string[]` | the names of the apps in `/apps` |
| `sys.app.run(name, args = {}, input = null)` | `Value` | runs another app, its params by name, and gives its value |
| `sys.clock.now()` | `Datetime` | the kernel's time now |
| `sys.clock.monotonic()` | `number` | milliseconds since the kernel booted |
| `sys.audit.list()` | `AuditRecord[]` | the last 1000 audited records, oldest first |

The filesystem calls see the line's files, its own changes too: an app's
`fs.write` is part of the line, committed when the line ends.

**The terminal.** `term.read` and `term.write` need a terminal: a browser
session. In an agent's session (MCP, RPC) they fail with `no_terminal`,
after the kernel checked, counted and audited them like any call (an app
with no `term` gets `denied`).
From an app's first `term` call to the end of its call, the keys typed are
the app's, not the shell's. Ctrl-C stays the shell's: it stops the call
(`drsh::app::interrupted`), and a waiting `term.read` fails with
`interrupted`. The time an app waits in `term.read` is not app time, so an
interactive app is not stopped by the time limit while it waits for keys.

`term.write` drops terminal queries: every control sequence that a
terminal could answer as if keys were typed, so `term.read` gets only the
keys the user typed (or pasted), and an app cannot start its own turns
(see "Limits"). The sequences pass by a list of those known only to draw:
the cursor moves, erases, scrolls, inserts and deletes, colors (SGR), the
scroll region, saving and restoring the cursor, the cursor style
(`CSI n SP q`), DEC modes 1, 6, 7, 12, 25, 47, 1047, 1048, 1049, 2004 and
2026 (ANSI modes 4 and 20), the title and links (OSC 0, 1, 2 and 8), and
`ESC 7`, `ESC 8`, `ESC =`, `ESC >`, `ESC D`, `ESC E`, `ESC M` and the
character sets `ESC ( B`, `ESC ( 0`, `ESC ) B`, `ESC ) 0`. All else is
dropped whole: status and cursor position reports (`CSI 6 n`), device
attributes (`CSI c`, `CSI > c`, `CSI = c`), `XTVERSION`, window reports
(`CSI … t`), mode and setting requests (`DECRQM`, `DECRQSS`,
`XTGETTCAP`), color and clipboard queries (OSC 4, 10, 11, 12, 52), mouse
and focus reports, every DCS, APC, PM and SOS string, the 8-bit (C1)
forms, `ESC Z`, and control characters other than BEL, BS, TAB, LF and
CR. A sequence cut off at the end of one write is dropped too, so two
writes cannot join one. The kernel counts the text as the app wrote it.

While `term.read` waits, the line holds no files, so other sessions'
lines, agents and new sessions go on. The line's changes so far are set
aside, as a waiting line's are (`sleep`), and the kernel takes them back
when the keys come. If another session changed a file the line used
meanwhile, the read fails with `changed`: a line that changed files keeps
none of its changes and can change no more, so it never commits a part of
itself; a line that only read files may read them again and go on. The
keys stay for the next read. A line that runs right after a waiting line
in the same update, before that line's changes are saved, cannot wait for
keys after it used files: `busy`.

**Running apps.** `app.run` loads the other app and runs it as a child
process. The child gets the parent's time that is left, its own memory
limit, and the capabilities it declares that the parent holds too. Its
failure is the parent's `SysError`, with the child's code when the child
failed in a syscall, else `app_failed`. A builtin, keyword or help topic is
not an app: `not_an_app`.

A small replacement shell:

```ts
export default command({
  name: "mysh",
  description: "Read a line, run the app it names",
  abi: "1.1",
  caps: ["term", "app"],
  run() {
    for (;;) {
      const line = sys.term.readLine("mysh> ");
      if (line === "exit") return "bye";
      try {
        sys.term.write(`${sys.app.run(line)}\r\n`);
      } catch (e) {
        if (!(e instanceof SysError)) throw e;
        sys.term.write(`mysh: ${e.code}\r\n`);
      }
    }
  },
});
```

## Errors

A failed call throws a `SysError`: `e.name` is `"SysError"`, `e.code` one
of the codes below, and `e.message` says what failed and what to do. An
app may catch it. Uncaught, it fails the line with one error,
`drsh::sys::<code>`, at the call's line in `main.ts`:

```text
Error: drsh::sys::denied
  × the app `snoop` failed: `fs.read` needs the `fs.read` capability, which the app does not declare: add "fs.read" to `caps` in its command({ … })
```

| Code | When |
|---|---|
| `denied` | the app does not declare the call's capability |
| `abi` | the call is newer than the ABI the app declares; or, for `app.run`, the other app needs an ABI the kernel cannot serve |
| `not_found` | no such file or folder |
| `not_a_dir` | a part of the path is a file |
| `is_a_dir` | a file call on a folder |
| `exists` | the target is there already |
| `too_big` | a file past its size limit |
| `full` | the filesystem is full |
| `too_deep` | a path nested too deep |
| `too_long` | a path or name too long |
| `changed` | another session changed the file first, or changed a file the line used while `term.read` waited |
| `protected` | removing or moving `/` or a top folder (`/home`, `/apps`, `/config`, `/tmp`) |
| `read_only` | a path in `/sys` |
| `into_itself` | a folder moved or copied into itself |
| `bad_path` | not a Dream path: empty, a host path (`C:\x`, `\`), a URL, or control characters |
| `bad_argument` | an argument of the wrong type, or an app's param that is wrong or missing |
| `limit` | past a limit below |
| `ended` | the app's call has ended (or no call runs yet, while `main.ts` loads) |
| `no_terminal` | a `term` call in a session with no terminal |
| `busy` | `term.read` in a line that cannot let go of its files now (see "The terminal") |
| `interrupted` | Ctrl-C while the call waited |
| `not_an_app` | `app.run` of a name with no app in `/apps` |
| `app_failed` | `app.run` of an app that failed |

## Limits

A turn is the work between two `term.read`s that got keys. A line starts
with a turn, and a `term.read` that got keys the user typed starts a new
one, for the whole app call and the apps it runs: the syscall, output and
time limits hold in full again. A `term.read` that failed (the terminal
closed, Ctrl-C, `changed`) starts no turn. Since `term.write` drops the
queries a terminal would answer (see "The terminal"), only the user's keys
start a turn: an interactive app, such as a shell, lives for a session,
and a loop that never reads, or that reads keys nobody types, still stops.
There is no ceiling across turns: a line that waits for keys runs until
its app returns, fails or is stopped with Ctrl-C.

**Time.** Each turn, an app call (with the apps it runs) gets 2 s, and the
apps of the line together get 10 s; the time spent waiting for keys is not
counted. At a turn, each call that runs gets the time it started with
again in full (2 s, or less if the line had less left when it started),
and the line's 10 s count again from the turn. So after an interactive
app returns, the next app of the same line gets what is left of the 10 s
since the last key was read, not since the line started.

Each one fails the call with `limit` (the app may catch it); uncaught, it
fails the line with one error, and the session goes on.

| Limit | Value |
|---|---|
| Syscalls | 1,000 per turn, with the apps it runs (`app.run`) |
| Terminal output | 1 MiB per turn, with the apps it runs |
| Read | 64 KiB per `term.read` |
| Depth | apps that run apps, 8 deep |
| Time | 2 s per app call, with the apps it runs, and 10 s for the apps of the line together, both per turn (see "Time"); it fails with `drsh::app::time_limit` |
| Memory | 64 MiB per sandbox ([drsh.md](drsh.md), "Limits") |

## The audit

The kernel audits every app syscall, allowed or not, in a log of the last
1000 records: when, the session, the process, the app, the call, its
subject (the path, the app's name, the byte count) and its result (`ok` or
the code). A path is the absolute path the kernel used, from the app's
folder (`./x` from `/home` is `/home/x`), shortened from the left past 120
characters; one that is not a Dream path is shown as typed. `/sys/audit` is
the log as a table, and `sys.audit.list()` gives it to an app that declares
`audit`.

One app call, with the apps it runs, adds at most 200 records of calls that
succeeded and 200 of calls that failed. It counts the rest in one record
whose call is `more`: its subject is ``251 more calls of this app call, 0 failed``,
and its result is the code of the first of them that failed, or `ok`. So
an app call cannot push its own records, denials or changes, out of the
log.

```text
❯ open /sys/audit | where result != ok | select app call result
```

**After the call.** The kernel ends an app's process when its call ends:
on return, on failure, on Ctrl-C, or when its caller stops waiting for it
(a native built-in that runs past the time limit). A syscall that the
app's code makes after that, from a thread that still runs, fails with
`ended` and is audited; it changes nothing.

## How it works

The supervisor runs the app on QuickJS. The glue gives `sys` one host
function; it passes each call as JSON to the supervisor's port
(`crates/dream/src/port.rs`), which makes it a kernel call,
`KernelCall::AppSyscall { session, pid, call }`. The kernel
(`crates/dream-kernel/src/session/apps.rs`) checks the process, the limits,
the ABI and the capability, runs the call, and audits it. For `term.*` and
`app.run`, the kernel checks and grants the call, and the port carries it
out: on the session's console (`crates/dream/src/console.rs`, which
drops terminal queries from `term.write` with `crates/dream/src/inert.rs`), or by
loading and running the other app on the session's QuickJS. Before a
`term.read` waits, the kernel sets the line's changes aside and lets go of
the filesystem; when the read ends, the port makes
`KernelCall::AppReadDone { keys }`, and the kernel takes them back. If the
read got keys and the take-back held, the kernel starts a new turn (the
syscall and output counts), and the sandbox does the same for the time:
one signal, the read's success, for both. The shell
starts and ends each app's process (`app.spawn`, `app.exit`, internal
calls an app cannot make).
