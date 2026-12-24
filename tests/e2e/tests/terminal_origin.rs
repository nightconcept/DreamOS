//! `/ws/terminal` opens only for Dream's own page, or for a client that is
//! not a web page. A page on another site, or one that rebinds its own name
//! to this machine, gets 403 and no session.

use std::time::Duration;

use dream_e2e::{Dream, Error, Handshake, Terminal, plain};

const WAIT: Duration = Duration::from_secs(10);

fn port_of(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit(':')
        .next()
        .unwrap_or_else(|| panic!("no port in {url}"))
        .to_owned()
}

fn refused(dream: &Dream, headers: &[(&str, &str)]) -> Result<(), Error> {
    match dream.socket_with("/ws/terminal", headers)? {
        Handshake::Refused(response) => {
            assert_eq!(response.status, 403, "{headers:?}: {}", response.body);
            assert!(
                response.body.starts_with("forbidden: "),
                "{headers:?}: {}",
                response.body
            );
            Ok(())
        }
        Handshake::Open(_) => panic!("{headers:?}: the terminal opened"),
    }
}

fn opened(dream: &Dream, path: &str, headers: &[(&str, &str)]) -> Result<Terminal, Error> {
    match dream.socket_with(path, headers)? {
        Handshake::Open(term) => Ok(*term),
        Handshake::Refused(response) => {
            panic!("{headers:?}: HTTP {} {}", response.status, response.body)
        }
    }
}

fn nothing_ran(dream: &Dream) -> Result<(), Error> {
    let listed = dream.rpc("fs.list", serde_json::json!({ "path": "/home" }))?;
    assert_eq!(
        listed["result"]["value"],
        serde_json::json!([]),
        "no refused socket ran a line: {listed}"
    );
    Ok(())
}

#[test]
fn a_page_on_another_site_cannot_open_a_terminal() -> Result<(), Error> {
    let dream = Dream::start()?;
    let port = port_of(dream.url());
    let other_port = format!(
        "http://127.0.0.1:{}",
        port.parse::<u16>().map_or(1, |p| p ^ 1)
    );
    let https = format!("https://127.0.0.1:{port}");
    for origin in [
        "http://evil.example",
        "null",
        other_port.as_str(),
        https.as_str(),
    ] {
        refused(
            &dream,
            &[("Origin", origin), ("Sec-Fetch-Site", "cross-site")],
        )?;
        refused(&dream, &[("Origin", origin)])?;
    }
    nothing_ran(&dream)
}

#[test]
fn a_missing_origin_with_fetch_metadata_from_another_site_is_refused() -> Result<(), Error> {
    let dream = Dream::start()?;
    for site in ["cross-site", "same-site", "none"] {
        refused(&dream, &[("Sec-Fetch-Site", site)])?;
    }
    nothing_ran(&dream)?;
    let mut term = opened(&dream, "/ws/terminal", &[])?;
    assert_eq!(plain(&term.output_of("1 + 1", WAIT)?).trim(), "2");
    Ok(())
}

#[test]
fn a_rebound_host_name_cannot_open_a_terminal() -> Result<(), Error> {
    let dream = Dream::start()?;
    let port = port_of(dream.url());
    for name in ["evil.example", "localhost.evil.example", "127.0.0.1.nip.io"] {
        let host = format!("{name}:{port}");
        let origin = format!("http://{host}");
        refused(
            &dream,
            &[
                ("Host", &host),
                ("Origin", &origin),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )?;
        refused(&dream, &[("Host", &host)])?;
    }
    nothing_ran(&dream)
}

#[test]
fn dreams_own_page_opens_a_terminal_from_each_local_address() -> Result<(), Error> {
    let dream = Dream::start()?;
    let port = port_of(dream.url());
    for name in ["localhost", "127.0.0.1", "[::1]"] {
        let host = format!("{name}:{port}");
        let origin = format!("http://{host}");
        let mut term = opened(
            &dream,
            "/ws/terminal",
            &[
                ("Host", &host),
                ("Origin", &origin),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )?;
        assert_eq!(
            plain(&term.output_of("1 + 1", WAIT)?).trim(),
            "2",
            "{origin}"
        );
        let elsewhere = format!("http://{name}:{}", port.parse::<u16>().map_or(1, |p| p ^ 1));
        refused(&dream, &[("Host", &host), ("Origin", &elsewhere)])?;
    }
    Ok(())
}

#[test]
fn dreams_own_page_opens_a_terminal_on_the_host_address_in_the_banner() -> Result<(), Error> {
    let mut dream = Dream::launch()?
        .args(["up", "--host", "0.0.0.0", "--port", "0"])
        .start()?;
    dream.expect_stdout("Data:", WAIT)?;
    let network = dream
        .stdout()
        .lines()
        .find(|l| l.contains("Network:"))
        .and_then(|l| l.split_whitespace().find(|w| w.starts_with("http://")))
        .map(|url| url.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| panic!("banner has no Network line:\n{}", dream.stdout()));
    let host = network.trim_start_matches("http://").to_owned();
    let mut term = opened(
        &dream,
        "/ws/terminal",
        &[
            ("Host", &host),
            ("Origin", &network),
            ("Sec-Fetch-Site", "same-origin"),
        ],
    )?;
    assert_eq!(
        plain(&term.output_of("1 + 1", WAIT)?).trim(),
        "2",
        "{network}"
    );
    refused(
        &dream,
        &[("Host", &host), ("Origin", "http://evil.example")],
    )?;
    Ok(())
}

#[test]
fn dreams_own_page_reconnects_to_its_session_after_a_restart() -> Result<(), Error> {
    let dream = Dream::start()?;
    let page = |dream: &Dream| {
        let host = dream.url().trim_start_matches("http://").to_owned();
        (host, dream.url().to_owned())
    };
    let (host, origin) = page(&dream);
    let headers = [
        ("Host", host.as_str()),
        ("Origin", origin.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
    ];
    let mut term = opened(&dream, "/ws/terminal", &headers)?;
    let key = term.session_key(WAIT)?;
    term.output_of("cd /config", WAIT)?;
    drop(term);
    let dream = dream.restart()?;
    let (host, origin) = page(&dream);
    let headers = [
        ("Host", host.as_str()),
        ("Origin", origin.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
    ];
    let mut term = opened(&dream, &format!("/ws/terminal?session={key}"), &headers)?;
    assert_eq!(plain(&term.output_of("pwd", WAIT)?).trim(), "/config");
    let evil = [("Host", host.as_str()), ("Origin", "http://evil.example")];
    match dream.socket_with(&format!("/ws/terminal?session={key}"), &evil)? {
        Handshake::Refused(response) => assert_eq!(response.status, 403, "{}", response.body),
        Handshake::Open(_) => panic!("a foreign page reopened the session"),
    }
    Ok(())
}

#[test]
fn the_page_and_every_asset_refuse_to_be_framed() -> Result<(), Error> {
    let dream = Dream::start()?;
    for path in ["/", "/style.css", "/terminal.js", "/missing", "/api/config"] {
        let page = dream.get(path)?;
        let header = |name: &str| {
            page.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            header("content-security-policy"),
            Some("frame-ancestors 'none'"),
            "{path}"
        );
        assert_eq!(header("x-frame-options"), Some("DENY"), "{path}");
    }
    Ok(())
}
