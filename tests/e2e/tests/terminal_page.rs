//! F1-04: the web terminal page. The server side: the `theme` setting, the
//! vendored assets, and the typed text that the page shows.

use std::fs;
use std::time::Duration;

use dream_e2e::{Dream, Error};

const WAIT: Duration = Duration::from_secs(10);

/// A launch whose `DREAM_HOME` already holds this `config.toml`.
fn launch_with_config(config: &str) -> Result<dream_e2e::Launch, Error> {
    let launch = Dream::launch()?;
    let home = launch.temp_path().join("configured");
    fs::create_dir_all(&home)?;
    fs::write(home.join("config.toml"), config)?;
    Ok(launch.env("DREAM_HOME", home))
}

/// The `theme` the page gets from `/api/config`.
fn page_theme(dream: &Dream) -> Result<String, Error> {
    let page = dream.get("/api/config")?;
    assert_eq!(page.status, 200, "{}", page.body);
    let json: serde_json::Value = serde_json::from_str(&page.body)
        .unwrap_or_else(|e| panic!("/api/config is not JSON: {e}: {}", page.body));
    let theme = json["theme"]
        .as_str()
        .unwrap_or_else(|| panic!("/api/config has no theme string: {}", page.body));
    Ok(theme.to_owned())
}

#[test]
fn page_theme_is_auto_by_default() -> Result<(), Error> {
    let dream = Dream::start()?;
    assert_eq!(page_theme(&dream)?, "auto");
    Ok(())
}

#[test]
fn theme_in_config_toml_reaches_the_page() -> Result<(), Error> {
    for theme in ["auto", "tokyo-night-dark", "tokyo-night-light"] {
        let dream = launch_with_config(&format!("theme = \"{theme}\"\n"))?.start()?;
        assert_eq!(page_theme(&dream)?, theme);
    }
    Ok(())
}

#[test]
fn unknown_theme_in_config_toml_gives_a_one_line_error_that_names_the_file() {
    let cases = [
        (
            "theme = \"solarized\"\n",
            "`theme` must be \"auto\", \"tokyo-night-dark\" or \"tokyo-night-light\", not \"solarized\"",
        ),
        (
            "theme = 1\n",
            "`theme` must be \"auto\", \"tokyo-night-dark\" or \"tokyo-night-light\", not integer",
        ),
    ];
    for (text, expect) in cases {
        let launch = launch_with_config(text).expect("launch");
        let err = match launch.start() {
            Ok(_) => panic!("dream started with config.toml {text:?}"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("config.toml"), "{text:?}: {err}");
        assert!(err.contains(expect), "{text:?}: {err}");
        assert!(!err.contains("panicked"), "{text:?}: {err}");
    }
}

#[test]
fn new_config_toml_shows_the_theme_default() -> Result<(), Error> {
    let dream = Dream::start()?;
    let text = fs::read_to_string(dream.home().join("config.toml"))?;
    assert!(text.contains("# theme = \"auto\""), "config.toml:\n{text}");
    Ok(())
}

#[test]
fn page_assets_xterm_fonts_and_theme_are_served() -> Result<(), Error> {
    // The harness reads text bodies; the browser tests load the woff2 fonts.
    let dream = Dream::start()?;
    for path in [
        "/vendor/xterm/xterm.mjs",
        "/vendor/xterm/xterm.css",
        "/vendor/xterm/addon-fit.mjs",
        "/vendor/xterm/addon-unicode11.mjs",
        "/vendor/xterm/addon-webgl.mjs",
        "/vendor/xterm/LICENSE-addon-webgl",
        "/vendor/xterm/LICENSE",
        "/fonts/JetBrainsMono/OFL.txt",
        "/fonts/SymbolsNerdFont/LICENSE",
        "/theme/tokyo-night.json",
        "/theme/tokyo-night.css",
        "/terminal.js",
        "/style.css",
    ] {
        assert_eq!(dream.get(path)?.status, 200, "GET {path}");
    }
    Ok(())
}

#[test]
fn enter_echoes_a_new_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.send("hello")?;
    term.send("\r")?;
    term.expect("hello\r\n", WAIT)?;
    Ok(())
}

#[test]
fn backspace_erases_one_cell() -> Result<(), Error> {
    // Since F2-01 drsh edits the line: Backspace redraws it without the cell
    // (clear to the end of the screen, then `❯ a`).
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.send("ab")?;
    term.expect("ab", WAIT)?;
    term.send("\u{7f}")?;
    term.expect("\r\x1b[J\x1b[32m❯\x1b[0m a", WAIT)?;
    Ok(())
}
