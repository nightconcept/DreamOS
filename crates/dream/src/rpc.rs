use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use drsh::Request;
use serde_json::{Map, Value as Json, json};

use crate::session::{self, AgentError, AgentSlot, Computer};
use crate::swap::{Refused, Staged};
use crate::upgrade::Upgrades;
use dream_kernel::swap::Part;

/// The largest request body: a file at the filesystem's limit, with every
/// byte escaped in JSON (`\u0000` is 6 bytes), and room for the rest.
pub const MAX_BODY: usize = 6 * dream_kernel::fs::MAX_FILE as usize + 64 * 1024;

/// The most calls in one batch.
pub const MAX_BATCH: usize = 64;

pub(crate) const PARSE_ERROR: i64 = -32700;
pub(crate) const INVALID_REQUEST: i64 = -32600;
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
pub(crate) const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
pub(crate) const SHELL_ERROR: i64 = -32000;
const UNAUTHORIZED: i64 = -32001;
const FORBIDDEN: i64 = -32002;
const FULL: i64 = -32003;
const NOT_ADMIN: i64 = -32004;
const REFUSED: i64 = -32005;

/// The header that holds the administrator key (PRD S-05).
pub const ADMIN_HEADER: &str = "dream-admin";

/// The port's kernel and shell operations (F9-04): not shell lines, but
/// calls to the supervisor, each with its params.
pub const KERNEL_METHODS: [(&str, &[&str]); 3] = [
    (
        "kernel.stage",
        &["wasm", "receipt", "module", "signature", "override"],
    ),
    ("kernel.status", &[]),
    ("kernel.rollback", &["module"]),
];

/// The port's supervisor operations (F9-06), each with its params.
pub const SUPERVISOR_METHODS: [(&str, &[&str]); 2] = [
    ("supervisor.upgrade", &["binary", "receipt"]),
    ("supervisor.status", &[]),
];

const METHODS: [(&str, &[&str]); 8] = [
    ("shell.run", &["line"]),
    ("fs.read", &["path"]),
    ("fs.write", &["path", "text"]),
    ("fs.list", &["path"]),
    ("fs.remove", &["path", "recursive"]),
    ("sys.info", &[]),
    ("app.send", &["app", "msg"]),
    ("app.state", &["app"]),
];

/// The agent port's shared state: the computer, the token, and the one
/// agents' session that `/rpc` and `/mcp` both run their calls in.
pub struct Rpc {
    computer: Arc<Computer>,
    token: String,
    agent: AgentSlot,
    upgrades: Upgrades,
}

/// The agent port: `/rpc` (JSON-RPC 2.0) and `/mcp` (MCP Streamable HTTP),
/// for `computer`, with the bearer `token`.
/// `upgrades` carries out `supervisor.upgrade`.
pub fn router(computer: Arc<Computer>, token: String, upgrades: Upgrades) -> Router {
    let rpc = Arc::new(Rpc {
        computer,
        token,
        agent: AgentSlot::default(),
        upgrades,
    });
    Router::new()
        .route("/rpc", post(handle))
        .route(crate::hello::PATH, post(hello))
        .route(
            crate::mcp::PATH,
            post(crate::mcp::handle)
                .get(crate::mcp::not_allowed)
                .delete(crate::mcp::not_allowed),
        )
        .with_state(rpc)
}

async fn handle(State(rpc): State<Arc<Rpc>>, request: axum::extract::Request) -> Response {
    match rpc.admit(request).await {
        Ok((bytes, admin)) => rpc.body(&bytes, admin).await,
        Err(refused) => refused,
    }
}

const HELLO_BODY: usize = 1024;

async fn hello(State(rpc): State<Arc<Rpc>>, request: axum::extract::Request) -> Response {
    let (parts, body) = request.into_parts();
    if let Err(why) = crate::guard::agent(&parts.headers) {
        return refuse(StatusCode::FORBIDDEN, FORBIDDEN, why);
    }
    if !is_json(&parts.headers) {
        return refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            INVALID_REQUEST,
            "the request must be JSON, with `Content-Type: application/json`",
        );
    }
    let asked = axum::body::to_bytes(body, HELLO_BODY)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
        .and_then(|json| json.get("nonce").and_then(Json::as_str).map(str::to_owned))
        .filter(|nonce| crate::hello::is_nonce(nonce));
    let Some(client) = asked else {
        return refuse(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST,
            "send {\"nonce\": <64 lowercase hex digits>}",
        );
    };
    let server = match crate::hello::nonce() {
        Ok(nonce) => nonce,
        Err(why) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_ERROR, &why),
    };
    let proof = crate::hello::proof(&rpc.token, &client, &server);
    reply(&json!({ "nonce": server, "proof": proof }))
}

impl Rpc {
    /// The guards of the agent port, in order: no web page and a local
    /// `Host` (403), the token (401), JSON (415), the size limit (413).
    /// The body, and whether the request shows the administrator key; or
    /// the response that refuses the request.
    pub async fn admit(&self, request: axum::extract::Request) -> Result<(Bytes, bool), Response> {
        let (parts, body) = request.into_parts();
        if let Err(why) = crate::guard::agent(&parts.headers) {
            return Err(refuse(StatusCode::FORBIDDEN, FORBIDDEN, why));
        }
        if !authorized(&parts.headers, &self.token) {
            return Err(unauthorized());
        }
        if !is_json(&parts.headers) {
            return Err(refuse(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                INVALID_REQUEST,
                "the request must be JSON, with `Content-Type: application/json`",
            ));
        }
        let too_big = || {
            refuse(
                StatusCode::PAYLOAD_TOO_LARGE,
                INVALID_REQUEST,
                &format!("the request is larger than {MAX_BODY} bytes (the limit)"),
            )
        };
        let declared = parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if declared.is_some_and(|n| n > MAX_BODY as u64) {
            return Err(too_big());
        }
        let admin = self.computer.swaps().is_admin(
            parts
                .headers
                .get(ADMIN_HEADER)
                .and_then(|v| v.to_str().ok())
                .map(str::trim),
        );
        axum::body::to_bytes(body, MAX_BODY)
            .await
            .map(|bytes| (bytes, admin))
            .map_err(|_| too_big())
    }
}

fn unauthorized() -> Response {
    let mut response = refuse(
        StatusCode::UNAUTHORIZED,
        UNAUTHORIZED,
        "unauthorized: send the token in DREAM_HOME/token as `Authorization: Bearer <token>`",
    );
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static("Bearer realm=\"dream\""),
    );
    response
}

impl Rpc {
    async fn body(&self, bytes: &Bytes, admin: bool) -> Response {
        let json: Json = match serde_json::from_slice(bytes) {
            Ok(json) => json,
            Err(e) => {
                return reply(&error(&Json::Null, PARSE_ERROR, &format!("not JSON: {e}")));
            }
        };
        match json {
            Json::Array(calls) if calls.is_empty() => {
                reply(&error(&Json::Null, INVALID_REQUEST, "the batch is empty"))
            }
            Json::Array(calls) if calls.len() > MAX_BATCH => reply(&error(
                &Json::Null,
                INVALID_REQUEST,
                &format!("the batch has more than {MAX_BATCH} calls (the limit)"),
            )),
            Json::Array(calls) => {
                let mut replies = Vec::new();
                for call in calls {
                    replies.extend(self.one(call, admin).await);
                }
                if replies.is_empty() {
                    StatusCode::NO_CONTENT.into_response()
                } else {
                    reply(&Json::Array(replies))
                }
            }
            call => match self.one(call, admin).await {
                Some(answer) => reply(&answer),
                None => StatusCode::NO_CONTENT.into_response(),
            },
        }
    }

    async fn one(&self, call: Json, admin: bool) -> Option<Json> {
        let Json::Object(call) = call else {
            return Some(error(
                &Json::Null,
                INVALID_REQUEST,
                "a call must be a JSON object",
            ));
        };
        let id = call.get("id").cloned();
        let shown_id = match &id {
            None => Json::Null,
            Some(id @ (Json::Null | Json::String(_) | Json::Number(_))) => id.clone(),
            Some(_) => {
                return Some(error(
                    &Json::Null,
                    INVALID_REQUEST,
                    "`id` must be a string, a number or null",
                ));
            }
        };
        if call.get("jsonrpc") != Some(&json!("2.0")) {
            return Some(error(
                &shown_id,
                INVALID_REQUEST,
                "`jsonrpc` must be \"2.0\"",
            ));
        }
        let Some(Json::String(method)) = call.get("method") else {
            return Some(error(
                &shown_id,
                INVALID_REQUEST,
                "`method` must be a string",
            ));
        };
        let answer = match supervisor_op(method, call.get("params")) {
            Ok(Some(op)) => self.supervisor(op, admin).await,
            Ok(None) => {
                self.call(method, call.get("params"), admin, &shown_id)
                    .await
            }
            Err((code, message)) => Err(error(&shown_id, code, &message)),
        };
        id.map(|id| match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(mut e) => {
                e["id"] = id;
                e
            }
        })
    }

    async fn call(
        &self,
        method: &str,
        params: Option<&Json>,
        admin: bool,
        shown_id: &Json,
    ) -> Result<Json, Json> {
        match kernel_op(method, method, params) {
            Ok(Some(op)) => self.kernel(op, admin).await,
            Ok(None) => match request(method, method, params) {
                Ok(request) => self.run(request).await,
                Err((code, message)) => Err(error(shown_id, code, &message)),
            },
            Err((code, message)) => Err(error(shown_id, code, &message)),
        }
    }

    async fn supervisor(&self, op: SupervisorOp, admin: bool) -> Result<Json, Json> {
        let done = match op {
            SupervisorOp::Status => Ok(self.upgrades.status()),
            SupervisorOp::Upgrade { binary, receipt } => {
                self.upgrades
                    .upgrade(admin, &binary, receipt, &self.agent)
                    .await
            }
        };
        match done {
            Ok((text, value)) => Ok(json!({ "value": value, "text": text })),
            Err(Refused::NotAdmin(why)) => Err(error(&Json::Null, NOT_ADMIN, &why)),
            Err(Refused::Checks(why)) => Err(error(&Json::Null, REFUSED, &why)),
        }
    }

    /// Run `request` in the agents' session: `{value, text}`, or a
    /// JSON-RPC error object (a shell error has `data: {name, text}`).
    pub async fn run(&self, request: Request) -> Result<Json, Json> {
        match session::call(&self.computer, &self.agent, request).await {
            Ok(Ok(answer)) => Ok(json!({ "value": answer.value, "text": answer.text })),
            Ok(Err(failure)) => {
                let mut e = error(&Json::Null, SHELL_ERROR, &failure.message);
                e["error"]["data"] = json!({ "name": failure.name, "text": failure.text });
                Err(e)
            }
            Err(AgentError::Full) => Err(error(
                &Json::Null,
                FULL,
                &format!(
                    "Dream already has {} sessions open, the most it allows; end one with `kill <id>` (see `ps`)",
                    session::MAX_SESSIONS
                ),
            )),
            Err(AgentError::Ended(why)) => Err(error(&Json::Null, INTERNAL_ERROR, &why)),
        }
    }
}

/// A supervisor operation of the port.
pub enum SupervisorOp {
    Upgrade {
        binary: String,
        receipt: Option<Json>,
    },
    Status,
}

fn receipt_of(called: &str, value: Option<&Json>) -> Result<Option<Json>, (i64, String)> {
    match value {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(text)) => serde_json::from_str(text).map(Some).map_err(|e| {
            (
                INVALID_PARAMS,
                format!("`receipt` of `{called}` is not JSON: {e}"),
            )
        }),
        Some(receipt) => Ok(Some(receipt.clone())),
    }
}

/// The supervisor operation of the RPC `method` with `params`; `None` if
/// the method is not one of [`SUPERVISOR_METHODS`].
pub fn supervisor_op(
    method: &str,
    params: Option<&Json>,
) -> Result<Option<SupervisorOp>, (i64, String)> {
    let Some((_, names)) = SUPERVISOR_METHODS.iter().find(|(name, _)| *name == method) else {
        return Ok(None);
    };
    let params = by_name(method, names, params)?;
    if method == "supervisor.status" {
        return Ok(Some(SupervisorOp::Status));
    }
    let binary = match params.get("binary") {
        Some(Json::String(path)) if !path.is_empty() => path.clone(),
        _ => {
            return Err((
                INVALID_PARAMS,
                format!(
                    "`{method}` needs the param `binary`, the absolute path of the new dream binary on the host"
                ),
            ));
        }
    };
    Ok(Some(SupervisorOp::Upgrade {
        binary,
        receipt: receipt_of(method, params.get("receipt"))?,
    }))
}

/// A kernel or shell operation of the port.
pub enum KernelOp {
    Stage(Staged),
    Status,
    Rollback(Part),
}

fn part_of(called: &str, value: Option<&Json>) -> Result<Part, (i64, String)> {
    match value {
        None | Some(Json::Null) => Ok(Part::Kernel),
        Some(Json::String(s)) if s == "kernel" => Ok(Part::Kernel),
        Some(Json::String(s)) if s == "shell" => Ok(Part::Shell),
        Some(_) => Err((
            INVALID_PARAMS,
            format!("`module` of `{called}` must be \"kernel\" or \"shell\""),
        )),
    }
}

fn base64_of(
    called: &str,
    name: &str,
    value: Option<&Json>,
) -> Result<Option<Vec<u8>>, (i64, String)> {
    use base64::Engine as _;
    match value {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(text)) => base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map(Some)
            .map_err(|e| {
                (
                    INVALID_PARAMS,
                    format!("`{name}` of `{called}` must be base64: {e}"),
                )
            }),
        Some(_) => Err((
            INVALID_PARAMS,
            format!("`{name}` of `{called}` must be a base64 string"),
        )),
    }
}

/// The kernel operation of the RPC `method` with `params`; `None` if the
/// method is not one of [`KERNEL_METHODS`].
pub fn kernel_op(
    method: &str,
    called: &str,
    params: Option<&Json>,
) -> Result<Option<KernelOp>, (i64, String)> {
    let Some((_, names)) = KERNEL_METHODS.iter().find(|(name, _)| *name == method) else {
        return Ok(None);
    };
    let params = by_name(called, names, params)?;
    Ok(Some(match method {
        "kernel.stage" => {
            let wasm = base64_of(called, "wasm", params.get("wasm"))?.ok_or_else(|| {
                (
                    INVALID_PARAMS,
                    format!("`{called}` needs the param `wasm`, the module's bytes in base64"),
                )
            })?;
            let receipt = receipt_of(called, params.get("receipt"))?;
            let override_apps = match params.get("override") {
                None | Some(Json::Null) => None,
                Some(Json::String(text)) => Some(
                    text.split(',')
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .collect(),
                ),
                Some(Json::Array(items)) => Some(
                    items
                        .iter()
                        .map(|item| {
                            item.as_str().map(str::to_owned).ok_or_else(|| {
                                (
                                    INVALID_PARAMS,
                                    format!("`override` of `{called}` must list app names"),
                                )
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                Some(_) => {
                    return Err((
                        INVALID_PARAMS,
                        format!("`override` of `{called}` must list app names"),
                    ));
                }
            };
            KernelOp::Stage(Staged {
                part: part_of(called, params.get("module"))?,
                wasm,
                receipt,
                signature: base64_of(called, "signature", params.get("signature"))?,
                override_apps,
            })
        }
        "kernel.rollback" => KernelOp::Rollback(part_of(called, params.get("module"))?),
        _ => KernelOp::Status,
    }))
}

fn status_text(status: &dream_kernel::swap::Status) -> String {
    let line = |name: &str, m: &dream_kernel::swap::Module| {
        let watched = if m.watched_until.is_some() {
            ", in its watch window"
        } else {
            ""
        };
        format!(
            "{name}: {} ({}{watched}), known good: {}",
            m.sha256.get(..12).unwrap_or(&m.sha256),
            m.source,
            m.known_good
                .as_deref()
                .map_or("none", |g| g.get(..12).unwrap_or(g))
        )
    };
    format!(
        "{}\n{}",
        line("kernel", &status.kernel),
        line("shell", &status.shell)
    )
}

impl Rpc {
    /// Run a kernel operation of the port, for a caller who showed the
    /// administrator key (`admin`) or not: `{value, text}`, or a JSON-RPC
    /// error object.
    pub async fn kernel(&self, op: KernelOp, admin: bool) -> Result<Json, Json> {
        let swaps = self.computer.swaps().clone();
        let done = session::supervise(move || match op {
            KernelOp::Stage(staged) => swaps
                .stage(admin, staged)
                .map(|text| (text, swaps.status())),
            KernelOp::Rollback(part) => swaps
                .rollback(admin, part)
                .map(|text| (text, swaps.status())),
            KernelOp::Status => {
                let status = swaps.status();
                Ok((status_text(&status), status))
            }
        })
        .await;
        match done {
            Some(Ok((text, status))) => Ok(json!({ "value": status, "text": text })),
            Some(Err(Refused::NotAdmin(why))) => Err(error(&Json::Null, NOT_ADMIN, &why)),
            Some(Err(Refused::Checks(why))) => Err(error(&Json::Null, REFUSED, &why)),
            None => Err(error(
                &Json::Null,
                INTERNAL_ERROR,
                "the supervisor stopped in the middle of the call",
            )),
        }
    }
}

/// The shell request of the RPC `method` with `params`. Error messages
/// name the call as `called` (the method, or the MCP tool that maps to it).
pub fn request(
    method: &str,
    called: &str,
    params: Option<&Json>,
) -> Result<Request, (i64, String)> {
    let Some((_, names)) = METHODS.iter().find(|(name, _)| *name == method) else {
        let known: Vec<&str> = METHODS
            .iter()
            .chain(KERNEL_METHODS.iter())
            .map(|(name, _)| *name)
            .collect();
        return Err((
            METHOD_NOT_FOUND,
            format!(
                "no method `{}`; the methods are {}",
                shown(method),
                known.join(", ")
            ),
        ));
    };
    let params = by_name(called, names, params)?;
    let text = |name: &str| match params.get(name) {
        Some(Json::String(s)) => Ok(Some(s.clone())),
        None | Some(Json::Null) => Ok(None),
        Some(_) => Err((
            INVALID_PARAMS,
            format!("`{name}` of `{called}` must be a string"),
        )),
    };
    let needed = |name: &str| {
        text(name)?.ok_or_else(|| {
            (
                INVALID_PARAMS,
                format!("`{called}` needs the param `{name}`"),
            )
        })
    };
    Ok(match method {
        "shell.run" => Request::Run(needed("line")?),
        "fs.read" => Request::Read(needed("path")?),
        "fs.write" => Request::Write {
            path: needed("path")?,
            text: needed("text")?,
        },
        "fs.list" => Request::List(text("path")?),
        "fs.remove" => Request::Remove {
            path: needed("path")?,
            recursive: match params.get("recursive") {
                None | Some(Json::Null) => false,
                Some(Json::Bool(b)) => *b,
                Some(_) => {
                    return Err((
                        INVALID_PARAMS,
                        format!("`recursive` of `{called}` must be true or false"),
                    ));
                }
            },
        },
        "app.send" => Request::AppSend {
            app: needed("app")?,
            msg: params.get("msg").cloned().ok_or_else(|| {
                (
                    INVALID_PARAMS,
                    format!("`{called}` needs the param `msg`, any JSON value"),
                )
            })?,
        },
        "app.state" => Request::AppState(needed("app")?),
        _ => Request::Info,
    })
}

fn by_name(
    method: &str,
    names: &[&str],
    params: Option<&Json>,
) -> Result<Map<String, Json>, (i64, String)> {
    let list = |names: &[&str]| {
        if names.is_empty() {
            "none".to_owned()
        } else {
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    match params {
        None | Some(Json::Null) => Ok(Map::new()),
        Some(Json::Object(map)) => {
            if let Some(unknown) = map.keys().find(|k| !names.contains(&k.as_str())) {
                return Err((
                    INVALID_PARAMS,
                    format!(
                        "`{method}` has no param `{}`; its params: {}",
                        shown(unknown),
                        list(names)
                    ),
                ));
            }
            Ok(map.clone())
        }
        Some(Json::Array(items)) => {
            if items.len() > names.len() {
                return Err((
                    INVALID_PARAMS,
                    format!(
                        "`{method}` takes at most {} params: {}",
                        names.len(),
                        list(names)
                    ),
                ));
            }
            Ok(names
                .iter()
                .zip(items)
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect())
        }
        Some(_) => Err((
            INVALID_PARAMS,
            "`params` must be an object (by name) or an array (by position)".to_owned(),
        )),
    }
}

/// `text` as an error shows it: control characters as `?`, at most 40
/// characters.
pub fn shown(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(40)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if text.chars().nth(40).is_some() {
        out.push('…');
    }
    out
}

/// A JSON-RPC error response.
pub fn error(id: &Json, code: i64, message: &str) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// `json` as an `application/json` response.
pub fn reply(json: &Json) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    )
        .into_response()
}

/// A JSON-RPC error with no id, as a response with the HTTP `status`.
pub fn refuse(status: StatusCode, code: i64, message: &str) -> Response {
    let mut response = reply(&error(&Json::Null, code, message));
    *response.status_mut() = status;
    response
}

pub(crate) fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let Some(given) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, given)| given.trim())
    else {
        return false;
    };
    same_bytes(given.as_bytes(), token.as_bytes())
}

pub(crate) fn same_text(given: &str, text: &str) -> bool {
    same_bytes(given.as_bytes(), text.as_bytes())
}

fn same_bytes(given: &[u8], token: &[u8]) -> bool {
    let mut diff = given.len() ^ token.len();
    for (i, t) in token.iter().enumerate() {
        let g = given.get(i).copied().unwrap_or(0);
        diff |= usize::from(g ^ t);
    }
    std::hint::black_box(diff) == 0
}

fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
}
