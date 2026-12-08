use std::cell::RefCell;
use std::sync::Arc;

use crate::abi::{
    self, Cap, Caps, Client, Effect, FsError, Host, Input, LineEnd, Login, Size, Syscall, Time,
};
use crate::host::{self, Accepted, Clock, HostCalls, Recent, Retention, Saved, no_probe};
use crate::host::{SavedSession, Store, StoreError, Terminal, Transition};
use crate::version::Version;
use crate::{BootError, Kernel, Session, Shell};

struct MemStore {
    inputs: u64,
}

impl Store for MemStore {
    fn load(&mut self) -> Result<Saved, StoreError> {
        Ok(Saved::default())
    }
    fn session(&mut self, _: &str) -> Result<Option<SavedSession>, StoreError> {
        Ok(None)
    }
    fn history(&mut self, _: usize, _: usize) -> Result<Vec<String>, StoreError> {
        Ok(Vec::new())
    }
    fn prune(&mut self, _: &Retention) -> Result<(), StoreError> {
        Ok(())
    }
    fn prune_failed(&mut self, _: &StoreError) {}
    fn accept(&mut self, _: &Accepted<'_>) -> Result<u64, StoreError> {
        self.inputs = self.inputs.saturating_add(1);
        Ok(self.inputs)
    }
    fn begin(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
    fn changed_since(&mut self, _: u64, _: usize) -> Result<Recent, StoreError> {
        Ok(Recent::default())
    }
    fn commit(&mut self, _: &Transition) -> Result<(), StoreError> {
        Ok(())
    }
    fn rollback(&mut self) {}
}

struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> Time {
        Time {
            unix_ms: 1_000,
            offset_min: 0,
        }
    }
    fn monotonic_ms(&self) -> u64 {
        1
    }
}

struct Quiet;

impl Terminal for Quiet {
    fn size(&self) -> Size {
        Size::default()
    }
    fn hang_up(&self) {}
}

struct Everything<const MAJOR: u16, const MINOR: u16>;

impl<const MAJOR: u16, const MINOR: u16> Shell for Everything<MAJOR, MINOR> {
    type State = ();
    type Engine = ();
    const ABI: Version = Version::new(MAJOR, MINOR);

    fn first(_: Vec<String>, _: Option<String>) {}

    fn update<H: Host<Engine = ()>>(_: (), _: Input, sys: &mut H) -> ((), Vec<Effect>) {
        let login = Login {
            at: sys.now(),
            client: Client::Cli,
        };
        let _ = (sys.term_size(), sys.shell_config(), sys.last_login());
        let _ = (sys.record_login(&login), sys.running_apps());
        let _ = (sys.fs_stat("/"), sys.fs_list("/"), sys.fs_read("/x"));
        let _ = (sys.fs_write("/x", String::new()), sys.fs_touch("/x"));
        let _ = (sys.fs_mkdir("/d"), sys.fs_remove("/x"));
        let _ = (sys.fs_move("/a", "/b"), sys.fs_copy("/a", "/b"));
        sys.fs_end(LineEnd::Commit);
        let _ = sys.fs_resume(false);
        let _ = (sys.procs(), sys.session_id(), sys.kill(9_999));
        let _ = (sys.uptime_ms(), sys.monotonic_ms());
        let _ = (sys.app_names(), sys.app_source("a"));
        let _ = sys.app_engine();
        ((), Vec::new())
    }

    fn history(_: &()) -> &[String] {
        &[]
    }
    fn history_count(_: &()) -> u64 {
        0
    }
    fn cwd(_: &()) -> &str {
        "/home"
    }
}

type Current = Everything<1, 0>;

fn calls(version: Version) -> HostCalls {
    HostCalls {
        version,
        store: Box::new(MemStore { inputs: 0 }),
        clock: Arc::new(FixedClock),
        probe: no_probe,
    }
}

fn boot_current() -> Arc<Kernel> {
    Kernel::boot::<Current>(calls(host::VERSION), None)
        .map(|(kernel, _)| kernel)
        .expect("the kernel boots")
}

fn run_with(kernel: &Arc<Kernel>, caps: Caps) {
    let mut session = Session::open_as(
        kernel,
        None,
        "b".repeat(32),
        Client::Cli,
        Arc::new(Quiet),
        caps,
    )
    .map_err(|_| "full")
    .expect("a session opens");
    session
        .update::<Current>((), Input::Keys("x".to_owned()), None)
        .expect("the update commits");
}

fn denied_calls(caps: Caps) -> Vec<Syscall> {
    let kernel = boot_current();
    run_with(&kernel, caps);
    kernel.denials().iter().map(|d| d.call).collect()
}

fn needing(missing: Option<Cap>) -> Vec<Syscall> {
    Syscall::ALL
        .into_iter()
        .filter(|call| {
            let cap = call.schema(abi::VERSION).and_then(|s| s.cap);
            cap.is_some() && cap == missing
        })
        .collect()
}

#[test]
fn a_session_with_every_capability_is_never_denied() {
    assert_eq!(denied_calls(Caps::SESSION), Vec::<Syscall>::new());
}

#[test]
fn without_a_capability_every_call_that_needs_it_is_denied_and_audited() {
    for missing in Cap::ALL {
        let held: Vec<Cap> = Cap::ALL.into_iter().filter(|c| *c != missing).collect();
        let denied = denied_calls(Caps::of(&held));
        let want = needing(Some(missing));
        assert!(!want.is_empty(), "no syscall needs {}", missing.name());
        let mut got = denied.clone();
        got.sort();
        got.dedup();
        let mut want_sorted = want.clone();
        want_sorted.sort();
        assert_eq!(got, want_sorted, "missing {}", missing.name());
    }
}

#[test]
fn a_session_with_no_capability_is_denied_every_call_that_has_one() {
    let kernel = boot_current();
    run_with(&kernel, Caps::NONE);
    let denials = kernel.denials();
    let guarded = Syscall::ALL
        .into_iter()
        .filter(|call| call.schema(abi::VERSION).and_then(|s| s.cap).is_some())
        .count();
    assert_eq!(denials.len(), guarded);
    for denial in &denials {
        let cap = denial.call.schema(abi::VERSION).and_then(|s| s.cap);
        assert_eq!(Some(denial.cap), cap);
    }
}

#[test]
fn a_session_without_fs_write_is_denied_only_the_write_calls() {
    let kernel = boot_current();
    let mut session = Session::open_as(
        &kernel,
        None,
        "c".repeat(32),
        Client::Cli,
        Arc::new(Quiet),
        Caps::of(&[Cap::FsRead]),
    )
    .map_err(|_| "full")
    .expect("a session opens");
    session
        .update::<Current>((), Input::Keys("x".to_owned()), None)
        .expect("the update commits");
    let writes = kernel
        .denials()
        .into_iter()
        .filter(|d| d.cap == Cap::FsWrite)
        .count();
    assert!(writes >= 7, "{writes} write denials");
    assert!(kernel.denials().iter().all(|d| d.cap != Cap::FsRead));
}

#[test]
fn the_host_calls_must_serve_what_the_kernel_needs() {
    let need = Version::new(1, 1);
    assert_eq!(host::refusal(need, Version::new(1, 1)), None);
    assert_eq!(host::refusal(need, Version::new(1, 2)), None);
    let why = host::refusal(need, Version::new(1, 0)).expect("too old a minor");
    assert_eq!(
        why,
        "this kernel needs host calls 1.1, the supervisor serves 1.0"
    );
    assert!(host::refusal(need, Version::new(2, 0)).is_some());
    assert!(host::refusal(need, Version::new(0, 9)).is_some());
}

#[test]
fn the_kernel_boots_on_host_calls_that_only_add() {
    let newer = Version::new(host::VERSION.major, host::VERSION.minor + 1);
    assert!(Kernel::boot::<Current>(calls(newer), None).is_ok());
    assert!(Kernel::boot::<Current>(calls(host::VERSION), None).is_ok());
}

#[test]
fn the_kernel_refuses_host_calls_of_another_major() {
    let other = Version::new(host::VERSION.major + 1, 0);
    assert!(matches!(
        Kernel::boot::<Current>(calls(other), None),
        Err(BootError::Version(_))
    ));
    let older = Version::new(host::VERSION.major.saturating_sub(1), 9);
    assert!(matches!(
        Kernel::boot::<Current>(calls(older), None),
        Err(BootError::Version(_))
    ));
}

#[test]
fn the_kernel_refuses_a_shell_built_for_an_abi_it_does_not_serve() {
    assert!(Kernel::boot::<Everything<1, 0>>(calls(host::VERSION), None).is_ok());
    assert!(matches!(
        Kernel::boot::<Everything<1, 1>>(calls(host::VERSION), None),
        Err(BootError::Version(_))
    ));
    assert!(matches!(
        Kernel::boot::<Everything<2, 0>>(calls(host::VERSION), None),
        Err(BootError::Version(_))
    ));
    assert!(matches!(
        Kernel::boot::<Everything<0, 9>>(calls(host::VERSION), None),
        Err(BootError::Version(_))
    ));
}

#[test]
fn each_syscall_has_a_schema_in_each_served_version_and_none_in_others() {
    for call in Syscall::ALL {
        assert!(call.schema(abi::VERSION).is_some());
        assert!(
            call.schema(Version::new(abi::VERSION.major + 1, 0))
                .is_none()
        );
    }
}

thread_local! {
    static RETURNED: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
}

fn note(call: &'static str, value: impl std::fmt::Debug) {
    RETURNED.with(|r| r.borrow_mut().push((call, format!("{value:?}"))));
}

fn returned() -> Vec<(&'static str, String)> {
    RETURNED.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

struct Recording;

impl Shell for Recording {
    type State = ();
    type Engine = ();
    const ABI: Version = Version::new(1, 0);

    fn first(_: Vec<String>, _: Option<String>) {}

    fn update<H: Host<Engine = ()>>(_: (), _: Input, sys: &mut H) -> ((), Vec<Effect>) {
        note("fs_stat", sys.fs_stat("/"));
        note("fs_list", sys.fs_list("/"));
        note("fs_read", sys.fs_read("/x"));
        note("fs_write", sys.fs_write("/x", "kept".to_owned()));
        note("fs_touch", sys.fs_touch("/t"));
        note("fs_mkdir", sys.fs_mkdir("/d"));
        note("fs_remove", sys.fs_remove("/x"));
        note("fs_move", sys.fs_move("/a", "/b"));
        note("fs_copy", sys.fs_copy("/a", "/b"));
        note("fs_resume", sys.fs_resume(false));
        note("kill", sys.kill(9_999));
        note("app_source", sys.app_source("a"));
        note("shell_config", sys.shell_config());
        note("last_login", sys.last_login());
        let login = Login {
            at: sys.now(),
            client: Client::Cli,
        };
        note("record_login", sys.record_login(&login));
        note("procs", sys.procs());
        note("app_names", sys.app_names());
        note("app_engine", sys.app_engine());
        ((), Vec::new())
    }

    fn history(_: &()) -> &[String] {
        &[]
    }
    fn history_count(_: &()) -> u64 {
        0
    }
    fn cwd(_: &()) -> &str {
        "/home"
    }
}

struct Readback;

impl Shell for Readback {
    type State = ();
    type Engine = ();
    const ABI: Version = Version::new(1, 0);

    fn first(_: Vec<String>, _: Option<String>) {}

    fn update<H: Host<Engine = ()>>(_: (), _: Input, sys: &mut H) -> ((), Vec<Effect>) {
        note("fs_read", sys.fs_read("/x"));
        note("fs_stat", sys.fs_stat("/t"));
        note("fs_stat_d", sys.fs_stat("/d"));
        ((), Vec::new())
    }

    fn history(_: &()) -> &[String] {
        &[]
    }
    fn history_count(_: &()) -> u64 {
        0
    }
    fn cwd(_: &()) -> &str {
        "/home"
    }
}

fn run_shell<S: Shell<State = ()>>(kernel: &Arc<Kernel>, id: &str, caps: Caps) {
    let mut session = Session::open_as(
        kernel,
        None,
        id.repeat(32),
        Client::Cli,
        Arc::new(Quiet),
        caps,
    )
    .map_err(|_| "full")
    .expect("a session opens");
    session
        .update::<S>((), Input::Keys("x".to_owned()), None)
        .expect("the update commits");
}

fn result_of(results: &[(&'static str, String)], call: &str) -> String {
    results
        .iter()
        .find(|(name, _)| *name == call)
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| panic!("{call} did not return"))
}

#[test]
fn a_denied_call_is_refused_and_changes_nothing() {
    let kernel = boot_current();
    returned();
    run_shell::<Recording>(&kernel, "d", Caps::NONE);
    let refused = returned();
    let fs_calls = [
        ("fs_stat", Syscall::FsStat),
        ("fs_list", Syscall::FsList),
        ("fs_read", Syscall::FsRead),
        ("fs_write", Syscall::FsWrite),
        ("fs_touch", Syscall::FsTouch),
        ("fs_mkdir", Syscall::FsMkdir),
        ("fs_remove", Syscall::FsRemove),
        ("fs_move", Syscall::FsMove),
        ("fs_copy", Syscall::FsCopy),
        ("fs_resume", Syscall::FsResume),
    ];
    for (call, syscall) in fs_calls {
        let cap = syscall
            .schema(abi::VERSION)
            .and_then(|s| s.cap)
            .unwrap_or_else(|| panic!("{call} needs no capability"));
        assert_eq!(
            result_of(&refused, call),
            format!("Err({:?})", FsError::Denied(cap)),
            "{call}"
        );
    }
    for call in [
        "kill",
        "app_source",
        "shell_config",
        "last_login",
        "record_login",
    ] {
        let got = result_of(&refused, call);
        if call == "kill" {
            assert_eq!(got, "false");
        } else {
            assert!(
                got.starts_with("Err(\"this process does not hold the `")
                    && got.contains("` capability"),
                "{call}: {got}"
            );
        }
    }
    assert_eq!(result_of(&refused, "procs"), "[]");
    assert_eq!(result_of(&refused, "app_names"), "[]");
    assert_eq!(result_of(&refused, "app_engine"), "None");

    run_shell::<Readback>(&kernel, "e", Caps::SESSION);
    let after = returned();
    assert_eq!(
        result_of(&after, "fs_read"),
        format!("Err({:?})", FsError::NotFound)
    );
    assert_eq!(
        result_of(&after, "fs_stat"),
        format!("Err({:?})", FsError::NotFound)
    );
    assert_eq!(
        result_of(&after, "fs_stat_d"),
        format!("Err({:?})", FsError::NotFound)
    );
}

#[test]
fn the_same_calls_succeed_with_the_capabilities() {
    let kernel = boot_current();
    returned();
    run_shell::<Recording>(&kernel, "f", Caps::SESSION);
    let allowed = returned();
    assert_eq!(result_of(&allowed, "fs_write"), "Ok(())");
    run_shell::<Readback>(&kernel, "g", Caps::SESSION);
    let after = returned();
    assert!(result_of(&after, "fs_stat").starts_with("Ok("));
    assert!(result_of(&after, "fs_stat_d").starts_with("Ok("));
}
