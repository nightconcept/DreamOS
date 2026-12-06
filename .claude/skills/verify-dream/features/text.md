# Text builtins

## What it is

The `text` family in `help`: `echo`, `lines`, `split row`, `split chars`,
`split words`, `str upcase`, `str downcase`, `str contains`, `str trim`,
`str replace`, `str length`, `str starts-with`, `str ends-with`, `grep`,
`wrap`. See "Filters, Text, Formats and Math" in `docs/repo/drsh.md`.

## How to drive it

```sh
just verify run '"Hello World" | str downcase' '"a\nb\nc" | lines | length' \
       '"a b" | split row " " | to text' '"é" | str length' \
       '"one two" | str replace o 0 --all' '"x\ny\nxy" | grep x | to text' \
       'echo a b | describe' '[1 2] | wrap n | columns | to text'
```

## What proves it works

```text
❯ "Hello World" | str downcase
hello world
[ok]

❯ "a\nb\nc" | lines | length
3
[ok]
```

`"é" | str length` gives `2` (bytes, as in Nushell); `str replace o 0 --all`
gives `0ne tw0`; `grep x` gives `x` and `xy`; `echo a b | describe` gives
`list`.

## Known limits

- `grep` matches plain text, not a pattern, and `str replace` finds plain
  text.
- A huge `split chars` or `str replace --all` fails with `too_much_work`
  before it makes anything.
