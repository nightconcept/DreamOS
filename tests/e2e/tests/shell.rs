//! F2-01: drsh behind `/ws/terminal`: the line editor, the history, the
//! greeting and the two-line prompt.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal};

const WAIT: Duration = Duration::from_secs(10);

// Nerd Font glyphs, as docs/repo/drsh.md and crates/drsh name them.
const CRESCENT: &str = "\u{f0f65}";
const FOLDER: &str = "\u{f07c}";
const HOURGLASS: &str = "\u{f252}";
const CLOCK: &str = "\u{f017}";

// SGR from the design.md tables.
const OK: &str = "\x1b[32m❯";
const FAILED: &str = "\x1b[31m❯";

// Keys as xterm.js sends them.
const LEFT: &str = "\x1b[D";
const RIGHT: &str = "\x1b[C";
const UP: &str = "\x1b[A";
const DOWN: &str = "\x1b[B";
const HOME: &str = "\x1b[H";
const END: &str = "\x1b[F";
const BACKSPACE: &str = "\x7f";
const DELETE: &str = "\x1b[3~";
const CTRL_A: &str = "\x01";
const CTRL_E: &str = "\x05";
const CTRL_C: &str = "\x03";
const CTRL_L: &str = "\x0c";

/// `text` without escape sequences: CSI (colors, cursor moves) and OSC
/// (the title).
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else if c == '\x1b' && chars.peek() == Some(&']') {
            for c in chars.by_ref() {
                if c == '\x07' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A session whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal()?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// Wait for the next prompt. Returns its info line without colors, and the
/// raw text of the `❯` it ends with (SGR included).
fn next_prompt(term: &mut Terminal) -> Result<(String, String), Error> {
    // A line that waited repaints its own `❯` (save cursor, up, `❯`) first:
    // that one is not the prompt.
    loop {
        term.expect("❯", WAIT)?;
        let tail = term.matched().rsplit_once("\r\n").map_or("", |(_, t)| t);
        if !tail.starts_with("\x1b7") {
            break;
        }
    }
    let matched = term.matched();
    let (before, symbol) = matched
        .rsplit_once("\r\n")
        .unwrap_or_else(|| panic!("no line break before the prompt: {matched:?}"));
    let info = before.rsplit_once("\r\n").map_or(before, |(_, line)| line);
    // After Ctrl-L the info line follows the clear, not a line break.
    let info = info.rsplit_once("\x1b[3J").map_or(info, |(_, line)| line);
    let symbol = symbol.trim_start_matches("\r\x1b[J").to_owned();
    Ok((plain(info), symbol))
}

/// Run a line and wait for its output line.
fn run(term: &mut Terminal, line: &str, output: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("\r\n{output}\r\n"), WAIT)
}

/// The info line after its clock. Fails unless the line starts with the
/// clock glyph, two spaces and a 24-hour time like `20:14`.
fn after_clock(info: &str) -> String {
    let rest = info
        .strip_prefix(&format!("{CLOCK}  "))
        .unwrap_or_else(|| panic!("the info line does not start with the clock: {info:?}"));
    let time: String = rest.chars().take(5).collect();
    assert!(
        ends_with_clock(&time),
        "no HH:MM after the clock glyph: {info:?}"
    );
    rest.chars().skip(5).collect()
}

/// True if `text` ends with a 24-hour clock, like `20:14`.
fn ends_with_clock(text: &str) -> bool {
    let tail: Vec<char> = text.chars().rev().take(5).collect();
    tail.len() == 5 && tail[2] == ':' && [0, 1, 3, 4].iter().all(|&i| tail[i].is_ascii_digit())
}

/// A running dream whose `/config/shell.toml` (in Dream's own filesystem)
/// is `record`, a drsh record that a first session saves as TOML. The next
/// session reads it.
fn start_with_shell_toml(record: &str) -> Result<Dream, Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    let line = format!("{record} | save --force /config/shell.toml");
    assert_eq!(term.output_of(&line, WAIT)?, "", "the output of {line:?}");
    Ok(dream)
}

// --- The crate boundary ---

fn drsh_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("crates")
        .join("drsh")
}

#[test]
fn drsh_has_no_tokio_rusqlite_fs_or_net() {
    let manifest = fs::read_to_string(drsh_dir().join("Cargo.toml")).expect("drsh Cargo.toml");
    let deps = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("a [dependencies] table")
        .split("\n[")
        .next()
        .unwrap_or("");
    for banned in ["tokio", "rusqlite"] {
        assert!(!deps.contains(banned), "drsh depends on {banned}:\n{deps}");
    }
    // build.rs reads the theme JSON at build time; the library is src/.
    let mut checked = 0;
    for entry in fs::read_dir(drsh_dir().join("src")).expect("drsh/src") {
        let path = entry.expect("a dir entry").path();
        let text = fs::read_to_string(&path).expect("a source file");
        for banned in ["std::fs", "std::net", "tokio", "rusqlite"] {
            assert!(!text.contains(banned), "{} uses {banned}", path.display());
        }
        checked += 1;
    }
    assert!(checked > 3, "only {checked} files in drsh/src");
}

// --- Greeting ---

/// After `DreamOS 0.1.0`: ` (2026-12-04 a1b2c3d)` in muted text for a dev
/// build, nothing for a release build. Read from git.
fn stamp_suffix() -> String {
    let build = dream_e2e::build_info_from_git().expect("git can read the build info");
    match build.strip_prefix("0.1.0 ") {
        Some(stamp) => format!(" \x1b[38;5;20m{stamp}\x1b[0m"),
        None => String::new(),
    }
}

#[test]
fn first_session_greets_a_fresh_computer() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    // One contiguous string: line 1, then the title and a blank line. A second
    // greeting line anywhere in between makes this fail.
    term.expect(
        &format!(
            "\x1b[34m{CRESCENT}\x1b[0m  \x1b[1mDreamOS 0.1.0\x1b[0m{}\r\n\x1b]2;dream — ~\x07\r\n",
            stamp_suffix()
        ),
        WAIT,
    )?;
    let (info, symbol) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));
    assert_eq!(symbol, OK);
    Ok(())
}

#[test]
fn later_sessions_show_the_last_login_from_browser() -> Result<(), Error> {
    let dream = Dream::start()?;
    drop(session(&dream)?);
    let term = session(&dream)?;
    let greeting = plain(term.matched());
    assert!(!greeting.contains("fresh computer"), "{greeting}");
    let line = greeting
        .lines()
        .find(|l| l.starts_with("Last login: "))
        .unwrap_or_else(|| panic!("no Last login line:\n{greeting}"));
    // "Last login: Thu Dec 4 20:14 from browser"
    let words: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(words.len(), 8, "{line:?}");
    assert!(
        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].contains(&words[2]),
        "{line:?}"
    );
    assert!(
        [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"
        ]
        .contains(&words[3]),
        "{line:?}"
    );
    assert!(
        words[4].parse::<u8>().is_ok_and(|d| (1..=31).contains(&d)),
        "{line:?}"
    );
    assert!(ends_with_clock(words[5]), "{line:?}");
    assert_eq!(&words[6..], ["from", "browser"], "{line:?}");
    drop(term);

    // The record is on disk: a restarted dream still knows it.
    let dream = dream.restart()?;
    let term = session(&dream)?;
    let greeting = plain(term.matched());
    assert!(greeting.contains("Last login: "), "{greeting}");
    assert!(greeting.contains(" from browser\r\n"), "{greeting}");
    Ok(())
}

#[test]
fn greeting_false_in_shell_toml_turns_the_greeting_off() -> Result<(), Error> {
    let dream = start_with_shell_toml("{greeting: false}")?;
    let term = session(&dream)?;
    let screen = plain(term.matched());
    assert!(!screen.contains("DreamOS"), "{screen:?}");
    let first = screen.split("\r\n").next().unwrap_or("");
    assert_eq!(after_clock(first), format!("  {FOLDER}  ~"));
    Ok(())
}

#[test]
fn a_new_computer_gets_a_commented_shell_toml() -> Result<(), Error> {
    // It is Dream's own /config/shell.toml, not a file on the host.
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    // As one JSON string, so its blank lines do not end the output.
    let text = term.output_of("cat /config/shell.toml | to json", WAIT)?;
    for line in [
        "# greeting = true",
        "# [prompt]",
        "# took = true",
        "# clock = true",
    ] {
        assert!(text.contains(line), "shell.toml has no {line:?}:\n{text}");
    }
    Ok(())
}

#[test]
fn a_bad_shell_toml_warns_in_one_line_and_keeps_the_defaults() -> Result<(), Error> {
    let dream = start_with_shell_toml("{greeting: \"yes\"}")?;
    let term = session(&dream)?;
    let screen = plain(term.matched());
    assert!(
        screen.starts_with(
            "warning: /config/shell.toml: `greeting` must be true or false, not string\r\n"
        ),
        "{screen:?}"
    );
    assert!(screen.contains("DreamOS 0.1.0"), "{screen:?}");
    Ok(())
}

// --- Prompt ---

#[test]
fn prompt_is_green_after_success_and_red_after_failure() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo fine", "fine")?;
    // The submitted line keeps its status color, not the running accent.
    assert!(
        term.matched().contains("\x1b[32m❯\x1b[0m echo fine\r\n"),
        "{:?}",
        term.matched()
    );
    assert_eq!(next_prompt(&mut term)?.1, OK);
    term.send("nope\r")?;
    term.expect(
        "\r\n\x1b[1;31mError:\x1b[0m \x1b[31mdrsh::parser::unknown_command\x1b[0m\r\n",
        WAIT,
    )?;
    term.expect("\x1b[31m× unknown command `nope`\x1b[0m\r\n", WAIT)?;
    assert!(
        term.matched().contains("\x1b[31m❯\x1b[0m nope\r\n"),
        "{:?}",
        term.matched()
    );
    assert_eq!(next_prompt(&mut term)?.1, FAILED);
    run(&mut term, "echo again", "again")?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    Ok(())
}

#[test]
fn the_symbol_is_the_accent_color_while_a_line_runs() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("sleep 1s\r")?;
    term.expect("\x1b[34m❯\x1b[0m sleep 1s\r\n", WAIT)?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    // When it ends, the line's `❯` is repainted green: save the cursor, go up
    // one row (the cursor is on the row below the line), write `❯`, restore.
    assert!(
        term.matched()
            .contains("\x1b7\x1b[1A\r\x1b[32m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    Ok(())
}

#[test]
fn took_shows_only_after_a_line_that_ran_longer_than_2_s() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("sleep 1s\r")?;
    term.expect("sleep 1s", WAIT)?;
    let (info, _) = next_prompt(&mut term)?;
    assert!(!info.contains("took"), "{info:?}");

    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    let (info, symbol) = next_prompt(&mut term)?;
    assert!(
        after_clock(&info).starts_with(&format!("  {FOLDER}  ~  {HOURGLASS}  took 2.")),
        "{info:?}"
    );
    assert_eq!(symbol, OK);
    // took colors: yellow, from design.md.
    assert!(
        term.matched()
            .contains(&format!("\x1b[33m{HOURGLASS}  took 2.")),
        "{:?}",
        term.matched()
    );

    // A quick line clears it again.
    run(&mut term, "echo quick", "quick")?;
    let (info, _) = next_prompt(&mut term)?;
    assert!(!info.contains("took"), "{info:?}");
    Ok(())
}

#[test]
fn the_prompt_at_120_columns_is_clock_then_folder() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(120, 40)?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));
    // Clock in muted text, folder in bold blue (design.md).
    let raw = term.matched();
    assert!(raw.contains(&format!("\x1b[38;5;20m{CLOCK}  ")), "{raw:?}");
    assert!(
        raw.contains(&format!("\x1b[1;34m{FOLDER}  ~\x1b[0m")),
        "{raw:?}"
    );

    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    let (info, _) = next_prompt(&mut term)?;
    let rest = after_clock(&info);
    assert!(
        rest.starts_with(&format!("  {FOLDER}  ~  {HOURGLASS}  took 2.")),
        "{info:?}"
    );
    assert!(rest.ends_with('s'), "{info:?}");
    Ok(())
}

#[test]
fn the_prompt_at_60_columns_keeps_every_segment() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(60, 20)?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));

    // "<clock>  20:14  <folder>  ~  <hourglass>  took 2.5s" is 28 cells.
    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    let (info, _) = next_prompt(&mut term)?;
    assert!(
        after_clock(&info).starts_with(&format!("  {FOLDER}  ~  {HOURGLASS}  took 2.")),
        "{info:?}"
    );
    Ok(())
}

#[test]
fn a_narrow_prompt_drops_segments_from_the_right_but_never_the_clock() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(24, 20)?;
    next_prompt(&mut term)?;
    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    // 28 cells do not fit in 24 columns: took goes, the folder stays.
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));

    // At 12 columns the folder goes too, and the clock stays.
    term.resize(12, 20)?;
    run(&mut term, "echo narrow", "narrow")?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), "");
    Ok(())
}

#[test]
fn the_prompt_follows_a_resize() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(120, 40)?;
    next_prompt(&mut term)?;
    term.resize(20, 20)?;
    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    let (info, _) = next_prompt(&mut term)?;
    assert!(!info.contains("took"), "{info:?}");
    Ok(())
}

/// A waiting line that takes 51 cells with its `❯ `: two rows at 40 columns,
/// one at 80, three at 20.
const LONG_WAIT: &str = "sleep                                          1s";

/// A waiting line that takes 52 cells with its `❯ `: exactly two rows at 26
/// columns.
const EXACT_WAIT: &str = "sleep                                           1s";

#[test]
fn the_green_mark_lands_on_the_right_row_after_a_resize_that_unwraps_the_line() -> Result<(), Error>
{
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(40, 24)?;
    next_prompt(&mut term)?;
    term.send(&format!("{LONG_WAIT}\r"))?;
    term.expect("1s\r\n", WAIT)?;
    // The browser reflows the line to one row.
    term.resize(80, 24)?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    assert!(
        term.matched()
            .contains("\x1b7\x1b[1A\r\x1b[32m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    Ok(())
}

#[test]
fn the_green_mark_lands_on_the_right_row_after_a_resize_that_wraps_the_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(80, 24)?;
    next_prompt(&mut term)?;
    term.send(&format!("{LONG_WAIT}\r"))?;
    term.expect("1s\r\n", WAIT)?;
    term.resize(20, 24)?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    assert!(
        term.matched()
            .contains("\x1b7\x1b[3A\r\x1b[32m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    Ok(())
}

#[test]
fn the_green_mark_lands_on_the_right_row_when_the_new_width_divides_the_line() -> Result<(), Error>
{
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(40, 24)?;
    next_prompt(&mut term)?;
    term.send(&format!("{EXACT_WAIT}\r"))?;
    term.expect("1s\r\n", WAIT)?;
    // 52 cells fill exactly two rows at 26 columns, with no third row.
    term.resize(26, 24)?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    assert!(
        term.matched()
            .contains("\x1b7\x1b[2A\r\x1b[32m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    Ok(())
}

#[test]
fn the_green_mark_lands_on_the_right_row_when_the_line_filled_its_last_row() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(26, 24)?;
    next_prompt(&mut term)?;
    term.send(&format!("{EXACT_WAIT}\r"))?;
    term.expect("1s\r\n", WAIT)?;
    // At 26 columns the line filled two rows exactly, so the shell moved to
    // a third, empty row. That row stays when the line reflows to two rows.
    term.resize(40, 24)?;
    assert_eq!(next_prompt(&mut term)?.1, OK);
    assert!(
        term.matched()
            .contains("\x1b7\x1b[3A\r\x1b[32m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    Ok(())
}

#[test]
fn no_mark_is_repainted_when_the_line_has_scrolled_off_the_screen() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(80, 24)?;
    next_prompt(&mut term)?;
    term.send(&format!("{LONG_WAIT}\r"))?;
    term.expect("1s\r\n", WAIT)?;
    // 20 columns make the line 3 rows; on a 3-row screen its `❯` row is gone.
    term.resize(20, 3)?;
    next_prompt(&mut term)?;
    assert!(!term.matched().contains("\x1b7"), "{:?}", term.matched());
    Ok(())
}

#[test]
fn shell_toml_turns_prompt_segments_off() -> Result<(), Error> {
    let dream = start_with_shell_toml("{prompt: {clock: false, took: false}}")?;
    let mut term = dream.terminal_sized(120, 40)?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(info, format!("{FOLDER}  ~"));
    term.send("sleep 2500ms\r")?;
    term.expect("sleep 2500ms", WAIT)?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(info, format!("{FOLDER}  ~"));

    let dream = start_with_shell_toml("{prompt: {folder: false}}")?;
    let mut term = dream.terminal_sized(120, 40)?;
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), "");
    Ok(())
}

// --- Line editing ---

#[test]
fn typed_text_runs_on_enter() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo \"hello dream\"")?;
    term.expect("echo \"hello dream\"", WAIT)?;
    term.send("\r")?;
    term.expect("\r\nhello dream\r\n", WAIT)?;
    Ok(())
}

#[test]
fn backspace_deletes_before_the_cursor() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo hix")?;
    term.send(BACKSPACE)?;
    run(&mut term, "", "hi")?;
    Ok(())
}

#[test]
fn left_moves_the_cursor_to_insert_earlier() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo i")?;
    term.send(LEFT)?;
    term.send("h")?;
    run(&mut term, "", "hi")?;
    Ok(())
}

#[test]
fn right_moves_the_cursor_back() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo h")?;
    term.send(&format!("{LEFT}{LEFT}{RIGHT}{RIGHT}"))?;
    term.send("i")?;
    run(&mut term, "", "hi")?;
    Ok(())
}

#[test]
fn home_and_end_jump_to_the_ends_of_the_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("cho hi")?;
    term.send(HOME)?;
    term.send("e")?;
    term.send(END)?;
    term.send("!")?;
    run(&mut term, "", "hi!")?;
    // Ctrl-A and Ctrl-E do the same.
    term.send("cho yo")?;
    term.send(CTRL_A)?;
    term.send("e")?;
    term.send(CTRL_E)?;
    term.send("?")?;
    run(&mut term, "", "yo?")?;
    Ok(())
}

#[test]
fn delete_removes_under_the_cursor() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo xhi")?;
    term.send(&format!("{LEFT}{LEFT}{LEFT}{DELETE}"))?;
    run(&mut term, "", "hi")?;
    Ok(())
}

#[test]
fn ctrl_c_cancels_the_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo nope")?;
    term.send(CTRL_C)?;
    term.expect("\x1b[38;5;20m^C\x1b[0m\r\n", WAIT)?;
    let (info, symbol) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));
    assert_eq!(symbol, OK);
    run(&mut term, "echo yes", "yes")?;
    assert!(
        !term.screen().contains("\r\nnope\r\n"),
        "{:?}",
        term.screen()
    );
    Ok(())
}

#[test]
fn ctrl_c_stops_a_running_line_and_the_prompt_turns_red() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("sleep 1min\r")?;
    term.expect("sleep 1min\r\n", WAIT)?;
    term.send(CTRL_C)?;
    term.expect("^C", WAIT)?;
    // The stopped line's `❯` is repainted red before `^C` is written.
    assert!(
        term.matched()
            .contains("\x1b7\x1b[1A\r\x1b[31m❯\x1b[0m\x1b8"),
        "{:?}",
        term.matched()
    );
    assert_eq!(next_prompt(&mut term)?.1, FAILED);
    Ok(())
}

#[test]
fn ctrl_l_clears_the_screen_and_keeps_the_line() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    term.send("echo kept")?;
    term.expect("echo kept", WAIT)?;
    term.send(CTRL_L)?;
    term.expect("\x1b[H\x1b[2J\x1b[3J", WAIT)?;
    // The prompt is redrawn at the top, with the line still in it.
    let (info, _) = next_prompt(&mut term)?;
    assert_eq!(after_clock(&info), format!("  {FOLDER}  ~"));
    term.expect(" echo kept", WAIT)?;
    run(&mut term, "", "kept")?;
    Ok(())
}

#[test]
fn up_and_down_walk_the_history() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = session(&dream)?;
    run(&mut term, "echo one", "one")?;
    run(&mut term, "echo two", "two")?;
    term.send("echo dra")?;
    term.send(UP)?;
    term.expect("echo two", WAIT)?;
    term.send(UP)?;
    term.expect("echo one", WAIT)?;
    term.send(UP)?; // the oldest entry stays
    term.send(DOWN)?;
    term.expect("echo two", WAIT)?;
    run(&mut term, "", "two")?;

    // Down past the newest entry gives back the line being typed.
    term.send("echo dra")?;
    term.send(UP)?;
    term.expect("echo two", WAIT)?;
    term.send(DOWN)?;
    term.expect("echo dra", WAIT)?;
    run(&mut term, "ft", "draft")?;
    Ok(())
}

#[test]
fn a_long_line_wraps_and_still_edits() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal_sized(20, 10)?;
    term.expect("❯", WAIT)?;
    // 2 + 30 cells: the line takes two rows.
    term.send("echo abcdefghijklmnopqrstuvwxy")?;
    term.send(HOME)?;
    term.send(&format!("{RIGHT}{RIGHT}{RIGHT}{RIGHT}{RIGHT}"))?;
    term.send("0")?;
    run(&mut term, "", "0abcdefghijklmnopqrstuvwxy")?;
    Ok(())
}

#[test]
fn the_terminal_title_is_dream_and_the_folder() -> Result<(), Error> {
    let dream = Dream::start()?;
    let mut term = dream.terminal()?;
    term.expect("\x1b]2;dream — ~\x07", WAIT)?;
    Ok(())
}

#[test]
fn greeting_and_prompt_are_flush_left() -> Result<(), Error> {
    let dream = Dream::start()?;
    let term = session(&dream)?;
    let screen = plain(term.matched());
    let lines: Vec<&str> = screen.split("\r\n").collect();
    assert!(
        lines[0].starts_with(&format!("{CRESCENT}  DreamOS 0.1.0")),
        "{screen:?}"
    );
    assert_eq!(lines[1], "", "{screen:?}");
    assert_eq!(after_clock(lines[2]), format!("  {FOLDER}  ~"));
    assert!(
        lines[3].trim_start_matches('\r').starts_with('❯'),
        "{screen:?}"
    );
    Ok(())
}
