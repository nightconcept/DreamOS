//! The `dream` binary: the Dream server entry point.

mod banner;
mod home;
mod listen;
mod web;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use clap::{Args, Parser, Subcommand};
use tokio::sync::watch;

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
    /// Port to listen on (default: `port` in config.toml, else 7777). If it is
    /// taken, the next free port is used (0 lets the OS pick)
    #[arg(long)]
    port: Option<u16>,
    /// Do not open the default browser (also: `open_browser = false` in config.toml)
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
    let config = home::Config::load(&home)?;
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(serve(args, &config, &home, started))
}

async fn serve(
    args: &UpArgs,
    config: &home::Config,
    home: &Path,
    started: Instant,
) -> Result<(), String> {
    let assets = if args.dev {
        web::Assets::dev()?
    } else {
        web::Assets::embedded()
    };
    // Flags win over config.toml, which wins over the built-in defaults.
    let wanted = args.port.or(config.port).unwrap_or(7777);
    let open_browser = !args.no_open && config.open_browser.unwrap_or(true);
    let listen::Listeners { v4, v6, port } = listen::bind(wanted).await?;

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

    if open_browser && let Err(e) = open::that_detached(&local) {
        eprintln!("dream: cannot open a browser: {e}");
    }

    // The page reads its settings here (F1-04: the theme, F1-07: screen_reader).
    let page_config = serde_json::json!({
        "theme": config.theme.unwrap_or_default().name(),
        "screen_reader": config.screen_reader.unwrap_or(false),
    });
    let app = Router::new()
        .route("/ws/terminal", get(terminal))
        .route(
            "/api/config",
            get(move || std::future::ready(axum::Json(page_config.clone()))),
        )
        .merge(assets.router());
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(async move {
        ctrl_c().await;
        let _ = stop.send(true);
    });
    let wait = |mut stopped: watch::Receiver<bool>| async move {
        let _ = stopped.wait_for(|stop| *stop).await;
    };
    let on_v4 = axum::serve(v4, app.clone()).with_graceful_shutdown(wait(stopped.clone()));
    let on_v6 = async {
        match v6 {
            Some(v6) => {
                axum::serve(v6, app)
                    .with_graceful_shutdown(wait(stopped))
                    .await
            }
            None => Ok(()),
        }
    };
    tokio::try_join!(on_v4, on_v6)
        .map(|_| ())
        .map_err(|e| format!("server stopped: {e}"))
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

/// Echo each text message back, like a terminal line discipline: Enter
/// (`\r`) starts a new line and Backspace (DEL) erases one cell. F2 replaces
/// this with the shell.
async fn echo(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        if let Message::Text(text) = message {
            let echoed = text
                .as_str()
                .replace('\r', "\r\n")
                .replace('\u{7f}', "\u{8} \u{8}");
            if socket.send(Message::Text(echoed.into())).await.is_err() {
                break;
            }
        }
    }
}
