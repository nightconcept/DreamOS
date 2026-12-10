# Surfaces: `surface/1` beside the terminal

## What it is

An app's `view(state)` gives a `surface/1` tree (`text`, `button`, `input`,
`list`, `table`, `row`, `column`, `panel`, each with a stable `id`), or a
string (one `text` node). drsh checks it, and the page draws it in a pane
beside the terminal: one tab for each running app with a view, in every
page. A click, an input change or an Enter in an input becomes a typed
message to `update` (`{type: "click", id}`, `{type: "change" | "submit",
id, value}`), journaled as an `event` input. A line can open a surface in
its own page: `ls | table --interactive` (a sortable table), or any line
whose value is `{surface: "surface/1", root}`. F6 moves the focus between
the terminal and the pane. Schema, limits and wire: `docs/repo/surfaces.md`.

## How to drive it

```sh
just verify up --name surfaces
just verify run 'mkdir /apps/counter' \
  "'export default app({ name: \"counter\", init() { return { state: 0, effects: [] }; }, update(s, m) { return { state: m.type === \"click\" ? s + 1 : s, effects: [] }; }, view(s) { return { surface: \"surface/1\", root: { type: \"row\", id: \"main\", children: [{ type: \"text\", id: \"n\", text: \"count: \" + s }, { type: \"button\", id: \"inc\", label: \"Add one\", primary: true }] } }; } });' | save /apps/counter/main.ts" \
  'run counter'
just verify shot --name pane
just verify rpc app.send '{"app": "counter", "msg": {"type": "click", "id": "inc"}}'
just verify shot --type "ls | table --interactive\n" --wait-for "opened" --name table
just verify down
```

## What proves it works

```text
❯ run counter
`counter` runs: its surface is in the pane beside the terminal
[ok]
```

The shot shows the pane on the right with a `counter` tab, `count: 0` and
an "Add one" button; after the `app.send`, every open page shows `count: 1`.
`ls | table --interactive` prints ``opened `table` in the pane beside the
terminal`` and the pane gets a `table` tab with a Close button, whose
headers sort the rows. A view with an unknown node, an unknown prop
(`onclick`, `href`), raw HTML (`<b>`), a script URL, a repeated id or too big
a tree fails `run` with `drsh::surface::unknown_node`, `bad_prop`, `html`
or `too_big`, and nothing reaches the page. A failed update on a click shows
its error at the top of the app's tab, and the state stays.

The PRD's first demo (F6-03, `help agents`): an MCP client writes
`/apps/counter/main.ts` with `dream_write` and starts it with `dream_run
"run counter"`; three presses of + show `3`, a second `dream_write` that
steps by 2 turns the next press into `5`, and after dream is killed and
started on the same port the page reconnects to the same `counter` tab
with `5`. `tests/browser/demo.spec.mjs` runs it and saves
`target/browser/screenshots/demo-{1-three,2-step-by-two,3-after-restart}.png`.

## Known limits

- A surface a line opened is shown once, and closes with its Close button;
  it does not update.
- Sorting a table is the page's own: it sends no event.
- The muted tone is `fg-muted` (4.18:1 on the dark `bg`): only for text
  that is not essential.
