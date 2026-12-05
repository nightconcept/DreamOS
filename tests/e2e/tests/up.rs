//! `dream up`: default command, port, banner, DREAM_HOME, shutdown, --dev.

use std::fs;
use std::net::TcpListener;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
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
    assert!(out.contains("DREAM v0.1.0"), "no version:\n{out}");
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
