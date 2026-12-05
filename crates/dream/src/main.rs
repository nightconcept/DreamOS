//! The `dream` binary: the Dream server entry point.

mod banner;
mod home;
mod web;

use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use clap::{Args, Parser, Subcommand};
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(
    name = "dream",
    version,
    about = "Dream: an AI-native virtual operating system",
    long_about = "Dream: an AI-native virtual operating system\n\n\
        With no command, `dream` runs `dream up`.\n\
        DREAM_HOME sets the data dir (default: ~/.config/dream, or %APPDATA%\\dream on Windows).",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    up: UpArgs,
}

#[derive(Subcommand)]
enum Command {
    /// Start the Dream server on localhost (the default command)
    Up(UpArgs),
}

#[derive(Args)]
struct UpArgs {
    /// Port to listen on. If it is taken, the next free port is used (0 lets the OS pick)
    #[arg(long, default_value_t = 7777)]
    port: u16,
    /// Do not open the default browser
    #[arg(long)]
    no_open: bool,
    /// Print one JSON line {"url": ...} to stdout once listening, before the banner
    #[arg(long)]
    ready_json: bool,
    /// Serve web/ from the source tree and reload the page when a file in it changes
    #[arg(long)]
    dev: bool,
}

fn main() -> ExitCode {
    let started = Instant::now();
    let cli = Cli::parse();
    let args = match cli.command {
        Some(Command::Up(args)) => args,
        None => cli.up,
    };
    match up(&args, started) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("dream: {message}");
            ExitCode::FAILURE
        }
    }
}

fn up(args: &UpArgs, started: Instant) -> Result<(), String> {
    let home = home::resolve()?;
    home::prepare(&home)?;
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(serve(args, &home, started))
}

async fn serve(args: &UpArgs, home: &Path, started: Instant) -> Result<(), String> {
    let assets = if args.dev {
        web::Assets::dev()?
    } else {
        web::Assets::embedded()
    };
    let listener = bind(args.port).await?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("cannot read the listening address: {e}"))?
        .port();

    let mut out = std::io::stdout().lock();
    if args.ready_json {
        let url = format!("http://127.0.0.1:{port}");
        writeln!(out, "{}", serde_json::json!({ "url": url }))
            .map_err(|e| format!("cannot write the ready line: {e}"))?;
    }
    let local = format!("http://localhost:{port}/");
    banner::write(&mut out, started.elapsed().as_millis(), &local, home)
        .map_err(|e| format!("cannot write the banner: {e}"))?;
    // println! flushes on the newline only for a terminal; a pipe (the e2e
    // harness) needs an explicit flush.
    out.flush()
        .map_err(|e| format!("cannot write the banner: {e}"))?;
    drop(out);

    if !args.no_open
        && let Err(e) = open::that_detached(&local)
    {
        eprintln!("dream: cannot open a browser: {e}");
    }

    let app = Router::new()
        .route("/ws/terminal", get(terminal))
        .merge(assets.router());
    axum::serve(listener, app)
        .with_graceful_shutdown(ctrl_c())
        .await
        .map_err(|e| format!("server stopped: {e}"))
}

/// Listen on `127.0.0.1:<port>`, or on the next free port if it is taken.
/// Port 0 lets the OS pick.
async fn bind(port: u16) -> Result<TcpListener, String> {
    let mut candidate = port;
    loop {
        match TcpListener::bind(("127.0.0.1", candidate)).await {
            Ok(listener) => return Ok(listener),
            // Windows reports ports reserved by the system as access denied.
            Err(e)
                if candidate != 0
                    && candidate < u16::MAX
                    && matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) =>
            {
                candidate += 1;
            }
            Err(e) => {
                return Err(format!(
                    "cannot listen on 127.0.0.1:{candidate} (asked for {port}): {e}"
                ));
            }
        }
    }
}

/// Resolve when the user presses Ctrl-C (or Ctrl-Break on Windows).
async fn ctrl_c() {
    #[cfg(windows)]
    {
        let ctrl_break = async {
            match tokio::signal::windows::ctrl_break() {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(_) => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = ctrl_break => {}
        }
    }
    #[cfg(not(windows))]
    {
        // If the handler cannot be installed, the default Ctrl-C action
        // (terminate) stays in place, so wait forever here.
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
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
