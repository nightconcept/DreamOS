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
$V run 'mkdir notes' 'cd notes' '"keep me" | save a.txt' \
       '"scratch" | save /tmp/s.txt' 'let x = 1'
$V restart --kill        # a crash; plain `restart` is a clean Ctrl-C
$V run 'pwd' 'cat a.txt' 'ls /tmp | length' '$x' 'history | last 3'
```

## What proves it works

```text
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

`history | last 3` still holds the lines from before the restart, and
`restart` reports the same `DREAM_HOME` with a new pid.

## Known limits

- On Windows every stop is a kill (TerminateProcess), so `restart` and
  `restart --kill` are the same there.
- The helper cannot kill dream in the middle of a commit. For that, the
  store tests use `DREAM_FAULT` (see `docs/repo/testing.md`).
