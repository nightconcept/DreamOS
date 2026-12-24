// https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#streamable-http

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value as Json, json};

use crate::rpc::{self, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, Rpc};

/// The path of the MCP endpoint.
pub const PATH: &str = "/mcp";

/// The MCP protocol versions `/mcp` speaks, newest first.
pub const VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];

const VERSION_HEADER: &str = "mcp-protocol-version";

const INSTRUCTIONS: &str = "Dream is a virtual computer with its own filesystem (/home, /apps, /sys, /config, /tmp) and shell, drsh. Act on it only through these tools, never through the host's files. dream_run runs one drsh line in the agents' session; its folder and variables carry over between calls. dream_app_send and dream_app_state talk to an app with a state that `run <app>` started. Run `help` for the commands, and `help agents` to build a tool.";

const ANY_JSON: [&str; 1] = ["msg"];

struct Tool {
    name: &'static str,
    method: &'static str,
    description: &'static str,
    params: &'static [(&'static str, &'static str, bool)],
}

const TOOLS: [Tool; 10] = [
    Tool {
        name: "dream_run",
        method: "shell.run",
        description: "Run one drsh line in Dream's agents' session, as if typed, and give its rendered text and its value as JSON.",
        params: &[(
            "line",
            "The drsh line, for example `ls | where size > 1kb`",
            true,
        )],
    },
    Tool {
        name: "dream_read",
        method: "fs.read",
        description: "Read a text file from Dream's own filesystem (not the host's).",
        params: &[(
            "path",
            "The file, absolute or from the session's folder",
            true,
        )],
    },
    Tool {
        name: "dream_write",
        method: "fs.write",
        description: "Write a text file in Dream's own filesystem, and replace it if it exists.",
        params: &[
            (
                "path",
                "The file, absolute or from the session's folder; its folder must exist",
                true,
            ),
            ("text", "The whole text of the file", true),
        ],
    },
    Tool {
        name: "dream_list",
        method: "fs.list",
        description: "List the entries of a folder in Dream's own filesystem.",
        params: &[("path", "The folder (default: the session's folder)", false)],
    },
    Tool {
        name: "dream_info",
        method: "sys.info",
        description: "Give facts about the Dream computer, as `sys` does: version, uptime, sessions and more.",
        params: &[],
    },
    Tool {
        name: "dream_app_send",
        method: "app.send",
        description: "Send a message to a running app with a state (`run <app>` starts one): its update(state, msg) runs, and you get its new state.",
        params: &[
            ("app", "The app's name: its folder in /apps", true),
            (
                "msg",
                "The message, any JSON value, as update(state, msg) gets it",
                true,
            ),
        ],
    },
    Tool {
        name: "dream_app_state",
        method: "app.state",
        description: "Read the state of an app with a state, running or stopped.",
        params: &[("app", "The app's name: its folder in /apps", true)],
    },
    Tool {
        name: "dream_kernel_stage",
        method: "kernel.stage",
        description: "Stage a kernel.wasm (or a signed shell.wasm) with its test receipt from `just kernel-release`: Dream checks it, replays recent lines on it in a shadow, activates it live and watches it. Needs the administrator capability (the `Dream-Admin` header), not only the agent token.",
        params: &[
            ("wasm", "The module's bytes, in base64", true),
            ("receipt", "The test receipt, as JSON text", false),
            ("module", "`kernel` (the default) or `shell`", false),
            (
                "signature",
                "A shell's Dream release signature, in base64",
                false,
            ),
            (
                "override",
                "The apps that would stop working, by name, separated by commas: an administrator's override",
                false,
            ),
        ],
    },
    Tool {
        name: "dream_kernel_status",
        method: "kernel.status",
        description: "Show the kernel and the shell that run, their known good builds, and the newest staging and rollback attempts.",
        params: &[],
    },
    Tool {
        name: "dream_kernel_rollback",
        method: "kernel.rollback",
        description: "Go back to the last known good kernel (or shell). Needs the administrator capability.",
        params: &[("module", "`kernel` (the default) or `shell`", false)],
    },
];

impl Tool {
    fn listed(&self) -> Json {
        let properties: Map<String, Json> = self
            .params
            .iter()
            .map(|(name, description, _)| {
                let schema = if ANY_JSON.contains(name) {
                    json!({ "description": description })
                } else {
                    json!({ "type": "string", "description": description })
                };
                ((*name).to_owned(), schema)
            })
            .collect();
        let required: Vec<&str> = self
            .params
            .iter()
            .filter(|(_, _, needed)| *needed)
            .map(|(name, _, _)| *name)
            .collect();
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
        })
    }
}

/// `POST /mcp`: one JSON-RPC message. A request gets its response as
/// `application/json`; a notification or a response gets 202.
pub async fn handle(State(rpc): State<Arc<Rpc>>, request: axum::extract::Request) -> Response {
    let version = request
        .headers()
        .get(VERSION_HEADER)
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let accepts = accepts_json(request.headers());
    let (bytes, admin) = match rpc.admit(request).await {
        Ok(admitted) => admitted,
        Err(refused) => return refused,
    };
    if let Some(version) = version
        && !VERSIONS.contains(&version.as_str())
    {
        return rpc::refuse(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST,
            &format!(
                "this MCP server speaks the protocol versions {}, not `{}`",
                VERSIONS.join(", "),
                rpc::shown(&version)
            ),
        );
    }
    if !accepts {
        return rpc::refuse(
            StatusCode::NOT_ACCEPTABLE,
            INVALID_REQUEST,
            "the reply is application/json: send `Accept: application/json, text/event-stream`",
        );
    }
    let message = match serde_json::from_slice::<Json>(&bytes) {
        Ok(Json::Object(message)) => message,
        Ok(_) => {
            return rpc::refuse(
                StatusCode::BAD_REQUEST,
                INVALID_REQUEST,
                "send one JSON-RPC message, an object, in each request (no batches)",
            );
        }
        Err(e) => {
            return rpc::refuse(
                StatusCode::BAD_REQUEST,
                PARSE_ERROR,
                &format!("not JSON: {e}"),
            );
        }
    };
    if message.get("jsonrpc") != Some(&json!("2.0")) {
        return rpc::refuse(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST,
            "`jsonrpc` must be \"2.0\"",
        );
    }
    let id = message.get("id");
    let method = message.get("method");
    match (id, method) {
        (None, Some(Json::String(_))) => StatusCode::ACCEPTED.into_response(),
        (Some(_), None) if message.contains_key("result") || message.contains_key("error") => {
            StatusCode::ACCEPTED.into_response()
        }
        (Some(id @ (Json::String(_) | Json::Number(_))), Some(Json::String(method))) => {
            let reply = match answer(&rpc, method, message.get("params"), admin).await {
                Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                Err((code, text)) => rpc::error(id, code, &text),
            };
            rpc::reply(&reply)
        }
        _ => rpc::refuse(
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST,
            "a request needs a string `method` and an `id` that is a string or a number",
        ),
    }
}

/// GET and DELETE on `/mcp`: 405. There is no server stream and no
/// session to end.
pub async fn not_allowed() -> Response {
    let mut response = rpc::refuse(
        StatusCode::METHOD_NOT_ALLOWED,
        INVALID_REQUEST,
        "/mcp takes POST only: it opens no stream and keeps no session",
    );
    response
        .headers_mut()
        .insert(header::ALLOW, header::HeaderValue::from_static("POST"));
    response
}

async fn answer(
    rpc: &Rpc,
    method: &str,
    params: Option<&Json>,
    admin: bool,
) -> Result<Json, (i64, String)> {
    let params = params.cloned().unwrap_or(Json::Null);
    match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS
                .into_iter()
                .find(|v| *v == asked)
                .unwrap_or(VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "dream",
                    "title": "Dream",
                    "version": env!("DREAM_BUILD_VERSION"),
                },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": TOOLS.iter().map(Tool::listed).collect::<Vec<_>>() })),
        "tools/call" => call(rpc, &params, admin).await,
        _ => Err((
            METHOD_NOT_FOUND,
            format!(
                "no method `{}`; this MCP server answers initialize, ping, tools/list and tools/call",
                rpc::shown(method)
            ),
        )),
    }
}

async fn call(rpc: &Rpc, params: &Json, admin: bool) -> Result<Json, (i64, String)> {
    let name = params["name"].as_str().unwrap_or_default();
    let Some(tool) = TOOLS.iter().find(|t| t.name == name) else {
        let names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        return Err((
            INVALID_PARAMS,
            format!(
                "no tool `{}`; the tools are {}",
                rpc::shown(name),
                names.join(", ")
            ),
        ));
    };
    let arguments = params.get("arguments");
    if arguments.is_some_and(|a| !a.is_object() && !a.is_null()) {
        return Ok(failed(&format!(
            "the `arguments` of `{}` must be an object",
            tool.name
        )));
    }
    let ran = match rpc::kernel_op(tool.method, tool.name, arguments) {
        Ok(Some(op)) => rpc.kernel(op, admin).await,
        Ok(None) => match rpc::request(tool.method, tool.name, arguments) {
            Ok(request) => rpc.run(request).await,
            Err((_, message)) => return Ok(failed(&message)),
        },
        Err((_, message)) => return Ok(failed(&message)),
    };
    Ok(match ran {
        Ok(result) => json!({
            "content": [{ "type": "text", "text": result["text"] }],
            "structuredContent": result,
            "isError": false,
        }),
        Err(e) => {
            let error = &e["error"];
            let text = error["data"]["text"]
                .as_str()
                .or_else(|| error["message"].as_str())
                .unwrap_or_default();
            failed(text)
        }
    })
}

fn failed(text: &str) -> Json {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

fn accepts_json(headers: &HeaderMap) -> bool {
    let all: Vec<&str> = headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|kind| kind.split(';').next().unwrap_or_default().trim())
        .collect();
    all.is_empty()
        || all.iter().any(|kind| {
            ["application/json", "application/*", "*/*"]
                .iter()
                .any(|ok| kind.eq_ignore_ascii_case(ok))
        })
}
