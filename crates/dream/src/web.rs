//! The page assets in `web/`: embedded in the binary, or with `--dev` read
//! from the source tree with a reload channel at `/__dream/reload`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::broadcast;

/// The dev-only WebSocket that sends `reload` when a file in `web/` changes.
const RELOAD_PATH: &str = "/__dream/reload";

/// Added before `</body>` in dev mode. It reloads on a change, and after the
/// server comes back from a restart (`just dev` restarts on Rust changes).
const RELOAD_SCRIPT: &str = "<script>
(() => {
  const connect = (reloadOnOpen) => {
    const ws = new WebSocket(`ws://${location.host}/__dream/reload`);
    ws.onopen = () => { if (reloadOnOpen) location.reload(); };
    ws.onmessage = () => location.reload();
    ws.onclose = () => setTimeout(() => connect(true), 500);
  };
  connect(false);
})();
</script>
";

#[derive(rust_embed::Embed)]
#[folder = "../../web/"]
struct Embedded;

/// Where page assets come from.
pub enum Assets {
    Embedded,
    Dev(Box<Dev>),
}

pub struct Dev {
    dir: PathBuf,
    reload: broadcast::Sender<()>,
    // Watching stops when this drops, so it lives as long as the server.
    _watcher: RecommendedWatcher,
}

impl Assets {
    /// Serve the `web/` files embedded in the binary.
    pub fn embedded() -> Assets {
        Assets::Embedded
    }

    /// Serve `web/` from the source tree this binary was built from, and
    /// watch it for changes.
    #[allow(
        clippy::disallowed_methods,
        reason = "--dev serves web/ from the source tree, not DREAM_HOME"
    )]
    pub fn dev() -> Result<Assets, String> {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("web");
        let dir = source.canonicalize().map_err(|e| {
            format!(
                "--dev serves web/ from the source tree, but {} is missing: {e}",
                source.display()
            )
        })?;
        let (reload, _) = broadcast::channel(16);
        let sender = reload.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                    )
                {
                    // Fails only when no page is connected, which is fine.
                    let _ = sender.send(());
                }
            })
            .map_err(|e| format!("cannot watch {}: {e}", dir.display()))?;
        watcher
            .watch(&dir, RecursiveMode::Recursive)
            .map_err(|e| format!("cannot watch {}: {e}", dir.display()))?;
        Ok(Assets::Dev(Box::new(Dev {
            dir,
            reload,
            _watcher: watcher,
        })))
    }

    /// Routes for the page assets, plus the reload channel in dev mode.
    pub fn router(self) -> Router {
        let dev = matches!(self, Assets::Dev(_));
        let router = Router::new();
        let router = if dev {
            router.route(RELOAD_PATH, get(reload))
        } else {
            router
        };
        router.fallback(asset).with_state(Arc::new(self))
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "--dev serves web/ from the source tree, not DREAM_HOME"
    )]
    async fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Assets::Embedded => Embedded::get(path).map(|file| file.data.into_owned()),
            Assets::Dev(dev) => {
                let file = path.split('/').fold(dev.dir.clone(), |p, s| p.join(s));
                tokio::fs::read(file).await.ok()
            }
        }
    }
}

/// Every response says that no other site may frame Dream's page. A framed
/// page would pass the terminal's own-page check.
pub async fn refuse_framing(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static("frame-ancestors 'none'"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    response
}

/// Serve a file from `web/`. `/` and paths ending in `/` serve `index.html`.
async fn asset(State(assets): State<Arc<Assets>>, uri: Uri) -> Response {
    let mut path = uri.path().trim_start_matches('/').to_owned();
    if path.is_empty() || path.ends_with('/') {
        path.push_str("index.html");
    }
    // Only plain names: no `..`, no drive letters, no backslashes.
    let safe = path
        .split('/')
        .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(['\\', ':']));
    let Some(mut body) = (if safe { assets.read(&path).await } else { None }) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let kind = content_type(&path);
    if matches!(*assets, Assets::Dev(_)) && kind.starts_with("text/html") {
        body = inject_reload(&body);
    }
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}

fn inject_reload(html: &[u8]) -> Vec<u8> {
    let html = String::from_utf8_lossy(html);
    let at = html.rfind("</body>").unwrap_or(html.len());
    format!("{}{RELOAD_SCRIPT}{}", &html[..at], &html[at..]).into_bytes()
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn reload(State(assets): State<Arc<Assets>>, upgrade: WebSocketUpgrade) -> Response {
    let Assets::Dev(dev) = &*assets else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // Subscribe before the upgrade, so a change right after the handshake
    // is not missed.
    let changes = dev.reload.subscribe();
    upgrade.on_upgrade(move |socket| push_reloads(socket, changes))
}

async fn push_reloads(mut socket: WebSocket, mut changes: broadcast::Receiver<()>) {
    loop {
        tokio::select! {
            change = changes.recv() => {
                if matches!(change, Err(broadcast::error::RecvError::Closed)) {
                    break;
                }
                // A lagged receiver missed events, which still means "reload".
                if socket.send(Message::Text("reload".into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                if !matches!(incoming, Some(Ok(_))) {
                    break;
                }
            }
        }
    }
}
