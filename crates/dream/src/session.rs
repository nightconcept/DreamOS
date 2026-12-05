//! One terminal session: the `/ws/terminal` socket driven through drsh.
//!
//! Text messages are keystrokes. A binary message is a JSON control message;
//! the only one is `{"resize":{"cols":120,"rows":40}}`. The first size comes
//! from the query string: `/ws/terminal?cols=120&rows=40` (80x24 if absent).

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket};
use drsh::{Client, Drsh, Effect, Host, Input, Login, Size, Time};
use tokio::time::Sleep;

/// The `sys` primitives for one session, backed by `DREAM_HOME`.
pub struct DreamHost {
    /// `DREAM_HOME/computers/default`.
    computer: PathBuf,
    size: Size,
}

impl DreamHost {
    pub fn new(computer: PathBuf, size: Size) -> Self {
        DreamHost { computer, size }
    }

    fn last_login_path(&self) -> PathBuf {
        self.computer.join("last-login.json")
    }
}

impl Host for DreamHost {
    fn now(&mut self) -> Time {
        let unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let offset_secs = chrono::Local::now().offset().local_minus_utc();
        Time {
            unix_ms,
            offset_min: offset_secs / 60,
        }
    }

    fn term_size(&mut self) -> Size {
        self.size
    }

    fn shell_config(&mut self) -> Result<Option<String>, String> {
        let path = self.computer.join("config").join("shell.toml");
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn last_login(&mut self) -> Result<Option<Login>, String> {
        let path = self.last_login_path();
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let bad = || format!("{} is not a login record", path.display());
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| bad())?;
        let unix_ms = json["unix_ms"].as_i64().ok_or_else(bad)?;
        let offset_min = json["offset_min"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(bad)?;
        let client = json["client"]
            .as_str()
            .and_then(Client::from_name)
            .ok_or_else(bad)?;
        Ok(Some(Login {
            at: Time {
                unix_ms,
                offset_min,
            },
            client,
        }))
    }

    fn record_login(&mut self, login: &Login) -> Result<(), String> {
        let json = serde_json::json!({
            "unix_ms": login.at.unix_ms,
            "offset_min": login.at.offset_min,
            "client": login.client.name(),
        });
        let path = self.last_login_path();
        fs::write(&path, format!("{json}\n")).map_err(|e| e.to_string())
    }

    fn running_apps(&mut self) -> usize {
        // Apps arrive with the app runtime (F5, F6). Until then none can run.
        0
    }
}

/// Parse `cols` and `rows` from a query string. Missing or bad values keep
/// the default.
pub fn size_from_query(query: Option<&str>) -> Size {
    let mut size = Size::default();
    for pair in query.unwrap_or("").split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let Ok(n) = value.parse::<u16>() else {
            continue;
        };
        match key {
            "cols" if n > 0 => size.cols = n,
            "rows" if n > 0 => size.rows = n,
            _ => {}
        }
    }
    size
}

/// The size in a binary control message, if it is a resize.
fn resize(bytes: &[u8]) -> Option<Size> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let cell = |key: &str| {
        json["resize"][key]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
    };
    Some(Size {
        cols: cell("cols")?,
        rows: cell("rows")?,
    })
}

/// Run one session until the socket closes.
pub async fn run(mut socket: WebSocket, mut host: DreamHost) {
    let mut timer: Option<(u64, Pin<Box<Sleep>>)> = None;
    let stamp = env!("DREAM_BUILD_STAMP");
    let start = Input::Start {
        client: Client::Browser,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        stamp: (!stamp.is_empty()).then(|| stamp.to_owned()),
    };
    let (mut state, effects) = Drsh::update(Drsh::init(), start, &mut host);
    if apply(&mut socket, &mut timer, effects).await.is_err() {
        return;
    }
    loop {
        let input = tokio::select! {
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => Input::Keys(text.as_str().to_owned()),
                Some(Ok(Message::Binary(bytes))) => {
                    if let Some(size) = resize(&bytes) {
                        host.size = size;
                    }
                    continue;
                }
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return,
            },
            id = async {
                match timer.as_mut() {
                    Some((id, sleep)) => {
                        sleep.as_mut().await;
                        *id
                    }
                    None => std::future::pending().await,
                }
            } => {
                timer = None;
                Input::Timer(id)
            }
        };
        let effects;
        (state, effects) = Drsh::update(state, input, &mut host);
        if apply(&mut socket, &mut timer, effects).await.is_err() {
            return;
        }
    }
}

async fn apply(
    socket: &mut WebSocket,
    timer: &mut Option<(u64, Pin<Box<Sleep>>)>,
    effects: Vec<Effect>,
) -> Result<(), axum::Error> {
    for effect in effects {
        match effect {
            Effect::Output(text) => socket.send(Message::Text(text.into())).await?,
            Effect::Timer { id, after_ms } => {
                *timer = Some((
                    id,
                    Box::pin(tokio::time::sleep(Duration::from_millis(after_ms))),
                ));
            }
        }
    }
    Ok(())
}
