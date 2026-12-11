//! Shell screens (owner: Shell, T17). Contract: ../mod.rs. References: rust/tools/swiftui-ref-shell
//! (original Sidebar.swift / HomeIdleView.swift / RecordingView.swift with the same fixtures).

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ember_app::model::AppRoute;
use ember_app::ui::home::home_idle_view;
use ember_app::ui::recording::{RecordingProps, recording_view};
use ember_app::ui::shell::sidebar_divider;
use ember_app::ui::sidebar::{SidebarProps, sidebar};
use ember_core::{
    AccentPreset, AppLanguage, LocaleManager, LocalizedStrings, Meeting, MemoryPrefs, RecordingStatus, ThemeManager,
    ToastInfo, ToastTone, TranscriptSegment, TranscriptSource,
};
use ember_design::prelude::*;
use objc2_foundation::{NSCalendar, NSCalendarOptions, NSCalendarUnit, NSDate, NSDateComponents};
use ember_ui::prelude::*;

use crate::catalog::{Case, Tolerance};

fn setup(lang: AppLanguage) -> State<LocaleManager> {
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    State::new(LocaleManager::new(Some(lang)))
}

fn unix(t: SystemTime) -> f64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn from_unix(s: f64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs_f64(s)
}

/// `Calendar.current.date(bySettingHour:h, minute:m, of: today + dayOffset)` (Swift `Fixture.at`).
fn at(day_offset: i64, h: i64, m: i64) -> SystemTime {
    let cal = NSCalendar::currentCalendar();
    let now = NSDate::dateWithTimeIntervalSince1970(unix(SystemTime::now()));
    let today = cal.startOfDayForDate(&now);
    let comps = NSDateComponents::new();
    comps.setDay(day_offset as isize);
    comps.setHour(h as isize);
    comps.setMinute(m as isize);
    let d = cal.dateByAddingComponents_toDate_options(&comps, &today, NSCalendarOptions::empty()).expect("date");
    from_unix(d.timeIntervalSince1970())
}

/// Dec 1, 14:00 of last year (Swift `Fixture.lastYear`).
fn last_year() -> SystemTime {
    let cal = NSCalendar::currentCalendar();
    let now = NSDate::dateWithTimeIntervalSince1970(unix(SystemTime::now()));
    let year = cal.component_fromDate(NSCalendarUnit::Year, &now);
    let comps = NSDateComponents::new();
    comps.setYear(year - 1);
    comps.setMonth(12);
    comps.setDay(1);
    comps.setHour(14);
    comps.setMinute(0);
    let d = cal.dateFromComponents(&comps).expect("date");
    from_unix(d.timeIntervalSince1970())
}

fn meeting(id: &str, title: &str, created: SystemTime, dur: Option<f64>) -> Meeting {
    let mut m = Meeting::new(title);
    m.id = id.into();
    m.created_at = created;
    m.updated_at = created;
    m.duration_seconds = dur;
    m
}

fn meetings() -> Vec<Meeting> {
    vec![
        meeting("m1", "Планёрка · Sprint review", at(0, 10, 30), Some(2730.0)),
        meeting("m2", "Design sync", at(0, 9, 5), Some(42.0)),
        meeting("m3", "Интервью с кандидатом на позицию iOS-разработчика", at(-1, 16, 20), Some(5400.0)),
        meeting("m4", "Customer call — Acme", at(-3, 11, 0), None),
        meeting("m5", "Retro Q3", last_year(), Some(1800.0)),
    ]
}

fn segments(lang: AppLanguage) -> Vec<TranscriptSegment> {
    let t: [&str; 3] = if lang == AppLanguage::Ru {
        [
            "Всем привет, начинаем планёрку. Сегодня у нас три пункта на повестке.",
            "Да, у меня обновления по релизу и по нагрузочным тестам.",
            "Отлично, давай начнём с релиза.",
        ]
    } else {
        [
            "Hi everyone, let's start the stand-up. We have three items on the agenda today.",
            "Yes, I have updates on the release and on the load tests.",
            "Great, let's start with the release.",
        ]
    };
    let seg = |id: &str, text: &str, start: f64, end: f64, source| TranscriptSegment {
        id: id.into(),
        meeting_id: "live".into(),
        text: text.into(),
        start_seconds: start,
        end_seconds: end,
        source,
    };
    vec![
        seg("s1", t[0], 4.0, 10.0, TranscriptSource::Mic),
        seg("s2", t[1], 12.0, 18.0, TranscriptSource::System),
        seg("s3", t[2], 27.0, 30.0, TranscriptSource::Mic),
    ]
}

const LEVELS: [f64; 15] = [0.05, 0.1, 0.2, 0.35, 0.5, 0.42, 0.3, 0.6, 0.75, 0.9, 0.7, 0.55, 0.4, 0.25, 0.15];

fn noop() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

fn home(lang: AppLanguage, is_empty: bool, banner: bool) -> View {
    let locale = setup(lang);
    let text = banner.then(|| LocalizedStrings::lookup(lang, "update.available").replace("{v}", "1.8.0"));
    home_idle_view(&locale, is_empty, text, Some(noop()), noop())
}

fn recording_body(locale: &State<LocaleManager>, lang: AppLanguage, status: RecordingStatus, with_segments: bool) -> View {
    let props = RecordingProps {
        elapsed: 754.0,
        paused: status == RecordingStatus::Paused,
        levels: LEVELS.to_vec(),
        segments: if with_segments { segments(lang) } else { Vec::new() },
        preview_reveal_all: true,
    };
    recording_view(locale, &props, noop(), noop())
}

fn recording(lang: AppLanguage, status: RecordingStatus, with_segments: bool) -> View {
    let locale = setup(lang);
    recording_body(&locale, lang, status, with_segments)
}

fn sidebar_body(locale: &State<LocaleManager>, route: AppRoute, selected: Option<&str>, list: Vec<Meeting>, rec: bool, query: &str) -> View {
    let props = SidebarProps {
        route: Binding::constant(route),
        selected_meeting_id: Binding::constant(selected.map(str::to_string)),
        meetings: list,
        width: 266.0,
        is_recording: rec,
        recording_elapsed: 754.0,
        on_tap_recording: noop(),
        on_rename: Rc::new(|_| {}),
        on_delete: Rc::new(|_| {}),
        initial_query: query.into(),
    };
    sidebar(locale, &props)
}

fn side(lang: AppLanguage, route: AppRoute, selected: Option<&str>, list: Vec<Meeting>, rec: bool, query: &str) -> View {
    let locale = setup(lang);
    sidebar_body(&locale, route, selected, list, rec, query)
}

/// AppShell.swift:23-37 layout + toast slot (mirrors the Swift reference composite).
fn full(lang: AppLanguage, recording_on: bool) -> View {
    let locale = setup(lang);
    let content = if recording_on {
        recording_body(&locale, lang, RecordingStatus::Recording, true)
    } else {
        home_idle_view(&locale, false, None, Some(noop()), noop())
    };
    let toast = recording_on.then(|| {
        ember_toast(&ToastInfo::new(LocalizedStrings::lookup(lang, "toast.recStarted"), ToastTone::Info))
            .padding_edges(Edges::BOTTOM, 28.0)
    });
    HStack::new(views![
        sidebar_body(&locale, AppRoute::Home, None, meetings(), recording_on, ""),
        sidebar_divider(&State::new(266.0), &State::new(None)),
        content.frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY)),
    ])
    .spacing(0.0)
    .background(EmberColor::BG)
    .overlay_aligned(Group::new(views![toast]), Alignment::BOTTOM)
}

macro_rules! case4 {
    ($v:ident, $base:literal, $w:expr, $h:expr, |$l:ident| $body:expr) => {{
        fn b_en_dark() -> View { let $l = AppLanguage::En; $body }
        fn b_ru_light() -> View { let $l = AppLanguage::Ru; $body }
        fn b_ru_dark() -> View { let $l = AppLanguage::Ru; $body }
        fn b_en_light() -> View { let $l = AppLanguage::En; $body }
        $v.push(Case::new(concat!($base, "_en_dark"), $w, $h, b_en_dark).tolerance(tol()));
        $v.push(Case::new(concat!($base, "_ru_light"), $w, $h, b_ru_light).light().tolerance(tol()));
        $v.push(Case::new(concat!($base, "_ru_dark"), $w, $h, b_ru_dark).tolerance(tol()));
        $v.push(Case::new(concat!($base, "_en_light"), $w, $h, b_en_light).light().tolerance(tol()));
    }};
}

/// Screens include breathing halos / blinking carets captured at an arbitrary phase on the SwiftUI
/// side, so the per-case budget is wider than the component default.
fn tol() -> Tolerance {
    Tolerance { threshold: 0.1, max_diff_percent: 1.5, include_aa: false }
}

pub fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    case4!(v, "shell_home_idle", 760.0, 640.0, |l| home(l, false, false));
    case4!(v, "shell_home_empty", 760.0, 640.0, |l| home(l, true, false));
    case4!(v, "shell_home_update", 760.0, 640.0, |l| home(l, false, true));
    case4!(v, "shell_recording", 760.0, 640.0, |l| recording(l, RecordingStatus::Recording, true));
    case4!(v, "shell_recording_paused", 760.0, 640.0, |l| recording(l, RecordingStatus::Paused, true));
    case4!(v, "shell_recording_empty", 760.0, 640.0, |l| recording(l, RecordingStatus::Starting, false));
    case4!(v, "shell_sidebar_groups", 266.0, 640.0, |l| side(l, AppRoute::Home, None, meetings(), false, ""));
    case4!(v, "shell_sidebar_selected", 266.0, 640.0, |l| side(l, AppRoute::Meetings, Some("m3"), meetings(), true, ""));
    case4!(v, "shell_sidebar_settings", 266.0, 640.0, |l| side(l, AppRoute::Settings, None, meetings(), false, ""));
    case4!(v, "shell_sidebar_empty", 266.0, 640.0, |l| side(l, AppRoute::Home, None, Vec::new(), false, ""));
    case4!(v, "shell_sidebar_noresults", 266.0, 640.0, |l| side(l, AppRoute::Home, None, meetings(), false, "zzz"));
    case4!(v, "shell_sidebar_search_time", 266.0, 640.0, |l| side(l, AppRoute::Home, None, meetings(), false, "10:30"));
    case4!(v, "shell_full_home", 1027.0, 640.0, |l| full(l, false));
    case4!(v, "shell_full_recording_toast", 1027.0, 640.0, |l| full(l, true));
    v
}
