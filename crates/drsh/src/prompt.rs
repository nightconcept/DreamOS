//! The greeting and the prompt's info line. See "Session start and prompt" in
//! `docs/repo/drsh.md`.

use unicode_width::UnicodeWidthStr;

use crate::config::Segments;
use crate::theme::Role;
use crate::{Login, Time, clock};

// Glyphs from the bundled Symbols Nerd Font (Nerd Fonts cheat sheet names).
/// nf-md-moon_waning_crescent
const CRESCENT: char = '\u{f0f65}';
/// nf-fa-folder_open
const FOLDER: char = '\u{f07c}';
/// nf-md-apps
const APPS: char = '\u{f003b}';
/// nf-fa-hourglass_half (before `took`)
const HOURGLASS: char = '\u{f252}';
/// nf-fa-clock_o (before the time)
const CLOCK: char = '\u{f017}';

// A Nerd Font glyph is drawn a little wider than its cell, so two spaces
// follow each glyph.

/// Spaces between two segments of the info line.
const GAP: &str = "  ";
/// A `took` segment shows only when the line ran longer than this.
const TOOK_AFTER_MS: u64 = 2000;

/// The greeting: the first line, then the last login when there is one. Each
/// line ends in a line break.
pub fn greeting(version: &str, stamp: Option<&str>, last: Option<Login>) -> String {
    let mut line1 = format!(
        "{}  {}",
        Role::GreetingGlyph.paint(&CRESCENT.to_string()),
        Role::GreetingName.paint(&format!("DreamOS {version}")),
    );
    if let Some(stamp) = stamp {
        line1.push(' ');
        line1.push_str(&Role::GreetingDetail.paint(&format!("({stamp})")));
    }
    match last {
        Some(login) => {
            let line2 = Role::GreetingDetail.paint(&format!(
                "Last login: {} from {}",
                clock::login(login.at),
                login.client.name()
            ));
            format!("{line1}\r\n{line2}\r\n")
        }
        None => format!("{line1}\r\n"),
    }
}

/// What the info line shows.
pub struct Info<'a> {
    pub cwd: &'a str,
    pub apps: usize,
    pub took_ms: Option<u64>,
    pub now: Time,
    pub cols: u16,
}

/// `/home/notes` -> `~/notes`; more than 3 parts keep the last 3 after `…/`.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn short_folder(cwd: &str) -> String {
    let path = match cwd.strip_prefix("/home") {
        Some("") => "~".to_owned(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => cwd.to_owned(),
    };
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() > 3 {
        format!("…/{}", parts[parts.len() - 3..].join("/"))
    } else {
        path
    }
}

/// The info line, without a line break, or `None` when every segment is off.
///
/// The segments are left to right: clock, folder, apps, took. When the line
/// does not fit, segments drop from the right. The clock never drops.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn info_line(info: &Info<'_>, on: &Segments) -> Option<String> {
    // (plain text for the width, role)
    let mut segments: Vec<(String, Role)> = Vec::new();
    if on.clock {
        segments.push((
            format!("{CLOCK}  {}", clock::hm(info.now)),
            Role::PromptClock,
        ));
    }
    let fixed = segments.len();
    if on.folder {
        segments.push((
            format!("{FOLDER}  {}", short_folder(info.cwd)),
            Role::PromptFolder,
        ));
    }
    if on.apps && info.apps > 0 {
        segments.push((format!("{APPS}  {}", info.apps), Role::PromptApps));
    }
    if on.took
        && let Some(ms) = info.took_ms.filter(|ms| *ms > TOOK_AFTER_MS)
    {
        segments.push((
            format!("{HOURGLASS}  took {}", clock::duration(ms)),
            Role::PromptTook,
        ));
    }
    // The last column stays empty, so the line never wraps.
    let room = usize::from(info.cols).saturating_sub(1);
    let width = |segments: &[(String, Role)]| -> usize {
        segments.iter().map(|(t, _)| t.width()).sum::<usize>()
            + GAP.len() * segments.len().saturating_sub(1)
    };
    // Keep at least one segment: the clock, or else the leftmost one.
    while width(&segments) > room && segments.len() > fixed.max(1) {
        segments.pop();
    }
    if segments.is_empty() {
        return None;
    }
    let painted: Vec<String> = segments.iter().map(|(t, role)| role.paint(t)).collect();
    Some(painted.join(GAP))
}
