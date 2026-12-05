//! The startup banner, styled like vite's dev server.
//!
//! ```text
//!
//!   DREAM v0.1.0  ready in 123 ms
//!
//!   ➜  Local:   http://localhost:7777/
//!   ➜  Data:    ~/.config/dream
//!
//! ```

use std::io::{self, IsTerminal, Write};
use std::path::{MAIN_SEPARATOR, Path};

use drsh::theme::Role;

use crate::home::user_home;

/// Write the banner. Colors only go to a terminal, and never when
/// `NO_COLOR` is set to a non-empty value.
pub fn write(out: &mut impl Write, ready_ms: u128, local: &str, home: &Path) -> io::Result<()> {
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
            &format!("v{}", env!("CARGO_PKG_VERSION"))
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
    writeln!(
        out,
        "  {arrow}  {}   {}",
        paint(Role::BannerLabel, "Local:"),
        url(local, &paint)
    )?;
    writeln!(
        out,
        "  {arrow}  {}    {}",
        paint(Role::BannerLabel, "Data:"),
        paint(Role::BannerData, &tilde(home))
    )?;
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
fn tilde(path: &Path) -> String {
    let rest = user_home().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf));
    match rest {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{MAIN_SEPARATOR}{}", rest.display()),
        None => path.display().to_string(),
    }
}
