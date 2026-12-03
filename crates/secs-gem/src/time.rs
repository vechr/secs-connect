//! TIME strings for S2F31, without a date library.

use std::time::{SystemTime, UNIX_EPOCH};

/// The two TIME formats of SEMI E5 (chosen on the equipment by its TimeFormat constant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeFormat {
    /// `YYMMDDhhmmss` (12 characters, TimeFormat 0).
    Short,
    /// `YYYYMMDDhhmmsscc`, centiseconds (16 characters, TimeFormat 1).
    Long,
}

/// The current UTC time as a TIME string.
///
/// Equipment clocks usually run on plant local time; supply your own
/// [`GemConfig::clock`](crate::GemConfig) when the equipment expects that.
pub fn utc_now(format: TimeFormat) -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_unix(since.as_secs(), since.subsec_millis() / 10, format)
}

/// A TIME string for a Unix time (seconds) and centiseconds, UTC.
///
/// ```
/// use secs_gem::{format_unix, TimeFormat};
/// assert_eq!(format_unix(0, 0, TimeFormat::Long), "1970010100000000");
/// assert_eq!(format_unix(1_796_225_445, 7, TimeFormat::Short), "261202153045");
/// ```
pub fn format_unix(seconds: u64, centiseconds: u32, format: TimeFormat) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rest / 3600, rest % 3600 / 60, rest % 60);
    match format {
        TimeFormat::Short => format!("{:02}{m:02}{d:02}{hh:02}{mm:02}{ss:02}", y % 100),
        TimeFormat::Long => format!(
            "{y:04}{m:02}{d:02}{hh:02}{mm:02}{ss:02}{:02}",
            centiseconds.min(99)
        ),
    }
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (H. Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        assert_eq!(format_unix(0, 0, TimeFormat::Long), "1970010100000000");
        // 2000-02-29 (leap day, century rule) 12:34:56.78
        assert_eq!(
            format_unix(951_827_696, 78, TimeFormat::Long),
            "2000022912345678"
        );
        // 2026-12-02 15:30:45
        assert_eq!(
            format_unix(1_796_225_445, 0, TimeFormat::Short),
            "261202153045"
        );
        // 2100-03-01 (not a leap year) 00:00:00
        assert_eq!(
            format_unix(4_107_542_400, 0, TimeFormat::Long),
            "2100030100000000"
        );
        // Centiseconds are capped at two digits.
        assert_eq!(format_unix(0, 150, TimeFormat::Long), "1970010100000099");
    }

    #[test]
    fn every_day_for_a_thousand_years_is_valid_and_increasing() {
        let mut previous = String::new();
        for day in 0..366_000u64 {
            let s = format_unix(day * 86_400, 0, TimeFormat::Long);
            let (m, d): (u32, u32) = (s[4..6].parse().unwrap(), s[6..8].parse().unwrap());
            assert!((1..=12).contains(&m) && (1..=31).contains(&d), "{s}");
            assert!(s > previous, "{s} after {previous}");
            previous = s;
        }
    }

    #[test]
    fn now_has_the_right_shape() {
        assert_eq!(utc_now(TimeFormat::Long).len(), 16);
        assert_eq!(utc_now(TimeFormat::Short).len(), 12);
    }
}
