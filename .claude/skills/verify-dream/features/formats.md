# Formats builtins

## What it is

The `formats` family in `help`: `to json` (`--raw` for one line),
`from json`, `to toml`, `from toml`, `to text`, `table`. `open` and `save`
use the same forms for `.json` and `.toml` files. See "Formats" in
`docs/repo/drsh.md`.

## How to drive it

```sh
just verify run '{a: 1} | to json --raw' '"{\"a\":1}" | from json | get a' \
       '{a: 1, b: [1 2]} | to toml' '[1 2] | to text' \
       'let v = {a: [1 2], b: "x"}' '($v | to json | from json) == $v' \
       '{a: null} | to toml'
```

## What proves it works

```text
❯ {a: 1} | to json --raw
{"a":1}
[ok]

❯ {a: 1, b: [1 2]} | to toml
a = 1
b = [1, 2]
[ok]
```

The round trip `($v | to json | from json) == $v` gives `true`.
`{a: null} | to toml` fails with `drsh::shell::cannot_save` (TOML has no
null).

## Known limits

- Lossy, as in Nushell: a filesize and a duration come back as ints, a
  datetime as a string.
- Infinity and NaN have no JSON or TOML form (`cannot_save`).
