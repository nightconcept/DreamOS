use std::fs;
use std::time::Duration;

use dream_e2e::{Dream, Error, get};

#[test]
fn home_page_returns_200_with_title_dream() -> Result<(), Error> {
    let dream = Dream::start()?;
    let page = dream.get("/")?;
    assert_eq!(page.status, 200);
    assert!(
        page.body.contains("<title>Dream</title>"),
        "page has no <title>Dream</title>:\n{}",
        page.body
    );
    Ok(())
}

#[test]
fn ready_url_is_on_localhost() -> Result<(), Error> {
    let dream = Dream::start()?;
    assert!(
        dream.url().starts_with("http://127.0.0.1:"),
        "unexpected url {}",
        dream.url()
    );
    Ok(())
}

#[test]
fn dream_creates_its_home_dir() -> Result<(), Error> {
    let dream = Dream::start()?;
    assert!(
        dream.home().is_dir(),
        "{} was not created",
        dream.home().display()
    );
    Ok(())
}

#[test]
fn restart_keeps_the_same_home_and_its_files() -> Result<(), Error> {
    let dream = Dream::start()?;
    let home = dream.home().to_path_buf();
    let old_pid = dream.pid();
    fs::write(home.join("marker.txt"), "still here")?;

    let dream = dream.restart()?;

    assert_eq!(dream.home(), home.as_path());
    assert_ne!(dream.pid(), old_pid, "restart did not start a new process");
    assert_eq!(fs::read_to_string(home.join("marker.txt"))?, "still here");
    assert_eq!(dream.get("/")?.status, 200);
    Ok(())
}

#[test]
fn dropping_dream_stops_the_server() -> Result<(), Error> {
    let dream = Dream::start()?;
    let url = format!("{}/", dream.url());
    assert_eq!(get(&url)?.status, 200);

    drop(dream);

    assert!(get(&url).is_err(), "{url} still answers after drop");
    Ok(())
}

#[test]
fn terminal_echoes_what_is_sent() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.send("hello dream")?;
    term.expect("hello dream", Duration::from_secs(5))?;
    Ok(())
}

#[test]
fn expect_timeout_error_shows_the_screen() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.send("abc123")?;
    term.expect("abc123", Duration::from_secs(5))?;

    let err = term
        .expect("never-sent", Duration::from_millis(200))
        .expect_err("expect should time out");

    let message = err.to_string();
    assert!(
        message.contains("never-sent"),
        "error does not name the text: {message}"
    );
    assert!(
        message.contains("abc123"),
        "error does not show the screen: {message}"
    );
    Ok(())
}
