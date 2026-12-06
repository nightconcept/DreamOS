# The shell language

## What it is

drsh is a Nushell-style pipeline language: `cmd arg --flag value`,
pipelines with `|`, literals (strings, ints, floats, bools, `null`, units
such as `1kb` and `5sec`), lists `[a, b]`, records `{a: 1}`, `let`
variables, column paths `$x.name.0`, subexpressions `( … )`, blocks
`{ |it| … }`, `$in`, and `;` between pipelines. See "The pipeline language" in `docs/repo/drsh.md`.

## How to drive it

```sh
just verify run 'let big = ([{n: a, v: 3} {n: b, v: 1}] | where v > 1)' '$big.n.0' \
       '[1 2 3] | each { |x| $x * 2 } | to text' '1 | $in + 1' '1kb + 24b' \
       'sl'
```

Variables live only in one session and one `run`: give `let` and its use in
the same `run`.

## What proves it works

```text
❯ $big.n.0
a
[ok]

❯ [1 2 3] | each { |x| $x * 2 } | to text
2
4
6
[ok]

❯ 1 | $in + 1
2
[ok]
```

`;` runs pipelines in order, and a failed one stops the line and undoes it:

```sh
just verify run 'mkdir d; touch d/x' 'ls d | get name' 'mkdir e; cp nope e/x; touch e/y' 'ls | get name'
```

The last line fails and `e` is not made. A typo names the closest builtin: `sl` gives
`[error drsh::parser::unknown_command]` with ``did you mean `ls`?``.

## Known limits

- No loops, functions or modules: real programs are apps (`apps.md`).
- No `;` and no short flags. One statement per line: in
  `mkdir d; touch x` the words `d;`, `touch` and `x` are all folder names.
  `rm -r x` fails with ``did you mean `--recursive`?``.
- Operators need spaces: `size > 1kb`, not `size>1kb`.
- Variables are not saved: a new `run`, a reconnect or a restart has none.
