//! The `dream` binary: the Dream server entry point.

use std::path::PathBuf;
use std::process::ExitCode;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{Html, Response};
use axum::routing::get;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "dream",
    version,
    about = "Dream: an AI-native virtual operating system"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the Dream server on 127.0.0.1
    Up {
        /// Port to listen on (0 lets the OS pick a free port)
        #[arg(long)]
        port: u16,
        /// Do not open a browser
        #[arg(long)]
        no_open: bool,
        /// Print one JSON line {"url": ...} to stdout once listening
        #[arg(long)]
        ready_json: bool,
    },
}

const INDEX_HTML: &str = "<!DOCTYPE html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<title>Dream</title>
</head>
<body>
</body>
</html>
";

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Up {
            port,
            no_open: _,
            ready_json,
        } => match up(port, ready_json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("dream: {message}");
                ExitCode::FAILURE
            }
        },
    }
}

fn up(port: u16, ready_json: bool) -> Result<(), String> {
    if let Some(home) = std::env::var_os("DREAM_HOME") {
        let home = PathBuf::from(home);
        std::fs::create_dir_all(&home)
            .map_err(|e| format!("cannot create DREAM_HOME {}: {e}", home.display()))?;
    }
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(serve(port, ready_json))
}

async fn serve(port: u16, ready_json: bool) -> Result<(), String> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("cannot read the listening address: {e}"))?;
    if ready_json {
        let url = format!("http://{addr}");
        // println! flushes on the newline only for a terminal; the harness
        // reads a pipe, so flush explicitly.
        println!("{}", serde_json::json!({ "url": url }));
        use std::io::Write;
        std::io::stdout()
            .flush()
            .map_err(|e| format!("cannot write the ready line: {e}"))?;
    }
    let app = Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .route("/ws/terminal", get(terminal));
    axum::serve(listener, app)
        .await
        .map_err(|e| format!("server stopped: {e}"))
}

async fn terminal(upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(echo)
}

/// Echo each text message back. F2 replaces this with the shell.
async fn echo(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        if let Message::Text(text) = message
            && socket.send(Message::Text(text)).await.is_err()
        {
            break;
        }
    }
}
