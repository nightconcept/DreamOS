//! F3-02: the store conformance suite (decision 0005). Every test runs
//! against every backend (`DREAM_STORE`), and drives the real binary: it
//! writes through the shell, kills the process (SIGKILL, or
//! TerminateProcess on Windows), restarts it on the same `DREAM_HOME`, and
//! checks what a user sees. A backend is supported only when it passes all
//! of it: atomic commit, durability after a kill at each commit boundary,
//! the F2-04 concurrency rule, the limits, and restart recovery.

use std::time::Duration;

use dream_e2e::{Dream, Error, Terminal, plain};

const WAIT: Duration = Duration::from_secs(20);

/// The backends `DREAM_STORE` takes. A new backend joins this list.
const BACKENDS: [&str; 1] = ["sqlite"];

/// A dream on a fresh home with the store `backend`, and the fault plan
/// `fault` (`DREAM_FAULT`), if any. A restart keeps both.
fn start(backend: &str, fault: Option<&str>) -> Result<Dream, Error> {
    let mut launch = Dream::launch()?.env("DREAM_STORE", backend);
    if let Some(fault) = fault {
        launch = launch.env("DREAM_FAULT", fault);
    }
    launch.start()
}

/// A new session 120 columns wide whose first prompt has arrived.
fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// The saved session `key`, as a tab that reconnects opens it.
fn resume(dream: &Dream, key: &str) -> Result<Terminal, Error> {
    let mut term = dream.socket(&format!("/ws/terminal?cols=120&rows=40&session={key}"))?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

/// The plain output of a line, with rows separated by `\n`.
fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

/// Run a line and check its whole plain output.
fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

/// The commands of the session's history, as compact JSON.
const HISTORY: &str = "history | get command | to json --raw";

const DOUBLE: &str = "export default command({\\n  name: \\\"double\\\",\\n  description: \\\"Double a number\\\",\\n  params: {},\\n  run(args, input) { return input * 2; },\\n});\\n";

#[test]
fn a_restart_restores_home_apps_config_the_history_and_the_folder() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut term = session(&dream)?;
        let key = term.session_key(WAIT)?;
        ok(&mut term, "mkdir notes", "")?;
        ok(&mut term, "\"first\" | save notes/a.txt", "")?;
        ok(&mut term, "mkdir /apps/double", "")?;
        ok(
            &mut term,
            &format!("\"{DOUBLE}\" | save /apps/double/main.ts"),
            "",
        )?;
        ok(
            &mut term,
            "{prompt: {took: false}} | save --force /config/shell.toml",
            "",
        )?;
        ok(&mut term, "cd notes", "")?;
        drop(term);

        let dream = dream.restart()?;
        // The tab reconnects with its key: same folder, same history.
        let mut term = resume(&dream, &key)?;
        assert_eq!(term.session_key(WAIT)?, key, "{backend}");
        // Up recalls the last saved line.
        term.send("\x1b[A")?;
        term.expect("cd notes", WAIT)?;
        term.send("\x03")?;
        term.expect("^C", WAIT)?;
        // The six saved lines, and this one.
        ok(&mut term, "history | length", "7")?;
        ok(&mut term, "(history).command.0", "mkdir notes")?;
        ok(&mut term, "(history).command.5", "cd notes")?;
        ok(&mut term, "pwd", "/home/notes")?;
        ok(&mut term, "cat a.txt", "first")?;
        ok(&mut term, "21 | double", "42")?;
        ok(
            &mut term,
            "open /config/shell.toml | to json --raw",
            "{\"prompt\":{\"took\":false}}",
        )?;
        // A new tab is a new session: it starts at home, with no history.
        let mut other = session(&dream)?;
        assert_ne!(other.session_key(WAIT)?, key, "{backend}");
        ok(
            &mut other,
            HISTORY,
            "[\"history | get command | to json --raw\"]",
        )?;
        ok(&mut other, "pwd", "/home")?;
    }
    Ok(())
}

#[test]
fn every_committed_file_is_back_after_a_kill() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut term = session(&dream)?;
        for i in 1..=20 {
            ok(&mut term, &format!("\"file {i}\" | save f{i:02}.txt"), "")?;
        }
        ok(&mut term, "mkdir deep/er/still", "")?;
        ok(&mut term, "\"deep\" | save deep/er/still/x.txt", "")?;
        ok(&mut term, "cp --recursive deep copy", "")?;
        ok(&mut term, "mv f20.txt deep/moved.txt", "")?;
        ok(&mut term, "rm f19.txt", "")?;
        // `restart` kills the process: SIGKILL, or TerminateProcess.
        let dream = dream.restart()?;
        let mut term = session(&dream)?;
        let names: Vec<String> = (1..=18).map(|i| format!("\"f{i:02}.txt\"")).collect();
        ok(
            &mut term,
            "[(ls).name] | to text",
            &format!("[\"copy\", \"deep\", {}]", names.join(", ")),
        )?;
        for i in 1..=18 {
            ok(&mut term, &format!("cat f{i:02}.txt"), &format!("file {i}"))?;
        }
        ok(&mut term, "cat copy/er/still/x.txt", "deep")?;
        ok(&mut term, "cat deep/moved.txt", "file 20")?;
    }
    Ok(())
}

/// Where a fault kills the process, and whether the killed line's changes
/// are kept after the restart.
const BOUNDARIES: [(&str, bool); 4] = [
    ("accept", false),
    ("before-commit", false),
    ("mid-commit", false),
    ("after-commit", true),
];

#[test]
fn a_kill_at_each_commit_boundary_recovers_a_committed_history() -> Result<(), Error> {
    for backend in BACKENDS {
        for (point, kept) in BOUNDARIES {
            // The fault fires on the line that holds this text, and only on it.
            let mut dream = start(backend, Some(&format!("{point}:| cp base.txt dir/b")))?;
            let mut term = session(&dream)?;
            let key = term.session_key(WAIT)?;
            ok(&mut term, "\"base\" | save base.txt", "")?;
            // One line with three changes: all of them or none survive.
            let line = "mkdir dir | cp base.txt dir/a.txt | cp base.txt dir/b.txt";
            term.send(&format!("{line}\r"))?;
            let status = dream.wait_exit(WAIT)?;
            assert!(!status.success(), "{backend} {point}: {status:?}");
            // Nothing of the update reached the terminal, not even the
            // echo of the line: the process died before it sent output.
            assert!(
                term.expect("mkdir dir", Duration::from_secs(2)).is_err(),
                "{backend} {point}: {}",
                term.screen()
            );

            let dream = dream.restart()?;
            let mut term = resume(&dream, &key)?;
            if kept {
                ok(
                    &mut term,
                    HISTORY,
                    &format!("[\"\\\"base\\\" | save base.txt\",\"{line}\",\"{HISTORY}\"]"),
                )?;
                ok(
                    &mut term,
                    "[(ls).name] | to text",
                    "[\"base.txt\", \"dir\"]",
                )?;
                ok(&mut term, "cat dir/a.txt dir/b.txt", "basebase")?;
            } else {
                ok(
                    &mut term,
                    HISTORY,
                    &format!("[\"\\\"base\\\" | save base.txt\",\"{HISTORY}\"]"),
                )?;
                ok(&mut term, "[(ls).name] | to text", "[\"base.txt\"]")?;
            }
            // The computer works on: the same line runs and commits now.
            ok(&mut term, "cat base.txt", "base")?;
            ok(&mut term, "\"after\" | save after.txt", "")?;
            ok(&mut term, "cat after.txt", "after")?;
        }
    }
    Ok(())
}

#[test]
fn a_line_that_fails_commits_nothing_across_a_restart() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut term = session(&dream)?;
        // The mkdir runs, then the cp fails: the line changes nothing.
        let got = out(&mut term, "mkdir half | cp missing.txt half/x.txt")?;
        assert!(got.starts_with("Error: drsh::shell::not_found"), "{got}");
        let dream = dream.restart()?;
        let mut term = session(&dream)?;
        ok(&mut term, "[(ls).name] | to text", "[]")?;
    }
    Ok(())
}

/// The error a waiting line gives when another session changed a path it
/// used before it could commit.
const CHANGED: &str =
    "files changed by another session while this line waited; nothing was saved — run it again";

/// Start a line that waits in `term`, without waiting for it to end.
fn start_waiting(term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("❯\x1b[0m {line}"), WAIT)
}

#[test]
fn the_concurrency_rule_holds_in_the_store() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut a = session(&dream)?;
        let mut b = session(&dream)?;
        // A saves x and waits; B saves x meanwhile. B's commit wins, and
        // A's line saves nothing.
        start_waiting(&mut a, "\"from a\" | save x.txt | sleep 2sec")?;
        ok(&mut b, "\"from b\" | save x.txt", "")?;
        a.expect(CHANGED, WAIT)?;
        // A waiting line on other paths commits.
        start_waiting(&mut a, "\"y\" | save y.txt | sleep 1sec")?;
        ok(&mut b, "\"z\" | save z.txt", "")?;
        a.expect("\x1b8", WAIT)?;
        ok(&mut a, "echo ok", "ok")?;
        // A line still waiting when the process dies saves nothing.
        start_waiting(&mut b, "\"pending\" | save pending.txt | sleep 30sec")?;

        let dream = dream.restart()?;
        let mut term = session(&dream)?;
        ok(
            &mut term,
            "[(ls).name] | to text",
            "[\"x.txt\", \"y.txt\", \"z.txt\"]",
        )?;
        ok(&mut term, "cat x.txt", "from b")?;
        // The rule holds after the restart: a commit numbered after the
        // restart still fails a line that waited on its path.
        let mut other = session(&dream)?;
        start_waiting(&mut term, "\"t\" | save --force y.txt | sleep 2sec")?;
        ok(&mut other, "\"other\" | save --force y.txt", "")?;
        term.expect(CHANGED, WAIT)?;
        ok(&mut term, "cat y.txt", "other")?;
    }
    Ok(())
}

#[test]
fn the_limits_hold_after_a_restart() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut term = session(&dream)?;
        // 1 MiB, then 14 copies: about 15 MiB of the 16 MiB.
        let chunk = "a".repeat(32 * 1024);
        ok(&mut term, &format!("let s = \"{chunk}\""), "")?;
        for _ in 0..5 {
            ok(&mut term, "let s = $s + $s", "")?;
        }
        ok(&mut term, "$s | save one-mib.txt", "")?;
        for i in 1..15 {
            ok(&mut term, &format!("cp one-mib.txt copy-{i}.txt"), "")?;
        }
        let dream = dream.restart()?;
        let mut term = session(&dream)?;
        ok(&mut term, "[(ls copy-14.txt).size] | to text", "[1.0 MB]")?;
        let got = out(&mut term, "cp one-mib.txt copy-15.txt")?;
        assert!(
            got.starts_with(
                "Error: drsh::shell::filesystem_limit\n  × Dream's filesystem is full (the limit is 16 MiB)"
            ),
            "{backend}: {got}"
        );
        ok(&mut term, "rm copy-1.txt", "")?;
        ok(&mut term, "cp one-mib.txt copy-15.txt", "")?;
    }
    Ok(())
}

#[test]
fn shell_toml_and_the_last_login_survive_a_restart() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut term = session(&dream)?;
        assert!(!plain(term.matched()).contains("Last login:"));
        ok(
            &mut term,
            "{greeting: false} | save --force /config/shell.toml",
            "",
        )?;
        drop(term);
        let dream = dream.restart()?;
        // The greeting is off: the saved shell.toml is back.
        let term = session(&dream)?;
        assert!(
            !plain(term.matched()).contains("DreamOS"),
            "{}",
            term.matched()
        );
        drop(term);
        let mut term = session(&dream)?;
        ok(
            &mut term,
            "{greeting: true} | save --force /config/shell.toml",
            "",
        )?;
        let dream = dream.restart()?;
        // The last login, from the store, shows in the greeting.
        let term = session(&dream)?;
        let greeting = plain(term.matched());
        assert!(greeting.contains(" from browser\r\n"), "{greeting}");
        // No host file holds it.
        let dir = dream.home().join("computers").join("default");
        assert!(!dir.join("last-login.json").exists());
        assert!(dir.join("dream.db").is_file());
    }
    Ok(())
}

#[test]
fn a_key_that_an_open_tab_uses_gets_a_new_session() -> Result<(), Error> {
    for backend in BACKENDS {
        let dream = start(backend, None)?;
        let mut first = session(&dream)?;
        let key = first.session_key(WAIT)?;
        ok(&mut first, "cd /apps", "")?;
        // A duplicated tab sends the same key while the first is open.
        let mut copy = resume(&dream, &key)?;
        assert_ne!(copy.session_key(WAIT)?, key, "{backend}");
        ok(&mut copy, "pwd", "/home")?;
        // Once the first tab is gone, its key gets its session back.
        drop(first);
        let deadline = std::time::Instant::now() + WAIT;
        let mut again = loop {
            let mut term = resume(&dream, &key)?;
            if term.session_key(WAIT)? == key {
                break term;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{backend}: the key never came back"
            );
        };
        ok(&mut again, "pwd", "/apps")?;
    }
    Ok(())
}

#[test]
fn a_second_dream_on_the_same_home_stops_with_a_clear_error() -> Result<(), Error> {
    for backend in BACKENDS {
        let first = start(backend, None)?;
        let second = Dream::launch()?
            .env("DREAM_STORE", backend)
            .env("DREAM_HOME", first.home())
            .start();
        let Err(e) = second else {
            panic!("{backend}: a second dream started on the same DREAM_HOME");
        };
        let e = e.to_string();
        assert!(
            e.contains("dream: another dream is already running on "),
            "{backend}: {e}"
        );
        assert!(e.contains("stop it first"), "{backend}: {e}");
        // The first one still works.
        let mut term = session(&first)?;
        ok(&mut term, "echo \"still here\"", "still here")?;
    }
    Ok(())
}

#[test]
fn an_unknown_store_is_a_one_line_error() -> Result<(), Error> {
    let Err(e) = start("nosuch", None) else {
        panic!("dream started with DREAM_STORE=nosuch");
    };
    assert!(
        e.to_string()
            .contains("dream: DREAM_STORE must be one of sqlite, not \"nosuch\"\n"),
        "{e}"
    );
    Ok(())
}

/// What a session that hit a bug (a panic) prints as it ends.
const BUG_ENDED: &str = "Session ended: Dream could not save this line (a bug stopped it; Dream went back to the last saved state). Nothing of it was saved.";

/// A panic (a bug, from `DREAM_FAULT`) at `point` in the line that saves
/// `boom.txt`: the session ends, nothing of the line is in memory or in the
/// store, and the computer goes on from its last commit.
fn a_panic_saves_nothing(backend: &str, point: &str) -> Result<(), Error> {
    let dream = start(backend, Some(&format!("{point}:boom")))?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"keep\" | save keep.txt", "")?;
    term.send("\"half\" | save half.txt | \"boom\" | save boom.txt\r")?;
    term.expect(BUG_ENDED, WAIT)?;
    // Another session sees only what committed, and saves on.
    let mut other = session(&dream)?;
    ok(&mut other, "[(ls).name] | to text", "[\"keep.txt\"]")?;
    ok(&mut other, "\"after\" | save after.txt", "")?;
    ok(&mut other, "mkdir more", "")?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[(ls).name] | to text",
        "[\"after.txt\", \"keep.txt\", \"more\"]",
    )?;
    Ok(())
}

#[test]
fn a_panic_inside_a_file_change_saves_nothing_of_its_line() -> Result<(), Error> {
    for backend in BACKENDS {
        a_panic_saves_nothing(backend, "panic-in-change")?;
    }
    Ok(())
}

#[test]
fn a_panic_while_a_line_commits_saves_nothing_of_it() -> Result<(), Error> {
    for backend in BACKENDS {
        a_panic_saves_nothing(backend, "panic-in-commit")?;
    }
    Ok(())
}

#[test]
fn a_kill_at_each_boundary_of_a_waiting_lines_commit_recovers() -> Result<(), Error> {
    for backend in BACKENDS {
        for (point, kept) in BOUNDARIES {
            // The fault fires in the transition that commits the waiting
            // line's files when its timer fires, not in the one that ran it.
            let mut dream = start(backend, Some(&format!("wait-{point}:save dir/w.txt")))?;
            let mut term = session(&dream)?;
            let key = term.session_key(WAIT)?;
            let line = "mkdir dir | \"w\" | save dir/w.txt | sleep 1sec";
            start_waiting(&mut term, line)?;
            let status = dream.wait_exit(WAIT)?;
            assert!(!status.success(), "{backend} {point}: {status:?}");

            let dream = dream.restart()?;
            let mut term = resume(&dream, &key)?;
            // The line itself was saved when it ran; its files only if the
            // commit at the end of its wait made it.
            ok(
                &mut term,
                HISTORY,
                &format!("[\"{}\",\"{HISTORY}\"]", line.replace('"', "\\\"")),
            )?;
            if kept {
                ok(&mut term, "cat dir/w.txt", "w")?;
            } else {
                ok(&mut term, "[(ls).name] | to text", "[]")?;
            }
            ok(&mut term, "\"after\" | save after.txt", "")?;
            ok(&mut term, "cat after.txt", "after")?;
        }
    }
    Ok(())
}
