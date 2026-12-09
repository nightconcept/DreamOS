//! `dream up`: default command, port, banner, DREAM_HOME, shutdown, --dev.

use std::fs;
use std::net::{Ipv6Addr, TcpListener};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use dream_e2e::{Dream, Error};

const WAIT: Duration = Duration::from_secs(10);

/// The port in a base URL like `http://127.0.0.1:7777`.
fn port_of(url: &str) -> u16 {
    url.rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("no port in {url}"))
}

/// Start dream and wait for the whole banner (its last line is `Data:`).
fn start_with_banner(launch: dream_e2e::Launch) -> Result<Dream, Error> {
    let mut dream = launch.start()?;
    dream.expect_stdout("Data:", WAIT)?;
    Ok(dream)
}

#[test]
fn dream_with_no_subcommand_serves_on_7777_or_the_next_free_port() -> Result<(), Error> {
    let launch = Dream::launch()?.args(Vec::<&str>::new());
    let dream = start_with_banner(launch)?;
    let port = port_of(dream.url());
    assert!(port >= 7777, "port {port} is below the default 7777");
    assert_eq!(dream.get("/")?.status, 200);
    let local = format!("➜  Local:   http://localhost:{port}/");
    assert!(
        dream.stdout().contains(&local),
        "banner has no {local:?}:\n{}",
        dream.stdout()
    );
    Ok(())
}

#[test]
fn banner_shows_the_version_and_the_ready_time_in_ms() -> Result<(), Error> {
    let dream = start_with_banner(Dream::launch()?)?;
    let out = dream.stdout();
    let build = dream_e2e::build_info_from_git().expect("git can read the build info");
    assert!(
        out.contains(&format!("DREAM v{build}  ready in ")),
        "no version {build:?}:\n{out}"
    );
    let after = out
        .split_once("ready in ")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| panic!("no `ready in`:\n{out}"));
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    assert!(!digits.is_empty(), "no number after `ready in`:\n{out}");
    assert!(
        after[digits.len()..].starts_with(" ms"),
        "no ` ms` after the ready time:\n{out}"
    );
    Ok(())
}

#[test]
fn banner_data_line_shows_dream_home_with_tilde() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let user = launch.temp_path().join("user");
    let launch = launch
        .env("HOME", &user)
        .env("USERPROFILE", &user)
        .env("DREAM_HOME", user.join("dreamdata"));
    let dream = start_with_banner(launch)?;
    let data = format!("➜  Data:    ~{MAIN_SEPARATOR}dreamdata\n");
    assert!(
        dream.stdout().contains(&data),
        "banner has no {data:?}:\n{}",
        dream.stdout()
    );
    Ok(())
}

#[test]
fn banner_has_no_color_codes_when_stdout_is_not_a_terminal() -> Result<(), Error> {
    let dream = start_with_banner(Dream::launch()?)?;
    assert!(
        !dream.stdout().contains('\u{1b}'),
        "ANSI escape in piped stdout:\n{:?}",
        dream.stdout()
    );
    Ok(())
}

#[test]
fn taken_port_falls_back_to_the_next_free_port() -> Result<(), Error> {
    let taken = TcpListener::bind("127.0.0.1:0")?;
    let port = taken.local_addr()?.port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let dream = start_with_banner(launch)?;
    let got = port_of(dream.url());
    assert!(got > port, "dream got port {got}, but {port} was taken");
    assert_eq!(dream.get("/")?.status, 200);
    let local = format!("➜  Local:   http://localhost:{got}/");
    assert!(
        dream.stdout().contains(&local),
        "banner has no {local:?}:\n{}",
        dream.stdout()
    );
    drop(taken);
    Ok(())
}

fn assert_dream_home_layout(home: &Path) {
    let config = home.join("config.toml");
    let text = fs::read_to_string(&config)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", config.display()));
    assert!(text.contains("# port = 7777"), "config.toml:\n{text}");
    assert!(
        text.contains("# open_browser = true"),
        "config.toml:\n{text}"
    );
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        assert!(
            line.starts_with('#'),
            "uncommented line {line:?} in config.toml"
        );
    }
    let computer = home.join("computers").join("default");
    assert!(computer.is_dir(), "{} was not created", computer.display());
}

#[test]
fn dream_home_gets_config_toml_and_computers_default() -> Result<(), Error> {
    let dream = Dream::start()?;
    assert_dream_home_layout(dream.home());
    Ok(())
}

#[test]
fn edited_config_toml_survives_a_restart() -> Result<(), Error> {
    let dream = Dream::start()?;
    let config = dream.home().join("config.toml");
    fs::write(&config, "port = 8000\n")?;
    let _dream = dream.restart()?;
    assert_eq!(fs::read_to_string(&config)?, "port = 8000\n");
    Ok(())
}

#[test]
fn dream_home_defaults_to_the_platform_config_dir() -> Result<(), Error> {
    let launch = Dream::launch()?.env_remove("DREAM_HOME");
    let user = launch.temp_path().join("user");
    let appdata = launch.temp_path().join("appdata");
    let launch = launch
        .env("HOME", &user)
        .env("USERPROFILE", &user)
        .env("APPDATA", &appdata);
    let expected: PathBuf = if cfg!(windows) {
        appdata.join("dream")
    } else {
        user.join(".config").join("dream")
    };
    let dream = start_with_banner(launch)?;
    assert_dream_home_layout(&expected);
    if !cfg!(windows) {
        assert!(
            dream.stdout().contains("➜  Data:    ~/.config/dream\n"),
            "banner has no ~/.config/dream Data line:\n{}",
            dream.stdout()
        );
    }
    Ok(())
}

// Windows has no SIGINT to send from a test; Ctrl-C there goes through
// tokio's ctrl_c and ctrl_break handlers and is checked by hand.
#[cfg(unix)]
#[test]
fn ctrl_c_shuts_down_with_exit_code_0() -> Result<(), Error> {
    let mut dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.send("open socket")?;
    term.expect("open socket", WAIT)?;
    dream.interrupt()?;
    let status = dream.wait_exit(WAIT)?;
    assert_eq!(status.code(), Some(0), "exit status {status:?}");
    Ok(())
}

#[test]
fn page_has_no_reload_script_without_dev() -> Result<(), Error> {
    let dream = Dream::start()?;
    let page = dream.get("/")?;
    assert!(page.body.contains("<title>Dream</title>"), "{}", page.body);
    assert!(!page.body.contains("/__dream/reload"), "{}", page.body);
    assert_eq!(dream.get("/__dream/reload")?.status, 404);
    Ok(())
}

/// The repo's `web/` dir, which `--dev` serves from disk.
fn web_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("web")
}

#[test]
fn dev_serves_web_from_disk_with_the_reload_script() -> Result<(), Error> {
    let dream = Dream::launch()?
        .args(["up", "--port", "0", "--dev"])
        .start()?;
    let page = dream.get("/")?;
    assert_eq!(page.status, 200);
    let on_disk = fs::read_to_string(web_dir().join("index.html"))?;
    assert!(page.body.contains("<title>Dream</title>"), "{}", page.body);
    assert!(page.body.contains("/__dream/reload"), "{}", page.body);
    // Everything from disk is served; dev only adds the reload script.
    let head = on_disk.split("</body>").next().unwrap_or_default();
    assert!(
        page.body.starts_with(head),
        "page does not start with web/index.html:\n{}",
        page.body
    );
    Ok(())
}

#[test]
fn dev_pushes_a_reload_event_when_a_web_file_changes() -> Result<(), Error> {
    let dream = Dream::launch()?
        .args(["up", "--port", "0", "--dev"])
        .start()?;
    let mut reload = dream.socket("/__dream/reload")?;
    // Rewrite a file with its own bytes: a real change event, and no diff left.
    let index = web_dir().join("index.html");
    let bytes = fs::read(&index)?;
    fs::write(&index, &bytes)?;
    reload.expect("reload", WAIT)?;
    Ok(())
}

/// A port that is free now. It is below the OS ephemeral ranges, so tests
/// running in parallel do not grab it from `--port 0` or an outgoing socket.
fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let start = 20_000 + (std::process::id() % 5_000) as u16 * 2;
    loop {
        let port = start + NEXT.fetch_add(1, Ordering::Relaxed);
        // Free on both loopbacks (a host without IPv6 cannot hold it there).
        let v6_free = match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::AddrInUse,
        };
        if TcpListener::bind(("127.0.0.1", port)).is_ok() && v6_free {
            return port;
        }
    }
}

/// A launch whose `DREAM_HOME` already holds this `config.toml`.
fn launch_with_config(config: &str) -> Result<dream_e2e::Launch, Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("configured");
    fs::create_dir_all(&home)?;
    fs::write(home.join("config.toml"), config)?;
    Ok(launch.env("DREAM_HOME", home))
}

#[test]
fn port_in_config_toml_is_used_when_there_is_no_port_flag() -> Result<(), Error> {
    let port = free_port();
    let launch = launch_with_config(&format!("port = {port}\n"))?.args(["up"]);
    let dream = start_with_banner(launch)?;
    assert_eq!(port_of(dream.url()), port);
    Ok(())
}

#[test]
fn port_flag_wins_over_config_toml() -> Result<(), Error> {
    let (from_file, from_flag) = (free_port(), free_port());
    assert_ne!(from_file, from_flag);
    let launch = launch_with_config(&format!("port = {from_file}\n"))?.args([
        "up",
        "--port",
        &from_flag.to_string(),
    ]);
    let dream = start_with_banner(launch)?;
    assert_eq!(port_of(dream.url()), from_flag);
    Ok(())
}

#[test]
fn config_toml_with_open_browser_false_starts_normally() -> Result<(), Error> {
    // The e2e harness always passes --no-open and a browser cannot be seen
    // from here, so this proves only that the setting parses and dream serves.
    let launch = launch_with_config("open_browser = false\n")?;
    let dream = start_with_banner(launch)?;
    assert_eq!(dream.get("/")?.status, 200);
    Ok(())
}

#[test]
fn bad_config_toml_gives_a_one_line_error_that_names_the_file() {
    let cases = [
        ("port = [\n", "line 1"),
        ("port = \"high\"\n", "`port` must be a number"),
        ("port = 70000\n", "`port` must be 0 to 65535"),
        (
            "open_browser = \"no\"\n",
            "`open_browser` must be true or false",
        ),
    ];
    for (text, expect) in cases {
        let launch = launch_with_config(text).expect("launch");
        let err = match launch.start() {
            Ok(_) => panic!("dream started with config.toml {text:?}"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("config.toml"), "{text:?}: {err}");
        assert!(err.contains(expect), "{text:?}: {err}");
        assert!(!err.contains("panicked"), "{text:?}: {err}");
    }
}

#[test]
fn port_held_on_ipv6_loopback_falls_back_to_a_free_port() -> Result<(), Error> {
    let Ok(taken) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)) else {
        eprintln!("skipped: no IPv6 loopback on this host");
        return Ok(());
    };
    let port = taken.local_addr()?.port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let dream = start_with_banner(launch)?;
    let got = port_of(dream.url());
    assert!(
        got > port,
        "dream got port {got}, but {port} was taken on [::1]"
    );
    drop(taken);
    Ok(())
}

#[test]
fn port_held_on_a_wildcard_address_falls_back_to_a_free_port() -> Result<(), Error> {
    let taken = TcpListener::bind("0.0.0.0:0")?;
    let port = taken.local_addr()?.port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let dream = start_with_banner(launch)?;
    let got = port_of(dream.url());
    assert!(
        got > port,
        "dream got port {got}, but {port} was taken on 0.0.0.0"
    );
    drop(taken);
    Ok(())
}

#[test]
fn port_held_on_the_ipv6_wildcard_address_falls_back_to_a_free_port() -> Result<(), Error> {
    let Ok(taken) = TcpListener::bind((Ipv6Addr::UNSPECIFIED, 0)) else {
        eprintln!("skipped: no IPv6 on this host");
        return Ok(());
    };
    let port = taken.local_addr()?.port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let dream = start_with_banner(launch)?;
    let got = port_of(dream.url());
    assert!(
        got > port,
        "dream got port {got}, but {port} was taken on [::]"
    );
    drop(taken);
    Ok(())
}

#[test]
fn localhost_works_over_ipv6_when_the_host_has_it() -> Result<(), Error> {
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_err() {
        eprintln!("skipped: no IPv6 loopback on this host");
        return Ok(());
    }
    let dream = Dream::start()?;
    let url = format!("http://[::1]:{}/", port_of(dream.url()));
    assert_eq!(dream_e2e::get(&url)?.status, 200);
    Ok(())
}

#[test]
fn a_restarted_dream_takes_the_same_port_after_a_client_was_connected_over_ipv6()
-> Result<(), Error> {
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_err() {
        eprintln!("skipped: no IPv6 loopback on this host");
        return Ok(());
    }
    let port = free_port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let mut dream = start_with_banner(launch)?;
    assert_eq!(port_of(dream.url()), port);
    // A browser opens `localhost` over [::1], so the old port is left with
    // TIME_WAIT sockets on [::1] only.
    let mut term = dream.terminal_at("[::1]")?;
    term.send("hi")?;
    term.expect("hi", WAIT)?;
    for round in 1..=3 {
        dream = dream.restart()?;
        assert_eq!(
            port_of(dream.url()),
            port,
            "restart {round} did not get the same port back after an IPv6 client"
        );
        let mut term = dream.terminal_at("[::1]")?;
        term.send("again")?;
        term.expect("again", WAIT)?;
    }
    Ok(())
}

/// Removes the probe file even if the test panics, so the tree stays clean.
struct Probe(PathBuf);

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn embedded_mode_does_not_read_web_from_disk() -> Result<(), Error> {
    // The binary was built before this file existed, so only a disk read can
    // serve it.
    let name = format!("zz-probe-{}.txt", std::process::id());
    let _probe = Probe(web_dir().join(&name));
    fs::write(web_dir().join(&name), "from disk")?;
    let embedded = Dream::start()?;
    assert_eq!(embedded.get(&format!("/{name}"))?.status, 404);
    let dev = Dream::launch()?
        .args(["up", "--port", "0", "--dev"])
        .start()?;
    let page = dev.get(&format!("/{name}"))?;
    assert_eq!((page.status, page.body.as_str()), (200, "from disk"));
    Ok(())
}

#[test]
fn a_restarted_dream_takes_the_same_port_after_a_client_was_connected() -> Result<(), Error> {
    let port = free_port();
    let launch = Dream::launch()?.args(["up", "--port", &port.to_string()]);
    let mut dream = start_with_banner(launch)?;
    assert_eq!(port_of(dream.url()), port);
    // A connected client, so the old port is left with TIME_WAIT sockets.
    let mut term = dream.terminal()?;
    term.send("hi")?;
    term.expect("hi", WAIT)?;
    for round in 1..=3 {
        dream = dream.restart()?;
        assert_eq!(
            port_of(dream.url()),
            port,
            "restart {round} did not get the same port back"
        );
        let mut term = dream.terminal()?;
        term.send("again")?;
        term.expect("again", WAIT)?;
    }
    Ok(())
}

#[test]
fn dream_writes_the_port_it_listens_on_to_home_port() -> Result<(), Error> {
    let dream = Dream::start()?;
    let port = dream
        .url()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned();
    let written = std::fs::read_to_string(dream.home().join("port"))?;
    assert_eq!(written.trim(), port);
    Ok(())
}

#[test]
fn dream_replaces_an_old_port_file_and_leaves_no_temp_file() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("old-port");
    fs::create_dir_all(&home)?;
    fs::write(home.join("port"), "1")?;
    let dream = launch.env("DREAM_HOME", &home).start()?;
    let written = fs::read_to_string(home.join("port"))?;
    assert_eq!(written, port_of(dream.url()).to_string());
    let mut names = Vec::new();
    for entry in fs::read_dir(&home)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    assert!(
        !names.iter().any(|n| n.starts_with("port.")),
        "a temp file stayed in DREAM_HOME: {names:?}"
    );
    Ok(())
}

#[test]
fn dream_says_so_on_stderr_when_it_cannot_write_the_port_file_and_still_runs() -> Result<(), Error>
{
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("port-is-a-folder");
    // A folder named `port` cannot be replaced by a file.
    fs::create_dir_all(home.join("port"))?;
    let dream = launch.env("DREAM_HOME", &home).start()?;
    dream.expect_stderr("dream: cannot write the port file", WAIT)?;
    let mut term = dream.terminal()?;
    let out = term.output_of("echo still-here", WAIT)?;
    assert!(out.contains("still-here"), "{out:?}");
    let mut names = Vec::new();
    for entry in fs::read_dir(&home)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    assert!(
        !names.iter().any(|n| n.starts_with("port.")),
        "a temp file stayed in DREAM_HOME: {names:?}"
    );
    Ok(())
}

#[test]
fn a_plain_boot_loads_the_built_in_modules_without_a_refusal_on_stderr() -> Result<(), Error> {
    let dream = Dream::launch()?.start()?;
    let mut term = dream.terminal()?;
    let out = term.output_of("echo booted", WAIT)?;
    assert!(out.contains("booted"), "{out:?}");
    let stderr = dream.stderr();
    assert!(
        !stderr.contains("compiled code does not fit"),
        "Wasmtime refused the code the build made: {stderr}"
    );
    Ok(())
}
