# Filters builtins

## What it is

The `filters` family in `help`: `where`, `each`, `select`, `reject`, `get`,
`sort-by`, `first`, `last`, `skip`, `length`, `reverse`, `uniq`,
`group-by`, `flatten`, `columns`, `insert`, `update`. They take a table, a
list or a record and give a new value. See "Filters, Text, Formats and
Math" in `docs/repo/drsh.md`.

## How to drive it

```sh
just verify run 'let t = [{n: a, v: 3} {n: b, v: 1} {n: c, v: 2}]' \
       '$t | where v > 1 | get n | to text' '$t | sort-by v | first | get n' \
       '$t | select n | columns | to text' '$t | update v { $in * 10 } | get v | to text' \
       '$t | group-by n | columns | length' '[3 1 2] | sort-by --reverse | to text' \
       '[] | first'
```

## What proves it works

```text
❯ $t | where v > 1 | get n | to text
a
c
[ok]

❯ $t | sort-by v | first | get n
b
[ok]
```

`update v { $in * 10 }` gives `30`, `10`, `20`; `[3 1 2] | sort-by --reverse`
gives `3`, `2`, `1`. `[] | first` fails with `drsh::shell::row_not_found`, and the session
keeps working.

## Known limits

- Each row of `where` and `each` counts as work: a huge list fails with
  `too_much_work` (1,000,000 steps per line).
- A bare word on the right of a comparison is a string (`where type == dir`);
  compare two columns with `$it.<name>`.
