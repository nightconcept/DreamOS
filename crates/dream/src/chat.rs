// docs/decisions/0008-claude-code-outside-through-ports.md

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Map, Value as Json, json};
use tokio::sync::{broadcast, mpsc};

/// The page's chat socket.
pub const PAGE_PATH: &str = "/ws/chat";

/// The host bridge's socket (`dream chat`).
pub const BRIDGE_PATH: &str = "/ws/chat/bridge";

/// The longest message the page may say, in bytes: the shell's line limit.
pub const MAX_SAY: usize = 64 * 1024;

/// The longest text in one event; the bridge cuts longer text to this.
pub const MAX_TEXT: usize = 64 * 1024;

const MAX_PAGE_FRAME: usize = 2 * MAX_SAY;

const MAX_BRIDGE_FRAME: usize = 1024 * 1024;

const KEPT_EVENTS: usize = 1000;

const LIVE_BACKLOG: usize = 256;

const SAYS_WAITING: usize = 64;

const NO_SESSION: &str =
    "No Claude Code session is attached. Run `dream chat` on the host to start one.";

/// The chat's shared state: the transcript, the pages that watch it and
/// the one bridge that may be attached.
pub struct Chat {
    token: String,
    state: Mutex<Shared>,
    live: broadcast::Sender<String>,
}

struct Shared {
    log: VecDeque<String>,
    bridge: Option<mpsc::Sender<String>>,
    model: Option<String>,
    busy: bool,
    repo: Option<String>,
}

/// The chat routes, with the bearer `token` that the bridge must send.
pub fn router(token: String) -> Router {
    let (live, _) = broadcast::channel(LIVE_BACKLOG);
    let chat = Arc::new(Chat {
        token,
        state: Mutex::new(Shared {
            log: VecDeque::new(),
            bridge: None,
            model: None,
            busy: false,
            repo: None,
        }),
        live,
    });
    Router::new()
        .route(PAGE_PATH, get(page))
        .route(BRIDGE_PATH, get(bridge))
        .with_state(chat)
}

async fn page(
    State(chat): State<Arc<Chat>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Err(why) = crate::guard::own_page(&headers) {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    upgrade
        .max_message_size(MAX_PAGE_FRAME)
        .on_upgrade(move |socket| chat.serve_page(socket))
}

async fn bridge(
    State(chat): State<Arc<Chat>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Err(why) = crate::guard::agent(&headers) {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    if !crate::rpc::authorized(&headers, &chat.token) {
        return (
            StatusCode::UNAUTHORIZED,
            "unauthorized: send the token in DREAM_HOME/token as `Authorization: Bearer <token>`",
        )
            .into_response();
    }
    let repo = match repo_of(&headers) {
        Ok(repo) => repo,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let Some(attached) = Attached::new(&chat, repo) else {
        return (
            StatusCode::CONFLICT,
            "a Claude Code session is already attached to this Dream (another `dream chat`)",
        )
            .into_response();
    };
    upgrade
        .max_message_size(MAX_BRIDGE_FRAME)
        .on_upgrade(move |socket| attached.serve(socket))
}

impl Chat {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn serve_page(self: Arc<Self>, mut socket: WebSocket) {
        let (replay, mut live) = {
            let shared = self.shared();
            let mut replay: Vec<String> = shared.log.iter().cloned().collect();
            replay.push(status(&shared).to_string());
            (replay, self.live.subscribe())
        };
        for event in replay {
            if socket.send(Message::Text(event.into())).await.is_err() {
                return;
            }
        }
        loop {
            tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(answer) = self.said(text.as_str())
                            && socket.send(Message::Text(answer.to_string().into())).await.is_err()
                        {
                            return;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    Some(Ok(_)) => {}
                },
                event = live.recv() => match event {
                    Ok(event) => {
                        if socket.send(Message::Text(event.into())).await.is_err() {
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = socket.send(Message::Close(None)).await;
                        return;
                    }
                },
            }
        }
    }

    fn said(&self, message: &str) -> Option<Json> {
        let refused = |text: &str| Some(json!({ "type": "error", "text": text }));
        let Ok(Json::Object(message)) = serde_json::from_str::<Json>(message) else {
            return refused("The chat box sends {\"type\": \"say\", \"text\": \"...\"}.");
        };
        let (Some("say"), Some(text)) = (
            message.get("type").and_then(Json::as_str),
            message.get("text").and_then(Json::as_str),
        ) else {
            return refused("The chat box sends {\"type\": \"say\", \"text\": \"...\"}.");
        };
        if text.trim().is_empty() {
            return None;
        }
        if text.len() > MAX_SAY {
            return refused(&format!(
                "The message is longer than {MAX_SAY} bytes (the limit)."
            ));
        }
        let mut shared = self.shared();
        let Some(bridge) = shared.bridge.clone() else {
            return refused(NO_SESSION);
        };
        let say = json!({ "type": "say", "text": text }).to_string();
        if bridge.try_send(say).is_err() {
            return refused("Claude Code has too many messages waiting. Wait for a reply.");
        }
        self.record(&mut shared, &json!({ "type": "user", "text": text }));
        shared.busy = true;
        self.announce(&shared);
        None
    }

    fn record(&self, shared: &mut Shared, event: &Json) {
        let text = event.to_string();
        if shared.log.len() >= KEPT_EVENTS {
            shared.log.pop_front();
        }
        shared.log.push_back(text.clone());
        let _ = self.live.send(text);
    }

    fn announce(&self, shared: &Shared) {
        let _ = self.live.send(status(shared).to_string());
    }
}

const MAX_REPO: usize = 4096;

/// Whether `text` reads as it is: no control character and no invisible
/// format character (bidi overrides and isolates, zero-width marks), so a
/// checkout's name in the box cannot pose as another.
pub fn is_plain_label(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{00AD}'
                    | '\u{061C}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
            )
    })
}

fn repo_of(headers: &HeaderMap) -> Result<Option<String>, &'static str> {
    let Some(value) = headers.get(crate::claude::REPO_HEADER) else {
        return Ok(None);
    };
    match std::str::from_utf8(value.as_bytes()) {
        Ok(repo) if !repo.is_empty() && repo.len() <= MAX_REPO && is_plain_label(repo) => {
            Ok(Some(repo.to_owned()))
        }
        _ => Err("Dream-Chat-Repo must name the checkout in plain text"),
    }
}

fn status(shared: &Shared) -> Json {
    json!({
        "type": "status",
        "attached": shared.bridge.is_some(),
        "model": shared.model,
        "busy": shared.busy,
        "repo": shared.repo,
    })
}

struct Attached {
    chat: Arc<Chat>,
    says: mpsc::Receiver<String>,
    joined: bool,
}

impl Attached {
    fn new(chat: &Arc<Chat>, repo: Option<String>) -> Option<Attached> {
        let mut shared = chat.shared();
        if shared.bridge.is_some() {
            return None;
        }
        let (send, says) = mpsc::channel(SAYS_WAITING);
        shared.bridge = Some(send);
        shared.repo = repo;
        Some(Attached {
            chat: Arc::clone(chat),
            says,
            joined: false,
        })
    }

    async fn serve(mut self, mut socket: WebSocket) {
        {
            let mut shared = self.chat.shared();
            let joined = json!({ "type": "joined", "repo": shared.repo });
            self.chat.record(&mut shared, &joined);
            self.chat.announce(&shared);
        }
        self.joined = true;
        loop {
            tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(Message::Text(text))) => self.shown(text.as_str()),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    Some(Ok(_)) => {}
                },
                say = self.says.recv() => match say {
                    Some(say) => {
                        if socket.send(Message::Text(say.into())).await.is_err() {
                            return;
                        }
                    }
                    None => return,
                },
            }
        }
    }

    fn shown(&self, text: &str) {
        let Some(event) = bridge_event(text) else {
            return;
        };
        let mut shared = self.chat.shared();
        let changes_status = match event["type"].as_str() {
            Some("session") => {
                shared.model = event["model"].as_str().map(str::to_owned);
                true
            }
            Some("done") => {
                shared.busy = false;
                true
            }
            _ => false,
        };
        self.chat.record(&mut shared, &event);
        if changes_status {
            self.chat.announce(&shared);
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        let mut shared = self.chat.shared();
        shared.bridge = None;
        shared.model = None;
        shared.busy = false;
        shared.repo = None;
        if self.joined {
            self.chat.record(&mut shared, &json!({ "type": "left" }));
        }
        self.chat.announce(&shared);
    }
}

fn bridge_event(text: &str) -> Option<Json> {
    let Ok(Json::Object(event)) = serde_json::from_str::<Json>(text) else {
        return None;
    };
    let kind = event.get("type").and_then(Json::as_str)?;
    let fields: &[(&str, Field)] = match kind {
        "session" => &[("model", Field::Text), ("tools", Field::Names)],
        "text" | "error" | "note" => &[("text", Field::Text)],
        "tool" => &[
            ("id", Field::Text),
            ("name", Field::Text),
            ("input", Field::Any),
        ],
        "result" => &[
            ("id", Field::Text),
            ("text", Field::Text),
            ("error", Field::Flag),
        ],
        "done" => &[("error", Field::Flag), ("text", Field::Text)],
        _ => return None,
    };
    let mut kept = Map::new();
    kept.insert("type".to_owned(), json!(kind));
    for (name, field) in fields {
        if let Some(value) = event.get(*name).and_then(|value| field.kept(value)) {
            kept.insert((*name).to_owned(), value);
        }
    }
    Some(Json::Object(kept))
}

enum Field {
    Text,
    Flag,
    Names,
    Any,
}

impl Field {
    fn kept(&self, value: &Json) -> Option<Json> {
        match (self, value) {
            (Field::Text, Json::String(text)) => Some(json!(cut(text))),
            (Field::Flag, Json::Bool(flag)) => Some(json!(flag)),
            (Field::Names, Json::Array(names)) => Some(Json::Array(
                names
                    .iter()
                    .filter_map(Json::as_str)
                    .map(|name| json!(cut(name)))
                    .collect(),
            )),
            (Field::Any, value) if value.to_string().len() <= MAX_TEXT => Some(value.clone()),
            (Field::Any, value) => Some(json!(cut(&value.to_string()))),
            _ => None,
        }
    }
}

/// `text` cut to [`MAX_TEXT`] bytes at a character boundary, with a note
/// of how much was cut.
pub fn cut(text: &str) -> String {
    if text.len() <= MAX_TEXT {
        return text.to_owned();
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} more bytes)", &text[..end], text.len() - end)
}
