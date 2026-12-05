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
//! Three points panic instead of killing (a test of the panic path, see
//! "Panics" in `session.rs`):
//!
//! - `panic-in-line`: in the line, as it writes a file, before the
//!   filesystem changes. drsh's per-line guard catches the panic: the line
//!   fails with one error, and its earlier changes are undone.
//! - `panic-in-change`: inside a change of Dream's filesystem, after the
//!   tree changed and before the change is logged for its undo. drsh's
//!   per-line guard catches the panic.
//! - `panic-in-commit`: after the line's changes are staged, before the
//!   store commit, with the computer locked. Nothing catches it: the
//!   session's update thread ends.
//!
//! `DREAM_FAULT=clock-jump:<minutes>` is not a point: each reading of the
//! wall clock is `<minutes>` later than the one before, as if the clock
//! jumped forward (NTP, a resume from sleep) between any two readings.

/// A durability boundary of a transition, or a place to panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Accept,
    BeforeCommit,
    MidCommit,
    AfterCommit,
    PanicInLine,
    PanicInChange,
    PanicInCommit,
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
                Point::PanicInLine | Point::PanicInChange | Point::PanicInCommit => {
                    // Once: the panic path itself must not panic again.
                    ARMED.set(false);
                    panic!("DREAM_FAULT: a test panic at {point:?}");
                }
                _ => kill(),
            }
        }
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
pub use imp::{arm, disarm, hit};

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

/// Release builds have no fault injection.
#[cfg(not(debug_assertions))]
pub fn arm(_input: &str, _wait: bool) {}

#[cfg(not(debug_assertions))]
pub fn disarm() {}

#[cfg(not(debug_assertions))]
pub fn hit(_point: Point) {}
