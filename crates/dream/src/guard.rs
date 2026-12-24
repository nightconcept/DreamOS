use std::net::{Ipv4Addr, Ipv6Addr};

use axum::http::{HeaderMap, header};

const SEC_FETCH_SITE: &str = "sec-fetch-site";

/// The rule for the agent port (`/rpc`, `/mcp`): no web page at all, and a
/// local `Host`.
pub fn agent(headers: &HeaderMap) -> Result<(), &'static str> {
    if headers.contains_key(header::ORIGIN) || headers.contains_key(SEC_FETCH_SITE) {
        return Err(
            "forbidden: the agent port (/rpc, /mcp) takes no requests from web pages (this one has an Origin)",
        );
    }
    local_host(headers).map(|_| ())
}

/// The rule for `/ws/terminal` and `/ws/chat`: a local `Host`, and either Dream's own page
/// (an `Origin` of exactly `http://<Host>`) or a client that is not a web
/// page (no `Origin`, and no fetch metadata that names another site).
pub fn own_page(headers: &HeaderMap) -> Result<(), &'static str> {
    let host = local_host(headers)?;
    let site = headers.get(SEC_FETCH_SITE).map(|v| v.as_bytes());
    if site.is_some_and(|site| site != b"same-origin") {
        return Err(
            "forbidden: the terminal and the chat box open only from Dream's own page (this request came from another site)",
        );
    }
    match headers.get(header::ORIGIN) {
        None => Ok(()),
        Some(origin)
            if origin
                .to_str()
                .ok()
                .and_then(|origin| origin.strip_prefix("http://"))
                .is_some_and(|authority| authority.eq_ignore_ascii_case(host)) =>
        {
            Ok(())
        }
        Some(_) => Err(
            "forbidden: the terminal and the chat box open only from Dream's own page (this Origin is another site)",
        ),
    }
}

fn local_host(headers: &HeaderMap) -> Result<&str, &'static str> {
    match headers.get(header::HOST).and_then(|h| h.to_str().ok()) {
        Some(host) if is_localhost_or_ip(host) => Ok(host),
        _ => Err("forbidden: the Host header must be localhost or an IP address"),
    }
}

fn is_localhost_or_ip(host: &str) -> bool {
    let port_ok = |port: &str| {
        port.is_empty()
            || port
                .strip_prefix(':')
                .is_some_and(|p| p.parse::<u16>().is_ok())
    };
    if let Some(rest) = host.strip_prefix('[') {
        return rest
            .split_once(']')
            .is_some_and(|(ip, port)| ip.parse::<Ipv6Addr>().is_ok() && port_ok(port));
    }
    let (name, port) = match host.find(':') {
        Some(at) => host.split_at(at),
        None => (host, ""),
    };
    port_ok(port) && (name.eq_ignore_ascii_case("localhost") || name.parse::<Ipv4Addr>().is_ok())
}
