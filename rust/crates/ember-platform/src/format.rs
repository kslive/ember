//! Port of `Core/Utilities/Format.swift`: timecodes, durations, clock/date strings through
//! `NSDateFormatter` (byte-identical to Swift `DateFormatter` output) and sidebar date groups.
//!
//! `ember-platform` can't see `ember_core::AppLanguage`, so callers pass the language as its raw
//! value (`"en" | "ru"`, for [`duration`]) or as `AppLanguage.bcp47`
//! (`"en-US" | "ru-RU"`, for the date functions).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_foundation::{NSCalendar, NSDate, NSDateFormatter, NSLocale, NSString};

/// `FormatterCache` (Format.swift:7-21), keyed by `bcp47|format` (`""` locale = current).
struct FormatterCache(Mutex<HashMap<String, Retained<NSDateFormatter>>>);

// SAFETY: `DateFormatter.string(from:)` is thread-safe (macOS 10.9+); the map is lock-guarded and
// formatters are never mutated after insertion.
unsafe impl Send for FormatterCache {}
unsafe impl Sync for FormatterCache {}

static CACHE: LazyLock<FormatterCache> = LazyLock::new(|| FormatterCache(Mutex::new(HashMap::new())));

fn ns_date(t: SystemTime) -> Retained<NSDate> {
    let secs = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    NSDate::dateWithTimeIntervalSince1970(secs)
}

fn system_time(d: &NSDate) -> SystemTime {
    let s = d.timeIntervalSince1970();
    if s >= 0.0 { UNIX_EPOCH + Duration::from_secs_f64(s) } else { UNIX_EPOCH - Duration::from_secs_f64(-s) }
}

fn format_with(t: SystemTime, pattern: &str, locale: Option<&str>) -> String {
    let key = format!("{}|{pattern}", locale.unwrap_or(""));
    let mut map = CACHE.0.lock().unwrap_or_else(|e| e.into_inner());
    let f = map.entry(key).or_insert_with(|| {
        let f = NSDateFormatter::new();
        if let Some(id) = locale {
            f.setLocale(Some(&NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &NSString::from_str(id))));
        }
        f.setDateFormat(Some(&NSString::from_str(pattern)));
        f
    });
    f.stringFromDate(&ns_date(t)).to_string()
}

/// `Format.date(_:format:language:)` — `DateFormatter` with `Locale(identifier: bcp47)`.
pub fn date(t: SystemTime, pattern: &str, bcp47: &str) -> String {
    format_with(t, pattern, Some(bcp47))
}

/// A `DateFormatter()` with only `dateFormat` set (locale = `Locale.current`), as used by
/// `SummaryExport`.
pub fn date_current_locale(t: SystemTime, pattern: &str) -> String {
    format_with(t, pattern, None)
}

/// Swift `Int(x.rounded())` (schoolbook rounding, half away from zero).
fn rounded_int(x: f64) -> i64 {
    x.round() as i64
}

/// `mm:ss` timecode for transcript lines (`Format.timecode`). Minutes do not wrap at an hour.
pub fn timecode(seconds: f64) -> String {
    let s = rounded_int(seconds).max(0);
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// Human duration `32 min` / `1 h 05 min` / `30 sec` (`Format.duration`); `lang` = AppLanguage raw
/// value, anything but `ru` is English.
pub fn duration(seconds: f64, lang: &str) -> String {
    let total = rounded_int(seconds).max(0);
    let h = total / 3600;
    let m = (total % 3600) / 60;
    if h == 0 && m == 0 && total > 0 {
        let sec = match lang {
            "ru" => "сек",
            _ => "sec",
        };
        return format!("{total} {sec}");
    }
    let min = match lang {
        "ru" => "мин",
        _ => "min",
    };
    if h > 0 {
        let hl = match lang {
            "ru" => "ч",
            _ => "h",
        };
        return format!("{h} {hl} {m:02} {min}");
    }
    format!("{m} {min}")
}

/// Clock time `HH:mm` in the meeting locale (`Format.clock`).
pub fn clock(t: SystemTime, bcp47: &str) -> String {
    date(t, "HH:mm", bcp47)
}

/// Sidebar date grouping (`DateGroup`, Format.swift:62-73), using `Calendar.current`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DateGroup {
    Today,
    Yesterday,
    /// Start of that day (`calendar.startOfDay(for:)`).
    Day(SystemTime),
}

impl DateGroup {
    pub fn of(t: SystemTime) -> DateGroup {
        let cal = NSCalendar::currentCalendar();
        let d = ns_date(t);
        if cal.isDateInToday(&d) {
            DateGroup::Today
        } else if cal.isDateInYesterday(&d) {
            DateGroup::Yesterday
        } else {
            DateGroup::Day(system_time(&cal.startOfDayForDate(&d)))
        }
    }
}

/// The next local midnight after `t` (`Calendar.current`; DST days are 23–25 h long).
pub fn start_of_next_day(t: SystemTime) -> SystemTime {
    let cal = NSCalendar::currentCalendar();
    let today = system_time(&cal.startOfDayForDate(&ns_date(t)));
    system_time(&cal.startOfDayForDate(&ns_date(today + Duration::from_secs(26 * 3600))))
}

#[cfg(test)]
mod tests {
    //! FormatTests.swift.
    use super::*;

    #[test]
    fn test_timecode() {
        assert_eq!(timecode(0.0), "00:00");
        assert_eq!(timecode(65.0), "01:05");
        assert_eq!(timecode(-5.0), "00:00");
        assert_eq!(timecode(3599.0), "59:59");
    }

    #[test]
    fn test_duration_minutes() {
        assert_eq!(duration(32.0 * 60.0, "ru"), "32 мин");
        assert_eq!(duration(32.0 * 60.0, "en"), "32 min");
    }

    #[test]
    fn test_duration_hours() {
        assert_eq!(duration(3900.0, "en"), "1 h 05 min");
        assert_eq!(duration(3900.0, "ru"), "1 ч 05 мин");
    }

    #[test]
    fn test_clock() {
        // 2026-01-02 09:07 in the current time zone (Calendar.current.date(from:)).
        let cal = NSCalendar::currentCalendar();
        let c = objc2_foundation::NSDateComponents::new();
        c.setYear(2026);
        c.setMonth(1);
        c.setDay(2);
        c.setHour(9);
        c.setMinute(7);
        let d = cal.dateFromComponents(&c).unwrap();
        assert_eq!(clock(system_time(&d), "ru-RU"), "09:07");
    }

    fn days_ago(n: isize) -> SystemTime {
        let cal = NSCalendar::currentCalendar();
        let d = cal
            .dateByAddingUnit_value_toDate_options(
                objc2_foundation::NSCalendarUnit::Day,
                -n,
                &NSDate::now(),
                objc2_foundation::NSCalendarOptions::empty(),
            )
            .unwrap();
        system_time(&d)
    }

    #[test]
    fn test_date_group_today() {
        assert_eq!(DateGroup::of(SystemTime::now()), DateGroup::Today);
    }

    #[test]
    fn test_date_group_yesterday() {
        assert_eq!(DateGroup::of(days_ago(1)), DateGroup::Yesterday);
    }

    #[test]
    fn test_date_group_older_is_day() {
        assert!(matches!(DateGroup::of(days_ago(10)), DateGroup::Day(_)));
    }

    #[test]
    fn test_duration_sub_minute_seconds() {
        assert_eq!(duration(30.0, "en"), "30 sec");
        assert_eq!(duration(30.0, "ru"), "30 сек");
        assert_eq!(duration(30.0, "zh"), "30 sec", "a retired language code falls back to English");
    }

    #[test]
    fn test_timecode_rounds_and_no_hour_wrap() {
        assert_eq!(timecode(65.7), "01:06");
        assert_eq!(timecode(3661.0), "61:01");
    }

    #[test]
    fn date_uses_locale() {
        let t = UNIX_EPOCH + Duration::from_secs(1_767_225_600 + 12 * 3600); // 2026-01-01 12:00 UTC
        assert_eq!(date(t, "yyyy", "ru-RU"), "2026");
        assert!(!date(t, "LLLL", "ru-RU").is_ascii(), "Russian month name");
    }
}
