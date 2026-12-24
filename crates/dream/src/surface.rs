use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use drsh::{UiEvent, UiEventKind};
use serde_json::{Map, Value as Json, json};
use tokio::sync::watch;

/// The longest value of an input that a UI event may carry, in bytes.
pub const MAX_EVENT_VALUE: usize = 64 * 1024;

/// The surfaces of the running apps, which every page shows.
pub struct Board {
    apps: Mutex<BTreeMap<String, Json>>,
    changed: watch::Sender<u64>,
}

impl Default for Board {
    fn default() -> Self {
        Board {
            apps: Mutex::new(BTreeMap::new()),
            changed: watch::channel(0).0,
        }
    }
}

impl Board {
    /// Show `tree` as the surface of `app`.
    pub fn publish(&self, app: &str, tree: Json) {
        let mut apps = self.apps.lock().unwrap_or_else(PoisonError::into_inner);
        if apps.get(app) == Some(&tree) {
            return;
        }
        apps.insert(app.to_owned(), tree);
        drop(apps);
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// The app stopped: its surface closes.
    pub fn close(&self, app: &str) {
        let mut apps = self.apps.lock().unwrap_or_else(PoisonError::into_inner);
        if apps.remove(app).is_none() {
            return;
        }
        drop(apps);
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// A wake-up for each change of the board.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn snapshot(&self) -> BTreeMap<String, Json> {
        self.apps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[derive(Clone, PartialEq)]
struct Flat {
    root: String,
    nodes: BTreeMap<String, Json>,
}

fn flatten(tree: &Json) -> Flat {
    let mut nodes = BTreeMap::new();
    let root = node_id(tree);
    let mut todo = vec![tree];
    while let Some(node) = todo.pop() {
        let Some(fields) = node.as_object() else {
            continue;
        };
        let mut flat = Map::new();
        for (key, value) in fields {
            if key == "children" {
                let children = value.as_array().map(Vec::as_slice).unwrap_or_default();
                flat.insert(
                    key.clone(),
                    Json::Array(children.iter().map(|c| Json::String(node_id(c))).collect()),
                );
                todo.extend(children.iter());
            } else {
                flat.insert(key.clone(), value.clone());
            }
        }
        nodes.insert(node_id(node), Json::Object(flat));
    }
    Flat { root, nodes }
}

fn node_id(node: &Json) -> String {
    node.get("id")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

const APP: &str = "app:";

/// What one page was sent of the surfaces, to send it only what changed.
#[derive(Default)]
pub struct Pane {
    sent: BTreeMap<String, Flat>,
    lines: u64,
}

impl Pane {
    /// The messages that bring the page up to the board.
    pub fn sync(&mut self, board: &Board) -> Vec<String> {
        let apps = board.snapshot();
        let mut out = Vec::new();
        let gone: Vec<String> = self
            .sent
            .keys()
            .filter(|key| {
                key.strip_prefix(APP)
                    .is_some_and(|app| !apps.contains_key(app))
            })
            .cloned()
            .collect();
        for key in gone {
            self.sent.remove(&key);
            out.push(json!({ "surface": { "key": key, "closed": true } }).to_string());
        }
        for (app, tree) in &apps {
            let key = format!("{APP}{app}");
            let flat = flatten(tree);
            if let Some(message) = self.changes(&key, Some(app), app, flat) {
                out.push(message);
            }
        }
        out
    }

    /// The message that opens a surface a line gave, in a tab of its own.
    pub fn open_line(&mut self, title: &str, tree: &Json) -> Option<String> {
        self.lines = self.lines.wrapping_add(1);
        let key = format!("line:{}", self.lines);
        self.changes(&key, None, title, flatten(tree))
    }

    /// The message that shows the error of `app`'s view or UI event.
    pub fn failed(app: &str, name: &str, message: &str) -> String {
        json!({ "surface": {
            "key": format!("{APP}{app}"),
            "app": app,
            "title": app,
            "error": { "name": name, "message": message },
        }})
        .to_string()
    }

    fn changes(&mut self, key: &str, app: Option<&str>, title: &str, flat: Flat) -> Option<String> {
        let old = self.sent.get(key);
        if old == Some(&flat) {
            return None;
        }
        let full = old.is_none_or(|old| old.root != flat.root);
        let base = old.filter(|_| !full);
        let nodes: Vec<&Json> = flat
            .nodes
            .iter()
            .filter(|(id, node)| base.and_then(|b| b.nodes.get(*id)) != Some(*node))
            .map(|(_, node)| node)
            .collect();
        let removed: Vec<&String> = base
            .map(|b| {
                b.nodes
                    .keys()
                    .filter(|id| !flat.nodes.contains_key(*id))
                    .collect()
            })
            .unwrap_or_default();
        let message = json!({ "surface": {
            "key": key,
            "app": app,
            "title": title,
            "full": full,
            "root": flat.root,
            "nodes": nodes,
            "removed": removed,
        }})
        .to_string();
        self.sent.insert(key.to_owned(), flat);
        Some(message)
    }
}

/// The UI event in a binary message from the page, if it is one that is
/// well formed: `{"event":{"app","id","type","value"?}}`.
pub fn event(message: &Json) -> Option<UiEvent> {
    let event = message.get("event")?.as_object()?;
    let app = event.get("app")?.as_str()?;
    let id = event.get("id")?.as_str()?;
    let kind = match event.get("type")?.as_str()? {
        "click" => UiEventKind::Click,
        "change" => UiEventKind::Change,
        "submit" => UiEventKind::Submit,
        _ => return None,
    };
    let value = match event.get("value") {
        None | Some(Json::Null) => None,
        Some(Json::String(value)) if value.len() <= MAX_EVENT_VALUE => Some(value.clone()),
        Some(_) => return None,
    };
    let good_id = !id.is_empty()
        && id.len() <= drsh::surface::MAX_ID
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if !drsh::is_app_name(app) || !good_id {
        return None;
    }
    if (kind == UiEventKind::Click) != value.is_none() {
        return None;
    }
    Some(UiEvent {
        app: app.to_owned(),
        id: id.to_owned(),
        kind,
        value,
    })
}
