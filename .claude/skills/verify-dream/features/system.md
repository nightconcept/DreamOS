# System builtins

## What it is

The `system` family in `help`: `help`, `history`, `clear`, `ps`, `kill`,
`which`, `date now`, `sys`, `version`, `describe`, `sleep`. `help` also
lists the topics (family `topic`, today `paths`). See "System" in
`docs/repo/drsh.md`.

## How to drive it

```sh
just verify run 'help' 'help ls' 'which ls' 'version' 'sys | reject uptime' \
       'date now | describe' 'ps' 'sleep 1sec' 'clear' \
       'kill (ps | first | get id)' 'kill 99'
```

For `kill` of another session, see `sessions-and-history.md`.

## What proves it works

- `help` is a table of `name`, `family` and `description`. Its families
  are `files`, `filters`, `text`, `formats`, `math`, `system` and `topic`:
  check with `help | get family | uniq | to text`.
- `help ls` starts `ls: List the files and folders in a folder, as a table`
  and shows `Usage:` and `Example:`.
- `which ls` gives a row `ls │ │ builtin`.
- `version` gives the build string, like `0.1.0 (2026-12-05 1d0fdfd)`.
- `sys | reject uptime` gives `version`, `build`, `sessions`, `cols` and
  `rows` (`cols` is the `--cols` of the run, 120 by default).
- `date now | describe` gives `datetime`; `ps` lists the open sessions with
  `id`, `kind` (`browser`), `started` and `idle`, then the running apps with
  a state (kind `app`); while one runs, a `name` column comes after `kind`
  (see dream.md).
- `kill (ps | first | get id)` (your own session) fails with
  `drsh::shell::bad_argument` (`session <id> is your own session; you cannot
  kill it`); `kill 99` fails with `drsh::shell::process_not_found`.

## Known limits

- `ps` lists sessions (kind `browser`, also those from the helper, or
  `agent`) and running apps (kind `app`).
