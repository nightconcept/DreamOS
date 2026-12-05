# drsh: the Dream shell

drsh is Dream's shell. It reads like Nushell and runs TypeScript underneath.
Every command is a TypeScript function. The command syntax is sugar that drsh
rewrites into TypeScript calls.

## One runtime, two ways to write

```text
dream:/home $ ls | where size > 1kb | sort-by modified | first 5        # command syntax (Nushell-style)
dream:/home $ const big = ls().filter(f => f.size > 1024)               # TypeScript
dream:/home $ big | select name size                                    # mix both
```

- **Command syntax:** `cmd arg --flag value | cmd2 ...`. drsh rewrites it into
  TypeScript. The pipeline above becomes
  `first(sortBy(where(ls(), it => it.size > 1024), "modified"), 5)`.
- **Predicates and blocks** (`where`, `each`, `sort-by`, `{ ... }`) are
  TypeScript expressions. A free identifier that is not a known global means a
  column of the current row (`size` becomes `it.size`), as in Nushell. `it` is
  always the current row. If a session variable has the same name as a
  column, the variable wins (accepted trade-off, as in Nushell). Use `it.size`
  to force the column.
- **Unit literals:** `1kb`, `3mb`, `5sec` and `2min` become plain numbers with a
  unit tag.
- **TypeScript lines:** a line that starts with `const`, `let`, `function`,
  `type`, `interface`, `import` or `(` runs as TypeScript as written. Session
  variables persist, but only serializable `Value`s, never closures over host
  objects.
- Commands are ordinary functions, so TypeScript can call them too:
  `ls("/apps").map(a => a.name)`.

## The stdlib (`drsh-stdlib.ts`)

- The stdlib is TypeScript source, and drsh preloads it into every context.
  Users never import it.
- It lives in the repo at `crates/drsh/stdlib/`, one file per command family.
  It is built into the binary.
- Inside Dream it is visible read-only at `/sys/drsh/`, so you can inspect it
  (PRD G1: source first).
- Each command is `export function name(...)`, with a doc comment that is also
  its `help` text.
- Tools in `/apps/<name>/main.ts` load the same way and get the same prelude.

### The stdlib is sealed

The coreutils are a fixed reference. Nobody can edit, extend or replace them:
not users, not agents, and not tools.

- `/sys/drsh/` is read-only. The source ships in the binary and changes only
  with a Dream release.
- The prelude exports are frozen (`Object.freeze`). Code cannot patch or wrap
  them at runtime.
- No tool, function or session variable may take a stdlib name. Writing
  `/apps/ls/` or `const ls = ...` fails with an error that suggests a new name.
- To get different behavior, build a new tool under a new name, as `exa`
  replaces `ls`. A new tool may call stdlib commands.

## Host primitives

TypeScript has no ambient I/O. The `dream` crate passes one small object,
`sys`, into each context. Only stdlib and tools call it.

| Primitive | Does |
|---|---|
| `sys.fs.list/read/write/remove/move/stat` | Dream's own filesystem (never the host's) |
| `sys.proc.list/kill` | Dream processes |
| `sys.clock.now()` | Recorded time (replay-safe) |
| `sys.history()` | Session history |
| `sys.term.size()` | Terminal columns and rows, for rendering |

Every primitive is synchronous. The line's changes commit to the journal
together when the line finishes. A line that throws commits nothing.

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
  For a TypeScript error the span maps back through the rewrite to the line the
  user typed.

## Coreutils for the MVP

Each one is a stdlib function that returns structured data.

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
