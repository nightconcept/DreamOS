# Limits and errors

## What it is

Every error has a name (`drsh::parser::…`, `drsh::shell::…`,
`drsh::app::…`), a `×` message, the source line and a `╰──` marker. A line
that fails changes no file and no variable, and the session keeps working.
Each line has limits (input 64 KiB, nesting 128, work 1,000,000 steps,
output 1 MiB, wait 1 day, app time 10 s), and so do files, variables (16
MiB) and sessions (64). See "Limits", "Errors" and the files limits in
`docs/repo/drsh.md`.

## How to drive it

```sh
DEEP=$(python3 -c 'print("(" * 130 + "1" + ")" * 130)')
just verify run '1 / 0' 'ls nothere' 'nope' 'rm -r x' "$DEEP" 'echo still-here'
just verify run '[1 2 3] | each { |n| 10 / ($n - 2) }' --cols 60
```

## What proves it works

```text
❯ 1 / 0
Error: drsh::shell::division_by_zero
  × division by zero
   ╭─[input:1:1]
 1 │ 1 / 0
   · ──┬──
   ·   ╰── division by zero
   ╰────
[error drsh::shell::division_by_zero]
```

- The deep line gives `drsh::parser::nested_too_deep` and
  `× the line is nested too deep (the limit is 128 levels)`, with no source
  box (a whole-line error).
- `nope` adds ``help: run `help` to see the commands``; `rm -r x` gives
  `drsh::parser::unknown_flag` with ``did you mean `--recursive`?``.
- At `--cols 60` the `each` error points its `╰──` marker at
  `10 / ($n - 2)`, at `input:1:22`.
- `echo still-here` after the errors prints `still-here` with `[ok]`.

## Known limits

- The terminal socket has no size limit of its own; a line over 64 KiB is
  refused by drsh. `run` sends each line as one message.
- The work and app limits depend on the machine only through time; use the
  e2e tests for exact limit edges.
