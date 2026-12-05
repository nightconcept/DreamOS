//! Theme in code: `drsh::theme` is generated from `web/theme/tokyo-night.json`,
//! the CSS twin agrees with the JSON, and the banner takes its colors from
//! `Role`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use drsh::theme::{Palette, Role, THEMES};
use serde_json::Value;

fn theme_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("web")
        .join("theme")
}

fn json() -> Value {
    let text = fs::read_to_string(theme_dir().join("tokyo-night.json")).expect("read the JSON");
    serde_json::from_str(&text).expect("parse the JSON")
}

fn palette(id: &str) -> &'static Palette {
    THEMES
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no generated theme {id}"))
}

fn as_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn string_map(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .expect("an object")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("a string").to_owned()))
        .collect()
}

const XTERM_ANSI: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite",
];

#[test]
fn generated_palettes_match_the_json() {
    let json = json();
    let themes = json["themes"].as_object().expect("themes");
    assert_eq!(THEMES.len(), themes.len(), "theme count");
    for (id, theme) in themes {
        let generated = palette(id);
        assert_eq!(generated.variant, theme["variant"].as_str().unwrap());
        assert_eq!(
            as_map(generated.base),
            string_map(&theme["palette"]),
            "{id} base"
        );
        assert_eq!(
            as_map(generated.tokens),
            string_map(&theme["tokens"]),
            "{id} tokens"
        );
        // ANSI 0-15 and 16-21 come from the xterm object, a separate list in the JSON.
        let xterm = &theme["xterm"];
        for (i, key) in XTERM_ANSI.iter().enumerate() {
            assert_eq!(
                generated.ansi[i],
                xterm[key].as_str().unwrap(),
                "{id} ansi {i}"
            );
        }
        for (i, hex) in xterm["extendedAnsi"].as_array().unwrap().iter().enumerate() {
            assert_eq!(
                generated.ansi[16 + i],
                hex.as_str().unwrap(),
                "{id} ansi {}",
                16 + i
            );
        }
    }
}

#[test]
fn generated_roles_are_the_json_roles() {
    let json = json();
    let roles = json["roles"].as_object().expect("roles");
    assert_eq!(Role::ALL.len(), roles.len());
    for role in Role::ALL {
        let entry = &roles[role.name()];
        assert_eq!(
            role.bold(),
            entry["bold"].as_bool().unwrap(),
            "{}",
            role.name()
        );
        match entry["ansi"].as_u64() {
            Some(n) => assert_eq!(u64::from(role.ansi()), n, "{}", role.name()),
            None => assert!(role.is_default(), "{}", role.name()),
        }
    }
}

#[test]
fn roles_give_the_sgr_codes_in_the_design_tables() {
    // Literals from docs/repo/design.md.
    let expected = [
        (Role::String, 2, "32"),
        (Role::Number, 16, "38;5;16"),
        (Role::Bool, 14, "96"),
        (Role::Null, 20, "38;5;20"),
        (Role::TableHeader, 10, "1;92"),
        (Role::TableBorder, 8, "90"),
        (Role::Directory, 4, "1;34"),
        (Role::ErrorTitle, 1, "1;31"),
        (Role::WarningTitle, 3, "1;33"),
        (Role::PromptOk, 2, "32"),
        (Role::PromptFolder, 4, "1;34"),
        (Role::PromptTook, 3, "33"),
        (Role::BannerName, 4, "1;34"),
        (Role::BannerPort, 6, "1;36"),
    ];
    for (role, ansi, sgr) in expected {
        assert_eq!(role.ansi(), ansi, "{}", role.name());
        assert_eq!(role.sgr(), sgr, "{}", role.name());
    }
    assert_eq!(Role::Default.sgr(), "39");
    assert_eq!(Role::BannerLabel.sgr(), "1");
    assert!(Role::BannerLabel.is_default());
}

/// `(theme id, variable, value)` for every custom property in the CSS.
fn css_vars(css: &str) -> Vec<(String, BTreeMap<String, String>)> {
    let mut blocks = Vec::new();
    let mut selector_start = 0;
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let selector = css[selector_start..i].trim();
                let end = i + css[i..].find('}').expect("a closing brace");
                if !selector.starts_with('@') {
                    let id = if selector.contains("tokyo-night-dark") {
                        "tokyo-night-dark"
                    } else if selector.contains("tokyo-night-light")
                        || selector.contains(":not([data-theme])")
                    {
                        "tokyo-night-light"
                    } else {
                        panic!("unknown CSS selector {selector:?}")
                    };
                    let vars = css[i + 1..end]
                        .lines()
                        .filter_map(|l| l.trim().strip_prefix("--"))
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| {
                            (
                                k.trim().to_owned(),
                                v.trim().trim_end_matches(';').to_owned(),
                            )
                        })
                        .collect();
                    blocks.push((id.to_owned(), vars));
                    i = end;
                }
                selector_start = i + 1;
            }
            b'}' => selector_start = i + 1,
            _ => {}
        }
        i += 1;
    }
    blocks
}

#[test]
fn css_and_json_agree_on_every_token_and_ansi_value() {
    let json = json();
    let css = fs::read_to_string(theme_dir().join("tokyo-night.css")).expect("read the CSS");
    let blocks = css_vars(&css);
    assert_eq!(
        blocks.len(),
        3,
        "dark, auto-light and explicit light blocks"
    );
    for (id, vars) in blocks {
        let theme = &json["themes"][id.as_str()];
        let mut expected = string_map(&theme["tokens"]);
        for (slot, hex) in string_map(&theme["palette"]) {
            expected.insert(slot, hex);
        }
        let xterm = &theme["xterm"];
        for (i, key) in XTERM_ANSI.iter().enumerate() {
            expected.insert(format!("ansi-{i}"), xterm[key].as_str().unwrap().to_owned());
        }
        for (i, hex) in xterm["extendedAnsi"].as_array().unwrap().iter().enumerate() {
            expected.insert(format!("ansi-{}", 16 + i), hex.as_str().unwrap().to_owned());
        }
        for (name, hex) in &expected {
            assert_eq!(
                vars.get(name),
                Some(hex),
                "{id}: --{name} differs between CSS and JSON"
            );
        }
        for name in vars.keys() {
            assert!(
                expected.contains_key(name),
                "{id}: --{name} is in the CSS but not the JSON"
            );
        }
    }
}

#[cfg(unix)]
mod banner_in_a_terminal {
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use dream_e2e::dream_bin;

    /// Run `dream up` with a pseudo-terminal as stdout, and return what it
    /// printed up to the `Data:` line.
    fn banner(no_color: bool) -> String {
        let (mut master, mut slave) = (0, 0);
        // SAFETY: both out pointers are valid, and the other arguments may be null.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(rc, 0, "openpty failed");
        // SAFETY: openpty returned these two fds and nothing else owns them.
        let (master, slave) = unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        let temp = tempfile::tempdir().expect("temp dir");
        let mut cmd = Command::new(dream_bin());
        cmd.args(["up", "--port", "0", "--no-open", "--ready-json"])
            .env("DREAM_HOME", temp.path().join("dream"))
            .env("HOME", temp.path())
            .env_remove("NO_COLOR")
            .stdin(Stdio::null())
            .stdout(Stdio::from(slave))
            .stderr(Stdio::null());
        if no_color {
            cmd.env("NO_COLOR", "1");
        }
        let mut child = cmd.spawn().expect("start dream");
        drop(cmd); // closes our copy of the slave, so only the child holds it
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut master = master;
            let mut buf = [0u8; 1024];
            while let Ok(n) = master.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !String::from_utf8_lossy(&seen).contains("Data:") {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(chunk) => seen.extend(chunk),
                Err(_) => break,
            }
        }
        // Wait for the rest of the Data line.
        while !seen.ends_with(b"\n\r\n") && !seen.ends_with(b"\n\n") {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(chunk) => seen.extend(chunk),
                Err(_) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let text = String::from_utf8_lossy(&seen).into_owned();
        assert!(
            text.contains("Data:"),
            "no banner in the terminal output:\n{text:?}"
        );
        text
    }

    #[test]
    fn banner_in_a_terminal_uses_the_role_colors() {
        let out = banner(false);
        // The version carries the build info (F2-01).
        let version = dream_e2e::build_info_from_git().expect("git can read the build info");
        let name = format!("\x1b[1;34mDREAM\x1b[0m \x1b[35mv{version}\x1b[0m");
        for want in [
            name.as_str(),
            "\x1b[39mready in \x1b[0m\x1b[1m",
            "\x1b[0m\x1b[39m ms\x1b[0m",
            "\x1b[32m➜\x1b[0m  \x1b[1mLocal:\x1b[0m   \x1b[36mhttp://localhost:\x1b[0m\x1b[1;36m",
            "\x1b[0m\x1b[36m/\x1b[0m",
            "\x1b[32m➜\x1b[0m  \x1b[1mData:\x1b[0m    \x1b[36m",
        ] {
            assert!(out.contains(want), "banner lacks {want:?}:\n{out:?}");
        }
        // The banner never uses a color outside the host's 0-15 palette.
        assert!(
            !out.contains("38;5;"),
            "extended color in the banner:\n{out:?}"
        );
    }

    #[test]
    fn banner_in_a_terminal_has_no_color_when_no_color_is_set() {
        let out = banner(true);
        assert!(
            !out.contains('\u{1b}'),
            "ANSI escape with NO_COLOR set:\n{out:?}"
        );
        assert!(out.contains("DREAM v"), "{out:?}");
    }
}
