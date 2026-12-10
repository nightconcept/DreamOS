//! The `dream` binary: the Dream server entry point.

mod banner;
mod chat;
mod claude;
mod client;
#[allow(
    clippy::disallowed_methods,
    reason = "the Host clock: the one place dream reads the time"
)]
mod clock;
mod console;
mod fault;
mod guard;
mod hello;
#[allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the host disk (DREAM_HOME): the one module that reads and writes it"
)]
mod home;
mod inert;
mod kernel;
mod launcher;
mod listen;
mod mcp;
mod park;
mod port;
mod rpc;
mod session;
mod shell;
mod store;
mod surface;
mod swap;
mod upgrade;
mod vm;
mod wasm_config;
mod web;

use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use axum::Router;
use axum::extract::RawQuery;
use axum::extract::ws::WebSocketUpgrade;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use clap::{Args, Parser, Subcommand};
use tokio::sync::watch;

#[derive(Parser)]
#[command(
    name = "dream",
    version = env!("DREAM_BUILD_VERSION"),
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
    /// Start the Dream server (on localhost unless --host is given; the default command)
    Up(UpArgs),
    #[command(about = "Run one line on the running Dream, over its port, and print the output")]
    Run {
        #[arg(
            allow_hyphen_values = true,
            help = "The drsh line, for example \"ls | get name\""
        )]
        line: String,
        #[arg(long, help = "Print the value as JSON instead of the rendered text")]
        json: bool,
    },
    #[command(
        about = "Start the Dream server with the kernel and shell built into this dream, even if the active kernel cannot start. Takes the flags of `up`"
    )]
    Rescue(UpArgs),
    #[command(
        about = "Bridge MCP over stdio to the running Dream's /mcp, for clients that speak only stdio"
    )]
    Mcp,
    #[command(
        about = "Run one Claude Code session on this host and show it in the running Dream's chat box (Ctrl+` on the page). Claude Code gets only Dream's MCP tools, no host tools, unless --repo is given"
    )]
    Chat {
        #[arg(
            long,
            value_name = "PROGRAM",
            default_value = "claude",
            help = "The Claude Code program to run"
        )]
        claude: std::ffi::OsString,
        #[arg(
            long,
            value_name = "PATH",
            help = "Repo mode: run Claude Code in this checkout of Dream's source, where it may also edit files and run `just` and `mise exec -- just` (to build, test and stage a kernel). The box marks the session"
        )]
        repo: Option<std::path::PathBuf>,
    },
    #[command(
        about = "Stage a kernel.wasm (or with --shell a signed shell.wasm) into the running Dream through its port, as the administrator (DREAM_HOME/admin), with the test receipt <name>.receipt.json beside it"
    )]
    Stage {
        #[arg(
            value_name = "MODULE",
            help = "The module, for example target/kernel/kernel.wasm"
        )]
        module: std::path::PathBuf,
        #[arg(
            long,
            help = "Stage a shell.wasm, with its release signature <MODULE>.sig"
        )]
        shell: bool,
    },
    #[command(
        about = "Upgrade the running Dream's supervisor to another dream binary without losing state: its sessions park, the new binary takes over the same port, and the old one comes back if the new one fails its health check. Needs the binary's test receipt"
    )]
    Upgrade {
        #[arg(help = "The new dream binary")]
        binary: std::path::PathBuf,
        #[arg(
            long,
            value_name = "FILE",
            help = "Its test receipt (default: <binary>.receipt.json)"
        )]
        receipt: Option<std::path::PathBuf>,
    },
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
    /// Address to listen on, for example 0.0.0.0 for every interface (default:
    /// 127.0.0.1 and [::1], loopback only). Warning: a non-loopback address
    /// exposes Dream's terminal on the network with no authentication; only do
    /// this inside a container or on a trusted network
    #[arg(long, value_name = "ADDR")]
    host: Option<IpAddr>,
}

fn main() -> ExitCode {
    let started = clock::monotonic();
    let cli = Cli::parse();
    let done = match cli.command {
        Some(Command::Up(args)) => return exit(up(&args, session::Boot::Active, started)),
        None => return exit(up(&cli.up, session::Boot::Active, started)),
        Some(Command::Rescue(args)) => return exit(up(&args, session::Boot::Rescue, started)),
        Some(Command::Upgrade { binary, receipt }) => {
            home::resolve().and_then(|home| client::upgrade(&home, &binary, receipt.as_deref()))
        }
        Some(Command::Run { line, json }) => {
            home::resolve().and_then(|home| client::run(&home, &line, json))
        }
        Some(Command::Mcp) => home::resolve().and_then(|home| client::bridge(&home).map(|()| true)),
        Some(Command::Chat { claude, repo }) => {
            home::resolve().and_then(|home| claude::chat(&home, &claude, repo.as_deref()))
        }
        Some(Command::Stage { module, shell }) => {
            home::resolve().and_then(|home| client::stage(&home, &module, shell))
        }
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("dream: {message}");
            ExitCode::FAILURE
        }
    }
}

fn exit(done: Result<u8, String>) -> ExitCode {
    match done {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("dream: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Launched {
    pid: u32,
    handed: serde_json::Value,
    said: tokio::sync::mpsc::UnboundedReceiver<String>,
}

fn launched() -> Result<Option<Launched>, String> {
    let Some(pid) = std::env::var(launcher::ENV)
        .ok()
        .and_then(|pid| pid.parse::<u32>().ok())
    else {
        return Ok(None);
    };
    let mut stdin = std::io::BufReader::new(std::io::stdin());
    let mut first = String::new();
    std::io::BufRead::read_line(&mut stdin, &mut first)
        .map_err(|e| format!("cannot read what the launcher handed over: {e}"))?;
    let handed = serde_json::from_str(&first)
        .map_err(|e| format!("the launcher handed over no sockets ({e})"))?;
    let (tell, said) = tokio::sync::mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("dream-launcher".to_owned())
        .spawn(move || {
            for line in std::io::BufRead::lines(stdin) {
                match line {
                    Ok(line) => {
                        let _ = tell.send(line);
                    }
                    Err(_) => break,
                }
            }
            let _ = writeln!(
                std::io::stderr(),
                "dream: the launcher (process {pid}) is gone; this supervisor stops"
            );
            std::process::exit(1);
        })
        .map_err(|e| format!("cannot listen to the launcher: {e}"))?;
    Ok(Some(Launched { pid, handed, said }))
}

fn up(args: &UpArgs, boot: session::Boot, started: Instant) -> Result<u8, String> {
    let home = home::resolve()?;
    home::prepare(&home)?;
    let config = home::Config::load(&home)?;
    let launched = launched()?;
    let is_child = launched.is_some();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(vm::THREAD_STACK)
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    let served = runtime.block_on(serve(args, boot, &config, &home, started, launched))?;
    let Served::Upgrade(launcher) = served else {
        return Ok(0);
    };
    runtime.shutdown_background();
    match launcher {
        Some(launcher) => Ok(launcher::run(&launcher)),
        None if is_child => Ok(launcher::UPGRADE_EXIT),
        None => Err("the supervisor parked its sessions for an upgrade, but kept no listening sockets to hand over".to_owned()),
    }
}

enum Served {
    Stopped,
    Upgrade(Option<launcher::Launcher>),
}

const DRAIN: std::time::Duration = std::time::Duration::from_secs(3);

const UNCLAIMED: std::time::Duration = std::time::Duration::from_secs(60);

async fn serve(
    args: &UpArgs,
    boot: session::Boot,
    config: &home::Config,
    home: &Path,
    started: Instant,
    launched: Option<Launched>,
) -> Result<Served, String> {
    let assets = if args.dev {
        web::Assets::dev()?
    } else {
        web::Assets::embedded()
    };
    // Flags win over config.toml, which wins over the built-in defaults.
    let wanted = args.port.or(config.port).unwrap_or(7777);
    let open_browser = !args.no_open && config.open_browser.unwrap_or(true);
    // The computer boots before dream listens, so a second dream on the
    // same DREAM_HOME stops before it takes a port. It boots before dream
    // says it is ready.
    let admin = home::admin_key(home)?;
    let booted =
        session::Computer::boot(home::computer_dir(home), boot, admin, launched.is_some())?;
    let computer = booted.computer;
    let apps_lines = booted.apps.map(|m| m.lines()).unwrap_or_default();
    let token = home::token(home)?;
    let (listeners, kept) = match &launched {
        Some(launched) => (listen::Listeners::adopt(&launched.handed)?, None),
        None => {
            let listeners = match args.host {
                Some(host) => listen::bind_host(host, wanted).await?,
                None => listen::bind(wanted).await?,
            };
            let (listeners, kept) = listeners.keep()?;
            (listeners, Some(kept))
        }
    };
    let listen::Listeners {
        first,
        second,
        port,
    } = listeners;
    let (ready, urls) = addresses(args.host, port);
    // The container healthcheck reads the port from here, whatever chose it
    // (`--port`, `port` in config.toml, or the next free port). Dream runs
    // fine without it, so a failure to write it is a warning, not an error.
    if let Err(e) = home::write_port(home, port) {
        eprintln!(
            "dream: cannot write the port file {}: {e}",
            home.join("port").display()
        );
    }

    let pid = launched.as_ref().map_or_else(std::process::id, |l| l.pid);
    if let Err(e) = home::write_run(home, &ready, pid) {
        eprintln!(
            "dream: cannot write the run file {}: {e}",
            home.join("run.json").display()
        );
    }

    let mut out = std::io::stdout().lock();
    if args.ready_json {
        writeln!(out, "{}", serde_json::json!({ "url": ready }))
            .map_err(|e| format!("cannot write the ready line: {e}"))?;
    }
    banner::write(
        &mut out,
        started.elapsed().as_millis(),
        &urls,
        home,
        &apps_lines,
        booted.kernel.as_deref(),
    )
    .map_err(|e| format!("cannot write the banner: {e}"))?;
    // println! flushes on the newline only for a terminal; a pipe (the e2e
    // harness) needs an explicit flush.
    out.flush()
        .map_err(|e| format!("cannot write the banner: {e}"))?;
    drop(out);

    let (banner::Url::Local(first_url) | banner::Url::Network(first_url)) = &urls[0];
    if open_browser
        && launched.is_none()
        && let Err(e) = open::that_detached(first_url)
    {
        eprintln!("dream: cannot open a browser: {e}");
    }

    // The page reads its settings here (F1-04: the theme, F1-07: screen_reader).
    let page_config = serde_json::json!({
        "theme": config.theme.unwrap_or_default().name(),
        "screen_reader": config.screen_reader.unwrap_or(false),
    });
    let (stop, stopped) = watch::channel(upgrade::Stop::Serving);
    let chat = chat::router(token.clone());
    let upgrades = upgrade::Upgrades::new(computer.clone(), stop.clone());
    let rpc = rpc::router(computer.clone(), token.clone(), upgrades);
    let terminal_computer = computer.clone();
    let terminal = move |headers: HeaderMap,
                         upgrade: WebSocketUpgrade,
                         RawQuery(query): RawQuery| {
        if let Err(why) = guard::own_page(&headers) {
            return std::future::ready((StatusCode::FORBIDDEN, why).into_response());
        }
        let size = session::size_from_query(query.as_deref());
        let key = session::session_from_query(query.as_deref());
        let response = match session::open_terminal(terminal_computer.clone(), size, key.as_deref())
        {
            Ok((host, resumed)) => {
                upgrade.on_upgrade(move |socket| session::run(socket, host, resumed))
            }
            Err(session::Refusal::Full) => upgrade.on_upgrade(session::refuse),
            Err(session::Refusal::Upgrading) => upgrade.on_upgrade(session::refuse_upgrading),
            Err(session::Refusal::Failed(why)) => {
                upgrade.on_upgrade(move |socket| session::refuse_failed(socket, why))
            }
        };
        std::future::ready::<Response>(response)
    };
    let app = Router::new()
        .route("/ws/terminal", get(terminal))
        .route(
            "/api/config",
            get(move || std::future::ready(axum::Json(page_config.clone()))),
        )
        .merge(rpc)
        .merge(chat)
        .merge(assets.router())
        .layer(axum::middleware::map_response(web::refuse_framing));
    let quit = stop.clone();
    #[allow(clippy::disallowed_methods, reason = "the stop watcher runs no line")]
    tokio::spawn(async move {
        stop_signal().await;
        quit.send_replace(upgrade::Stop::Quit);
    });
    watch_parked(&computer, launched);
    let wait = |mut stopped: watch::Receiver<upgrade::Stop>| async move {
        let _ = stopped
            .wait_for(|stop| *stop != upgrade::Stop::Serving)
            .await;
    };
    let mut upgrading = stopped.clone();
    let ended = stopped.clone();
    let on_first = axum::serve(first, app.clone()).with_graceful_shutdown(wait(stopped.clone()));
    let on_second = async {
        match second {
            Some(second) => {
                axum::serve(second, app)
                    .with_graceful_shutdown(wait(stopped))
                    .await
            }
            None => Ok(()),
        }
    };
    let served = async {
        tokio::try_join!(on_first, on_second)
            .map(|_| ())
            .map_err(|e| format!("server stopped: {e}"))
    };
    let handed_over = async {
        let _ = upgrading
            .wait_for(|stop| *stop == upgrade::Stop::Upgrade)
            .await;
        tokio::time::sleep(DRAIN).await;
    };
    let served = tokio::select! {
        served = served => served,
        () = handed_over => Ok(()),
    };
    if *ended.borrow() == upgrade::Stop::Upgrade {
        return Ok(Served::Upgrade(kept.map(|kept| launcher::Launcher {
            kept,
            computer: home::computer_dir(home),
            url: ready,
            token,
        })));
    }
    if let Err(e) = home::remove_run(home) {
        eprintln!(
            "dream: cannot remove the run file {}: {e}",
            home.join("run.json").display()
        );
    }
    served.map(|()| Served::Stopped)
}

fn watch_parked(computer: &std::sync::Arc<session::Computer>, launched: Option<Launched>) {
    let settle = |computer: &session::Computer| {
        if let Err(e) = computer.settle_parked() {
            eprintln!("dream: {e}");
        }
    };
    let ending = computer.clone();
    #[allow(
        clippy::disallowed_methods,
        reason = "ends the parked sessions no tab took back; runs no line"
    )]
    tokio::spawn(async move {
        tokio::time::sleep(UNCLAIMED).await;
        ending.end_unclaimed();
    });
    let Some(mut launched) = launched else {
        settle(computer);
        return;
    };
    let settling = computer.clone();
    #[allow(
        clippy::disallowed_methods,
        reason = "hears the launcher; runs no line"
    )]
    tokio::spawn(async move {
        while let Some(line) = launched.said.recv().await {
            if line.trim() == launcher::HEALTHY {
                settle(&settling);
            }
        }
    });
}

fn addresses(host: Option<IpAddr>, port: u16) -> (String, Vec<banner::Url>) {
    let at = |ip: IpAddr| format!("http://{}", SocketAddr::new(ip, port));
    let localhost = || banner::Url::Local(format!("http://localhost:{port}/"));
    match host {
        None => (at(Ipv4Addr::LOCALHOST.into()), vec![localhost()]),
        Some(ip) if ip.is_unspecified() => {
            let loopback = match ip {
                IpAddr::V4(_) => IpAddr::from(Ipv4Addr::LOCALHOST),
                IpAddr::V6(_) => IpAddr::from(Ipv6Addr::LOCALHOST),
            };
            let network = format!("{}/", at(lan_address(ip).unwrap_or(ip)));
            // On `::` the page opens at `[::1]`, like the ready URL, not
            // `localhost` (which a browser may resolve to 127.0.0.1).
            let local = match ip {
                IpAddr::V4(_) => localhost(),
                IpAddr::V6(_) => banner::Url::Local(format!("{}/", at(loopback))),
            };
            (at(loopback), vec![local, banner::Url::Network(network)])
        }
        Some(ip) if ip.is_loopback() => (at(ip), vec![banner::Url::Local(format!("{}/", at(ip)))]),
        Some(ip) => (at(ip), vec![banner::Url::Network(format!("{}/", at(ip)))]),
    }
}

/// The address other machines reach this one on: the source address of the
/// default route for the family of `wildcard`. Connecting a UDP socket sends
/// nothing. `None` when there is no such route.
fn lan_address(wildcard: IpAddr) -> Option<IpAddr> {
    // Documentation addresses (RFC 5737, RFC 3849): never contacted.
    let probe: SocketAddr = match wildcard {
        IpAddr::V4(_) => (Ipv4Addr::new(192, 0, 2, 1), 9).into(),
        IpAddr::V6(_) => (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1), 9).into(),
    };
    let socket = UdpSocket::bind(SocketAddr::new(wildcard, 0)).ok()?;
    socket.connect(probe).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

pub(crate) async fn stop_signal() {
    #[cfg(windows)]
    {
        use tokio::signal::windows;
        macro_rules! on {
            ($signal:expr) => {
                async {
                    match $signal {
                        Ok(mut signal) => {
                            signal.recv().await;
                        }
                        Err(_) => std::future::pending().await,
                    }
                }
            };
        }
        tokio::select! {
            () = on!(windows::ctrl_c()) => {}
            () = on!(windows::ctrl_break()) => {}
            () = on!(windows::ctrl_close()) => {}
            () = on!(windows::ctrl_logoff()) => {}
            () = on!(windows::ctrl_shutdown()) => {}
        }
    }
    #[cfg(not(windows))]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let on = |kind: SignalKind| async move {
            match signal(kind) {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(_) => std::future::pending().await,
            }
        };
        tokio::select! {
            () = on(SignalKind::interrupt()) => {}
            () = on(SignalKind::terminate()) => {}
        }
    }
}
