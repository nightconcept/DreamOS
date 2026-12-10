//! Audit records: who asked the system to do what.
//!
//! - Each input that can run a line is journaled before it runs, as a
//!   [`Record`]: its kind and its data. An agent's call names its principal
//!   (`by`, decision 0010), its method and its params.
//! - Each syscall that the kernel's dispatch denies (the process lacks its
//!   capability) is kept as a [`Denial`], the newest [`MAX_DENIALS`].

use std::collections::VecDeque;

use crate::abi::{Cap, Client, Input, Request, Syscall, Time};

/// The journal form of one input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// `start`, `keys`, `timer`, `rpc` or `event`.
    pub kind: &'static str,
    pub data: String,
}

/// The audit record of `input`, if it can run a line: a session start,
/// keys with an Enter, a timer, or an agent's call. Keys with no Enter
/// only edit the line, and are not journaled.
pub fn record(input: &Input) -> Option<Record> {
    let (kind, data) = match input {
        Input::Start { client, .. } => ("start", client.name().to_owned()),
        Input::Keys(keys) if keys.contains(['\r', '\n']) => ("keys", keys.clone()),
        Input::Keys(_) => return None,
        Input::Timer(id) => ("timer", id.to_string()),
        Input::Request(request) => ("rpc", request_record(request)),
        Input::Event(event) => ("event", event_record(event)),
    };
    Some(Record { kind, data })
}

fn event_record(event: &crate::abi::UiEvent) -> String {
    let mut record = serde_json::Map::new();
    record.insert("by".to_owned(), Client::Browser.name().into());
    record.insert("app".to_owned(), event.app.clone().into());
    record.insert("id".to_owned(), event.id.clone().into());
    record.insert("type".to_owned(), event.kind.name().into());
    if let Some(value) = &event.value {
        record.insert("value".to_owned(), value.clone().into());
    }
    serde_json::Value::Object(record).to_string()
}

fn request_record(request: &Request) -> String {
    let (method, params) = match request {
        Request::Run(line) => ("shell.run", serde_json::json!({ "line": line })),
        Request::Read(path) => ("fs.read", serde_json::json!({ "path": path })),
        Request::Write { path, text } => (
            "fs.write",
            serde_json::json!({ "path": path, "text": text }),
        ),
        Request::List(path) => ("fs.list", serde_json::json!({ "path": path })),
        Request::Remove { path, recursive } => (
            "fs.remove",
            serde_json::json!({ "path": path, "recursive": recursive }),
        ),
        Request::Info => ("sys.info", serde_json::json!({})),
        Request::AppSend { app, msg } => {
            ("app.send", serde_json::json!({ "app": app, "msg": msg }))
        }
        Request::AppState(app) => ("app.state", serde_json::json!({ "app": app })),
    };
    serde_json::json!({ "by": Client::Agent.name(), "method": method, "params": params })
        .to_string()
}

/// One denied syscall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Denial {
    pub at: Time,
    /// The process that made the call.
    pub process: u64,
    pub call: Syscall,
    /// The capability it lacked.
    pub cap: Cap,
}

/// The most denials kept: the newest.
pub const MAX_DENIALS: usize = 1000;

/// The denials, oldest first.
#[derive(Default)]
pub struct Denials(VecDeque<Denial>);

impl Denials {
    /// Keep `denial`, and drop the oldest past [`MAX_DENIALS`].
    pub fn push(&mut self, denial: Denial) {
        if self.0.len() >= MAX_DENIALS {
            self.0.pop_front();
        }
        self.0.push_back(denial);
    }

    /// The denials kept, oldest first.
    pub fn list(&self) -> Vec<Denial> {
        self.0.iter().copied().collect()
    }
}
