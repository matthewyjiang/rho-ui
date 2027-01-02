//! Wall-clock helpers: Unix seconds, compact ages and running durations.

use chrono::{DateTime, Datelike as _, Local, NaiveDate, Utc};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::words::counted;

/// `at` as a wall-clock time here, 24-hour: "14:05".
pub(crate) fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

/// `at` in full, here, as a time's tooltip says it: "Thu 26 Nov 2026,
/// 14:05:09".
pub(crate) fn stamp(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format("%a %-d %b %Y, %H:%M:%S")
        .to_string()
}

/// The day `at` was, here, as of `now`, which says how far back a search
/// reached: "09:14" today, "Nov 28" this year, "Nov 28, 2025" before.
pub(crate) fn day(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    let format = if at.date_naive() == now.date_naive() {
        "%H:%M"
    } else if at.year() == now.year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };
    at.format(format).to_string()
}

/// `day` as a heading over what it has, as of `today`: "Today",
/// "Yesterday", "Saturday, Nov 28", with its year where that is another.
pub(crate) fn day_name(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        "Today".to_owned()
    } else if Some(day) == today.pred_opt() {
        "Yesterday".to_owned()
    } else if day.year() == today.year() {
        day.format("%A, %b %-d").to_string()
    } else {
        day.format("%A, %b %-d, %Y").to_string()
    }
}

/// The Unix second `at` as a wall-clock time here, with its day where that
/// isn't the day of `beside`: "09:00", or "Nov 28 09:00".
pub(crate) fn clock_beside(at: u64, beside: u64) -> String {
    let local = |at: u64| {
        let at = DateTime::from_timestamp(i64::try_from(at).ok()?, 0)?;
        Some(at.with_timezone(&Local))
    };
    let Some(there) = local(at) else {
        return String::new();
    };
    let same_day = local(beside).is_some_and(|beside| beside.date_naive() == there.date_naive());
    let format = if same_day { "%H:%M" } else { "%b %-d %H:%M" };
    there.format(format).to_string()
}

/// The day `at` was, here, as of now, as [`day`] says it.
pub(crate) fn day_of(at: SystemTime) -> String {
    DateTime::from_timestamp(unix(at), 0).map_or_else(String::new, |at| day(at, Local::now()))
}

/// Seconds since the Unix epoch, or 0 if the clock is before it.
pub(crate) fn now_unix() -> i64 {
    unix(SystemTime::now())
}

/// `at` in seconds since the Unix epoch, or 0 if it is before it.
pub(crate) fn unix(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_secs()).ok())
        .unwrap_or(0)
}

/// Compact age for `seconds` ago: "now", "5m", "3h", "2d", "6w", "1y".
pub(crate) fn relative_age(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    const YEAR: i64 = 365 * DAY;
    match seconds.max(0) {
        s if s < MINUTE => "now".to_owned(),
        s if s < HOUR => format!("{}m", s / MINUTE),
        s if s < DAY => format!("{}h", s / HOUR),
        s if s < WEEK => format!("{}d", s / DAY),
        s if s < YEAR => format!("{}w", s / WEEK),
        s => format!("{}y", s / YEAR),
    }
}

/// `seconds` ago in full: "just now", "5 minutes ago", "3 hours ago",
/// "19 days ago".
pub(crate) fn ago(seconds: i64) -> String {
    let minutes = seconds.max(0).unsigned_abs() / 60;
    match minutes {
        0 => "just now".to_owned(),
        1..60 => format!("{} ago", counted(minutes, "minute")),
        60..1440 => format!("{} ago", counted(minutes / 60, "hour")),
        _ => format!("{} ago", counted(minutes / 1440, "day")),
    }
}

/// A running duration in whole minutes: "4m", "1h 5m". `None` under a
/// minute, so a label that redraws every 30 seconds is never stale.
pub(crate) fn elapsed(seconds: u64) -> Option<String> {
    match seconds {
        s if s < 60 => None,
        s if s < 3600 => Some(format!("{}m", s / 60)),
        s => Some(format!("{}h {}m", s / 3600, s % 3600 / 60)),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;

    use super::*;

    /// A day reads shorter the nearer it is, in local time.
    #[test]
    fn a_day_reads_as_far_back_as_it_is() {
        let local = |y, mo, d, h, mi| {
            Local
                .with_ymd_and_hms(y, mo, d, h, mi, 0)
                .single()
                .expect("a local time that exists")
        };
        let now = local(2026, 12, 3, 14, 15);
        let cases = [
            (local(2026, 12, 3, 9, 14), "09:14"),
            (local(2026, 11, 28, 9, 14), "Nov 28"),
            (local(2025, 11, 28, 9, 14), "Nov 28, 2025"),
        ];
        for (at, want) in cases {
            assert_eq!(day(at.with_timezone(&Utc), now), want, "{at}");
        }
    }

    #[test]
    fn ages_and_durations_are_compact() {
        assert_eq!(relative_age(5), "now");
        assert_eq!(relative_age(5 * 60), "5m");
        assert_eq!(relative_age(3 * 3600), "3h");
        assert_eq!(relative_age(15 * 86_400), "2w");
        assert_eq!(ago(59), "just now");
        assert_eq!(ago(3600), "1 hour ago");
        assert_eq!(ago(19 * 86_400), "19 days ago");
        assert_eq!(elapsed(12), None);
        assert_eq!(elapsed(4 * 60 + 3).as_deref(), Some("4m"));
        assert_eq!(elapsed(3900).as_deref(), Some("1h 5m"));
    }
}
