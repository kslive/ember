//! Test helpers mirroring the Swift tests' `Calendar.current.date(from: DateComponents)`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use objc2_foundation::{NSCalendar, NSDateComponents};

/// Local (current calendar/time zone) date from components, like the Swift test helpers.
pub(crate) fn local_date(year: isize, month: isize, day: isize, hour: isize, minute: isize) -> SystemTime {
    let c = NSDateComponents::new();
    c.setYear(year);
    c.setMonth(month);
    c.setDay(day);
    c.setHour(hour);
    c.setMinute(minute);
    let date = NSCalendar::currentCalendar().dateFromComponents(&c).expect("valid components");
    let secs = date.timeIntervalSince1970();
    UNIX_EPOCH + Duration::from_secs_f64(secs)
}
