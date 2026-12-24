//! The container image (`docker/Dockerfile`): run it as a user would.
//!
//! Slow, so only `just docker-test` runs these (`DREAM_CONTAINER_TESTS=1`).
//! Otherwise, or without Docker, each test prints why it skipped. Build the
//! image first with `just docker`.

use std::time::Duration;

use dream_e2e::{Dream, Error, skip_container};

const WAIT: Duration = Duration::from_secs(20);

#[test]
fn container_serves_the_page() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    let dream = Dream::container()?;
    let page = dream.get("/")?;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("<title>Dream</title>"), "{}", page.body);
    let logs = dream.logs();
    assert!(
        logs.contains("➜  Local:   http://localhost:7777/"),
        "no Local line:\n{logs}"
    );
    Ok(())
}

#[test]
fn container_terminal_round_trips() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    let dream = Dream::container()?;
    let mut term = dream.terminal()?;
    term.send("hello container")?;
    term.expect("hello container", Duration::from_secs(10))?;
    Ok(())
}

#[test]
fn container_data_persists_in_the_volume_across_a_restart() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    let dream = Dream::container()?;
    // dream made its home in the volume on the first start.
    let config = dream.exec(&["cat", "/data/config.toml"])?;
    assert!(
        config.contains("theme"),
        "no defaults in config.toml:\n{config}"
    );
    dream.exec(&[
        "sh",
        "-c",
        "echo 'theme = \"tokyo-night-light\"' >> /data/config.toml",
    ])?;
    assert!(dream.get("/api/config")?.body.contains("\"auto\""));
    // A file in Dream's own filesystem, committed to the computer's
    // dream.db in the volume.
    let mut term = dream.terminal()?;
    term.expect("❯", WAIT)?;
    let out = term.output_of("\"kept in the volume\" | save notes.txt", WAIT)?;
    assert_eq!(out, "");
    drop(term);

    // A new container on the same volume reads the edited file. (The old
    // one is removed with `docker rm --force`: a SIGKILL.)
    let dream = dream.restart()?;
    let body = dream.get("/api/config")?.body;
    let config: serde_json::Value = serde_json::from_str(&body).expect("config is JSON");
    assert_eq!(config["theme"], "tokyo-night-light", "{body}");
    let config = dream.exec(&["cat", "/data/config.toml"])?;
    assert!(
        config.ends_with("theme = \"tokyo-night-light\"\n"),
        "edit lost:\n{config}"
    );
    let computers = dream.exec(&["ls", "/data/computers"])?;
    assert_eq!(computers.trim(), "default");
    let files = dream.exec(&["ls", "/data/computers/default"])?;
    assert!(files.lines().any(|f| f == "dream.db"), "{files}");
    // The committed file is back, from dream.db.
    let mut term = dream.terminal()?;
    term.expect("❯", WAIT)?;
    let out = dream_e2e::plain(&term.output_of("cat notes.txt", WAIT)?);
    assert_eq!(out, "kept in the volume");
    Ok(())
}

#[test]
fn container_runs_dream_as_a_non_root_user() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    let dream = Dream::container()?;
    // PID 1 is dream itself (the image runs it directly).
    let cmdline = dream.exec(&["cat", "/proc/1/cmdline"])?;
    assert!(cmdline.starts_with("dream\0up\0"), "PID 1 is {cmdline:?}");
    let status = dream.exec(&["cat", "/proc/1/status"])?;
    let uid = status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .unwrap_or_else(|| panic!("no Uid line:\n{status}"));
    // Real, effective, saved and filesystem uid: all the image's `dream` user.
    let ids: Vec<&str> = uid.split_whitespace().collect();
    assert_eq!(ids, ["10001"; 4], "uid line {uid:?}");
    Ok(())
}

#[test]
fn container_is_healthy_with_the_port_from_config_toml() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    // No `--port` and no environment variable: only config.toml names 8123.
    let mut dream = Dream::container_with_config("port = 8123", 8123)?;
    dream.wait_healthy()?;
    assert_eq!(dream.exec(&["cat", "/data/port"])?.trim(), "8123");
    Ok(())
}

#[test]
fn container_is_healthy_on_the_default_port() -> Result<(), Error> {
    if skip_container() {
        return Ok(());
    }
    let mut dream = Dream::container()?;
    dream.wait_healthy()?;
    Ok(())
}
