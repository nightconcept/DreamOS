# Apps: TypeScript in `/apps`

## What it is

An app is `/apps/<name>/main.ts` in Dream's filesystem, ending with
`export default command({ name, description, params, run })`. A pipeline
calls it like a builtin. It runs on QuickJS in a fresh sandbox for each
call, with time and memory limits and no I/O. See "Apps" and "Apps as
built" in `docs/repo/drsh.md`.

## How to drive it

Install the app through the shell, as an agent would through the port
(single quotes keep the double quotes inside):

```sh
just verify run 'mkdir /apps/shout' \
  "'export default command({ name: \"shout\", description: \"Shout the input\", params: { mark: { type: \"string\", default: \"!\" } }, run(args, input) { return String(input).toUpperCase() + args.mark; } });' | save /apps/shout/main.ts" \
  '"hi" | shout' '"hi" | shout --mark "?"' 'which shout' 'help shout'
```

For a longer app, put the lines in a file and use `just verify run --file <path>`.
Try the errors: an app that throws, `while (true) {}`, and a folder named
for a builtin (`/apps/ls`).

## What proves it works

```text
❯ "hi" | shout
HI!
[ok]

❯ "hi" | shout --mark "?"
HI?
[ok]
```

`which shout` gives `shout │ /apps/shout/main.ts │ app`. `help shout` shows
`Usage:`, `Params:` (`--mark  (string), default !`) and `Source:`. A
`throw new TypeError("bad")` gives `drsh::app::failed` pointing at its line
in `/apps/boom/main.ts`; a busy loop gives `drsh::app::time_limit`
(`it ran past its time limit of 2 s`). An app saved as `/apps/ls/main.ts`
does not load: `help ls` adds a `Note:` that says `` `ls` is a builtin, and
no app may take a builtin's name``.

## Known limits

- 2 s per call and 10 s per line, 64 MiB memory, 64 KiB source, no
  `import`, no `eval`. Apps cannot call builtins.
- An app may not take a builtin's, keyword's or topic's name, in any letter
  case.
- The helper does not write the interim host folder
  `DREAM_HOME/computers/default/apps/`: it reaches Dream only through its
  port.
