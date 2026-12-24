# Persistence: what survives a restart or a crash

## What it is

Each line's changes commit to the SQLite store
(`computers/default/dream.db`) before its output is sent. A restart or a
kill keeps every committed file, the shared history, the last login, and
each session's current folder. `/tmp` is emptied at each boot. Variables
are never saved. See "Saved" in `docs/repo/drsh.md` and "Transitions" and
`store/` in `docs/repo/architecture.md`.

## How to drive it

```sh
just verify run 'mkdir notes' 'cd notes' '"keep me" | save a.txt' \
       '"scratch" | save /tmp/s.txt' 'let x = 1'
just verify restart --kill        # a crash; plain `restart` is a clean Ctrl-C
just verify run 'history | where command == "let x = 1" | length' 'pwd' 'cat a.txt' \
       'ls /tmp | length' '$x'
```

## What proves it works

```text
❯ history | where command == "let x = 1" | length
1
[ok]

❯ pwd
/home/notes
[ok]

❯ cat a.txt
keep me
[ok]

❯ ls /tmp | length
0
[ok]

❯ $x
Error: drsh::shell::variable_not_found
  × the variable `$x` is not defined
[error drsh::shell::variable_not_found]
```

Real output after `restart --kill`: the first line prints `1` (the history
still holds `let x = 1` from before the restart), `pwd` gives `/home/notes`,
`cat a.txt` gives `keep me`, `ls /tmp | length` gives `0` (the `/tmp` file
is gone) and `$x` ends in `Error: drsh::shell::variable_not_found`
(`× the variable `$x` is not defined`). `restart` prints "on the same
DREAM_HOME" and a new pid; `--json` shows the path in `home`.

## Known limits

- On Windows every stop is a kill (TerminateProcess), so `restart` and
  `restart --kill` are the same there.
- The helper cannot kill dream in the middle of a commit. For that, the
  store tests use `DREAM_FAULT` (see `docs/repo/testing.md`).
