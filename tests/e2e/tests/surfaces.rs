//! F6-02: the surface protocol. An app's `view(state)` gives a `surface/1`
//! tree that drsh checks, the page gets it on the terminal socket and then
//! only the nodes that changed, UI events from the page become typed
//! messages to `update` that are journaled, a line can open a surface
//! (`ls | table --interactive`), and hostile trees are refused.

use std::collections::BTreeMap;
use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(30);

const COUNTER: &str = r#"type State = { count: number; name: string; items: string[]; last: any };

export default app({
  name: "counter",
  description: "Count the clicks, and keep a list of names",
  init() {
    return { state: { count: 0, name: "", items: [], last: null }, effects: [] };
  },
  update(state: State, msg: any) {
    if (msg.type === "click" && msg.id === "boom") throw new Error("boom: this button fails");
    if (msg.type === "click" && msg.id === "inc") {
      return { state: { ...state, count: state.count + 1, last: msg }, effects: [] };
    }
    if (msg.type === "change") return { state: { ...state, name: msg.value, last: msg }, effects: [] };
    if (msg.type === "submit") {
      return { state: { ...state, name: "", items: [...state.items, msg.value], last: msg }, effects: [] };
    }
    if (msg.add) return { state: { ...state, count: state.count + msg.add, last: msg }, effects: [] };
    return { state: { ...state, last: msg }, effects: [] };
  },
  view(state: State) {
    return {
      surface: "surface/1",
      root: {
        type: "column",
        id: "main",
        children: [
          {
            type: "panel",
            id: "box",
            title: "Counter",
            children: [
              { type: "text", id: "count", text: `count: ${state.count}`, tone: "strong" },
              {
                type: "row",
                id: "buttons",
                children: [
                  { type: "button", id: "inc", label: "Add one", primary: true },
                  { type: "button", id: "boom", label: "Fail" },
                ],
              },
            ],
          },
          { type: "input", id: "name", label: "Name", value: state.name, placeholder: "a name" },
          {
            type: "list",
            id: "names",
            children: state.items.map((item, i) => ({ type: "text", id: `name-${i}`, text: item })),
          },
          {
            type: "table",
            id: "lengths",
            columns: ["name", "length"],
            rows: state.items.map((item) => [item, item.length]),
            sortable: true,
          },
        ],
      },
    };
  },
});
"#;

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(160, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

fn fails(term: &mut Terminal, line: &str, name: &str, message: &str) -> Result<(), Error> {
    let got = out(term, line)?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "the error of {line:?}: {got}"
    );
    Ok(())
}

fn surface_of(term: &mut Terminal, key: &str) -> Result<Value, Error> {
    let json = term.expect_control(&format!("for {key}"), WAIT, |c| c["surface"]["key"] == key)?;
    Ok(json["surface"].clone())
}

fn nodes(surface: &Value) -> BTreeMap<String, Value> {
    surface["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|node| {
            (
                node["id"].as_str().unwrap_or_default().to_owned(),
                node.clone(),
            )
        })
        .collect()
}

fn click(term: &mut Terminal, id: &str) -> Result<(), Error> {
    term.send_control(&json!({ "event": { "app": "counter", "id": id, "type": "click" } }))
}

fn journal(dream: &Dream, kind: &str) -> Vec<Value> {
    let path = dream
        .home()
        .join("computers")
        .join("default")
        .join("dream.db");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    db.prepare("SELECT data FROM inputs WHERE kind = ?1 ORDER BY id")
        .and_then(|mut q| {
            q.query_map([kind], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_else(|e| panic!("read the journal: {e}"))
        .iter()
        .filter_map(|data| serde_json::from_str(data).ok())
        .collect()
}

#[test]
fn a_view_is_a_checked_tree_of_the_eight_primitives_that_the_page_gets_whole() -> Result<(), Error>
{
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "run counter",
        "`counter` runs: its surface is in the pane beside the terminal",
    )?;
    let surface = surface_of(&mut term, "app:counter")?;
    assert_eq!(surface["app"], "counter");
    assert_eq!(surface["title"], "counter");
    assert_eq!(surface["full"], true);
    assert_eq!(surface["root"], "main");
    assert_eq!(surface["removed"], json!([]));
    let expected: BTreeMap<String, Value> = [
        json!({"type": "column", "id": "main", "children": ["box", "name", "names", "lengths"]}),
        json!({"type": "panel", "id": "box", "title": "Counter", "children": ["count", "buttons"]}),
        json!({"type": "text", "id": "count", "text": "count: 0", "tone": "strong"}),
        json!({"type": "row", "id": "buttons", "children": ["inc", "boom"]}),
        json!({"type": "button", "id": "inc", "label": "Add one", "primary": true}),
        json!({"type": "button", "id": "boom", "label": "Fail"}),
        json!({"type": "input", "id": "name", "label": "Name", "value": "", "placeholder": "a name"}),
        json!({"type": "list", "id": "names", "children": []}),
        json!({"type": "table", "id": "lengths", "columns": ["name", "length"], "rows": [], "sortable": true}),
    ]
    .into_iter()
    .map(|node| (node["id"].as_str().unwrap_or_default().to_owned(), node))
    .collect();
    assert_eq!(nodes(&surface), expected);
    Ok(())
}

#[test]
fn a_click_is_a_typed_message_to_update_that_is_journaled_and_only_the_changed_node_is_sent()
-> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    out(&mut term, "run counter")?;
    surface_of(&mut term, "app:counter")?;

    click(&mut term, "inc")?;
    let patch = surface_of(&mut term, "app:counter")?;
    assert_eq!(patch["full"], false);
    assert_eq!(patch["removed"], json!([]));
    assert_eq!(
        patch["nodes"],
        json!([{"type": "text", "id": "count", "text": "count: 1", "tone": "strong"}])
    );
    ok(
        &mut term,
        "app state counter | get last | to json --raw",
        r#"{"type":"click","id":"inc"}"#,
    )?;
    ok(&mut term, "app state counter | get count", "1")?;
    assert_eq!(
        journal(&dream, "event"),
        vec![json!({"by": "browser", "app": "counter", "id": "inc", "type": "click"})]
    );
    Ok(())
}

#[test]
fn an_input_change_and_a_submit_reach_update_with_the_value() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    out(&mut term, "run counter")?;
    surface_of(&mut term, "app:counter")?;

    term.send_control(
        &json!({ "event": { "app": "counter", "id": "name", "type": "change", "value": "Ada" } }),
    )?;
    let patch = surface_of(&mut term, "app:counter")?;
    assert_eq!(
        patch["nodes"],
        json!([{"type": "input", "id": "name", "label": "Name", "value": "Ada", "placeholder": "a name"}])
    );
    term.send_control(
        &json!({ "event": { "app": "counter", "id": "name", "type": "submit", "value": "Ada" } }),
    )?;
    let patch = surface_of(&mut term, "app:counter")?;
    assert_eq!(patch["removed"], json!([]));
    let changed = nodes(&patch);
    assert_eq!(
        changed.keys().collect::<Vec<_>>(),
        ["lengths", "name", "name-0", "names"]
    );
    assert_eq!(changed["name"]["value"], "");
    assert_eq!(
        changed["names"],
        json!({"type": "list", "id": "names", "children": ["name-0"]})
    );
    assert_eq!(
        changed["name-0"],
        json!({"type": "text", "id": "name-0", "text": "Ada"})
    );
    assert_eq!(changed["lengths"]["rows"], json!([["Ada", 3]]));
    ok(
        &mut term,
        "app state counter | select name items last | to json --raw",
        r#"{"name":"","items":["Ada"],"last":{"type":"submit","id":"name","value":"Ada"}}"#,
    )?;
    assert_eq!(
        journal(&dream, "event"),
        vec![
            json!({"by": "browser", "app": "counter", "id": "name", "type": "change", "value": "Ada"}),
            json!({"by": "browser", "app": "counter", "id": "name", "type": "submit", "value": "Ada"}),
        ]
    );
    Ok(())
}

#[test]
fn a_failed_update_shows_its_error_in_the_pane_and_keeps_the_state() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    out(&mut term, "run counter")?;
    surface_of(&mut term, "app:counter")?;
    click(&mut term, "boom")?;
    let failed = surface_of(&mut term, "app:counter")?;
    assert_eq!(failed["app"], "counter");
    assert_eq!(failed["error"]["name"], "drsh::app::failed");
    let message = failed["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("boom: this button fails"), "{message}");
    ok(&mut term, "app state counter | get count", "0")?;
    ok(
        &mut term,
        "ps | where kind == app | get name | to json --raw",
        r#"["counter"]"#,
    )?;
    Ok(())
}

#[test]
fn a_malformed_event_from_the_page_is_dropped() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    out(&mut term, "run counter")?;
    surface_of(&mut term, "app:counter")?;
    for bad in [
        json!({ "event": { "app": "counter", "id": "<b>", "type": "click" } }),
        json!({ "event": { "app": "counter", "id": "inc", "type": "hover" } }),
        json!({ "event": { "app": "../counter", "id": "inc", "type": "click" } }),
        json!({ "event": { "app": "counter", "id": "inc", "type": "click", "value": "x" } }),
        json!({ "event": { "app": "counter", "id": "name", "type": "submit" } }),
        json!({ "event": { "app": "counter", "id": "name", "type": "change", "value": "x".repeat(65 * 1024) } }),
        json!({ "event": "click" }),
    ] {
        term.send_control(&bad)?;
    }
    ok(&mut term, "app state counter | get count", "0")?;
    assert_eq!(journal(&dream, "event"), Vec::<Value>::new());
    Ok(())
}

#[test]
fn an_agents_message_changes_the_pane_of_every_page_and_kill_closes_it() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut one = session(&dream)?;
    let mut two = session(&dream)?;
    out(&mut one, "run counter")?;
    surface_of(&mut one, "app:counter")?;
    let whole = surface_of(&mut two, "app:counter")?;
    assert_eq!(whole["full"], true);

    dream.rpc_result("app.send", json!({ "app": "counter", "msg": { "add": 5 } }))?;
    for term in [&mut one, &mut two] {
        let patch = surface_of(term, "app:counter")?;
        assert_eq!(
            patch["nodes"],
            json!([{"type": "text", "id": "count", "text": "count: 5", "tone": "strong"}])
        );
    }

    ok(&mut two, "kill counter", "")?;
    for term in [&mut one, &mut two] {
        let closed = surface_of(term, "app:counter")?;
        assert_eq!(closed, json!({"key": "app:counter", "closed": true}));
    }
    Ok(())
}

#[test]
fn a_page_that_opens_gets_the_surfaces_of_the_running_apps_also_after_a_restart()
-> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app("counter", COUNTER)?;
    let mut term = session(&dream)?;
    out(&mut term, "run counter")?;
    out(&mut term, "app send counter {add: 2}")?;
    drop(term);
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    let surface = surface_of(&mut term, "app:counter")?;
    assert_eq!(surface["full"], true);
    assert_eq!(nodes(&surface)["count"]["text"], "count: 2");
    Ok(())
}

#[test]
fn a_string_view_is_a_text_node_and_still_prints() -> Result<(), Error> {
    let dream = Dream::start()?;
    dream.install_app(
        "hello",
        r#"export default app({
  name: "hello",
  init() { return { state: 1, effects: [] }; },
  update(state: number) { return { state: state + 1, effects: [] }; },
  view(state: number) { return `hello ${state}`; },
});
"#,
    )?;
    let mut term = session(&dream)?;
    ok(&mut term, "run hello", "hello 1")?;
    let surface = surface_of(&mut term, "app:hello")?;
    assert_eq!(surface["root"], "view");
    assert_eq!(
        surface["nodes"],
        json!([{"type": "text", "id": "view", "text": "hello 1"}])
    );
    Ok(())
}

#[test]
fn ls_into_table_interactive_opens_a_sortable_table_in_this_page_only() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let mut other = session(&dream)?;
    out(
        &mut term,
        "mkdir notes; \"hello\" | save b.txt; \"a\" | save a.txt",
    )?;
    ok(
        &mut term,
        "ls | table --interactive",
        "opened `table` in the pane beside the terminal",
    )?;
    let surface = surface_of(&mut term, "line:1")?;
    assert_eq!(surface["app"], Value::Null);
    assert_eq!(surface["title"], "table");
    assert_eq!(surface["root"], "table");
    let table = &nodes(&surface)["table"];
    assert_eq!(table["sortable"], true);
    assert_eq!(
        table["columns"],
        json!(["name", "type", "size", "modified"])
    );
    let rows = table["rows"].as_array().cloned().unwrap_or_default();
    let names: Vec<&Value> = rows.iter().map(|row| &row[0]).collect();
    assert_eq!(names, [&json!("a.txt"), &json!("b.txt"), &json!("notes")]);
    assert_eq!(rows[1][1], "file");
    assert_eq!(rows[1][2]["sort"], 5);
    assert_eq!(rows[1][2]["text"], "5 B");
    assert!(rows[1][3]["sort"].is_i64(), "{}", rows[1][3]);

    ok(
        &mut term,
        "ls | table --interactive | get root.type",
        "table",
    )?;
    ok(
        &mut term,
        "[3 1 2] | table --interactive | get root.columns.0",
        "value",
    )?;
    fails(
        &mut term,
        "42 | table --interactive",
        "drsh::shell::type_mismatch",
        "`table` needs a list, a table or a record as its input, not int",
    )?;
    ok(&mut other, "1 + 1", "2")?;
    assert!(
        !other.controls().iter().any(|c| c.contains("line:")),
        "{:?}",
        other.controls()
    );
    Ok(())
}

#[test]
fn a_line_that_gives_a_surface_opens_it_and_a_bad_one_fails() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "{surface: \"surface/1\", title: notes, root: {type: text, id: t, text: hi}}",
        "opened `notes` in the pane beside the terminal",
    )?;
    let surface = surface_of(&mut term, "line:1")?;
    assert_eq!(
        surface["nodes"],
        json!([{"type": "text", "id": "t", "text": "hi"}])
    );
    fails(
        &mut term,
        "{surface: \"surface/1\", root: {type: text, id: t, text: \"<b>hi</b>\"}}",
        "drsh::surface::html",
        "the `text` of the text at root holds raw HTML (`<b>hi</b>`); a surface draws text only, never markup",
    )?;
    Ok(())
}

fn hostile(view: &str) -> String {
    format!(
        r#"export default app({{
  name: "bad",
  init() {{ return {{ state: 0, effects: [] }}; }},
  update(state: number) {{ return {{ state, effects: [] }}; }},
  view(state: number) {{ return {view}; }},
}});
"#
    )
}

#[test]
fn hostile_trees_are_refused_before_they_reach_the_page() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let tree = |root: &str| format!(r#"{{ surface: "surface/1", root: {root} }}"#);
    let deep = (0..40).fold(
        r#"{ type: "text", id: "leaf", text: "x" }"#.to_owned(),
        |inner, i| format!(r#"{{ type: "column", id: "c{i}", children: [{inner}] }}"#),
    );
    let cases: Vec<(String, &str, &str)> = vec![
        (
            tree(r#"{ type: "script", id: "s", text: "alert(1)" }"#),
            "drsh::surface::unknown_node",
            "the view() of the app `bad` gave a tree that is refused: the node at root has the type `script`; surface/1 has only text, button, input, list, table, row, column, panel",
        ),
        (
            tree(r#"{ type: "row", id: "r", children: [{ type: "html", id: "h", html: "<b>x</b>" }] }"#),
            "drsh::surface::unknown_node",
            "the view() of the app `bad` gave a tree that is refused: the node at root.children[0] has the type `html`",
        ),
        (
            tree(r#"{ type: "button", id: "b", label: "Go", onclick: "alert(1)" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the button at root has the prop `onclick`; a button has only `type`, `id`, `label`, `primary`, `disabled`",
        ),
        (
            tree(r#"{ type: "text", id: "t", text: "x", innerHTML: "<img src=x onerror=alert(1)>" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the text at root has the prop `innerHTML`",
        ),
        (
            tree(r#"{ type: "button", id: "b", label: "Go", href: "javascript:alert(1)" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the button at root has the prop `href`",
        ),
        (
            tree(r#"{ type: "text", id: "t", text: "<script>alert(1)</script>" }"#),
            "drsh::surface::html",
            "the view() of the app `bad` gave a tree that is refused: the `text` of the text at root holds raw HTML",
        ),
        (
            tree(r#"{ type: "button", id: "b", label: "<img src=x onerror=alert(1)>" }"#),
            "drsh::surface::html",
            "the view() of the app `bad` gave a tree that is refused: the `label` of the button at root holds raw HTML",
        ),
        (
            tree(r#"{ type: "text", id: "t", text: "JavaScript: alert(1)" }"#),
            "drsh::surface::html",
            "the view() of the app `bad` gave a tree that is refused: the `text` of the text at root holds a script URL",
        ),
        (
            tree(r#"{ type: "table", id: "t", columns: ["<i>a</i>"], rows: [] }"#),
            "drsh::surface::html",
            "the view() of the app `bad` gave a tree that is refused: column 0 of the `columns` of the table at root holds raw HTML",
        ),
        (
            tree(r#"{ type: "table", id: "t", columns: ["a"], rows: [[{ text: "x", html: "<b>" }]] }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: cell 0 of row 0 of the `rows` of the table at root has the field `html`",
        ),
        (
            tree(r#"{ type: "text", id: "t", text: 5 }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the `text` of the text at root must be a string, not int",
        ),
        (
            tree(r#"{ type: "text", id: "t", tone: "red", text: "x" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the `tone` of the text at root must be one of body, strong, muted, success, warning, error, info",
        ),
        (
            tree(r#"{ type: "button", id: "b" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the button at root has no `label`; a button needs one",
        ),
        (
            tree(r#"{ type: "text", text: "x" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the node at root has no `id`",
        ),
        (
            tree(r#"{ type: "text", id: "a b", text: "x" }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the node at root has the id `a b`",
        ),
        (
            tree(r#"{ type: "row", id: "x", children: [{ type: "text", id: "x", text: "a" }] }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the node at root.children[0] has the id `x`, which another node of the tree has; ids are unique",
        ),
        (
            tree(r#"{ type: "table", id: "t", columns: ["a", "b"], rows: [["x"]] }"#),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: row 0 of the table at root has 1 cells, and the table has 2 columns",
        ),
        (
            tree(&deep),
            "drsh::surface::too_big",
            "the view() of the app `bad` gave a tree that is refused: the node at root",
        ),
        (
            tree(r#"{ type: "column", id: "many", children: Array.from({ length: 1200 }, (_, i) => ({ type: "text", id: `t${i}`, text: "x" })) }"#),
            "drsh::surface::too_big",
            "the view() of the app `bad` gave a tree that is refused: the surface has more than 1000 nodes",
        ),
        (
            tree(r#"{ type: "text", id: "t", text: "x".repeat(5000) }"#),
            "drsh::surface::too_big",
            "the view() of the app `bad` gave a tree that is refused: the `text` of the text at root has 5000 bytes of text, and a surface text may have at most 4096",
        ),
        (
            r#"{ surface: "surface/2", root: { type: "text", id: "t", text: "x" } }"#.to_owned(),
            "drsh::surface::version",
            "the view() of the app `bad` gave a tree that is refused: the surface is `surface/2`, and this shell draws only `surface/1`",
        ),
        (
            r#"{ surface: "surface/1" }"#.to_owned(),
            "drsh::surface::not_a_surface",
            "the view() of the app `bad` gave a tree that is refused: the surface has no `root` node",
        ),
        (
            r#"{ surface: "surface/1", script: "alert(1)", root: { type: "text", id: "t", text: "x" } }"#.to_owned(),
            "drsh::surface::bad_prop",
            "the view() of the app `bad` gave a tree that is refused: the surface has the field `script`",
        ),
        (
            "42".to_owned(),
            "drsh::surface::not_a_surface",
            "the view() of the app `bad` returned int; a view returns a surface/1 tree",
        ),
        (
            r#"{ type: "text", id: "t", text: "x" }"#.to_owned(),
            "drsh::surface::not_a_surface",
            "the view() of the app `bad` returned record; a view returns a surface/1 tree",
        ),
        (
            r#""<script>alert(1)</script>""#.to_owned(),
            "drsh::surface::html",
            "the view() of the app `bad` gave a tree that is refused: the view holds raw HTML",
        ),
    ];
    for (view, name, message) in &cases {
        dream.install_app("bad", &hostile(view))?;
        fails(&mut term, "run bad", name, message)?;
        ok(&mut term, "ps | where kind == app | length", "0")?;
    }
    assert!(
        !term.controls().iter().any(|c| c.contains("app:bad")),
        "a refused tree reached the page: {:?}",
        term.controls()
    );
    Ok(())
}

#[test]
fn table_interactive_shows_markup_and_script_file_names_as_text() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    out(
        &mut term,
        "\"x\" | save \"a<b.txt\"; \"x\" | save \"javascript:x\"",
    )?;
    ok(
        &mut term,
        "ls | table --interactive",
        "opened `table` in the pane beside the terminal",
    )?;
    let surface = surface_of(&mut term, "line:1")?;
    let rows = nodes(&surface)["table"]["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let names: Vec<&Value> = rows.iter().map(|row| &row[0]).collect();
    assert_eq!(names, [&json!("a<b.txt"), &json!("javascript:x")]);
    fails(
        &mut term,
        "{ surface: \"surface/1\", root: { type: \"text\", id: \"t\", text: \"a<b\" } }",
        "drsh::surface::html",
        "the `text` of the text at root holds raw HTML",
    )?;
    Ok(())
}
