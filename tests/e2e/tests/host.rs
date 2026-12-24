//! `dream up --host <addr>`: listen on the given address. The default stays
//! loopback only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use dream_e2e::{Dream, Error, dream_bin};

const WAIT: Duration = Duration::from_secs(10);

fn port_of(url: &str) -> u16 {
    url.trim_end_matches('/')
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("no port in {url}"))
}

/// Start dream with these `up` flags and wait for the whole banner.
fn start(args: &[&str]) -> Result<Dream, Error> {
    let mut dream = Dream::launch()?
        .args(["up"].iter().chain(args).copied())
        .start()?;
    dream.expect_stdout("Data:", WAIT)?;
    Ok(dream)
}

/// The URL on a banner line that starts with `label`, if there is one.
fn banner_url(stdout: &str, label: &str) -> Option<String> {
    let line = stdout.lines().find(|l| l.contains(label))?;
    line.split_whitespace()
        .find(|w| w.starts_with("http://"))
        .map(str::to_owned)
}

/// This machine's address on its default route (what other machines use),
/// found without sending anything. `None` on a host with no network.
fn lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

fn accepts(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok()
}

#[test]
fn host_0_0_0_0_serves_on_every_interface_and_shows_a_network_line() -> Result<(), Error> {
    let dream = start(&["--host", "0.0.0.0", "--port", "0"])?;
    let port = port_of(dream.url());
    assert_eq!(dream.url(), format!("http://127.0.0.1:{port}"));
    assert_eq!(dream.get("/")?.status, 200);
    let out = dream.stdout();
    let local = format!("➜  Local:   http://localhost:{port}/");
    assert!(out.contains(&local), "banner has no {local:?}:\n{out}");
    let network = banner_url(out, "➜  Network: ")
        .unwrap_or_else(|| panic!("banner has no `➜  Network: ` line:\n{out}"));
    assert!(
        network.ends_with(&format!(":{port}/")),
        "Network URL {network} is not on port {port}:\n{out}"
    );
    // The Network URL really answers: dream is not on loopback only.
    assert_eq!(dream_e2e::get(&network)?.status, 200, "GET {network}");
    // Local comes before Network, and Data stays last.
    let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{out}"));
    assert!(at("Local:") < at("Network:") && at("Network:") < at("Data:"));
    Ok(())
}

#[test]
fn host_double_colon_shows_the_ipv6_loopback_as_its_local_url() -> Result<(), Error> {
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_err() {
        eprintln!("skipped: this machine has no IPv6 loopback");
        return Ok(());
    }
    let dream = start(&["--host", "::", "--port", "0"])?;
    let port = port_of(dream.url());
    let out = dream.stdout();
    let local = format!("➜  Local:   http://[::1]:{port}/");
    assert!(out.contains(&local), "banner has no {local:?}:\n{out}");
    assert!(!out.contains("localhost"), "banner names localhost:\n{out}");
    Ok(())
}

#[test]
fn host_127_0_0_1_listens_on_that_address_only() -> Result<(), Error> {
    let dream = start(&["--host", "127.0.0.1", "--port", "0"])?;
    let port = port_of(dream.url());
    assert_eq!(dream.url(), format!("http://127.0.0.1:{port}"));
    assert_eq!(dream.get("/")?.status, 200);
    let out = dream.stdout();
    let local = format!("➜  Local:   http://127.0.0.1:{port}/");
    assert!(out.contains(&local), "banner has no {local:?}:\n{out}");
    assert!(
        !out.contains("Network:"),
        "loopback has no Network line:\n{out}"
    );
    let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
    assert!(!accepts(v6), "dream also answers on {v6}");
    Ok(())
}

#[test]
fn host_with_a_taken_port_falls_back_to_the_next_free_port() -> Result<(), Error> {
    let taken = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let port = taken.local_addr()?.port();
    let dream = start(&["--host", "0.0.0.0", "--port", &port.to_string()])?;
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

#[test]
fn without_host_dream_is_not_reachable_on_the_network_address() -> Result<(), Error> {
    let dream = start(&["--port", "0"])?;
    let port = port_of(dream.url());
    assert_eq!(dream.get("/")?.status, 200);
    assert!(
        !dream.stdout().contains("Network:"),
        "default has no Network line:\n{}",
        dream.stdout()
    );
    match lan_ip() {
        Some(ip) => {
            let addr = SocketAddr::new(ip, port);
            assert!(!accepts(addr), "dream answers on {addr} without --host");
        }
        None => eprintln!("skipped the network check: this host has no network address"),
    }
    Ok(())
}

#[test]
fn host_that_is_not_an_ip_address_is_an_error() {
    let err = match Dream::launch()
        .expect("launch")
        .args(["up", "--host", "example", "--port", "0"])
        .start()
    {
        Ok(_) => panic!("dream started with --host example"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("--host"), "{err}");
    assert!(err.contains("example"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn up_help_warns_that_a_non_loopback_host_has_no_authentication() {
    let out = std::process::Command::new(dream_bin())
        .args(["up", "--help"])
        .output()
        .expect("run dream up --help");
    let text = String::from_utf8_lossy(&out.stdout).replace('\n', " ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        text.contains("exposes Dream's terminal on the network with no authentication"),
        "{text}"
    );
}
