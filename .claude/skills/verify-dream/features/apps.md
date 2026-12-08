# Apps: TypeScript tools in `/apps`

## What it is

An app (a tool) is `/apps/<name>/main.ts` in Dream's filesystem, ending with
`export default command({ name, description, params, run })`. A pipeline
calls it like a builtin. It runs on QuickJS in a fresh sandbox for each
call, with time and memory limits and no I/O. Each call reads the current
`main.ts`, so an edit takes effect on the next call. `apps` lists the
tools. See "Apps" and "Apps as built" in `docs/repo/drsh.md`.

## How to drive it

Install the app through the shell, as an agent would through the port
(single quotes keep the double quotes inside):

```sh
just verify run 'mkdir /apps/shout' \
  "'export default command({ name: \"shout\", description: \"Shout the input\", params: { mark: { type: \"string\", default: \"!\" } }, run(args, input) { return String(input).toUpperCase() + args.mark; } });' | save /apps/shout/main.ts" \
  '"hi" | shout' '"hi" | shout --mark "?"' 'which shout' 'help shout' 'apps'
```

Hot reload: save a new `main.ts` (`save --force /apps/shout/main.ts`) and
run `"hi" | shout` again; it uses the new code with no restart.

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
does not load: the session start warns, `apps` shows the reason as its
description, and `help ls` adds a `Note:` that says `` `ls` is a builtin,
and no app may take a builtin's name``. `ls | exa` works with `/apps/exa`.
`apps` gives `name │ description │ modified`; a broken tool's description
starts with `does not load:`.

Moving old apps: stop Dream, put `<name>/main.ts` folders in
`DREAM_HOME/computers/default/apps/`, and start it. The banner ends with
`➜  Apps:    moved 2 apps into Dream's /apps: …` and `the old folder … is
now …/apps.moved; Dream no longer reads it`. `which <name>` then gives
`/apps/<name>/main.ts`. A later boot prints no `Apps:` line.

## Known limits

- 2 s per call and 10 s per line (per turn for an app that reads keys), 64 MiB memory, 64 KiB source, no
  `import`, no `eval`. Apps cannot call builtins; with `caps` they make syscalls through `sys` (see syscalls.md).
- An app may not take a builtin's, keyword's or topic's name, in any letter
  case.
- The helper reaches Dream only through its port. Nothing reads apps from
  the host disk; the old host folder is moved once at boot.
