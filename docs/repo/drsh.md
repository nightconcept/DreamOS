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
  with `--`. There are no short flags: `rm -r x` fails with
  ``did you mean `--recursive`?`` (quote text that starts with `-`: `"-r"`).
  An unknown command names the closest builtin, counting a swap of two
  letters as one edit (`mkdri`, `sl`).
- **Pipelines:** `cmd1 | cmd2 | cmd3`. Each command gets the value of the
  command before it as its input.
- **Separator `;`:** `mkdir d; touch d/x` runs the first pipeline, then the
  second, as in Nushell. See "Several pipelines on one line" below.
- **Literals:** strings (`"text"` or a bare word), ints, floats (`1.5`, `.5`,
  `1e3`, as in Nushell), bools
  (`true`, `false`), `null`, and unit literals (`1kb`, `3mb`, `5sec`, `2min`).
  A unit literal is a filesize or a duration value.
- **Lists:** `[a, b, c]`.
- **Records:** `{name: "x", n: 1}`.
- **Variables:** `let x = <pipeline>` binds a name. `$x` reads it.
- **Column paths:** `$x.name.0` reads a field, then a list index.
- **Subexpressions:** `( … )` runs a pipeline and gives its value, for
  example `let n = (ls | length)`. It may hold several statements split by
  `;`, as in Nushell; its value is the last one's: `(mkdir g; touch g/x)`.
- **Row conditions:** `where` takes a condition with comparison (`==`, `!=`,
  `<`, `<=`, `>`, `>=`), boolean (`and`, `or`, `not`) and arithmetic (`+`,
  `-`, `*`, `/`) operators. A bare identifier is a column of the current row
  (`where size > 1kb`), except on the right side of a comparison, up to the
  next `and` or `or`, where it is a string, as in Nushell (`where type == dir`,
  and `where name == a + b` compares with `"ab"`). To compare two columns,
  write the right one as `$it.name`. A variable is always written `$name`.
  So a column and a variable can never have the same spelling, and no rule
  picks one over the other.
- **Blocks:** `each { |it| … }` runs the block once for each row, with the row
  bound to `$it`. The parameter is optional: `each { $in * 2 }`. A block
  holds statements split by `;`, as in Nushell: see "Statements in `( )`
  and blocks" below.
- **`$in`:** the input, as in Nushell. In a block, it is the block's input
  (the row for `each`); in any step after `|`, a value or a call, it is
  that step's input (`1 | $in + 1` and `1 | echo $in` give 2 and 1); in `where`, it is the row, like `$it`. At the start
  of a line it is nothing. `in` cannot be bound by `let` or as a block
  parameter.

### Several pipelines on one line

`;` ends a pipeline and starts the next one. It needs no spaces
(`mkdir d;touch d/x`). A bare `;` ends a bare word, so `echo a;b` runs
`echo a` and then `b`.

- **Order and output.** The pipelines run left to right, each after the
  previous one has finished. Each pipeline's output is shown, in order, when
  the line ends (the output of a line waits for its `sleep`, see "Sessions
  and their cost"). A pipeline that gives nothing shows nothing. The line's
  result, as the prompt's color shows it, is the last pipeline's. Nushell's
  rules for showing an earlier result are subtle; drsh always shows it,
  because an agent that types `ls; ls` expects two tables (decision 0006).
- **State flows on.** A later pipeline sees the earlier ones' filesystem
  changes, their `cd` and their `let`s (`let n = 4; $n + 1` gives 5). The
  `let`s and the folder are kept when the line ends.
- **Empty pipelines.** A trailing `;`, a doubled `;;` and a leading `;` are
  allowed and do nothing, as in Nushell: `echo a;; echo b;` shows `a` and
  `b`, and a line of only `;` does nothing. A `|` still needs a command after
  it: `echo a |; echo b` is an error.
- **An error stops the line.** The first pipeline that fails ends the line:
  the later pipelines do not run, and their files stay as they were. Nushell
  keeps what the earlier pipelines already did, because each command ran
  at once. A Dream line is one unit (see below), so a failed line changes
  nothing at all: the earlier pipelines' files, `let`s and `cd` are undone,
  and their output is not shown. Only the error shows, and the prompt turns
  red. `mkdir d; cp missing x; touch y` leaves no `d` and no `y`. A syntax
  error anywhere in the line is found before the first pipeline runs.
- **Where `;` is text.** In quotes (`"a;b"`), in a list (`[a;b]`) and in a
  record (`{k: a;b}`), `;` is part of the word, as it was before this
  separator existed. A `{` is a record when the same rule as for `insert`
  and `update` says so (`{}`, or a key and `:`); any other `{` is a block.
  Inside `( )` and blocks, `;` separates statements (next section).
- **`clear` mid-line.** `clear` empties the screen and drops the output of
  the pipelines before it, each time it runs: `echo a; clear; echo b; clear;
  echo c` shows only `c`.
- **One line, one journal entry, one commit.** The whole line is one input in
  the journal and its filesystem changes make one commit (decision 0001), so a
  crash cannot save half of it.
- **Limits are for the whole line.** The work limit (1,000,000 steps) and the
  output limit (1 MiB) count all the pipelines together, not each one.
- **An app installed on the line runs from the next line.** The whole line
  is parsed before it runs, against the apps that exist then. So
  `mkdir /apps/hi; … | save /apps/hi/main.ts; hi` fails with `unknown
  command`, and its help says to run `hi` on the next line.

### Statements in `( )` and blocks

Inside `( )` and a block `{ … }` (of `each`, `insert`, `update`, `find`,
with or without a parameter), `;` separates statements, as in Nushell:

- **The value is the last statement's.** The values of the statements
  before it are dropped, not shown, as in Nushell (`do { ls; "What?!" }`
  gives only `"What?!"`). `[1] | each { echo a; echo b }` gives `[b]`, and
  `(echo a; echo b)` gives `b`. A body that ends in a `let` gives nothing.
  At the top of a line it is different: each pipeline's output is shown
  (see above).
- **Each statement runs in order**, with the effects of the ones before:
  `(mkdir g; touch g/x)` makes the folder `g` and the file `g/x`.
- **`let` binds for the rest of that body only.** `each { |x| let y = $x
  * 2; $y }` gives each `$y`. After the `)` or `}` the name is gone (or has
  its outer value again), and each run of a block starts afresh, as in
  Nushell. A `let` in a block may shadow a variable or the parameter.
- **Input.** The first statement takes the block's input; the later ones
  start with nothing. `$in` is the block's input in every statement:
  `each { let d = $in * 10; $d + $in }`.
- **Empty statements.** A trailing `;` and `;;` in a body do nothing:
  `each { |x| $x + 1; }` is `each { |x| $x + 1 }`. A body with nothing at
  all (`()`) is still an error.
- `where` takes a row condition, not a block; a `( )` inside the condition
  may hold statements.
- The depth, work and output limits count the statements of every body,
  and the line stays one unit: an error in a block stops the whole line and
  undoes it.

The parser has explicit limits on nesting depth and on input size. A line that
goes past a limit fails with a clear error. A crafted line never crashes the
process.

Details of the grammar as built (F2-02):

- Words are split by spaces, so operators need spaces around them:
  `size > 1kb`, not `size>1kb`. A bare word in an argument, a list or a
  record is a string. Strings take double quotes (with the escapes `\"`,
  `\\`, `\n`, `\t` and `\r`) or single quotes (no escapes).
- List items and record fields are separated by commas, spaces or both:
  `[1, 2]` and `[1 2]` are the same. A trailing comma is allowed, but two
  commas in a row (`[1, , 2]`) are an error. They hold values, not operators: write
  `[(1 + 2)]`.
- Units: filesizes `b`, `kb`, `mb`, `gb`, `tb`, `pb`, `eb` (powers of 1000)
  and `kib` … `eib` (powers of 1024), in any case. Durations `ns`, `us`, `µs`,
  `ms`, `s` (the same as `sec`), `sec`, `min`, `hr`, `day`, `wk`.
- Arithmetic: an int divided by an int is an int when it divides evenly,
  else a float. Mixed ints and floats give a float. `+` joins two strings.
  Filesizes and durations add to their own kind and scale by a number.
  Division by zero and an int overflow are errors.
- `==` and `!=` compare any two values. Two ints compare as ints, exactly. An
  int and a float are equal only if they are the same number (no rounding:
  `9007199254740993 == 9007199254740992.0` is false), and they order the same
  way. The same holds inside lists, records and tables: `[1] == [1.0]`. `<`,
  `<=`, `>`, `>=` compare numbers, strings, filesizes, durations or
  datetimes of one kind. Comparisons do not chain: `a < b < c` is an error.
  `not` binds looser than comparisons: `not a == b` is `not (a == b)`.
- In `where`, `$it` is also the current row, for lists of plain values:
  `[1, 2, 3] | where $it > 1`. A subexpression inside a condition is a normal
  pipeline, so it reads the row through `$it`: `where not ($it.age > 30)`.
- Where a command takes a block or a value (`insert`, `update`), a `{`
  followed by `|` or by anything that does not read as a record (`{}`,
  `{a: 1}`) is a block: `update a { $in + 1 }` is a block, and
  `update a {b: 2}` is a record.
- `each { |x| … }` gives a list of the block's values (a table if they are
  records with the same columns). A block that gives `null` adds nothing,
  unless `--keep-empty` is set. The row is the block's parameter and also
  its pipeline input.
- A column path reads a record field (`.name`), a list item or a table row
  (`.0`), or a column of a table or of a list of records (`.name`).
- `echo` with no argument gives nothing, with one gives that value, and with
  more gives the list of their values, as in Nushell: `echo a b` is
  `[a, b]`. Quote text with spaces: `echo "hello dream"`.
- `sleep <duration>` gives nothing. drsh waits after the line has run, then
  prints its output. Ctrl-C stops the wait, and the line changes nothing.
- **Keys typed while a line runs** (type-ahead) are kept and run when it
  ends, the same during a `sleep` wait as during an app call, as a
  terminal buffers them. A Ctrl-C that stops the line drops the keys typed
  before it, as a terminal drops its type-ahead on Ctrl-C. A Ctrl-C in the
  same message as the Enter (a paste such as `spin⏎^C`) came while the line
  ran: it stops the line's app calls the same way.
  Its file changes commit when the wait ends (see
  [Concurrency](#concurrency)).
- A value at the end of a line renders as described in
  [Rendering](#rendering). `to text` gives the compact text of each item
  of a list, one to a line, like `[1, 2]`.
- `each` on a list or a table runs the block for each row. On any other
  value (a record, a string) it runs the block once and gives its value,
  as in Nushell. On nothing it gives nothing.

### Limits

Each line has these limits. A line past one fails with a short error, such
as `Error: drsh::parser::nested_too_deep` and
`× the line is nested too deep (the limit is 128 levels)`. It changes no
variable, and the session keeps working.

| Limit | Value | Counts |
|---|---|---|
| Input size | 64 KiB (65,536 bytes) | The bytes of the line, before it is parsed |
| Nesting depth | 128 levels | The height of the syntax tree: each `( … )`, `[ … ]`, `{ … }`, block, `not` and binary operator is a level, however it is written (so `1 + 1 + …` over 128 operators is too deep, brackets or not) |
| Work | 1,000,000 steps | Each expression, each row of `where` and `each`, and each part of a value that is copied or made (one per item, field or cell, and one per 16 bytes of text, keys and column names included) |
| Value depth | 128 levels | How deep any value nests. It is checked after each step of a pipeline |
| Output | 1 MiB | The text one line prints |
| Wait | 1 day | The total `sleep` of one line |
| App time | 10 s | The total run time of the line's app calls since the line started, or since an app's last `term.read` that got keys, by the host's monotonic clock, so a jump of the wall clock does not use it up; time waiting for keys is not counted (see [Apps as built](#apps-as-built-f2-06)) |

The parser recurses only for brackets and blocks, and the evaluator recurses
only along the syntax tree, so the two depth limits bound both. Every walk
over a value that can be deep (the work charge, the depth check) uses a stack,
not recursion. Every integer operation is checked: an overflow is the error
`the result is too big`, never a panic. If a bug still panics, the shell
(`shell.wasm`) traps: the supervisor puts the shell back as it was before
the update, the line fails with a short error (`drsh::shell::internal`), and
the session keeps its variables. A shell update that runs out of fuel fails
the same way (`drsh::shell::out_of_fuel`), as does a line whose syscall
stopped the DreamKernel (`dream::kernel::trap`,
`dream::kernel::out_of_fuel`; see "WASM modules" in architecture.md).

The work limit bounds the time and memory of the shell's own work in a
line: data is charged before it is copied, by its size, so the builtins
cannot run for long or allocate much: `each` over a huge list fails at the
limit instead. It also slows a variable that grows line after line to at
most 16 MB of text or 1,000,000 parts a line. The output limit bounds what
rendering can make. An app call is not charged by its time in steps, so
the app time limit bounds it instead: the app calls of one line may run 10
s together (`drsh::app::time_limit`), and Ctrl-C stops a running app call
at once (`drsh::app::interrupted`). So a line ends within about 10.5 s
(the last call may run 0.5 s past its limit, see below), plus its shell
work.

## Builtins

drsh and its builtins are sealed, source-available primitives (decision
0009). Nothing inside Dream can edit or replace them, and their source can be
read there, read-only. To build something different, write an app that uses
the DreamKernel's syscalls, under a new name.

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

The table of names, families, usage lines, flags and examples is
`crates/drsh/src/builtins.rs`. `help` gives it as a table (`name`,
`family`, `description`), and `help <cmd>` gives one builtin's help text.
A command can have subcommands, like `date now`. In a builtin's arguments a
bare operator word is a string, so `cd /` and `find *` work.

### Files (F2-04)

The Files builtins work on Dream's own filesystem, through `sys.fs`. It is
never the host's filesystem, and there is no mapping to host paths at all.

| Command | Gives |
|---|---|
| `ls [path]` | A table: `name`, `type` (`file` or `dir`), `size`, `modified`. Names are below the path as typed (`ls notes` gives `notes/a.txt`) |
| `cd [path]` | Nothing. With no path, `~`. The prompt and the title follow |
| `pwd` | The current folder, a string |
| `mkdir <path>...` | Nothing. Missing parent folders are made too |
| `touch <path>...` | Nothing. An empty file, or a file or folder marked as changed now (only its `modified` time changes) |
| `cp [--recursive] <from> <to>`, `mv <from> <to>` | Nothing. If `<to>` is a folder, the entry goes into it. A file replaces a file. The same path for both (`mv a.txt .`) is an error, as is a folder into itself |
| `rm [--recursive] <path>...` | Nothing. A folder needs `--recursive`. `/` and the top folders stay |
| `open <path>` | `.json` and `.toml` as values (a JSON object or a TOML table is a record), other files as a string |
| `<value> \| save [--force] <path>` | Nothing. A string as it is; another value as JSON (`.json`) or TOML (`.toml`, a record only); else an error. An existing file needs `--force` |
| `cat <path>...` | The raw text of the files, joined |
| `find [pattern \| { \|it\| condition }]` | A table like `ls` of every entry below the current folder, in tree order, whose name matches the pattern (`*`, `?`) or for which the block gives `true` |
| `du [path]...` | A table: `path` and `size` (the bytes of all files below). With no path, each entry of the current folder |

- **Paths.** Absolute (`/home/notes`) or relative to the current folder.
  `.` is the folder, `..` its parent (the parent of `/` is `/`), and `~` is
  `/home`. A path with `\`, a control character, a drive (`C:`) or a URL
  scheme (`file://`) fails with `drsh::shell::bad_path`.
- **Text only.** A file holds UTF-8 text.
- **A line's changes are one unit.** A line that fails changes no file. See
  [Concurrency](#concurrency) for lines that wait.
- **Saved.** The filesystem is shared by all sessions of the computer, and
  each line's changes commit to the computer's SQLite store
  (`computers/default/dream.db`) before the line's output is sent. A
  restart, or a kill, finds every committed file. See
  [Layout](#layout-f3-01) for what a computer boots with, and
  "Runtime locations" in [architecture.md](architecture.md) for the store.
- **Errors** name the path as typed: `drsh::shell::not_found`,
  `not_a_folder`, `is_a_folder`, `already_exists`, `protected`, `read_only`,
  `filesystem_limit`, `cannot_parse` and `cannot_save`. A waiting line that
  cannot commit fails with `files_changed`.

Limits (each fails with a clear error and changes nothing):

| Limit | Value |
|---|---|
| One file | 1 MiB (1,048,576 bytes) |
| All files | 16 MiB of text and names |
| Entries | 10,000 files and folders |
| Depth | 64 folders |
| A name | 255 bytes |
| A path | 4,096 bytes |

The depth and path limits hold for the absolute path, so also below a deep
current folder, and for every path below a folder that `mv` or `cp` puts
somewhere. Every change checks every limit, also when a waiting line
commits.

What a builtin reads, copies or lists counts as the line's work (one step
per 16 bytes, and one per entry), so `cat`, `open`, `cp` and `find` stay
inside the per-line work limit. `du` reads only sizes, so it is charged per
entry. `touch` and `mv` copy nothing.

#### Layout (F3-01)

Dream's layout is its own, not POSIX. `help paths` explains it in five
lines.

| Path | Holds |
|---|---|
| `/home` | Your files. The shell starts here |
| `/apps` | Userland TypeScript apps, one folder each (`/apps/<name>/main.ts`), on the command path |
| `/sys` | Live views that are read-only: `procs`, `history`, `info`, `apps.d.ts`. Made on demand, never stored |
| `/config` | The shell and system config: `/config/shell.toml` |
| `/tmp` | Scratch space, empty at each boot |

- **Boot.** `crates/dream-kernel/src/boot.rs` runs on the filesystem as the store
  gives it (empty for a new computer, else as saved). It makes
  each missing top folder and a commented `/config/shell.toml` if there is
  none, empties `/tmp`, and commits that as one unit before dream says it
  is ready. It keeps everything else.
- **Top folders stay.** `/home`, `/apps`, `/config` and `/tmp` cannot be
  removed or moved (`protected`). What is in them can.
- **`/sys` views.** `/sys/procs` is the table of `ps`, `/sys/history` the
  table of `history` (the session's history, this line last), and `/sys/info`
  the record of `sys`. drsh makes each one from live state when a builtin
  reads it (`sysfs.rs`). `cat` gives it as JSON text, `open` gives the
  value, and `ls`, `cd`, `find` and `du` see the folder like any other. A
  copy out of `/sys` (`cp /sys/info ~/info.json`) stores a snapshot.
  `/sys/apps.d.ts` is text, not a value: the TypeScript types of the
  `dream` module for tools (`command`, `Value`, the param types, `Filesize`,
  `Duration`, `Datetime` and `Float`), made from the param types and limits
  that drsh checks (`tool.rs`). Agents read it with `dream_read`; copy it
  next to a `main.ts` to check the tool in an editor.
- **`/sys` is read-only.** Every change at or below it (`save`, `touch`,
  `mkdir`, `rm`, `mv` into or out of it, `cp` into it) fails, and the line
  changes nothing:

  ```text
  Error: drsh::shell::read_only
    × `/sys/info` is in /sys, which is read-only: its files are live views of the system
  ```

  The store has nothing at `/sys` and refuses every change there too, so a
  view is never stored and takes no part in the concurrency rule below.
- **`/config/shell.toml`** is a file of Dream's own filesystem, not of the
  host. A new session reads it. An edit is saved like any other file.

#### Concurrency

All sessions share one filesystem. Each line's changes are one unit, and
the units commit in one global order (PRD §5), numbered by a commit
sequence. Nothing is ever written back from a stale copy.

- **A line that does not wait** runs and commits while its session holds
  the filesystem. No other line runs in between.
- **A line that waits** (`sleep`) ran against the filesystem as it was at
  one commit, but it commits only when its wait ends. Until then its
  changes are set aside, and other sessions do not see them. When the wait
  ends, Dream checks every path that the line read or changed. If another
  session committed a change to one of them since (to the path, to a folder
  above it, or, for a folder the line listed, copied or changed, to an
  entry below it), the line saves nothing and fails:

  ```text
  Error: drsh::shell::files_changed
    × files changed by another session while this line waited; nothing was saved — run it again
  ```

  Otherwise its changes are made again, with every limit check, and commit
  as one unit. If a limit fails now (another session filled the
  filesystem meanwhile), the line saves nothing and fails with
  `filesystem_limit`.
- **A waiting line that is stopped** saves nothing: Ctrl-C, `kill` of its
  session, or a closed tab.
- A line that only marks a folder as changed (`touch`) does not conflict
  with a change to a file in it.
- **A line that uses very many paths** (more than 256 distinct paths, a
  path counting once however often the line reads and changes it) is
  checked as if it used the whole filesystem: it fails if any other session
  committed anything while it waited, and only then. With no other commit
  it saves as usual, however many paths it used.
- **A line that changes very many paths** (more than 256, a path counting
  once however often the line changes it) is logged by the folders that
  hold its changes, deepest first, until at most 128 marks are left: 300
  files saved in `/home/q` log `/home/q`. A waiting line that used
  `/home/q` or a path in it then fails; one that used only other paths
  commits. The store rewrites only those folders' rows.
- **A long wait on a busy computer.** Dream keeps the last 4,096 changed
  paths. If more were logged while a line waited, the line fails, even when
  none of them touched its paths.
- A session folder that another session removes during a wait stays the
  session folder, as in a POSIX shell: `ls` then says it does not exist.

The store keeps this rule with SQLite (F3-02). Each update of a session
(the lines that one message of keys runs, or the end of a wait) commits
in one `BEGIN IMMEDIATE` transaction. SQLite has one writer, so commits
keep one order. Each committed line adds a row to the journal (`commits`)
with the next sequence number, and the paths it changed (`commit_paths`),
each marked as a change of the path and all below it or a change of its
time only (a `touch` must not conflict with a write below it). A waiting
line keeps the sequence it ran at and the paths it used. At the end of the
wait, the `BEGIN IMMEDIATE` transaction reads the paths of the journal rows
after that sequence. If none of them hits a path the line used, the line
makes its changes again and adds its own row in that transaction. Else
the line changes nothing. The transaction stays open to its commit, so no
other session commits in between.

### Filters, Text, Formats and Math (F2-05)

These builtins follow Nushell (decision 0006). `help <cmd>` gives the
usage of each. A command that reads rows takes a list or a table; a table's
rows are records.

| Command | Gives |
|---|---|
| `select <column>...`, `reject <column>...` | The record or table with only (or without) those columns. `select` gives them in the order named. A column no row has is an error; with `select`, a row that lacks a column other rows have gets nothing in it |
| `get <path>` | The value at a cell path: `get items`, `get 0`, `get items.0.name`. A name of a table gives that column as a list. A quoted path is one name, dots and all, as in Nushell: `get "a.b"` |
| `sort-by [--reverse] [column]...` | The rows sorted by those columns (with none, by the values). Stable. Values of different kinds sort by kind: bools, numbers, filesizes, durations, datetimes, strings, then the rest |
| `first [n]`, `last [n]` | With no count, the row itself (an empty input is an error); with a count, a list of at most `n` rows |
| `skip [n]` | The rows after the first `n` (1 with no count) |
| `length` | The number of rows (nothing has 0) |
| `reverse`, `uniq` | The rows in reverse order; each row once, in first-seen order |
| `group-by [column]` | A record: for each value of the column (by its text, in first-seen order), the table of its rows. With no column, by the values |
| `flatten` | One level: lists and tables in a list are spliced in. In a record or a row, a record field's fields are lifted (`a_b` if the name is taken), and a list field gives one row per item (every pair, for two list fields) |
| `columns` | The column names of a record or a table (for a list of records, every name, in first-seen order) |
| `insert <column> <value \| block>`, `update <column> <value \| block>` | The record or table with the column added (an error if it exists) or changed (an error if it does not). The block gets the row as its parameter; its input (`$in`) is the row for `insert`, and the old value for `update`: `update n { $in + 1 }` |
| `lines` | The lines of the text. A last line break does not start an empty line |
| `split row <sep>`, `split chars`, `split words` | A list of the parts. Words are runs of letters, digits and `'` |
| `str upcase`, `str downcase`, `str trim` | The changed text |
| `str contains [--ignore-case] <s>`, `str starts-with <s>`, `str ends-with <s>` | A bool |
| `str replace [--all] <find> <replace>` | The text with the first match (each, with `--all`) replaced. The text to find is plain, not a pattern |
| `str length` | The length in bytes, as in Nushell (`"é"` is 2) |
| `grep [--ignore-case] <text>` | The lines of a string, or the rows of a list or a table, that contain the text (a row of a table if any cell does). Plain text, as `grep -F` |
| `wrap <column>` | A record `{column: value}`, or for a list, a table with that one column |
| `to json [--raw]` | JSON text: pretty with two spaces (as Nushell), or one compact line with `--raw` |
| `from json`, `from toml` | The value of the text (`open` reads the same way) |
| `to toml` | TOML text of a record |
| `to text` | A string as it is; a list or table, one line per item; a record, one `key: value` line per field |
| `table` | The text that the value draws as at the end of a line; `--interactive` gives a `surface/1` table that opens, sortable, in the pane beside the terminal ([surfaces.md](surfaces.md)) |
| `math sum`, `math avg` | The sum or the average of numbers, filesizes or durations. The sum of an empty list is 0 |
| `math min`, `math max` | The smallest or largest of numbers, filesizes, durations, strings or datetimes of one kind |

`str` and `split` commands take a string, or a list of strings (each one).

**Formats.** JSON and TOML keep nothing, bools, ints, floats, strings,
lists and records (a table is a list of records) exactly, so
`($v | to json | from json) == $v`. As in Nushell, three kinds are lossy:
a filesize is written as its bytes and a duration as its nanoseconds (both
read back as ints), and a datetime as its RFC 3339 text (read back as a
string). A float that is Infinity or NaN has no JSON or TOML form, and TOML
has no form for nothing; each is an error (`drsh::shell::cannot_save`).
A JSON integer past the int range reads as a float.

**Math.** Every int, filesize and duration sum is checked: an overflow is
`drsh::shell::overflow`. A float sum that would be Infinity is the same
error, and a float input that is already Infinity or NaN is
`drsh::shell::bad_argument`, so no math result is ever Infinity or NaN.
The average divides like `/`: ints that divide evenly give an int.

**Limits.** Each of these builtins charges the line's work for what it
copies or makes, before it makes it: one step per row and per 16 bytes of
text. So a `split chars` of a huge string, a `flatten` that would make
millions of rows, or a `str replace --all` that would grow the text past
the limit fails with `too_much_work`, and nothing is made. `flatten` lifts
one level and nothing recurses into a value. The text that `to json`,
`to toml` and `to text` make is bounded too, before it is made: TOML
repeats a nested table's whole path in its header, so the bound counts
that.

### System (F2-04)

| Command | Gives |
|---|---|
| `help [--source] [command]` | The table of builtins by family, then the topics (family `topic`), or one builtin's or app's help text. `help --source <cmd>` shows its source, read-only: a builtin's Rust code from `/sys/src/drsh` (decision 0009), or an app's `main.ts`. `help paths` explains the [layout](#layout-f3-01), and `help agents` how an agent talks into Dream (F4-02), builds a tool (F5-02) and builds an app with a view, the counter of the PRD's first demo (F6-03) |
| `history` | A table with one `command` column: the session's history (see [History](#history)), this line last |
| `clear` | Nothing. It clears the screen and the scrollback, and drops the output of the pipelines before it on the same line |
| `ps` | A table of Dream's processes: `id`, `kind`, `started`, `idle`. The open sessions (kind `browser` or `agent`), then the running apps with a state (kind `app`); while an app runs, a `name` column comes after `kind` |
| `kill <id>` | Nothing. It ends that session, which shows `Session ended: killed by session <id>.` A line that waits in that session saves nothing, as with Ctrl-C. Your own session is an error. `kill <app>`, or the id of a running app, stops the app; its state stays |
| `which <command>...` | A table: `command`, `path` and `type` (`builtin`, `keyword` or `app`), as in Nushell; `path` is the app's `main.ts`, empty for a builtin or a keyword. A subcommand may be two words: `which ls date now` names `ls` and `date now`. The word operators `and`, `or` and `not` are no commands: `which` does not find them |
| `date now` | The datetime now, from `sys.clock.now()` |
| `sys` | A record: `version`, `build`, `uptime`, `sessions`, `cols`, `rows` |
| `version` | The build info string, as the greeting shows it |
| `describe` | The type name of its input, like `table` |
| `kernel status` | A record from the supervisor (not a syscall, F9-04): `kernel` and `shell` (each with `sha256`, `source`: `built-in`, `stored` or `staged`, `abi`, `activated`, `watched_until`, `known_good`) and `log`, the newest audited staging and rollback attempts (each with `at`, `by`, `op`, `part`, `sha256`, `outcome` and `times`, how many alike refused attempts it counts) |
| `kernel rollback [--shell]` | What happens, in one line: the supervisor goes back to the last known good kernel (or shell) at the end of the line. Any terminal session may run it, with no credential; refused in an agent's session (the port's `kernel.rollback` needs the administrator capability) |

## Session variables

`let` stores a session variable in Rust, as a `Value`. Variables persist
between lines for the session. Nothing about a shell line touches the JS
engine. A line that fails, or that Ctrl-C stops, changes no variable. Each
session has its own variables.

All the variables of a session together may take at most 16 MiB,
measured as the work limit charges a copy of them (one step per 16 bytes
of text, and one per item, field or cell: 1,048,576 steps). A `let` past
it fails and binds nothing; the other variables stay. A new value for an
old name counts once, so `let big = null` makes room:

```text
Error: drsh::shell::variables_full
  × the session variables would take more than 16 MiB together (the limit); give one you no longer need a small value, like `let big = null`
```

Variables are not saved: a session that goes on after a reconnect or a
restart has its current folder back and the shared history, but no variables, as
a new Nushell has none (decision 0006). Save a value to a file to keep it
(`$big | save big.json`).

`Value` (`crates/drsh/src/value.rs`) is nothing, bool, int, float, string,
filesize, duration, datetime, list, record or table. A list of records with
the same columns is always a table. Each value has one stable, tagged JSON
form (`Value::to_json` and `Value::from_json`) for the app boundary in F2-06.
The table of forms is at the top of `value.rs`.

## History

History is shared by all sessions, as Nushell's is by default (decision
0006). A session starts with the history of every session so far (a new
tab, and a tab that reconnects, after a restart too), then adds its own
lines; Up and Down walk it, and `history` gives it. Lines that another
open session runs meanwhile show up in the next session that starts. A
tab that reconnects with its key also gets its own current folder back.

The history keeps the newest 10,000 lines that fit in 1 MiB of text
(`MAX_HISTORY`, `MAX_HISTORY_BYTES` in `crates/drsh/src/editor.rs`), in
each session and in the store. Older lines are dropped (see "Retention" in
[architecture.md](architecture.md)).

## Sessions and their cost

Dream allows at most 64 sessions open at once (`MAX_SESSIONS` in
`crates/dream/src/session.rs`). One more socket gets this line, and is
closed with code 1013 ("try again later"):

```text
Session refused: Dream already has 64 sessions open, the most it allows. Close a tab, or end a session with `kill <id>` (see `ps`), then reload this page.
```

The page then shows "Dream is full. Reload the page to try again." and does
not reconnect on its own.

What one session can hold, at most:

| Part | Cost |
|---|---|
| Its socket and task | A few KiB while it is idle |
| A running update | One thread of tokio's blocking pool (2 MiB stack), only while an update runs |
| A running app call | One thread with a 256 MiB stack, reserved address space only: pages are used as the compiler needs them. QuickJS itself has a 384 KiB stack limit (170 KiB in the browser build's `engine.wasm`) and a 64 MiB heap limit. One call at a time |
| Its variables | 16 MiB (see [Session variables](#session-variables)) |
| One line's work | 1,000,000 steps (about 16 MB of values made during the line), freed when it ends |
| Its history | The retained history (see [History](#history)) |

So 64 sessions reserve at most 64 × 256 MiB of address space for app
stacks (plus 4 calls left running past their time limit, process-wide;
see [Apps as built](#apps-as-built-f2-06)), and use at most about 64 ×
(64 + 16 + 16) MiB of memory with every session at every limit at once.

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
- drsh runs an app only when a pipeline calls it (and when `help <app>`
  reads its definition). It runs on QuickJS through the `Engine` trait, in
  a fresh sandboxed context for each call. oxc strips the types first.
- Each call has time and memory limits, a recorded clock, and no ambient I/O.
  It runs on a dedicated thread with a large stack.
- The app gets copies of its args and of the pipeline input as `Value`s, and
  returns a `Value`. With no `caps`, it cannot change anything outside that
  value: a pure transform.
- An app that declares `abi: "1.1"` and `caps` reaches the system through
  `sys`, the DreamKernel's syscalls (F9-03): files, processes, the terminal
  (an interactive app), other apps and the clock, each call checked
  against its capabilities, limited and audited in `/sys/audit`. See
  [syscalls.md](syscalls.md). It cannot call builtins; pipelines compose
  them instead: `ls | exa`.
- Apps with a state, `app({ init, update, view })` (F6-01), are also
  TypeScript: see [Apps with a state](#apps-with-a-state-f6-01).

### Apps as built (F2-06, F5-01)

**Where.** An app (a tool) is a folder of Dream's own `/apps` with a
`main.ts` (`/apps/<name>/main.ts`), so `/apps` is on the command path. Its
source lives in Dream's filesystem and journal, never on the host disk:
write it with `save`, `dream_write` or `fs.write`. Each call reads
`main.ts` as it is then, so an edit takes effect on the next call, with no
restart. Before F5-01 apps lived in the host folder
`DREAM_HOME/computers/default/apps/`; the boot moves them into `/apps` once
and renames that folder (see "`DREAM_HOME`" in
[architecture.md](architecture.md)). A line finds the apps of `/apps` as last committed
(or, once it has used the filesystem, as it sees it, its own changes too),
so a line that uses no file never waits for another session's line, even
one that holds the filesystem through a long app call. The folder's name is
the command's name: a letter, then letters, digits, `-` and `_`. The
`name` in `command({ … })` must be the same, or the app does not load.
`which <app>` gives `app` and the path of its `main.ts` (`which ls`
gives `builtin`), and `help <app>` gives its description, usage, params
and source path. `apps` lists the tools as a table (`name`, `description`,
`modified`); a tool that does not load has why in its `description`
(``does not load: …``), as does a tool that took a builtin's name (see
below).

**Building a tool (F5-02).** `new tool <name>` makes `/apps/<name>/main.ts`
from a commented template (`tool.ts`) that runs as it is: `<name>` gives
`hello, world`, `<name> Ada --loud` gives `HELLO, ADA`, and with input it
gives a record of the greeting and the number of items. It fails if
`main.ts` is there already, or if the name is not a tool's name (a taken
name, or not a letter, then letters, digits, `-` and `_`). The types are
in `/sys/apps.d.ts`. An agent builds a tool through MCP (`help agents`):
discover with `apps` and `help`, write with `dream_write`, run with
`dream_run`, then fix and repeat. From F5-02 on, new userland tools are
built this way, not in Rust (rule 14 in [agent-rules.md](agent-rules.md)).

**main.ts.** One file, at most 64 KiB, with no `import`. It ends with
`export default command({ name, description, params, run })`. Other
`export`s are allowed and mean nothing. TypeScript types are stripped,
not checked. A name of the app's own may not be `command`.

**Params.** `params` maps each name to `{ type, default?, description? }`.
A type is `any`, `string`, `int`, `float`, `number` (an int or a float),
`bool`, `filesize`, `duration`, `datetime`, `list`, `record` or `table`.
A call gives a param by position (in the order of `params`) or as a flag,
`--top 5` or `--top=5` (as in Nushell). The text after `=` is read as any
argument, so `--top=$x`, `--name="a b"` and `--top=($x + 1)` work as with a
space. A `bool` param is a switch: `--verbose` alone is true,
`--verbose=true` or `--verbose=false` (or `--verbose=$v`) sets it, and its
default is false. Any other param with no `default` must be given. An int
is a float where a float is wanted, as in Nushell. `run(args, input)` gets
`args` as an object with one field per param.

**Values.** drsh builds the app's input in JS as a fresh copy:

| drsh | JS |
|---|---|
| nothing | `null` |
| bool, string | boolean, string |
| int | number, or a `BigInt` past 2^53 |
| float | number; a whole float (`2.0`) is a `Float`, so it comes back a float |
| filesize, duration | `Filesize` (`.bytes`), `Duration` (`.ns`); both compare and add like numbers |
| datetime | `Datetime`, a `Date` with `.offsetMin` |
| list, table | array (a table row is a plain object) |
| record | plain object, keys in order |

The value `run` returns comes back the same way: `undefined` and `null`
are nothing, a whole number up to 2^53 (a safe integer) is an int, any
other number is a float (so `2 ** 53` comes back a float; return a
`BigInt` for an exact int past it), and
a `Date` is a datetime. A function, a symbol, a `Map`, a class instance, a
cycle, a value nested past 128 levels or an integer past 64 bits is
`drsh::app::bad_value`. A float that is Infinity or NaN (from float
arithmetic) has no JSON form, so the app boundary gives it one:
`{"float": "Infinity"}`, `"-Infinity"` and `"NaN"` (see `value.rs`). It
crosses both ways and keeps its value, so `($inf | same) == $inf`. Outside
the boundary it still has no JSON form (`to json` fails).

**Limits.** Each one fails the line with one error, and the session goes on:

| Limit | Value | Error |
|---|---|---|
| Time | 2 s per call: the load of `main.ts` and the run together, so top-level code that runs in both sandboxes counts twice (QuickJS's interrupt handler). An interactive app gets its time again in full at each turn, a `term.read` that got typed keys ([syscalls.md](syscalls.md), "Limits"); waiting for keys is not counted | `drsh::app::time_limit` |
| Line time | 10 s for all the app calls of one line together, counted again from each turn; a call gets what is left. After an interactive app, the next app of the line gets what is left since the last key was read | `drsh::app::time_limit` |
| Stuck calls | 4 per Dream process, checked when a call starts (see below) | `drsh::app::busy` |
| Memory | 64 MiB per call (QuickJS's allocator) | `drsh::app::memory_limit` |
| Input | 4 MiB of JSON form, the args and the input together | `drsh::app::input_too_big` |
| Value | 4 MiB of JSON form, what `run` returns | `drsh::app::bad_value` |
| Source | 64 KiB of `main.ts` | `drsh::app::syntax` |
| Source nesting | 256 levels in `main.ts`, counted on its text before it compiles, the same in both builds: one for each open bracket (`(`, `[`, `{`, `${`), and one for each prefix or right-associative operator (`!`, `typeof`, `new`, `=`, `=>`, `**`, `?`, `:`, `<` …) or one-statement keyword (`if`, `for`, `while`, `do`, `with`) until its expression ends, also across line breaks. The count may be higher than the parser's depth, never lower: where a `/` may start a regular expression, it counts both readings, and a file with more than 16 such places does not compile (`nesting.rs` in drsh-quickjs) | `drsh::app::syntax` |
| Stack | 256 MiB per call thread; QuickJS throws a `RangeError` the app can catch past 384 KiB (170 KiB in the browser build's `engine.wasm`, where each C frame also counts 48 bytes): about 500 to 560 plain JS calls, 136 to 152 levels of recursion through array callbacks (enough to walk any value drsh holds), and 1,000 to 4,000 levels of `JSON.parse`, `JSON.stringify` or `flat` ("Browser build" in [architecture.md](architecture.md) has the depths of both builds) | `drsh::app::failed` |

**The sandbox.** QuickJS's standard globals, and `sys` and `SysError`
([syscalls.md](syscalls.md)): one host function, which the glue holds and
the app cannot reach, makes the app's syscalls through the kernel. No
modules, no `performance`, and no `eval` or Function
constructors (PRD §5 safety profile): `eval`, `new Function(…)` and the
generator, async and async generator function constructors throw an
`EvalError` (``an app may not use `eval` ``), so an app cannot compile code
at run time. `Date` and `Date.now()` give the
recorded time of the call, on every path (`Date.prototype.constructor`,
`Reflect.construct`, subclasses). `Math.random` is seeded from it. The
glue that reads the definition and the value takes the built-ins it uses
before the app's code runs, so an app that patches `Object.is`,
`JSON.stringify` or a prototype changes only its own code. Local time
is the recorded UTC offset of the call (the offset of `date now`), never
the host's time zone: the local-time `Date` methods (`getHours`,
`setDate`, `toString`, `getTimezoneOffset`, …), `new Date(year, month, …)`
and parsing a time with no zone (`"2024-07-15T12:00"`) all use that one
fixed offset, with no daylight saving rules, so a replayed call sees the
same local time. A time with a zone, and a date-only ISO form (UTC by the
spec), parse as they are. A panic in the engine fails the call with
`drsh::app::failed` (debug builds test it with
`DREAM_FAULT=app-panic:<text>`, which panics while loading a `main.ts`
that holds `<text>`).
TypeScript that oxc accepts but QuickJS cannot parse (decorators,
`accessor` fields) is `drsh::app::syntax`, at its line in `main.ts`. Every object the glue gives
to QuickJS and reads later (the `Date` proxy's handler, property
descriptors) has no prototype and is frozen, so a field that an app puts
on `Object.prototype` (`getPrototypeOf`, `get`, `value`) cannot become a
proxy trap or a descriptor field.

**Long built-ins and Ctrl-C.** QuickJS checks the time limit only between
bytecodes, so one long native built-in, such as
`"a".repeat(8e6).indexOf("a".repeat(2e5) + "b")`, runs past it. drsh waits
for a call at most its time limit and 0.5 s; then the call fails with
`drsh::app::time_limit`, the line ends and lets go of the filesystem, and
the call's thread is left to end on its own (it holds nothing shared). At
most 4 such threads may run in one Dream process: while 4 do, every app
call fails at once with `drsh::app::busy`, until one ends. The count is
checked when a call starts, and any call that runs can get stuck, so calls
that run at once in several sessions can leave more than 4 (at most one
more per session running a call then). A stuck thread runs until its
built-in returns, which can be days; only a killable app process can end
it (after the MVP). Ctrl-C while an
app call runs stops it the same way, with `drsh::app::interrupted`, and the
line changes nothing.

**The syscall ABI.** `abi` in `command({ … })` is the syscall ABI the app
needs (`"1.0"` when not given). An app that needs one the kernel cannot
serve does not load: `drsh::app::abi`, which names both versions, and
`apps` shows it as ``does not load: …``. `caps` lists its capabilities,
and `help <app>` shows both. Each call of an app is a process of the
kernel, from its start to its end, so `ps` and `sys.proc.list()` show it
while it runs.

**An app may not take a builtin's name.** A folder `/apps/ls/` does not
load. The session start shows a warning, `apps` gives the reason in the
row's description (``does not load: `ls` is a builtin, …``), and `help ls`
a note:
``the app `ls` in … does not load: `ls` is a builtin, and no app may take
a builtin's name. Rename its folder, such as `my-ls` ``. The shell's
keywords are taken the same way: `let`, `not`, `and`, `or`, `true`,
`false` and `null` (the message says ``is a keyword of the shell``).
`which let` gives the type `keyword`, and `help let` says it is a keyword
and shows the note. The topics of `help` are taken too: `paths` (the
message says ``is a topic of `help` ``), and `help paths` shows the note.
A name is taken in any ASCII letter case (`Ls`, `LS`, `Let`): on the
case-insensitive filesystems of macOS and Windows it is the same folder,
and it reads as the builtin. The message says
``is `ls` in other letter case``.

### Apps with a state (F6-01)

`export default app({ name, description?, abi?, caps?, init(), update(state,
msg), view?(state) })` defines a process (PRD §5; the types `Process`,
`Transition` and `app` are in `/sys/apps.d.ts`):

- `run <app>` starts it. With no saved state, `init()` makes the first
  one. It gives `view(state)` when that is a string, a note that its
  surface is in the pane when it is a `surface/1` tree, or the state with
  no `view`. A running app fails with `drsh::app::running`; a command with
  `not_a_process`.
- `view(state)` gives a `surface/1` tree, checked by drsh and drawn in the
  pane beside the terminal, or a string (one `text` node); it runs again
  after each message, and when a page opens. UI events in the pane come to
  `update` as typed messages. See [surfaces.md](surfaces.md) (F6-02).
- `app send <app> <msg>` runs `update(state, msg)` and gives the new state;
  `app state <app>` gives the state. Agents call them as `app.send {app,
  msg}` and `app.state {app}` on `/rpc`, and the MCP tools
  `dream_app_send` and `dream_app_state`.
- `init` and `update` return a transition, `{ state, effects: [] }`.
  `effects` must be empty or missing, the state a serializable `Value`;
  anything else fails with `drsh::app::bad_transition` or `bad_state`.
- Each handler runs as an app call (F2-06): a fresh QuickJS context, the
  sandbox, the limits, and the `caps` it declares. A throwing or stopped
  `update` shows its error, keeps the old state, and the app runs on.
- Each message reads `main.ts` again: an edit takes effect at the next
  message, with the state kept. A pipeline cannot call such an app
  (`drsh::app::not_a_command`).
- The kernel keeps the app's record in `/apps/<name>/state.json`
  (`running`, `started`, `updated`, the state), through the syscalls
  `app.state`, `app.save` and `app.running` (ABI 1.2). It is journaled
  with the line, so a restart, a kernel swap and a supervisor upgrade find
  the app running with its state.
- `ps` lists a running app (kind `app`, with its `name`); `kill <app>` or
  `kill <id>` stops it, and its state stays: `run` resumes it, without
  `init`.

## Host primitives

drsh does no host I/O. The DreamKernel (`crates/dream-kernel`) implements
the `Host` trait, the versioned syscall ABI, which gives the `sys`
primitives; the `dream` supervisor lends the kernel its host I/O. The builtins use them in Rust. Apps get no host
access in the MVP. A later design offers them to apps through the sandbox.

| Primitive | Does |
|---|---|
| `sys.fs.stat/list/read/write/touch/mkdir/remove/move/copy` | Dream's own filesystem (never the host's) |
| `sys.proc.list/kill` | Dream processes |
| `sys.clock.now()` | Recorded time (replay-safe) |
| `sys.uptime()` | How long the computer has run |
| `sys.history()` | Session history (drsh keeps it in the session; the `dream` crate saves it with each line) |
| `sys.term.size()` | Terminal columns and rows, for rendering |

Every primitive is synchronous. The line's changes commit together when the
line finishes. A line that fails commits nothing. A line that waits commits
at the end of its wait, if nothing it used changed (see
[Concurrency](#concurrency)).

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
  `browser`, `cli` or `agent`. A first boot has no previous login, so it shows
  only line 1.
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

The value at the end of a pipeline renders in Nushell's style
(`crates/drsh/src/render.rs`):

```text
╭───┬─────────┬──────┬─────────┬────────────────╮
│ # │  name   │ year │  size   │      tags      │
├───┼─────────┼──────┼─────────┼────────────────┤
│ 0 │ rust    │ 2015 │ 12.4 MB │ [list 2 items] │
│ 1 │ nushell │ 2019 │   512 B │ [list 1 item]  │
╰───┴─────────┴──────┴─────────┴────────────────╯
```

- Tables have rounded borders (`╭─┬╮│├┼┤╰┴╯`), a header row and a `#` index.
  Headers are centered. Numbers and filesizes align right, the rest left.
- Records are key and value tables with no header. Lists are indexed (`#`
  and the value, no header). A list of records with different columns
  draws as one table of all their columns, in first-seen order, with an
  empty cell where a record has no such column, as in Nushell (the value
  stays a list). An empty list or record is a box that says
  `empty list` or `empty record`.
- A string, a number or any other plain value at the top prints as text,
  with no table and no color. Nothing (`null`) prints nothing, and is an
  empty cell in a table.
- **Text from apps and files cannot drive the terminal.** A string printed
  at the top keeps its tabs, its line breaks and its colors (SGR,
  `ESC [ … m`, as `table` draws them), and text with colors ends with a
  reset (`ESC [ 0 m`), so hidden, inverse or colored text cannot reach the
  next prompt. Every other control character shows
  as `?`: any other escape sequence (cursor moves, clear screen, OSC title,
  hyperlink or clipboard), BEL, a lone `\r` and the C1 codes. `help <app>`
  follows the same rule. Table cells and errors already show them as `?`.
- A value inside a cell is a short summary: `[list 3 items]`,
  `[table 2 rows]`, `{record 2 fields}`. A column path reads it:
  `$x.tags.0`.
- Each type has its color role from `docs/repo/design.md` ("Values"):
  ANSI palette indices only, so the output follows the theme.
- Control characters in a cell show as a space (tab, line breaks) or `?`.
  Widths come from `unicode-width`, so CJK text and emoji align.

**Fit to the width.** Tables use the terminal width from `sys.term.size()`,
which a browser resize updates. If the natural widths do not fit, the
columns shrink, widest first (a water level), down to a small minimum (the
header up to 8 cells, at least 4). A cut cell ends in a muted `…`. If even
the minimums do not fit, the columns on the right are left out and a last
`…` column shows that. The `#` column is never cut.

**Big values.** At most 1,000 rows (or record fields) are drawn, and fewer
if the text would pass the 1 MiB output limit. The limit counts what the
terminal gets, each line break as `\r\n`, so a text with many lines is
counted in full. Then a muted line follows the
table: `… 500 more rows` (or `… 200 more fields`). Each cell is read only up
to the terminal width, and each cell is charged as work, so a huge value
renders fast and inside the line's limits.

**Errors** show the name, the message, the source line, and a `╰──` marker
under the span (`crates/drsh/src/error.rs`):

```text
Error: drsh::shell::division_by_zero
  × division by zero
   ╭─[input:1:24]
 1 │ [1, 2, 3] | each { |n| 10 / ($n - 2) }
   ·                        ──────┬──────
   ·                              ╰── division by zero
   ╰────
```

- The span comes straight from the parser: each token and syntax node keeps
  its byte span. A parse error points at its token (an unclosed bracket at
  the bracket). A runtime error points at the innermost expression that
  failed. A failing command input points at the command name.
- An unknown command adds `help: run `help` to see the commands`. When a
  builtin is one or two edits away (a swap of two letters is one edit),
  the label is ``did you mean `echo`?``.
- A line wider than the terminal is cut around the span, with `…` at the
  cut ends. A label that does not fit right of the `╰──` is cut with `…`
  (the `×` line keeps the whole message), so no row wraps on a phone.
- An error about the whole line (a limit, such as the nesting depth or the
  work limit) has no source line: just the name and the message.
- Names start with `drsh::parser::` (the line does not parse) or
  `drsh::shell::` (it failed while it ran).
- An error in an app points at the line in its `main.ts`, with the path
  and that line's number: `╭─[/apps/boom/main.ts:9:15]`
  and ` 9 │     throw new TypeError(…)`. Names start with `drsh::app::`.

## Builtins for the MVP

Each one is a Rust builtin that returns structured data.

| Family | Commands |
|---|---|
| Files | `ls`, `cd`, `pwd`, `mkdir`, `touch`, `cp`, `mv`, `rm`, `open` (parses json and toml), `save`, `cat` (raw text), `find` (recursive, with a predicate), `du` |
| Filters | `where`, `select`, `reject`, `get`, `sort-by`, `first`, `last`, `skip`, `length`, `reverse`, `uniq`, `group-by`, `each`, `flatten`, `columns`, `insert`, `update` |
| Text | `echo`, `lines`, `split`, `str` (`str upcase`, `str contains`, ...), `grep` (lines or rows that match), `wrap` |
| Formats | `to json`, `from json`, `to toml`, `from toml`, `to text`, `table` |
| Math | `math sum`, `math avg`, `math min`, `math max` |
| System | `help`, `history`, `clear`, `ps`, `kill`, `which` (where a command comes from), `date now`, `sys` (info), `version`, `describe` (the type of a value), `apps` (the tools in `/apps`, F5-01) |
| Dream | `new tool <name>` (F5-02) |

After the MVP, and planned in PRD §12: `ports`, `connect`, `logs`, `inspect`,
`edit`, `check`, `test`, `install`, `reload`, `diff`, `snapshot`, `fork`,
`replay`, `rollback`, `export`.
