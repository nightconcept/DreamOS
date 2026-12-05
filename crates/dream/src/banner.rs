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

use crate::home::user_home;

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const MAGENTA: &str = "\x1b[35m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

/// Write the banner. Colors only go to a terminal, and never when
/// `NO_COLOR` is set to a non-empty value.
pub fn write(out: &mut impl Write, ready_ms: u128, local: &str, home: &Path) -> io::Result<()> {
    let color =
        io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let paint = |code: &str, text: &str| {
        if color {
            format!("{code}{text}{RESET}")
        } else {
            text.to_owned()
        }
    };
    let arrow = paint(GREEN, "➜");
    let title = paint(
        &format!("{BOLD}{MAGENTA}"),
        &format!("DREAM v{}", env!("CARGO_PKG_VERSION")),
    );
    let ready = paint(DIM, &format!("ready in {ready_ms} ms"));
    writeln!(out)?;
    writeln!(out, "  {title}  {ready}")?;
    writeln!(out)?;
    writeln!(
        out,
        "  {arrow}  {}   {}",
        paint(BOLD, "Local:"),
        paint(CYAN, local)
    )?;
    writeln!(
        out,
        "  {arrow}  {}    {}",
        paint(BOLD, "Data:"),
        tilde(home)
    )?;
    writeln!(out)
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
