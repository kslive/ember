//! Port of `Core/Integrations/CalendarTitles.swift`: meeting titles from Apple Calendar.
//! The calendar is read only at recording start, only with the toggle on and access granted.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEvent, EKEventStore};
use objc2_foundation::{NSDate, NSError, NSString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    NotDetermined,
    Granted,
    Denied,
}

/// Candidate event for the pure picker (`CalendarTitles.Candidate`).
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub title: String,
    pub start: SystemTime,
    pub end: SystemTime,
    pub is_all_day: bool,
}

impl Candidate {
    pub fn new(title: impl Into<String>, start: SystemTime, end: SystemTime, is_all_day: bool) -> Self {
        Candidate { title: title.into(), start, end, is_all_day }
    }
}

/// Events starting up to this far in the future still count (`startTolerance`, 180 s).
pub const START_TOLERANCE: Duration = Duration::from_secs(180);

/// `EKEventStore.authorizationStatus(for: .event)`: `.fullAccess` → granted, `.notDetermined`,
/// everything else (incl. write-only, restricted, legacy authorized) → denied.
pub fn access_status() -> Access {
    // SAFETY: class method without side effects.
    match unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) } {
        EKAuthorizationStatus::FullAccess => Access::Granted,
        EKAuthorizationStatus::NotDetermined => Access::NotDetermined,
        _ => Access::Denied,
    }
}

/// `EKEventStore().requestFullAccessToEvents()`; `done(granted)` runs on an arbitrary thread
/// (errors → false). Shows the system prompt when not determined.
pub fn request_access(done: impl Fn(bool) + Send + Sync + 'static) {
    // SAFETY: plain allocation; the store is kept alive by the block until it completes.
    let store = unsafe { EKEventStore::new() };
    let keep = store.clone();
    let block = RcBlock::new(move |granted: Bool, err: *mut NSError| {
        let _ = &keep;
        done(granted.as_bool() && err.is_null())
    });
    // SAFETY: valid block; EventKit copies it.
    unsafe { store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&block)) };
}

fn ns_date(t: SystemTime) -> Retained<NSDate> {
    let s = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    NSDate::dateWithTimeIntervalSince1970(s)
}

fn system_time(d: &NSDate) -> SystemTime {
    let s = d.timeIntervalSince1970();
    if s >= 0.0 { UNIX_EPOCH + Duration::from_secs_f64(s) } else { UNIX_EPOCH - Duration::from_secs_f64(-s) }
}

/// Title of the calendar event active at `at` (or starting within the tolerance); `None` = no
/// access or no matching event. Window: `[at − 60 s, at + 180 s]`, all calendars.
pub fn event_title(at: SystemTime) -> Option<String> {
    if access_status() != Access::Granted {
        return None;
    }
    // SAFETY: EventKit calls on a fresh store; returned objects are retained.
    let candidates: Vec<Candidate> = unsafe {
        let store = EKEventStore::new();
        let pred = store.predicateForEventsWithStartDate_endDate_calendars(
            &ns_date(at - Duration::from_secs(60)),
            &ns_date(at + START_TOLERANCE),
            None,
        );
        let events = store.eventsMatchingPredicate(&pred);
        events
            .iter()
            .map(|e: Retained<EKEvent>| {
                // `title` is null_resettable in ObjC; read it as optional (`$0.title ?? ""`).
                let title: Option<Retained<NSString>> = msg_send![&*e, title];
                Candidate {
                    title: title.map(|t| t.to_string()).unwrap_or_default(),
                    start: system_time(&e.startDate()),
                    end: system_time(&e.endDate()),
                    is_all_day: e.isAllDay(),
                }
            })
            .collect()
    };
    pick(&candidates, at)
}

/// Swift `trimmingCharacters(in: .whitespacesAndNewlines)`.
fn trim_ws_nl(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace())
}

/// Pure picker (`CalendarTitles.pick`): skip all-day and untitled events; the event must cover
/// `at` or start within the tolerance; of several matches the one that starts LATEST wins
/// (Swift `max { $0.start < $1.start }` → the last of equal maxima).
pub fn pick(candidates: &[Candidate], at: SystemTime) -> Option<String> {
    let mut best: Option<(SystemTime, String)> = None;
    for c in candidates.iter().filter(|c| !c.is_all_day) {
        let title = trim_ws_nl(&c.title);
        if title.is_empty() {
            continue;
        }
        let ongoing = c.start <= at && at <= c.end;
        let upcoming = c.start > at && c.start.duration_since(at).map(|d| d <= START_TOLERANCE).unwrap_or(false);
        if !(ongoing || upcoming) {
            continue;
        }
        if best.as_ref().is_none_or(|(s, _)| !(c.start < *s)) {
            best = Some((c.start, title.to_owned()));
        }
    }
    best.map(|(_, t)| t)
}

#[cfg(test)]
mod tests {
    //! CalendarTitlesTests.swift.
    use super::*;

    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_700_000_000)
    }

    fn off(s: f64) -> SystemTime {
        if s >= 0.0 { now() + Duration::from_secs_f64(s) } else { now() - Duration::from_secs_f64(-s) }
    }

    fn cand(title: &str, start: f64, end: f64, all_day: bool) -> Candidate {
        Candidate::new(title, off(start), off(end), all_day)
    }

    #[test]
    fn test_ongoing_event_wins() {
        assert_eq!(pick(&[cand("Daily sync", -600.0, 1200.0, false)], now()).as_deref(), Some("Daily sync"));
    }

    #[test]
    fn test_upcoming_within_tolerance_counts() {
        assert_eq!(pick(&[cand("Планёрка", 120.0, 3600.0, false)], now()).as_deref(), Some("Планёрка"));
    }

    #[test]
    fn test_upcoming_beyond_tolerance_ignored() {
        assert_eq!(pick(&[cand("Later", 600.0, 3600.0, false)], now()), None);
    }

    #[test]
    fn test_finished_event_ignored() {
        assert_eq!(pick(&[cand("Done", -3600.0, -300.0, false)], now()), None);
    }

    #[test]
    fn test_all_day_and_untitled_skipped() {
        let list = [cand("Birthday", -10000.0, 10000.0, true), cand("   ", -600.0, 600.0, false)];
        assert_eq!(pick(&list, now()), None);
    }

    #[test]
    fn test_latest_start_wins_among_overlapping() {
        let list = [cand("Long planning", -3000.0, 3000.0, false), cand("1:1 с Димой", 60.0, 1800.0, false)];
        assert_eq!(pick(&list, now()).as_deref(), Some("1:1 с Димой"));
    }

    #[test]
    fn test_title_trimmed() {
        assert_eq!(pick(&[cand("  Sync  ", -60.0, 600.0, false)], now()).as_deref(), Some("Sync"));
    }

    #[test]
    fn test_empty_list_nil() {
        assert_eq!(pick(&[], now()), None);
    }
}
