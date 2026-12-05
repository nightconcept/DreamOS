# drsh: the Dream shell

drsh is Dream's shell. It is a Nushell-style pipeline language. drsh parses and
evaluates each line natively in Rust, inside `crates/drsh`. The coreutils are
Rust builtins that pass structured `Value`s. TypeScript is only for userland
apps, which drsh runs in a sandbox when a pipeline calls them.

drsh is a shell grammar to connect commands. It is not a general-purpose
language: it has no loops, function definitions or modules. Real programs are
TypeScript apps. This is how drsh fits PRD §4 ("no custom language") and §12
("native command syntax").

## The pipeline language

```text
❯ ls | where size > 1kb | sort-by modified | first 5
❯ let big = (ls | where size > 1kb)
❯ $big | select name size
❯ $big | each { |it| $it.name } | wordcount
```

The MVP grammar:

- **Commands:** `cmd arg --flag value`. Arguments are positional. Flags start
  with `--`.
- **Pipelines:** `cmd1 | cmd2 | cmd3`. Each command gets the value of the
  command before it as its input.
- **Literals:** strings (`"text"` or a bare word), ints, floats, bools
  (`true`, `false`), `null`, and unit literals (`1kb`, `3mb`, `5sec`, `2min`).
  A unit literal is a filesize or a duration value.
- **Lists:** `[a, b, c]`.
- **Records:** `{name: "x", n: 1}`.
- **Variables:** `let x = <pipeline>` binds a name. `$x` reads it.
- **Column paths:** `$x.name.0` reads a field, then a list index.
- **Subexpressions:** `( … )` runs a pipeline and gives its value, for
  example `let n = (ls | length)`.
- **Row conditions:** `where` takes a condition with comparison (`==`, `!=`,
  `<`, `<=`, `>`, `>=`), boolean (`and`, `or`, `not`) and arithmetic (`+`,
  `-`, `*`, `/`) operators. A bare identifier is a column of the current row
  (`where size > 1kb`). A variable is always written `$name`. So a column and
  a variable can never have the same spelling, and no rule picks one over the
  other.
- **Blocks:** `each { |it| … }` runs the block once for each row, with the row
  bound to `$it`.

The parser has explicit limits on nesting depth and on input size. A line that
goes past a limit fails with a clear error. A crafted line never crashes the
process.

## Builtins

The coreutils are builtins: Rust functions inside `crates/drsh` that take and
return `Value`s. The list is in [Builtins for the MVP](#builtins-for-the-mvp).

- Each builtin has help text in Rust. `help <cmd>` shows it.
- Builtins use the `sys` host primitives (below) for all I/O.

### The builtins are sealed

The builtins are a fixed reference. Nobody can edit, extend or replace them:
not users, not agents, and not apps.

- They are sealed by construction. They are compiled into the binary and
  change only with a Dream release.
- No app may take a builtin's name. An app at `/apps/ls/` does not load, and
  `apps` and `help` show why, with a suggestion for a new name.
- To get different behavior, write a new app under a new name, as `exa`
  replaces `ls`. Pipelines compose the two: `ls | exa`.

## Session variables

`let` stores a session variable in Rust, as a `Value`. Variables persist
between lines for the session. Nothing about a shell line touches the JS
engine.

## Apps

An app is TypeScript in `/apps/<name>/main.ts`:

```ts
export default command({
  name: "wordcount",
  description: "Count the words in each line",
  params: { top: { type: "int", default: 10 } },
  run(args, input) {
    // a pure transform: args and input in, a value out
  },
});
```

- An app is a command in a pipeline, like a builtin:
  `ls | where size > 1kb | wordcount`.
- drsh runs an app only when a pipeline calls it. It runs on QuickJS through
  the `Engine` trait, in a fresh sandboxed context for each call. oxc strips
  the types first.
- Each call has time and memory limits, a recorded clock, and no ambient I/O.
  It runs on a dedicated thread with a large stack.
- The app gets copies of its args and of the pipeline input as `Value`s, and
  returns a `Value`. It cannot change anything outside that value.
- Apps are pure transforms. An app cannot call builtins in the MVP (that comes
  later). Pipelines compose them instead: `ls | exa`.
- Stateful apps, `app({ init, update, view })` (F6), are also TypeScript.

## Host primitives

drsh does no host I/O. The `dream` crate implements the `Host` trait, which
gives the `sys` primitives. The builtins use them in Rust. Apps get no host
access in the MVP. A later design offers them to apps through the sandbox.

| Primitive | Does |
|---|---|
| `sys.fs.list/read/write/remove/move/stat` | Dream's own filesystem (never the host's) |
| `sys.proc.list/kill` | Dream processes |
| `sys.clock.now()` | Recorded time (replay-safe) |
| `sys.history()` | Session history |
| `sys.term.size()` | Terminal columns and rows, for rendering |

Every primitive is synchronous. The line's changes commit to the journal
together when the line finishes. A line that fails commits nothing.

## Session start and prompt

drsh should feel like a modern terminal configured with Starship: calm, colored
and informative, never noisy. All colors are roles from `docs/repo/design.md`,
and all icons are glyphs from the bundled Symbols Nerd Font.

**Greeting.** A new session prints a short welcome:

```text
<crescent>  DreamOS 0.1.0 (2026-12-04 a1b2c3d)
Last login: Thu Dec 4 20:14 from browser
```

- Line 1 is the crescent glyph in the accent color, then `DreamOS` and the
  version in bold. A dev build adds, in muted text, the build's commit date
  (UTC, `YYYY-MM-DD`) and its short commit hash. A build from a release tag
  (`v<version>`) shows only the version.
- Line 2 is the last login. It comes from the journal, and the client is
  `browser`, `cli` or `agent`. A first boot shows `Welcome. This is a fresh
  computer.` instead.
- `greeting = false` in `/config/shell.toml` turns it off.

**Build info.** One string is used everywhere: the greeting, the `dream up`
banner and `dream --version`. For example, `0.1.0 (2026-12-04 a1b2c3d)` for a
dev build, or `0.1.0` for a release. `crates/dream/build.rs` reads it from git.
`DREAM_BUILD_SHA` and `DREAM_BUILD_DATE` override git when it is not
available, as in the container build. With neither, it falls back to
`0.1.0 (unknown)`.

**Prompt.** It has two lines, in the style of Starship:

```text
<clock-glyph>  20:14  <folder-glyph>  ~/notes  <hourglass-glyph>  took 2.1s
❯ _
```

The greeting and prompt are flush left. Each Nerd Font icon is followed by two
spaces. The segments are plain colored text, with no pills or powerline caps
(direction A in `docs/repo/terminal-look.md`). drsh sets the terminal title to
`dream — <cwd>` with OSC 2.

The info line has these segments, left to right, each with its own color:

- the clock (`HH:MM`), in muted text
- the current folder, with `/home` shown as `~`, shortened to its last 3 parts
  with `…/` in front
- the running apps count, when it is more than 0
- `took <duration>`, when the last line ran longer than 2 s

The input line starts with
`❯`: green after success, red after an error, accent color while a line is
running. The prompt fits the terminal width and drops segments from the right
when it is narrow, and the clock is never dropped. `/config/shell.toml` can turn each segment on or off.

**Cursor.** It is a blinking bar in the accent color. It does not blink when the
OS asks for reduced motion.

## Rendering

The value at the end of a pipeline renders in Nushell's style:

- Tables have rounded borders and a `#` index. Records are key and value
  tables. Lists are indexed.
- Types have colors, and tables fit the terminal width.
- Errors show the name, the source line, and a `╰──` marker under the span.
  The span comes straight from the parser. An error in an app points at the
  line in its `main.ts`.

## Builtins for the MVP

Each one is a Rust builtin that returns structured data.

| Family | Commands |
|---|---|
| Files | `ls`, `cd`, `pwd`, `mkdir`, `touch`, `cp`, `mv`, `rm`, `open` (parses json and toml), `save`, `cat` (raw text), `find` (recursive, with a predicate), `du` |
| Filters | `where`, `select`, `reject`, `get`, `sort-by`, `first`, `last`, `skip`, `length`, `reverse`, `uniq`, `group-by`, `each`, `flatten`, `columns`, `insert`, `update` |
| Text | `echo`, `lines`, `split`, `str` (`str upcase`, `str contains`, ...), `grep` (lines or rows that match), `wrap` |
| Formats | `to json`, `from json`, `to toml`, `from toml`, `to text`, `table` |
| Math | `math sum`, `math avg`, `math min`, `math max` |
| System | `help`, `history`, `clear`, `ps`, `kill`, `which` (where a command comes from), `date now`, `sys` (info), `version`, `describe` (the type of a value) |
| Dream | `apps`, `new tool <name>` (F5) |

After the MVP, and planned in PRD §12: `ports`, `connect`, `logs`, `inspect`,
`edit`, `check`, `test`, `install`, `reload`, `diff`, `snapshot`, `fork`,
`replay`, `rollback`, `export`.
