use std::time::{Instant, SystemTime, UNIX_EPOCH};

use drsh::Time;

use crate::fault;

/// The wall clock with the local UTC offset: the time drsh's `Host` gives.
pub fn now() -> Time {
    let offset_secs = chrono::Local::now().offset().local_minus_utc();
    Time {
        unix_ms: unix_ms().saturating_add(fault::clock_jump_ms()),
        offset_min: offset_secs / 60,
    }
}

/// Milliseconds since the Unix epoch, 0 before it.
pub fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Nanoseconds since the Unix epoch, 0 before it.
pub fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// The monotonic clock, for uptime and idle times.
pub fn monotonic() -> Instant {
    Instant::now()
}

static CARRIED_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Milliseconds on the monotonic clock since its first reading in this
/// process, plus what [`carry_on_from`] carried over.
pub fn monotonic_ms() -> u64 {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let origin = *ORIGIN.get_or_init(Instant::now);
    u64::try_from(origin.elapsed().as_millis())
        .unwrap_or(u64::MAX)
        .saturating_add(CARRIED_MS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Go on from `ms`, the monotonic clock of the supervisor that a
/// supervisor upgrade replaced (F9-06), so uptimes and idle times go on.
/// Called once, at boot, before the kernel reads the clock.
pub fn carry_on_from(ms: u64) {
    let now = monotonic_ms();
    CARRIED_MS.store(ms.saturating_sub(now), std::sync::atomic::Ordering::Relaxed);
}
