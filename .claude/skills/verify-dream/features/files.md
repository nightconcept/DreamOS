# Files: the Files builtins, the layout and `/sys`

## What it is

The Files family (`ls`, `cd`, `pwd`, `mkdir`, `touch`, `cp`, `mv`, `rm`,
`open`, `save`, `cat`, `find`, `du`) works on Dream's own filesystem, never
the host's. The layout is `/home` (the shell starts here, `~`), `/apps`,
`/sys` (live, read-only views), `/config` and `/tmp`. Each line's changes
are one unit. See "Files", "Layout" and "Concurrency" in
`docs/repo/drsh.md`.

## How to drive it

```sh
just verify run 'mkdir notes/a' '"hello" | save notes/a/x.txt' 'cat notes/a/x.txt' \
       'ls notes' 'cd notes' 'pwd' 'find *.txt | get name' 'du' \
       '{n: 1} | save n.json' 'open n.json | get n' 'help paths' \
       'ls /' 'open /sys/info | get version' 'rm /sys/info' 'rm a' 'ls nothere' 'mv /home /x'
```

## What proves it works

- `cat notes/a/x.txt` gives `hello`; `pwd` after `cd notes` gives
  `/home/notes`; `find *.txt | get name` lists `a/x.txt`;
  `open n.json | get n` gives `1`.
- `ls /` lists `/apps`, `/config`, `/home`, `/sys` and `/tmp`.
- `/sys` is read-only:

  ```text
  ❯ rm /sys/info
  Error: drsh::shell::read_only
    × `/sys/info` is in /sys, which is read-only: its files are live views of the system
  ```

- Errors name the path as typed: `rm a` gives `drsh::shell::is_a_folder`
  (`` `a` is a folder``, with `help: use `rm --recursive` …`), `ls nothere`
  gives `drsh::shell::not_found` (`` `nothere` does not exist``), and
  `mv /home /x` gives `drsh::shell::protected` (`` `/home` is a system
  folder: it cannot be removed or moved``).

## Known limits

- Text only (UTF-8). One file at most 1 MiB, all files 16 MiB, 10,000
  entries, 64 folders deep (see `limits-and-errors.md`).
- No host paths: `\`, `C:` and `file://` fail with `drsh::shell::bad_path`.
- What survives a restart is in `persistence.md`.
