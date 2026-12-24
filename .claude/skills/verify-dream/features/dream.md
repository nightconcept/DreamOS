# Dream: build tools from inside Dream (`new tool`)

## What it is

The Dream family of `help` (F5-02). `new tool <name>` makes
`/apps/<name>/main.ts` from a commented template that runs as it is.
`/sys/apps.d.ts` is a read-only, generated file with the types of the
`dream` module (`command`, `Value`, the param types, `Filesize`, `Duration`,
`Datetime`, `Float`), for agents and editors. `help agents` gives the
workflow to build a tool through MCP, then the counter tutorial (F6-03). See "Building a tool (F5-02)" in
`docs/repo/drsh.md`; tools themselves are in [apps.md](apps.md), and
apps with a state (`run`, `app send`, `app state`) in
[processes.md](processes.md).

## How to drive it

```sh
just verify run "new tool hello" "hello" "hello Ada --loud" "ls | hello" "apps" "help hello" "help agents" "new tool hello" "new tool ls"
just verify rpc fs.read '{"path": "/sys/apps.d.ts"}'
just verify rpc fs.write '{"path": "/sys/apps.d.ts", "text": "x"}'
```

## What proves it works

```text
❯ new tool hello
Made /apps/hello/main.ts. Run it with `hello`, and see its params with `help hello`.
[ok]

❯ hello Ada --loud
HELLO, ADA
[ok]
```

`hello` gives `hello, world`; `ls | hello` gives a record (`greeting`,
`items`). `apps` shows `hello │ Say hello, and count the items of the input
│ <modified>`. `new tool hello` again fails with
`drsh::shell::already_exists` (`` `/apps/hello/main.ts` already exists``),
and `new tool ls` with `drsh::shell::bad_argument` (`` `ls` cannot be a
tool's name: it is a builtin``, help `pick another name, such as
`my-ls` ``). `fs.read /sys/apps.d.ts` starts with `// /sys/apps.d.ts: the
types of the `dream` module` and holds `declare module "dream" {`; the
write fails with `drsh::shell::read_only`. `help agents` goes on with `Build a
tool (a command in /apps) through MCP, then fix and repeat:` and the steps
discover, write, run and fix, and ends with `Build an app with a view, a
counter with + and − buttons, through MCP:` and the steps write, run,
click, change and restart (the PRD's first demo, F6-03). The MCP dogfood (a client with no LLM writes
`/apps/wordcount/main.ts` with `dream_write` and runs `open
/home/notes.txt | wordcount` with `dream_run`) is the e2e test
`an_mcp_client_with_no_llm_builds_wordcount_inside_dream` in
`tests/e2e/tests/build_tools.rs`.

## Known limits

- `new tool` never replaces a `main.ts`; remove it first or edit it.
- `/sys/apps.d.ts` describes the sandbox; it is not checked by Dream:
  TypeScript types are stripped, not checked, when a tool runs.
- Tools are pure transforms: no files, no network, no builtins from a tool.

