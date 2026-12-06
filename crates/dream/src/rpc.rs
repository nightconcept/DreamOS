use std::net::{Ipv4Addr, Ipv6Addr};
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

/// The largest request body: a file at the filesystem's limit, with every
/// byte escaped in JSON (`\u0000` is 6 bytes), and room for the rest.
pub const MAX_BODY: usize = 6 * crate::fs::MAX_FILE as usize + 64 * 1024;

/// The most calls in one batch.
pub const MAX_BATCH: usize = 64;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const SHELL_ERROR: i64 = -32000;
const UNAUTHORIZED: i64 = -32001;
const FORBIDDEN: i64 = -32002;
const FULL: i64 = -32003;

const METHODS: [(&str, &[&str]); 6] = [
    ("shell.run", &["line"]),
    ("fs.read", &["path"]),
    ("fs.write", &["path", "text"]),
    ("fs.list", &["path"]),
    ("fs.remove", &["path", "recursive"]),
    ("sys.info", &[]),
];

struct Rpc {
    computer: Arc<Computer>,
    token: String,
    agent: AgentSlot,
}

/// The `/rpc` route, for `computer`, with the bearer `token`.
pub fn router(computer: Arc<Computer>, token: String) -> Router {
    let rpc = Arc::new(Rpc {
        computer,
        token,
        agent: AgentSlot::default(),
    });
    Router::new().route("/rpc", post(handle)).with_state(rpc)
}

async fn handle(State(rpc): State<Arc<Rpc>>, request: axum::extract::Request) -> Response {
    let (parts, body) = request.into_parts();
    if let Err(why) = same_machine(&parts.headers) {
        return refuse(StatusCode::FORBIDDEN, FORBIDDEN, why);
    }
    if !authorized(&parts.headers, &rpc.token) {
        let mut response = refuse(
            StatusCode::UNAUTHORIZED,
            UNAUTHORIZED,
            "unauthorized: send the token in DREAM_HOME/token as `Authorization: Bearer <token>`",
        );
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Bearer realm=\"dream\""),
        );
        return response;
    }
    if !is_json(&parts.headers) {
        return refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            INVALID_REQUEST,
            "the request must be JSON, with `Content-Type: application/json`",
        );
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
        return too_big();
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        return too_big();
    };
    rpc.body(&bytes).await
}

impl Rpc {
    async fn body(&self, bytes: &Bytes) -> Response {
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
                    replies.extend(self.one(call).await);
                }
                if replies.is_empty() {
                    StatusCode::NO_CONTENT.into_response()
                } else {
                    reply(&Json::Array(replies))
                }
            }
            call => match self.one(call).await {
                Some(answer) => reply(&answer),
                None => StatusCode::NO_CONTENT.into_response(),
            },
        }
    }

    async fn one(&self, call: Json) -> Option<Json> {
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
        let answer = match request(method, call.get("params")) {
            Ok(request) => self.run(request).await,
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

    async fn run(&self, request: Request) -> Result<Json, Json> {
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

fn request(method: &str, params: Option<&Json>) -> Result<Request, (i64, String)> {
    let Some((_, names)) = METHODS.iter().find(|(name, _)| *name == method) else {
        let known: Vec<&str> = METHODS.iter().map(|(name, _)| *name).collect();
        return Err((
            METHOD_NOT_FOUND,
            format!(
                "no method `{}`; the methods are {}",
                shown(method),
                known.join(", ")
            ),
        ));
    };
    let params = by_name(method, names, params)?;
    let text = |name: &str| match params.get(name) {
        Some(Json::String(s)) => Ok(Some(s.clone())),
        None | Some(Json::Null) => Ok(None),
        Some(_) => Err((
            INVALID_PARAMS,
            format!("`{name}` of `{method}` must be a string"),
        )),
    };
    let needed = |name: &str| {
        text(name)?.ok_or_else(|| {
            (
                INVALID_PARAMS,
                format!("`{method}` needs the param `{name}`"),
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
                        "`recursive` of `fs.remove` must be true or false".to_owned(),
                    ));
                }
            },
        },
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

fn shown(text: &str) -> String {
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

fn error(id: &Json, code: i64, message: &str) -> Json {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn reply(json: &Json) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        json.to_string(),
    )
        .into_response()
}

fn refuse(status: StatusCode, code: i64, message: &str) -> Response {
    let mut response = reply(&error(&Json::Null, code, message));
    *response.status_mut() = status;
    response
}

fn same_machine(headers: &HeaderMap) -> Result<(), &'static str> {
    if headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-site") {
        return Err("forbidden: RPC takes no requests from web pages (this one has an Origin)");
    }
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    match host {
        Some(host) if local_host(host) => Ok(()),
        _ => Err("forbidden: the Host header must be localhost or an IP address"),
    }
}

fn local_host(host: &str) -> bool {
    let port_ok = |port: &str| {
        port.is_empty()
            || port
                .strip_prefix(':')
                .is_some_and(|p| p.parse::<u16>().is_ok())
    };
    if let Some(rest) = host.strip_prefix('[') {
        return rest
            .split_once(']')
            .is_some_and(|(ip, port)| ip.parse::<Ipv6Addr>().is_ok() && port_ok(port));
    }
    let (name, port) = match host.find(':') {
        Some(at) => host.split_at(at),
        None => (host, ""),
    };
    port_ok(port) && (name.eq_ignore_ascii_case("localhost") || name.parse::<Ipv4Addr>().is_ok())
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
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
