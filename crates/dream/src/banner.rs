//! The startup banner, styled like vite's dev server.
//!
//! ```text
//!
//!   DREAM v0.1.0 (2026-12-04 a1b2c3d)  ready in 123 ms
//!
//!   ➜  Local:   http://localhost:7777/
//!   ➜  Data:    ~/.config/dream
//!
//! ```
//!
//! With `--host 0.0.0.0` a `➜  Network: http://<address>:7777/` line follows
//! the `Local:` line. With `--host ::` the `Local:` URL is `http://[::1]:7777/`.

use std::io::{self, IsTerminal, Write};
use std::path::{MAIN_SEPARATOR, Path};

use drsh::theme::Role;

use crate::home::user_home;

/// A labelled URL line of the banner.
pub enum Url {
    /// `➜  Local:   <url>`: reachable from this machine.
    Local(String),
    /// `➜  Network: <url>`: reachable from other machines.
    Network(String),
}

/// Write the banner. Colors only go to a terminal, and never when
/// `NO_COLOR` is set to a non-empty value.
pub fn write(
    out: &mut impl Write,
    ready_ms: u128,
    urls: &[Url],
    home: &Path,
    apps: &[String],
    kernel: Option<&str>,
) -> io::Result<()> {
    let color =
        io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let paint = |role: Role, text: &str| {
        if color {
            role.paint(text)
        } else {
            text.to_owned()
        }
    };
    let arrow = paint(Role::BannerArrow, "➜");
    let title = format!(
        "{} {}",
        paint(Role::BannerName, "DREAM"),
        paint(
            Role::BannerVersion,
            &format!("v{}", env!("DREAM_BUILD_VERSION"))
        ),
    );
    let ready = format!(
        "{}{}{}",
        paint(Role::BannerReadyText, "ready in "),
        paint(Role::BannerReadyTime, &ready_ms.to_string()),
        paint(Role::BannerReadyText, " ms"),
    );
    writeln!(out)?;
    writeln!(out, "  {title}  {ready}")?;
    writeln!(out)?;
    for line in urls {
        let (label, address) = match line {
            Url::Local(address) => ("Local:", address),
            Url::Network(address) => ("Network:", address),
        };
        // Labels pad to the width of `Network:`, like vite.
        let pad = " ".repeat("Network:".len() - label.len() + 1);
        writeln!(
            out,
            "  {arrow}  {}{pad}{}",
            paint(Role::BannerLabel, label),
            url(address, &paint)
        )?;
    }
    writeln!(
        out,
        "  {arrow}  {}    {}",
        paint(Role::BannerLabel, "Data:"),
        paint(Role::BannerData, &tilde(home))
    )?;
    if let Some(kernel) = kernel {
        writeln!(
            out,
            "  {arrow}  {}  {kernel}",
            paint(Role::BannerLabel, "Kernel:")
        )?;
    }
    for (n, line) in apps.iter().enumerate() {
        if n == 0 {
            writeln!(
                out,
                "  {arrow}  {}    {line}",
                paint(Role::BannerLabel, "Apps:")
            )?;
        } else {
            writeln!(out, "              {line}")?;
        }
    }
    writeln!(out)
}

/// Paint a URL in the URL role, with its port in the port role.
fn url(local: &str, paint: &impl Fn(Role, &str) -> String) -> String {
    let host_start = local.find("://").map_or(0, |i| i + 3);
    let Some(colon) = local[host_start..].find(':').map(|i| host_start + i + 1) else {
        return paint(Role::BannerUrl, local);
    };
    let digits = local[colon..]
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    if digits == 0 {
        return paint(Role::BannerUrl, local);
    }
    let (head, rest) = local.split_at(colon);
    let (port, tail) = rest.split_at(digits);
    format!(
        "{}{}{}",
        paint(Role::BannerUrl, head),
        paint(Role::BannerPort, port),
        paint(Role::BannerUrl, tail)
    )
}

/// Show `path` with the user's home dir as `~`.
pub fn tilde(path: &Path) -> String {
    let rest = user_home().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf));
    match rest {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{MAIN_SEPARATOR}{}", rest.display()),
        None => path.display().to_string(),
    }
}
