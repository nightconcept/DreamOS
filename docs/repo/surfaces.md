# Surfaces: `surface/1`

A surface is a declarative UI tree that Dream draws in a pane beside the
terminal (PRD §12, F6-02). An app with a state gives one from
`view(state)`, and a line can give one too (`ls | table --interactive`).
Apps never send HTML or JS: drsh checks every tree, and the page's
renderer draws only the eight primitives below, with DOM elements and text
nodes.

## The tree

A surface is a record:

```ts
{ surface: "surface/1", title?: string, root: Node }
```

- `surface` is the schema version. drsh draws only `"surface/1"`; any other
  value fails with `drsh::surface::version`.
- `title` (1 to 64 characters) labels the tab of a surface a line opened.
  An app's tab always shows the app's name.
- `root` is the top node. A surface has no other field.

Each node is a record with a `type`, a stable `id`, and the props of its
type. An id has 1 to 64 of the characters `A-Z a-z 0-9 - _ . :`, and is
unique in its tree. Keep it the same from one view to the next for the same
thing: the renderer updates a node in place by its id, so the focus and the
text typed in an input stay.

| Type | Props | Draws |
|---|---|---|
| `text` | `text` (string, required), `tone`: `body` (default), `strong`, `muted`, `success`, `warning`, `error` or `info` | a paragraph |
| `button` | `label` (string, required), `primary` (bool), `disabled` (bool) | a button; a press sends `click` |
| `input` | `label` (string, required), `value` (string), `placeholder` (string), `disabled` (bool) | a labelled text field; a change sends `change`, Enter sends `submit` |
| `list` | `children` (nodes) | a list, one item for each child |
| `table` | `columns` (strings, required), `rows` (a list of rows, each a list of cells, one per column), `sortable` (bool) | a table; a sortable one sorts by a column when its header is pressed |
| `row` | `children` (nodes) | the children side by side |
| `column` | `children` (nodes) | the children one under another |
| `panel` | `title` (string), `children` (nodes) | a framed group with a title |

A table cell is a string, a number, a bool, `null` (empty), or
`{ text: string, sort?: number | string }`: the text to show and the key to
sort by (a size shows `5 B` and sorts by its bytes). A prop that is `null`
is the same as one left out.

```ts
export default app({
  name: "counter",
  init() {
    return { state: { count: 0 }, effects: [] };
  },
  update(state: { count: number }, msg: UiEvent) {
    if (msg.type === "click" && msg.id === "inc") return { state: { count: state.count + 1 }, effects: [] };
    return { state, effects: [] };
  },
  view(state: { count: number }) {
    return {
      surface: "surface/1",
      root: {
        type: "row",
        id: "main",
        children: [
          { type: "text", id: "count", text: `count: ${state.count}` },
          { type: "button", id: "inc", label: "Add one", primary: true },
        ],
      },
    };
  },
});
```

A view may also give a string. That is one `text` node with the id `view`,
and `run` prints the string, as before F6-02. Any other value fails with
`drsh::surface::not_a_surface`.

## What drsh refuses

drsh checks the tree when the view runs (at `run`, at each message to the
app, and when a page opens) and when a line gives one. A refused tree never
leaves the shell: the line or the message fails with the error, and the app
keeps its old state.

| Error | When |
|---|---|
| `drsh::surface::not_a_surface` | The view gave neither a surface record nor a string, or the surface has no `root`. |
| `drsh::surface::version` | `surface` is not `"surface/1"`. |
| `drsh::surface::unknown_node` | A node's `type` is not one of the eight, or a node is not a record. |
| `drsh::surface::bad_prop` | A prop the type does not have (`onclick`, `href`, `style`, `html` …), a prop of the wrong type, a missing required prop, a bad or repeated id, a table row with the wrong number of cells, or a control character other than a line break or a tab. |
| `drsh::surface::html` | Any text (a prop, a column, a cell, the title) holds raw HTML, a `<` before a letter, `/`, `!` or `?`, or a script URL (`javascript:`, `vbscript:`, `data:text/html`). Exception: a table built by `table --interactive` in the same line skips this check for its cells and column names, because they are command data and not authored markup. Every other tree stays strict. This is safe because the renderer sets only `textContent`, never HTML. |
| `drsh::surface::too_big` | More than 1000 nodes, nesting deeper than 32, a text over 4096 bytes, more than 1 MiB of text, more than 20,000 table cells or more than 64 columns. |

The renderer (`web/surfaces.js`) holds a second line: it draws only the
known types, sets text with `textContent`, uses ids only as `data-id`
(never as an element's `id`), and never uses `innerHTML` or an `on*`
attribute. The page's CSP and origin rules (F4-04) stay as they are.

## UI events

A press or an edit in the page becomes a typed message to the app's
`update`, as if sent with `app send`:

```ts
type UiEvent =
  | { type: "click"; id: string }
  | { type: "change"; id: string; value: string }
  | { type: "submit"; id: string; value: string };
```

Each event is an input of the page's session: it is journaled before it
runs (kind `event`, `{"by": "browser", "app", "id", "type", "value"}`), and
its new state commits like a line's. A failed update, a refused view, or an
event while the terminal runs a line, shows its error at the top of the
app's tab, and the state stays as it was.

## The pane

The page shows a tab for each running app with a view, and a tab for each
surface a line opened in this page. Every page shows the running apps: an
agent's `app.send` changes the app's tab in every open page. A tab that a
line opened has a Close button. F6 moves the focus between the terminal
and the pane; the arrow keys, Home and End move between the tabs.

The widgets use the `surface/1` tokens in [design.md](design.md), in both
Tokyo Night themes, and the terminal's font stack.

## The wire

The surfaces travel on the terminal socket (`/ws/terminal`) as binary JSON
messages. The supervisor (`crates/dream/src/surface.rs`) keeps, for each
page, what it sent, and sends only the nodes that changed:

```json
{"surface": {"key": "app:counter", "app": "counter", "title": "counter",
  "full": false, "root": "main",
  "nodes": [{"type": "text", "id": "count", "text": "count: 1"}],
  "removed": []}}
```

- Each node is flat: its `children` are the ids of its children.
- `full` is true when the page must drop what it holds of the key: the first
  send, or a new root.
- `{"surface": {"key": "app:counter", "closed": true}}`: the app stopped.
- `{"surface": {"key", "app", "title", "error": {"name", "message"}}}`: the
  view or an event failed.
- A surface a line opened has the key `line:<n>` and no `app`.

The page sends an event as `{"event": {"app", "id", "type", "value"?}}`. The
supervisor drops one that is malformed: an unknown type, an id or app name
that cannot be, a `value` on a click, none on a change or submit, or a value
over 64 KiB.
