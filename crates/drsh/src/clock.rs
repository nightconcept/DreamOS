//! Calendar arithmetic for the prompt clock and the greeting. Pure: the time
//! itself comes from the host.

use crate::Time;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A local date and time of day.
struct Local {
    year: i64,
    month: usize,
    day: i64,
    weekday: usize,
    hour: i64,
    minute: i64,
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn local(t: Time) -> Local {
    let secs = t.unix_ms.div_euclid(1000) + i64::from(t.offset_min) * 60;
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    // 1970-01-01 was a Thursday.
    let weekday = usize::try_from((days + 4).rem_euclid(7)).unwrap_or(0);
    // Howard Hinnant's civil_from_days: days since 1970-01-01 to a date in
    // the proleptic Gregorian calendar.
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 2 } else { mp - 10 };
    let year = yoe + z.div_euclid(146_097) * 400 + i64::from(month < 2);
    Local {
        year,
        month: usize::try_from(month).unwrap_or(0),
        day,
        weekday,
        hour: of_day / 3600,
        minute: of_day % 3600 / 60,
    }
}

/// `20:14`
pub fn hm(t: Time) -> String {
    let l = local(t);
    format!("{:02}:{:02}", l.hour, l.minute)
}

/// `Thu Dec 4 20:14`
#[allow(
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn login(t: Time) -> String {
    let l = local(t);
    format!(
        "{} {} {} {:02}:{:02}",
        WEEKDAYS[l.weekday], MONTHS[l.month], l.day, l.hour, l.minute
    )
}

/// `2026-12-04T20:14:05-08:00`: the local time with its UTC offset.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn rfc3339(t: Time) -> String {
    let l = local(t);
    let second = t.unix_ms.div_euclid(1000).rem_euclid(60);
    let sign = if t.offset_min < 0 { '-' } else { '+' };
    let offset = t.offset_min.unsigned_abs();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{second:02}{sign}{:02}:{:02}",
        l.year,
        l.month + 1,
        l.day,
        l.hour,
        l.minute,
        offset / 60,
        offset % 60
    )
}

/// A run time for `took`: `2.1s`, `1m 5s` or `1h 2m`.
pub fn duration(ms: u64) -> String {
    let tenths = ms / 100;
    if tenths < 600 {
        format!("{}.{}s", tenths / 10, tenths % 10)
    } else if ms < 3_600_000 {
        let secs = ms / 1000;
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        let mins = ms / 60_000;
        format!("{}h {}m", mins / 60, mins % 60)
    }
}
