//! Wall-clock helpers: Unix seconds, compact ages and turn lengths.

use std::time::Duration;

use chrono::{DateTime, Datelike as _, Local, Utc};
use web_time::{SystemTime, UNIX_EPOCH};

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

/// Seconds since the Unix epoch, or 0 if the clock is before it.
pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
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

/// A running duration in whole minutes: "4m", "1h 5m". `None` under a
/// minute, so a label that redraws every 30 seconds is never stale.
pub(crate) fn elapsed(seconds: u64) -> Option<String> {
    match seconds {
        s if s < 60 => None,
        s if s < 3600 => Some(format!("{}m", s / 60)),
        s => Some(format!("{}h {}m", s / 3600, s % 3600 / 60)),
    }
}

/// How long a turn took, as T3 Code writes it: "850ms", "4.2s", "38s",
/// "1m 20s", "2h 5m".
pub(crate) fn took(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1_000 {
        return format!("{}ms", millis.max(1));
    }
    if millis < 10_000 {
        // Tenths of a second, rounded half up: 4_250 ms is "4.3s".
        let tenths = (millis + 50) / 100;
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    // Round before choosing units, so 59.5 s never reads "60s".
    hms((millis + 500) / 1_000)
}

/// How long a running turn has run, in whole seconds so it ticks once a
/// second: "0s", "38s", "1m 20s". It reads as [`took`] from 10 s on.
pub(crate) fn running(duration: Duration) -> String {
    hms(u128::from(duration.as_secs()))
}

/// "38s", "1m 20s", "2h 5m": units with nothing in them are left out.
fn hms(seconds: u128) -> String {
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let parts = [
        (seconds / 3_600, "h"),
        (seconds % 3_600 / 60, "m"),
        (seconds % 60, "s"),
    ];
    parts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| format!("{count}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;

    use super::*;

    #[test]
    fn turn_lengths_read_like_t3_code() {
        let ms = Duration::from_millis;
        assert_eq!(took(ms(0)), "1ms");
        assert_eq!(took(ms(4_250)), "4.3s");
        assert_eq!(took(ms(59_400)), "59s");
        assert_eq!(took(ms(59_600)), "1m");
        assert_eq!(took(ms(80_000)), "1m 20s");
        assert_eq!(took(ms(7_500_000)), "2h 5m");
    }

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
    fn a_running_turn_ticks_in_whole_seconds() {
        let ms = Duration::from_millis;
        assert_eq!(running(ms(400)), "0s");
        assert_eq!(running(ms(4_900)), "4s");
        assert_eq!(running(ms(80_999)), "1m 20s");
    }

    #[test]
    fn ages_and_durations_are_compact() {
        assert_eq!(relative_age(5), "now");
        assert_eq!(relative_age(5 * 60), "5m");
        assert_eq!(relative_age(3 * 3600), "3h");
        assert_eq!(relative_age(15 * 86_400), "2w");
        assert_eq!(elapsed(12), None);
        assert_eq!(elapsed(4 * 60 + 3).as_deref(), Some("4m"));
        assert_eq!(elapsed(3900).as_deref(), Some("1h 5m"));
    }
}
