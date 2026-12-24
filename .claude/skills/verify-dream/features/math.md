# Math builtins

## What it is

The `math` family in `help`: `math sum`, `math avg`, `math min`,
`math max`, over lists of numbers, filesizes or durations (min and max also
strings and datetimes). Arithmetic in a line (`+ - * /`) is part of the
language. See "Math" in `docs/repo/drsh.md`.

## How to drive it

```sh
just verify run '[1 2 3] | math sum' '[1 2 3 4] | math avg' '[1kb 24b] | math sum' \
       '[b a c] | math min' '[] | math sum' '7 / 2' '1 / 0' \
       '9223372036854775807 + 1'
```

## What proves it works

```text
❯ [1 2 3] | math sum
6
[ok]

❯ [1 2 3 4] | math avg
2.5
[ok]
```

`[] | math sum` gives `0`; `7 / 2` gives `3.5`; `1 / 0` fails with
`drsh::shell::division_by_zero`; `9223372036854775807 + 1` fails with
`drsh::shell::overflow`, never a crash. `[1kb 24b] | math sum` gives
`1.0 kB`.

## Known limits

- No result is ever Infinity or NaN: such a sum is `drsh::shell::overflow`,
  such an input `drsh::shell::bad_argument`.
