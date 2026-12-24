//! Fault injection for the store conformance suite (PRD R-07, A08–A10,
//! A30): kill the process at one durability boundary of one transition, or
//! panic inside one, as a bug would.
//!
//! Only debug builds have it. In a release build every function here is
//! empty, and `DREAM_FAULT` is never read.
//!
//! `DREAM_FAULT=<point>:<text>` kills the process (SIGKILL on Unix, an abort
//! elsewhere) at `<point>` of the first transition whose input holds
//! `<text>`. The points, in the order a transition meets them:
//!
//! - `accept`: the input is in the journal, and has not run.
//! - `before-commit`: it ran in memory; its transaction has not begun.
//! - `mid-commit`: its transaction holds every write, but has not committed.
//! - `after-commit`: it committed; its output has not been sent.
//!
//! A line that waits (`sleep`) commits its files in a later transition,
//! when its timer fires. `wait-accept`, `wait-before-commit`,
//! `wait-mid-commit` and `wait-after-commit` are the same four points in
//! that transition of the waiting line that holds `<text>`.
//!
//! `DREAM_FAULT=clock-jump:<minutes>` is not a point: each reading of the
//! wall clock is `<minutes>` later than the one before, as if the clock
//! jumped forward (NTP, a resume from sleep) between any two readings.

use dream_kernel::host::Boundary;

/// A durability boundary of a transition, where `DREAM_FAULT` kills the
/// process, or a place where it fails or stops the transition instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    /// `accept`: kill.
    Accept,
    /// `before-commit`: kill.
    BeforeCommit,
    /// `mid-commit`: kill.
    MidCommit,
    /// `after-commit`: kill.
    AfterCommit,
    /// `panic-in-line`: a host call of the line's file write fails, as if
    /// it panicked; the line fails with `drsh::shell::internal`.
    PanicInLine,
    /// `panic-in-change`: a host call panics as a bug would, as the line
    /// changes a file.
    PanicInChange,
    /// `panic-in-commit`: a host call panics as a bug would, before the
    /// line's commit.
    PanicInCommit,
    /// `kernel-trap`: the kernel traps as the line writes a file.
    KernelTrap,
    /// `kernel-fuel`: the line's next kernel call gets too little fuel.
    KernelFuel,
    /// `shell-fuel`: the shell's update of the line gets too little fuel.
    ShellFuel,
}

/// What the kernel's probe at a boundary does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// Go on.
    Go,
    /// Fail the line that runs: a host call of its syscall failed.
    FailLine,
    /// Trap the kernel.
    Trap,
}

/// The probe at each boundary of a transition (`dream_kernel::host::Boundary`).
pub fn probe(boundary: Boundary<'_>) -> Probe {
    match boundary {
        Boundary::Accepted { data, waiting } => {
            arm(data, waiting);
            hit(Point::Accept);
        }
        Boundary::Write => {
            if take(Point::KernelTrap) {
                return Probe::Trap;
            }
            if take(Point::PanicInLine) {
                return Probe::FailLine;
            }
        }
        Boundary::Change => hit(Point::PanicInChange),
        Boundary::BeforeCommit => {
            hit(Point::PanicInCommit);
            hit(Point::BeforeCommit);
        }
        Boundary::AfterCommit => hit(Point::AfterCommit),
        Boundary::End => disarm(),
    }
    Probe::Go
}

#[cfg(debug_assertions)]
mod imp {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use super::Point;

    /// The point, the text, and whether it is in a waiting line's commit.
    type Plan = (Point, String, bool);

    fn plan() -> Option<&'static Plan> {
        static PLAN: OnceLock<Option<Plan>> = OnceLock::new();
        PLAN.get_or_init(|| {
            let value = std::env::var("DREAM_FAULT").ok()?;
            let (point, text) = value.split_once(':')?;
            let (point, wait) = match point.strip_prefix("wait-") {
                Some(point) => (point, true),
                None => (point, false),
            };
            let point = match point {
                "accept" => Point::Accept,
                "before-commit" => Point::BeforeCommit,
                "mid-commit" => Point::MidCommit,
                "after-commit" => Point::AfterCommit,
                "panic-in-line" => Point::PanicInLine,
                "panic-in-change" => Point::PanicInChange,
                "panic-in-commit" => Point::PanicInCommit,
                "kernel-trap" => Point::KernelTrap,
                "kernel-fuel" => Point::KernelFuel,
                "shell-fuel" => Point::ShellFuel,
                _ => return None,
            };
            (!text.is_empty()).then(|| (point, text.to_owned(), wait))
        })
        .as_ref()
    }

    thread_local! {
        /// The transition on this thread has the input the plan names.
        static ARMED: Cell<bool> = const { Cell::new(false) };
    }

    /// Arm for the transition of `input`: a line's keys, or for the commit
    /// of a waiting line (`wait`), the keys of that line.
    pub fn arm(input: &str, wait: bool) {
        ARMED.set(plan().is_some_and(|(_, text, w)| *w == wait && input.contains(text.as_str())));
    }

    pub fn disarm() {
        ARMED.set(false);
    }

    pub fn hit(point: Point) {
        if ARMED.get() && plan().is_some_and(|(p, _, _)| *p == point) {
            match point {
                Point::PanicInChange | Point::PanicInCommit => {
                    // Once: the panic path itself must not panic again.
                    ARMED.set(false);
                    panic!("DREAM_FAULT: a test panic at {point:?}");
                }
                _ => kill(),
            }
        }
    }

    /// Is this transition armed for `point`? Once: it disarms.
    pub fn take(point: Point) -> bool {
        let hit = ARMED.get() && plan().is_some_and(|(p, _, _)| *p == point);
        if hit {
            ARMED.set(false);
        }
        hit
    }

    #[cfg(unix)]
    fn kill() {
        // SAFETY: kill(2) and getpid(2) take and give plain integers.
        unsafe {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
        std::process::abort();
    }

    #[cfg(not(unix))]
    fn kill() {
        std::process::abort();
    }
}

#[cfg(debug_assertions)]
pub use imp::{arm, disarm, hit, take};

/// How far `DREAM_FAULT=clock-jump:<minutes>` moves this reading of the
/// wall clock, in milliseconds: one jump more than the reading before.
#[cfg(debug_assertions)]
pub fn clock_jump_ms() -> i64 {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicI64, Ordering};
    static JUMP: OnceLock<i64> = OnceLock::new();
    static JUMPS: AtomicI64 = AtomicI64::new(0);
    let jump = *JUMP.get_or_init(|| {
        std::env::var("DREAM_FAULT")
            .ok()
            .and_then(|v| v.strip_prefix("clock-jump:")?.parse::<i64>().ok())
            .map_or(0, |minutes| minutes.saturating_mul(60_000))
    });
    if jump == 0 {
        return 0;
    }
    jump.saturating_mul(JUMPS.fetch_add(1, Ordering::SeqCst))
}

#[cfg(not(debug_assertions))]
pub fn clock_jump_ms() -> i64 {
    0
}

/// Does a kernel stage hold before it keeps its files? `DREAM_HOLD=keep`,
/// in a debug build: once the new kernel is active, the stage waits before
/// it keeps the kernel's files until that kernel was rolled back (at most
/// 30 s), so that a test can roll it back while the stage is under way
/// (F9-04).
pub fn hold_keep() -> bool {
    cfg!(debug_assertions) && std::env::var("DREAM_HOLD").is_ok_and(|hold| hold == "keep")
}

/// Release builds have no fault injection.
#[cfg(not(debug_assertions))]
pub fn arm(_input: &str, _wait: bool) {}

#[cfg(not(debug_assertions))]
pub fn disarm() {}

#[cfg(not(debug_assertions))]
pub fn hit(_point: Point) {}

#[cfg(not(debug_assertions))]
pub fn take(_point: Point) -> bool {
    false
}
