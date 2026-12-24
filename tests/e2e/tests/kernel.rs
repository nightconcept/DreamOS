//! F9-02: the DreamKernel and the shell run on Wasmtime under the
//! supervisor. A trap or fuel that runs out fails only the line it stopped;
//! sessions and state survive. The supervisor embeds a known-good kernel and
//! shell: `dream rescue` boots with them when the stored active kernel cannot
//! start, and a stored shell is refused, as the shell is sealed.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use dream_e2e::{Dream, Error, Launch, Terminal, dream_bin, plain};

const WAIT: Duration = Duration::from_secs(20);

fn session(dream: &Dream) -> Result<Terminal, Error> {
    let mut term = dream.terminal_sized(120, 40)?;
    term.expect("❯", WAIT)?;
    Ok(term)
}

fn out(term: &mut Terminal, line: &str) -> Result<String, Error> {
    Ok(plain(&term.output_of(line, WAIT)?).replace("\r\n", "\n"))
}

fn ok(term: &mut Terminal, line: &str, expected: &str) -> Result<(), Error> {
    assert_eq!(out(term, line)?, expected, "the output of {line:?}");
    Ok(())
}

fn with_fault(fault: &str) -> Result<Dream, Error> {
    Dream::launch()?.env("DREAM_FAULT", fault).start()
}

fn modules(launch: &Launch) -> PathBuf {
    launch
        .temp_path()
        .join("home")
        .join("computers")
        .join("default")
        .join("kernel")
}

fn built_kernel() -> PathBuf {
    let target = dream_bin()
        .parent()
        .and_then(|debug| debug.parent())
        .expect("dream is in <target>/debug")
        .to_path_buf();
    target
        .join("wasm")
        .join("wasm32-unknown-unknown")
        .join("release")
        .join("dream_kernel.wasm")
}

fn a_fault_fails_only_its_line(fault: &str, name: &str, message: &str) -> Result<(), Error> {
    let dream = with_fault(&format!("{fault}:boom"))?;
    let mut other = session(&dream)?;
    ok(&mut other, "let y = 7", "")?;
    let mut term = session(&dream)?;
    ok(&mut term, "let x = 5", "")?;
    ok(&mut term, "\"kept\" | save kept.txt", "")?;
    let got = out(&mut term, "mkdir half | \"x\" | save half/boom.txt")?;
    assert!(
        got.starts_with(&format!("Error: {name}\n  × {message}")),
        "{fault}: {got}"
    );
    ok(&mut term, "$x", "5")?;
    ok(&mut term, "[(ls).name] | to text", "[\"kept.txt\"]")?;
    ok(&mut term, "\"after\" | save after.txt", "")?;
    ok(&mut other, "$y", "7")?;
    ok(
        &mut other,
        "[(ls).name] | to text",
        "[\"after.txt\", \"kept.txt\"]",
    )?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(
        &mut term,
        "[(ls).name] | to text",
        "[\"after.txt\", \"kept.txt\"]",
    )?;
    Ok(())
}

#[test]
fn a_kernel_trap_fails_only_its_line_and_sessions_survive() -> Result<(), Error> {
    a_fault_fails_only_its_line(
        "kernel-trap",
        "dream::kernel::trap",
        "the DreamKernel stopped with an error in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved",
    )
}

#[test]
fn a_kernel_out_of_fuel_fails_only_its_line_and_sessions_survive() -> Result<(), Error> {
    a_fault_fails_only_its_line(
        "kernel-fuel",
        "dream::kernel::out_of_fuel",
        "the DreamKernel ran out of fuel in a system call of this line; Dream went back to the last saved state, and nothing of the line was saved",
    )
}

#[test]
fn a_shell_out_of_fuel_fails_only_its_line_and_sessions_survive() -> Result<(), Error> {
    a_fault_fails_only_its_line(
        "shell-fuel",
        "drsh::shell::out_of_fuel",
        "the line ran out of fuel: the shell did more work than one line may; it was stopped, and nothing of it was saved",
    )
}

#[test]
fn a_kernel_trap_is_logged_with_why() -> Result<(), Error> {
    let dream = with_fault("kernel-trap:boom")?;
    let mut term = session(&dream)?;
    out(&mut term, "\"x\" | save boom.txt")?;
    dream.expect_stderr("the DreamKernel stopped", WAIT)?;
    dream.expect_stderr("it restarts", WAIT)?;
    Ok(())
}

#[test]
fn dream_up_boots_with_the_stored_active_kernel() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    fs::copy(built_kernel(), dir.join("kernel.wasm"))?;
    let mut dream = launch.start()?;
    dream.expect_stdout("Kernel:", WAIT)?;
    dream.expect_stdout("active, ", WAIT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"hi\" | save a.txt; open a.txt", "hi")?;
    Ok(())
}

#[test]
fn a_stored_kernel_that_cannot_start_fails_up_and_rescue_boots_the_built_in_one()
-> Result<(), Error> {
    let launch = Dream::launch()?;
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    let stored = dir.join("kernel.wasm");
    fs::write(&stored, b"not a kernel")?;

    let up = launch.start();
    let Err(error) = up else {
        panic!("dream up started with a broken active kernel");
    };
    let error = error.to_string();
    assert!(
        error.contains("cannot start the active kernel")
            && error.contains("`dream rescue` starts Dream with the kernel built into this dream"),
        "{error}"
    );

    let launch = Dream::launch()?.args(["rescue", "--port", "0"]);
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("kernel.wasm"), b"not a kernel")?;
    let mut dream = launch.start()?;
    dream.expect_stdout("Kernel:", WAIT)?;
    dream.expect_stdout("built-in (rescue); the active kernel", WAIT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "\"saved\" | save a.txt", "")?;
    ok(&mut term, "open a.txt", "saved")?;
    assert_eq!(fs::read(dir.join("kernel.wasm"))?, b"not a kernel");
    Ok(())
}

#[test]
fn a_stored_shell_is_refused_as_the_shell_is_sealed() -> Result<(), Error> {
    let launch = Dream::launch()?;
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("shell.wasm"), b"an unsigned shell")?;
    let dream = launch.start()?;
    dream.expect_stderr("the shell is sealed: ", WAIT)?;
    dream.expect_stderr(
        "is not a shell signed for a Dream release, so the built-in shell runs",
        WAIT,
    )?;
    let mut term = session(&dream)?;
    ok(&mut term, "1 + 1", "2")?;
    Ok(())
}

fn start_waiting(term: &mut Terminal, line: &str) -> Result<(), Error> {
    term.send(&format!("{line}\r"))?;
    term.expect(&format!("❯\x1b[0m {line}"), WAIT)
}

fn end_of_wait(term: &mut Terminal) -> Result<String, Error> {
    term.expect("\x1b8", WAIT)?;
    let start = term.matched().len();
    term.expect("\x1b[J", WAIT)?;
    let text = plain(&term.matched()[start..]).replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines.pop();
    Ok(lines.join("\n").trim().to_owned())
}

fn a_waiting_line_survives_a_kernel_trap_in_another_session(keys: &str) -> Result<(), Error> {
    let dream = with_fault("kernel-trap:boom")?;
    let mut waiting = session(&dream)?;
    let mut other = session(&dream)?;
    start_waiting(&mut waiting, "\"from b\" | save b.txt; sleep 3sec")?;
    let got = out(&mut other, "\"x\" | save boom.txt")?;
    assert!(got.starts_with("Error: dream::kernel::trap"), "{got}");
    if !keys.is_empty() {
        waiting.send(keys)?;
    }
    assert_eq!(end_of_wait(&mut waiting)?, "");
    ok(&mut waiting, "open b.txt", "from b")?;
    ok(&mut other, "[(ls).name] | to text", "[\"b.txt\"]")?;
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "open b.txt", "from b")?;
    Ok(())
}

#[test]
fn a_waiting_line_in_another_session_keeps_its_changes_through_a_kernel_trap() -> Result<(), Error>
{
    a_waiting_line_survives_a_kernel_trap_in_another_session("")
}

#[test]
fn a_waiting_line_keeps_its_changes_through_a_kernel_trap_when_keys_are_typed_in_the_wait()
-> Result<(), Error> {
    a_waiting_line_survives_a_kernel_trap_in_another_session("x\x7f")
}

#[test]
fn a_kernel_trap_in_a_pasted_line_fails_only_that_line() -> Result<(), Error> {
    let dream = with_fault("kernel-trap:boom")?;
    let mut term = session(&dream)?;
    ok(&mut term, "let v = 1", "")?;
    term.send("let w = 2\rmkdir kept\r\"x\" | save boom.txt\r")?;
    term.expect("dream::kernel::trap", WAIT)?;
    ok(&mut term, "$v + $w", "3")?;
    ok(&mut term, "[(ls).name] | to text", "[\"kept\"]")?;
    assert_eq!(
        plain(term.screen())
            .matches("Error: dream::kernel::trap")
            .count(),
        1,
        "{}",
        plain(term.screen())
    );
    let dream = dream.restart()?;
    let mut term = session(&dream)?;
    ok(&mut term, "[(ls).name] | to text", "[\"kept\"]")?;
    Ok(())
}

fn up_refuses_the_stored_kernel_and_rescue_boots(
    store: impl Fn(&std::path::Path) -> Result<(), Error>,
    why: &str,
) -> Result<(), Error> {
    let launch = Dream::launch()?;
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    store(&dir.join("kernel.wasm"))?;
    let Err(error) = launch.start() else {
        panic!("dream up started with a stored kernel that {why}");
    };
    let error = error.to_string();
    assert!(
        error.contains("cannot start the active kernel") && error.contains(why),
        "{error}"
    );

    let launch = Dream::launch()?.args(["rescue", "--port", "0"]);
    let dir = modules(&launch);
    fs::create_dir_all(&dir)?;
    store(&dir.join("kernel.wasm"))?;
    let mut dream = launch.start()?;
    dream.expect_stdout("built-in (rescue); the active kernel", WAIT)?;
    let mut term = session(&dream)?;
    ok(&mut term, "1 + 1", "2")?;
    Ok(())
}

#[test]
fn a_stored_kernel_larger_than_the_limit_is_not_read_and_rescue_boots() -> Result<(), Error> {
    up_refuses_the_stored_kernel_and_rescue_boots(
        |path| {
            fs::File::create(path)?.set_len((32 << 20) + 1)?;
            Ok(())
        },
        "it is larger than 32 MiB, the most a kernel may be",
    )
}

#[test]
fn a_stored_kernel_that_is_a_folder_is_refused_and_rescue_boots() -> Result<(), Error> {
    up_refuses_the_stored_kernel_and_rescue_boots(
        |path| {
            fs::create_dir(path)?;
            Ok(())
        },
        "it is not a regular file",
    )
}

#[cfg(unix)]
#[test]
fn a_stored_kernel_that_is_a_pipe_is_never_opened_and_rescue_boots() -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt as _;
    up_refuses_the_stored_kernel_and_rescue_boots(
        |path| {
            let name = std::ffi::CString::new(path.as_os_str().as_bytes())
                .map_err(|e| Error::new(e.to_string()))?;
            // SAFETY: `name` is a NUL-terminated path that lives for the call.
            let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
            assert_eq!(made, 0, "mkfifo {}", path.display());
            Ok(())
        },
        "it is not a regular file",
    )
}
