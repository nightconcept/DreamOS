//! Work and time budgets: what one line, one app call and one session may
//! spend. The shell charges against them as it runs a line; the numbers and
//! the rules are the kernel's.
//!
//! - [`MAX_STEPS`] steps of work per line. Each expression, each row of
//!   `where` and `each`, and each part of a value that is copied or created
//!   (a list item, a record field, a table cell, and 16 bytes of any text)
//!   is one step. So the steps bound the memory of a line as well as its
//!   time.
//! - [`MAX_VARS`] steps for all the variables of one session together.
//! - [`CALL_TIME`] for one app call (its load and its run together), and
//!   [`LINE_TIME`] for all the app calls of one line, measured on the
//!   monotonic clock (`clock.monotonic`), with [`MEMORY`] for each sandbox.
//! - [`MAX_HISTORY`] lines and [`MAX_HISTORY_BYTES`] bytes of the shared
//!   history that a session keeps.

use std::time::Duration;

/// The work one line may do, in steps.
pub const MAX_STEPS: u64 = 1_000_000;
/// The most steps all the session variables may take together: 16 MiB of
/// text at one step per 16 bytes.
pub const MAX_VARS: u64 = 1024 * 1024;
/// The most time one app call may run: its load and its run together.
pub const CALL_TIME: Duration = Duration::from_secs(2);
/// The most time all the app calls of one line may run together.
pub const LINE_TIME: Duration = Duration::from_secs(10);
/// The most memory one app sandbox may allocate: 64 MiB.
pub const MEMORY: usize = 64 * 1024 * 1024;
/// The most lines a history keeps: the newest ones.
pub const MAX_HISTORY: usize = 10_000;
/// The most bytes of text a history keeps: the newest lines.
pub const MAX_HISTORY_BYTES: usize = 1024 * 1024;

/// A line ran past [`MAX_STEPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooMuchWork;

/// Add `steps` to the line's work `total`, and fail past [`MAX_STEPS`].
pub fn charge(total: &mut u64, steps: u64) -> Result<(), TooMuchWork> {
    *total = total.saturating_add(steps);
    if *total > MAX_STEPS {
        return Err(TooMuchWork);
    }
    Ok(())
}

/// Do the variables fit in [`MAX_VARS`] with `more` steps added?
pub fn vars_fit(others: u64, more: u64) -> bool {
    others.saturating_add(more) <= MAX_VARS
}

/// Which app time ran out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutOfTime {
    /// The line's: its app calls ran past [`LINE_TIME`] together.
    Line,
    /// The call's: it ran past [`CALL_TIME`].
    Call,
}

/// The time the next sandbox may run: at most `call` (what is left of its
/// call's time), and at most what is left of the line's [`LINE_TIME`]
/// after `spent`. `true` if the line's time is the tighter one.
pub fn app_time(spent: Duration, call: Duration) -> Result<(Duration, bool), OutOfTime> {
    let line = LINE_TIME.saturating_sub(spent);
    if line.is_zero() {
        return Err(OutOfTime::Line);
    }
    if call.is_zero() {
        return Err(OutOfTime::Call);
    }
    Ok(if line < call {
        (line, true)
    } else {
        (call, false)
    })
}

/// What is left of [`CALL_TIME`] after a load that took `loaded_ms`.
pub fn call_left(loaded_ms: u64) -> Duration {
    CALL_TIME.saturating_sub(Duration::from_millis(loaded_ms))
}

/// Is what is left of the line's time, after `spent`, less than a call's?
pub fn line_time_is_tighter(spent: Duration) -> bool {
    LINE_TIME.saturating_sub(spent) < CALL_TIME
}
