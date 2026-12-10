# Dream: build tools from inside Dream (`new tool`), and apps with a state (`run`, `app send`, `app state`)

## What it is

The Dream family of `help` (F5-02). `new tool <name>` makes
`/apps/<name>/main.ts` from a commented template that runs as it is.
`/sys/apps.d.ts` is a read-only, generated file with the types of the
`dream` module (`command`, `Value`, the param types, `Filesize`, `Duration`,
`Datetime`, `Float`), for agents and editors. `help agents` ends with the
workflow to build a tool through MCP. See "Building a tool (F5-02)" in
`docs/repo/drsh.md`; tools themselves are in [apps.md](apps.md).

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
write fails with `drsh::shell::read_only`. `help agents` ends with `Build a
tool (a command in /apps) through MCP, then fix and repeat:` and the steps
discover, write, run and fix. The MCP dogfood (a client with no LLM writes
`/apps/wordcount/main.ts` with `dream_write` and runs `open
/home/notes.txt | wordcount` with `dream_run`) is the e2e test
`an_mcp_client_with_no_llm_builds_wordcount_inside_dream` in
`tests/e2e/tests/build_tools.rs`.

## Known limits

- `new tool` never replaces a `main.ts`; remove it first or edit it.
- `/sys/apps.d.ts` describes the sandbox; it is not checked by Dream:
  TypeScript types are stripped, not checked, when a tool runs.
- Tools are pure transforms: no files, no network, no builtins from a tool.

## Apps with a state (F6-01)

### What it is

An app whose `main.ts` ends with `export default app({ name, init(),
update(state, msg), view(state) })` (PRD §5) is a process: `run <app>`
starts it (`init()` makes its first state, only when it has none) and gives
its `view(state)`; `app send <app> <msg>` (and `app.send` on `/rpc`, the
MCP tool `dream_app_send`) runs `update(state, msg)` and gives the new
state; `app state <app>` (`app.state`, `dream_app_state`) gives the state;
`kill <app>` (or `kill <its id>`) stops it, and the state stays. `init`
and `update` return a transition, `{ state, effects: [] }`. The kernel
keeps the record in `/apps/<name>/state.json` (`running`, `started`,
`updated`, `state` in its tagged JSON form), committed with the line,
so a restart, a kernel swap and a supervisor upgrade find the app running
with its state. See "Apps with a state" in `docs/repo/drsh.md`.

### How to drive it

```sh
just verify run 'mkdir /apps/counter' \
  "'export default app({ name: \"counter\", init() { return { state: 0, effects: [] }; }, update(s, m) { if (m === \"boom\") throw new Error(\"boom\"); return { state: s + m, effects: [] }; }, view(s) { return \"count: \" + s; } });' | save /apps/counter/main.ts" \
  'run counter' 'app send counter 2' 'app send counter boom' 'app state counter' 'ps' 'kill counter' 'app state counter' 'run counter'
just verify rpc app.send '{"app": "counter", "msg": 3}'
```

### What proves it works

```text
❯ run counter
count: 0
[ok]

❯ app send counter 2
2
[ok]
```

`app send counter boom` fails with `drsh::app::failed` (`the app
`counter` failed: Error: boom`, at its line in `/apps/counter/main.ts`),
and `app state counter` still gives `2`. `ps` shows a row with kind `app`
and name `counter`, and the prompt's info line shows one running app.
After `kill counter`, `app state counter` gives `2` and `run counter`
gives `count: 2`. An edit of `main.ts` takes effect at the next `app
send`. Errors: `drsh::app::running` (`run` twice), `drsh::app::not_running`
(`app send` to a stopped app), `drsh::app::bad_transition` (`update`
returned no `{ state, effects }`), `drsh::app::not_a_command` (an app
called in a pipeline), `drsh::app::not_a_process` (`run` of a command).

### Known limits

- `effects` must be empty: no effect kinds exist an app may ask for.
- `view` gives a drsh value; the surface protocol and its pane are F6-02.
- An app's process id is given in each run of the kernel: a restart or a
  kernel swap may give it a new one. The name stays its identity.
