//! Fault injection for the store conformance suite (PRD R-07, A08–A10,
//! A30): kill the process at one durability boundary of one transition.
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

/// A durability boundary of a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Accept,
    BeforeCommit,
    MidCommit,
    AfterCommit,
}

#[cfg(debug_assertions)]
mod imp {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use super::Point;

    fn plan() -> Option<&'static (Point, String)> {
        static PLAN: OnceLock<Option<(Point, String)>> = OnceLock::new();
        PLAN.get_or_init(|| {
            let value = std::env::var("DREAM_FAULT").ok()?;
            let (point, text) = value.split_once(':')?;
            let point = match point {
                "accept" => Point::Accept,
                "before-commit" => Point::BeforeCommit,
                "mid-commit" => Point::MidCommit,
                "after-commit" => Point::AfterCommit,
                _ => return None,
            };
            (!text.is_empty()).then(|| (point, text.to_owned()))
        })
        .as_ref()
    }

    thread_local! {
        /// The transition on this thread has the input the plan names.
        static ARMED: Cell<bool> = const { Cell::new(false) };
    }

    pub fn arm(input: &str) {
        ARMED.set(plan().is_some_and(|(_, text)| input.contains(text.as_str())));
    }

    pub fn disarm() {
        ARMED.set(false);
    }

    pub fn hit(point: Point) {
        if ARMED.get() && plan().is_some_and(|(p, _)| *p == point) {
            kill();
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

/// Release builds have no fault injection.
#[cfg(not(debug_assertions))]
pub fn arm(_input: &str) {}

#[cfg(not(debug_assertions))]
pub fn disarm() {}

#[cfg(not(debug_assertions))]
pub fn hit(_point: Point) {}
