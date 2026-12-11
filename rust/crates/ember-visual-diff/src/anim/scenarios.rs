//! Animation scenarios: the Rust side of rust/tools/swiftui-ref-anim/Sources/Scenarios.swift. Names,
//! sizes, ROIs, step times and fixtures are the contract; `expect` lists the animations the Swift code
//! implies for the trigger (the structural check accepts nothing else).

use std::rc::Rc;
use std::sync::Arc;

use ember_app::model::AppRoute;
use ember_app::ui::home::home_idle_view;
use ember_app::ui::onboarding::{onboarding_view_at, OnboardingStep};
use ember_app::ui::overlay::{fixtures, live_context_overlay_view, OverlayUi};
use ember_app::ui::recording::{recording_view, RecordingProps};
use ember_app::ui::settings::preview::{preview_deps, PreviewBackend};
use ember_app::ui::settings::{settings_view_with, SettingsPreview, SettingsTab};
use ember_app::ui::shell::sidebar_divider;
use ember_app::ui::sidebar::{sidebar, SidebarProps};
use ember_app::ui::whats_new::whats_new_overlay;
use ember_core::{
    AccentPreset, AppLanguage, LocaleManager, Meeting, MemoryPrefs, ThemeManager, ToastInfo, ToastTone, TranscriptSegment, TranscriptSource,
};
use ember_design::model_card::{EmberModelCard, ModelCardState};
use ember_design::prelude::*;
use ember_ui::prelude::*;

pub enum Step {
    Click(Point),
    Down(Point),
    Up(Point),
    Hover(Point),
    Exit,
    Run(&'static str, Rc<dyn Fn()>),
}

impl Step {
    pub fn label(&self) -> String {
        match self {
            Step::Click(p) => format!("click {},{}", p.x as i64, p.y as i64),
            Step::Down(p) => format!("down {},{}", p.x as i64, p.y as i64),
            Step::Up(p) => format!("up {},{}", p.x as i64, p.y as i64),
            Step::Hover(p) => format!("hover {},{}", p.x as i64, p.y as i64),
            Step::Exit => "exit".into(),
            Step::Run(w, _) => (*w).into(),
        }
    }
}

pub struct Scenario {
    pub name: &'static str,
    pub width: f64,
    pub height: f64,
    /// Captured region (points, top-left origin).
    pub roi: Rect,
    pub duration: f64,
    pub steps: Vec<(f64, Step)>,
    pub build: Rc<dyn Fn() -> View>,
    /// Animations the SwiftUI code applies to this trigger (structural check).
    pub expect: Vec<Animation>,
    /// A point (view coordinates) inside the moving element at the end but not at the start: its extents
    /// along that row are tracked per frame.
    pub track: Option<Point>,
    /// The end state equals the start (hover in/out, press/release, pulses): compare the change signal.
    pub round_trip: bool,
    /// Repeat-forever animation of this period (s): captured at an arbitrary phase on each side, so
    /// the comparison searches a phase shift up to ± period / 2.
    pub period: Option<f64>,
    pub note: &'static str,
    /// The screen changes on purpose in 2.0 (why): a mismatch is a deliberate change, not a failure.
    pub redesign: Option<&'static str>,
}

impl Scenario {
    /// Same rule as the Swift capturer: Retina for small regions.
    pub fn scale(&self) -> f64 {
        if self.roi.width() * self.roi.height() > 150_000.0 {
            1.0
        } else {
            2.0
        }
    }
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

#[allow(clippy::too_many_arguments)]
fn sc(
    name: &'static str,
    w: f64,
    h: f64,
    roi: Option<Rect>,
    duration: f64,
    steps: Vec<(f64, Step)>,
    expect: Vec<Animation>,
    build: impl Fn() -> View + 'static,
) -> Scenario {
    Scenario {
        name,
        width: w,
        height: h,
        roi: roi.unwrap_or(Rect::new(0.0, 0.0, w, h)),
        duration,
        steps,
        build: Rc::new(build),
        expect,
        track: None,
        round_trip: false,
        period: None,
        note: "",
        redesign: None,
    }
}

fn run(what: &'static str, f: impl Fn() + 'static) -> Step {
    Step::Run(what, Rc::new(f))
}

fn noop() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

fn set_language_pref(lang: AppLanguage) {
    assert!(std::env::var_os("EMBER_DEFAULTS_SUITE").is_some(), "anim scenarios write ember.language: set EMBER_DEFAULTS_SUITE");
    ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
}

/// Global appearance every scenario starts from (a previous scenario may have picked another accent).
pub fn reset_globals() {
    set_language_pref(AppLanguage::Ru);
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
}

fn locale() -> State<LocaleManager> {
    set_language_pref(AppLanguage::Ru);
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    State::new(LocaleManager::new(Some(AppLanguage::Ru)))
}

fn seg(id: &str, text: &str, start: f64, source: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment { id: id.into(), meeting_id: "live".into(), text: text.into(), start_seconds: start, end_seconds: start + 5.0, source }
}

fn meeting(id: &str, title: &str, day: i64, h: i64, m: i64, dur: Option<f64>) -> Meeting {
    use std::time::{Duration, SystemTime};
    use objc2_foundation::{NSCalendar, NSCalendarOptions, NSDate, NSDateComponents};
    let cal = NSCalendar::currentCalendar();
    let now_s = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let today = cal.startOfDayForDate(&NSDate::dateWithTimeIntervalSince1970(now_s));
    let comps = NSDateComponents::new();
    comps.setDay(day as isize);
    comps.setHour(h as isize);
    comps.setMinute(m as isize);
    let d = cal.dateByAddingComponents_toDate_options(&comps, &today, NSCalendarOptions::empty()).expect("date");
    let created = SystemTime::UNIX_EPOCH + Duration::from_secs_f64(d.timeIntervalSince1970());
    let mut mt = Meeting::new(title);
    mt.id = id.into();
    mt.created_at = created;
    mt.updated_at = created;
    mt.duration_seconds = dur;
    mt
}

/// `Fixture.meetings` of swiftui-ref-shell (the last-year row is only below the captured regions).
fn meetings() -> Vec<Meeting> {
    vec![
        meeting("m1", "Планёрка · Sprint review", 0, 10, 30, Some(2730.0)),
        meeting("m2", "Design sync", 0, 9, 5, Some(42.0)),
        meeting("m3", "Интервью с кандидатом на позицию iOS-разработчика", -1, 16, 20, Some(5400.0)),
        meeting("m4", "Customer call — Acme", -3, 11, 0, None),
        meeting("m5", "Retro Q3", -400, 14, 0, Some(1800.0)),
    ]
}

fn sidebar_view(locale: &State<LocaleManager>, route: Binding<AppRoute>, selected: Binding<Option<String>>) -> View {
    sidebar(
        locale,
        &SidebarProps {
            route,
            selected_meeting_id: selected,
            meetings: meetings(),
            width: 266.0,
            is_recording: false,
            recording_elapsed: 0.0,
            on_tap_recording: noop(),
            on_rename: Rc::new(|_| {}),
            on_delete: Rc::new(|_| {}),
            initial_query: String::new(),
        },
    )
}

const LIVE_A: &str = "Всем привет, начинаем планёрку. Сегодня у нас три пункта на повестке.";
const LIVE_B: &str = "Да, у меня обновления по релизу и по нагрузочным тестам.";
const LIVE_C0: &str = "Отлично, давай";
const LIVE_C1: &str = "Отлично, давай начнём с релиза, а потом обсудим нагрузочные тесты.";
const LIVE_D: &str = "Хорошо, тогда я расскажу про метрики.";
const LEVELS0: [f64; 15] = [0.05, 0.1, 0.2, 0.35, 0.5, 0.42, 0.3, 0.6, 0.75, 0.9, 0.7, 0.55, 0.4, 0.25, 0.15];
const NOTES_SHORT: &str = "## Что нового\n- **Живой контекст** — подсказки по ходу встречи\n- Шаблоны саммари можно импортировать из `.md`";

fn rec_segs() -> Vec<TranscriptSegment> {
    vec![seg("s1", LIVE_A, 4.0, TranscriptSource::Mic), seg("s2", LIVE_B, 12.0, TranscriptSource::System), seg("s3", LIVE_C0, 27.0, TranscriptSource::Mic)]
}

fn rec_props(segments: Vec<TranscriptSegment>, elapsed: f64) -> State<RecordingProps> {
    State::new(RecordingProps { elapsed, paused: false, levels: LEVELS0.to_vec(), segments, preview_reveal_all: false })
}

fn recording(props: &State<RecordingProps>) -> impl Fn() -> View + 'static {
    let l = locale();
    let props = props.clone();
    move || recording_view(&l, &props.get(), noop(), noop())
}

fn settings_build() -> impl Fn() -> View + 'static {
    set_language_pref(AppLanguage::Ru);
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let preview = SettingsPreview { tab: Some(SettingsTab::General), ..Default::default() };
    let view = std::cell::RefCell::new(None::<View>);
    // `settings_view_with` is a `stateful` view: build it once and re-render the same identity.
    move || {
        let mut v = view.borrow_mut();
        v.get_or_insert_with(|| settings_view_with(&deps, preview.clone())).clone()
    }
}

/// AppShell.swift:22-62 chain (mirrors `MiniShell` in the Swift scenarios).
#[derive(Clone)]
struct ShellModel {
    toast: State<Option<ToastInfo>>,
    deleting: State<Option<String>>,
    whats_new: State<bool>,
}

impl ShellModel {
    fn new() -> ShellModel {
        ShellModel { toast: State::new(None), deleting: State::new(None), whats_new: State::new(false) }
    }
}

fn mini_shell(m: &ShellModel) -> impl Fn() -> View + 'static {
    let l = locale();
    let m = m.clone();
    let width = State::new(266.0);
    let drag = State::new(None);
    move || {
        let lang = l.with(|x| x.language);
        let t = |k: &str| l.with(|x| x.t(k));
        let toast = m.toast.get();
        let toast_view = toast.as_ref().map(|t| {
            ember_toast(t).padding_edges(Edges::BOTTOM, 28.0).transition(Transition::move_edge(Edge::Bottom).combined(Transition::opacity()))
        });
        let whats_new = m.whats_new.get().then(|| {
            whats_new_overlay("1.7.1", NOTES_SHORT, || {}).transition(Transition::opacity().combined(Transition::scale(0.97)))
        });
        let dialog = match m.deleting.get() {
            Some(_) => ember_dialog(DialogTone::Danger, &t("dialog.delete.title"), &t("dialog.delete.msg"), &t("common.delete"), &t("common.cancel"), || {}, || {})
                .transition(Transition::opacity().combined(Transition::scale(0.97))),
            None => EmptyView::new().into_view(),
        };
        HStack::new(views![
            sidebar_view(&l, Binding::constant(AppRoute::Home), Binding::constant(None)),
            sidebar_divider(&width, &drag),
            home_idle_view(&l, false, None, Some(noop()), noop()).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY)),
        ])
        .spacing(0.0)
        .content_transition_opacity()
        .animation(Animation::ease_in_out(0.3), lang)
        .background(EmberColor::BG)
        .overlay(dialog.animation(Animation::ease_in_out(0.18), m.deleting.get()))
        .overlay(Group::new(views![whats_new]))
        .overlay_aligned(Group::new(views![toast_view]), Alignment::BOTTOM)
        .animation(Animation::spring(0.4, 0.85), toast.map(|t| t.id))
    }
}

fn overlay(collapsed: bool) -> impl Fn() -> View + 'static {
    let _ = locale();
    let ui = OverlayUi::new();
    without_animation(|| {
        ui.collapsed.set(collapsed);
        ui.bloom_anchor.set(UnitPoint::TOP_LEADING);
    });
    let feed = fixtures::states().into_iter().find(|(n, _, _)| *n == "waiting").expect("waiting fixture").2;
    let view = std::cell::RefCell::new(None::<View>);
    move || {
        let mut v = view.borrow_mut();
        v.get_or_insert_with(|| live_context_overlay_view(&ui, feed.clone(), noop())).clone()
    }
}

fn onboarding() -> impl Fn() -> View + 'static {
    set_language_pref(AppLanguage::Ru);
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let view = std::cell::RefCell::new(None::<View>);
    move || {
        let mut v = view.borrow_mut();
        v.get_or_insert_with(|| onboarding_view_at(&deps, noop(), OnboardingStep::Language)).clone()
    }
}

fn card(state: &State<ModelCardState>) -> impl Fn() -> View + 'static {
    let _ = locale();
    let s = state.clone();
    move || {
        EmberModelCard::new("Whisper Large v3 Turbo", "Лучшее качество", "1.6 ГБ · 99 языков", s.get(), AppLanguage::Ru, || {})
            .total_mb(1600)
            .into_view()
            .frame(FrameSpec::new().width(560.0))
            .padding(20.0)
    }
}

pub fn all() -> Vec<Scenario> {
    let spring = Animation::spring;
    let mut v = primitives();

    // Design-system controls.
    let on = State::new(false);
    let mut t = sc("ds_toggle_on", 60.0, 40.0, None, 0.8, vec![(0.0, Step::Click(p(30.0, 20.0)))], vec![spring(0.32, 0.7)], {
        let on = on.clone();
        let _ = locale();
        move || ember_toggle(on.binding()).padding(8.0)
    });
    t.track = Some(p(40.0, 20.0));
    v.push(t);
    let cs = State::new(ModelCardState::Downloading(0.3));
    let c2 = cs.clone();
    v.push(sc(
        "ds_model_card_progress",
        600.0,
        120.0,
        None,
        0.6,
        vec![(0.0, run("downloading 0.3 → 0.6", move || c2.set(ModelCardState::Downloading(0.6))))],
        vec![Animation::ease_in_out(0.28)],
        card(&cs),
    ));
    let cr = State::new(ModelCardState::Downloading(0.9));
    let c3 = cr.clone();
    v.push(sc(
        "ds_model_card_ready",
        600.0,
        120.0,
        None,
        0.6,
        vec![(0.0, run("downloading 0.9 → ready", move || c3.set(ModelCardState::Ready)))],
        vec![Animation::ease_in_out(0.28)],
        card(&cr),
    ));
    let dots = State::new(0usize);
    let d2 = dots.clone();
    let mut d = sc("ds_onboarding_dots", 120.0, 46.0, None, 0.8, vec![(0.0, run("active 0 → 1", move || d2.set(1)))], vec![spring(0.4, 0.85)], {
        let _ = locale();
        move || onboarding_dots(dots.get(), 3, None).padding(20.0)
    });
    d.track = Some(p(47.0, 23.0));
    v.push(d);

    // Settings.
    let mut tb = sc(
        "settings_tab_bar",
        900.0,
        640.0,
        Some(Rect::new(30.0, 88.0, 660.0, 50.0)),
        0.8,
        vec![(0.0, Step::Click(p(316.0, 113.0)))],
        vec![spring(0.35, 0.85)],
        settings_build(),
    );
    tb.track = Some(p(316.0, 122.0));
    v.push(tb);
    v.push(sc(
        "settings_tab_content",
        900.0,
        640.0,
        Some(Rect::new(0.0, 140.0, 900.0, 500.0)),
        0.8,
        vec![(0.0, Step::Click(p(316.0, 113.0)))],
        vec![spring(0.35, 0.85)],
        settings_build(),
    ));
    // Every tab in turn (user recording: card layers morphed between tabs), back to General.
    let mut all_tabs = sc(
        "settings_tabs_all",
        900.0,
        640.0,
        Some(Rect::new(0.0, 140.0, 900.0, 500.0)),
        3.4,
        [188.0, 316.0, 450.0, 572.0, 88.0].iter().enumerate().map(|(i, x)| (i as f64 * 0.65, Step::Click(p(*x, 113.0)))).collect(),
        vec![spring(0.35, 0.85)],
        settings_build(),
    );
    all_tabs.round_trip = true;
    v.push(all_tabs);
    let mut sl = sc(
        "settings_seg_language",
        900.0,
        640.0,
        Some(Rect::new(50.0, 555.0, 380.0, 56.0)),
        0.8,
        vec![(0.0, Step::Click(p(115.0, 582.0)))],
        vec![spring(0.35, 0.8), Animation::ease_in_out(0.3)],
        settings_build(),
    );
    sl.track = Some(p(115.0, 595.0));
    v.push(sl);
    v.push(sc(
        "settings_accent",
        900.0,
        640.0,
        Some(Rect::new(52.0, 412.0, 270.0, 46.0)),
        0.4,
        vec![(0.0, Step::Click(p(163.0, 435.0)))],
        vec![Animation::ease_in_out(0.15)],
        settings_build(),
    ));

    // Sidebar.
    let sidebar_host = || {
        let l = locale();
        let route = State::new(AppRoute::Home);
        let sel = State::new(None::<String>);
        move || sidebar_view(&l, route.binding(), sel.binding())
    };
    v.push(sc(
        "sidebar_hover",
        266.0,
        640.0,
        Some(Rect::new(0.0, 300.0, 266.0, 90.0)),
        0.6,
        vec![(0.0, Step::Hover(p(92.0, 344.0))), (0.3, Step::Exit)],
        vec![Animation::ease_out(0.12)],
        sidebar_host(),
    ));
    v.push(sc(
        "sidebar_select",
        266.0,
        640.0,
        Some(Rect::new(0.0, 140.0, 266.0, 260.0)),
        0.5,
        vec![(0.0, Step::Click(p(92.0, 344.0)))],
        vec![],
        sidebar_host(),
    ));

    // Home.
    let home = || {
        let l = locale();
        move || home_idle_view(&l, false, None, Some(noop()), noop())
    };
    v.push(sc(
        "home_record_hover",
        760.0,
        640.0,
        Some(Rect::new(350.0, 375.0, 60.0, 60.0)),
        0.6,
        vec![(0.0, Step::Hover(p(380.0, 405.0))), (0.3, Step::Exit)],
        vec![Animation::ease_out(0.15)],
        home(),
    ));
    v.push(sc(
        "home_record_press",
        760.0,
        640.0,
        Some(Rect::new(350.0, 375.0, 60.0, 60.0)),
        0.8,
        vec![(0.0, Step::Down(p(380.0, 405.0))), (0.35, Step::Up(p(380.0, 405.0)))],
        vec![],
        home(),
    ));
    let mut halo = sc("home_halo", 760.0, 640.0, Some(Rect::new(300.0, 325.0, 160.0, 160.0)), 4.0, vec![], vec![], home());
    halo.period = Some(3.6);
    v.push(halo);

    // Recording.
    let rp = rec_props(rec_segs(), 754.0);
    let rp2 = rp.clone();
    v.push(sc(
        "rec_reveal",
        760.0,
        640.0,
        Some(Rect::new(30.0, 185.0, 730.0, 50.0)),
        1.0,
        vec![(0.0, run("hypothesis grows", move || rp2.update(|p| p.segments[2].text = LIVE_C1.into())))],
        vec![Animation::ease_out(0.25)],
        recording(&rp),
    ));
    let np = rec_props(rec_segs(), 754.0);
    let np2 = np.clone();
    v.push(sc(
        "rec_new_segment",
        760.0,
        640.0,
        Some(Rect::new(0.0, 60.0, 760.0, 300.0)),
        1.2,
        vec![(
            0.0,
            run("segment appended", move || {
                np2.update(|p| {
                    p.segments[2].text = LIVE_C1.into();
                    p.segments.push(seg("s4", LIVE_D, 34.0, TranscriptSource::System));
                })
            }),
        )],
        vec![Animation::ease_out(0.25)],
        recording(&np),
    ));
    let tp = rec_props(rec_segs(), 754.0);
    let tp2 = tp.clone();
    v.push(sc(
        "rec_timer",
        760.0,
        640.0,
        Some(Rect::new(440.0, 568.0, 80.0, 40.0)),
        0.5,
        vec![(0.1, run("elapsed 754 → 755", move || tp2.update(|p| p.elapsed = 755.0)))],
        vec![],
        recording(&tp),
    ));
    let bp = rec_props(rec_segs(), 754.0);
    let bp2 = bp.clone();
    v.push(sc(
        "rec_timer_badge",
        760.0,
        640.0,
        Some(Rect::new(130.0, 15.0, 70.0, 30.0)),
        0.5,
        vec![(0.1, run("elapsed 754 → 755", move || bp2.update(|p| p.elapsed = 755.0)))],
        vec![],
        recording(&bp),
    ));
    let lp = rec_props(rec_segs(), 754.0);
    let lp2 = lp.clone();
    v.push(sc(
        "rec_levels",
        760.0,
        640.0,
        Some(Rect::new(240.0, 550.0, 120.0, 70.0)),
        0.4,
        vec![(
            0.0,
            run("levels reversed", move || {
                lp2.update(|p| {
                    let mut l = LEVELS0.to_vec();
                    l.reverse();
                    p.levels = l
                })
            }),
        )],
        vec![Animation::linear(0.12)],
        recording(&lp),
    ));
    let ep = State::new(RecordingProps { elapsed: 0.0, paused: false, levels: LEVELS0.to_vec(), segments: vec![], preview_reveal_all: false });
    let mut caret = sc("rec_caret_empty", 760.0, 640.0, Some(Rect::new(30.0, 80.0, 200.0, 80.0)), 2.2, vec![], vec![], recording(&ep));
    caret.period = Some(1.0);
    v.push(caret);
    let sp = rec_props(rec_segs(), 754.0);
    v.push(sc(
        "rec_stop_press",
        760.0,
        640.0,
        Some(Rect::new(330.0, 540.0, 130.0, 100.0)),
        0.8,
        vec![(0.0, Step::Down(p(396.0, 588.0))), (0.35, Step::Up(p(10.0, 10.0)))],
        vec![spring(0.25, 0.72)],
        recording(&sp),
    ));

    // Shell overlays.
    let toast = || ToastInfo::new("Запись началась", ToastTone::Info);
    let mi = ShellModel::new();
    let mi2 = mi.clone();
    let mut ti = sc(
        "shell_toast_in",
        1027.0,
        640.0,
        Some(Rect::new(380.0, 520.0, 540.0, 120.0)),
        0.9,
        vec![(0.0, run("toast = info", move || mi2.toast.set(Some(toast()))))],
        vec![spring(0.4, 0.85)],
        mini_shell(&mi),
    );
    ti.track = Some(p(560.0, 592.0));
    v.push(ti);
    let mo = ShellModel::new();
    without_animation(|| mo.toast.set(Some(toast())));
    let mo2 = mo.clone();
    v.push(sc(
        "shell_toast_out",
        1027.0,
        640.0,
        Some(Rect::new(380.0, 520.0, 540.0, 120.0)),
        0.9,
        vec![(0.0, run("toast = nil", move || mo2.toast.set(None)))],
        vec![spring(0.4, 0.85)],
        mini_shell(&mo),
    ));
    let di = ShellModel::new();
    let di2 = di.clone();
    v.push(sc(
        "shell_dialog_in",
        1027.0,
        640.0,
        None,
        0.4,
        vec![(0.0, run("deleting = m2", move || di2.deleting.set(Some("m2".into()))))],
        vec![Animation::ease_in_out(0.18)],
        mini_shell(&di),
    ));
    let dout = ShellModel::new();
    without_animation(|| dout.deleting.set(Some("m2".into())));
    let do2 = dout.clone();
    v.push(sc(
        "shell_dialog_out",
        1027.0,
        640.0,
        None,
        0.4,
        vec![(0.0, run("deleting = nil", move || do2.deleting.set(None)))],
        vec![Animation::ease_in_out(0.18)],
        mini_shell(&dout),
    ));
    let wn = ShellModel::new();
    let wn2 = wn.clone();
    v.push(sc(
        "shell_whatsnew_in",
        1027.0,
        640.0,
        None,
        0.4,
        vec![(0.0, run("whatsNew = 1.7.1", move || wn2.whats_new.set(true)))],
        vec![],
        mini_shell(&wn),
    ));

    // Live overlay.
    v.push(sc("overlay_bloom", 352.0, 140.0, None, 0.8, vec![(0.0, Step::Click(p(40.0, 22.0)))], vec![spring(0.34, 0.82)], overlay(true)));
    v.push(sc("overlay_collapse", 352.0, 140.0, None, 0.4, vec![(0.0, Step::Click(p(286.0, 24.0)))], vec![Animation::ease_in(0.16)], overlay(false)));
    v.push(sc(
        "overlay_pill_hover",
        120.0,
        60.0,
        None,
        0.7,
        vec![(0.0, Step::Hover(p(40.0, 22.0))), (0.35, Step::Exit)],
        vec![spring(0.28, 0.7)],
        overlay(true),
    ));
    // The waiting card runs two independent loops (shimmer 1.3 s, LIVE dot recPulse 1.4 s): one
    // region each, so each compares at its own phase.
    let mut shimmer = sc("overlay_shimmer", 352.0, 140.0, Some(Rect::new(10.0, 38.0, 300.0, 50.0)), 2.6, vec![], vec![], overlay(false));
    shimmer.period = Some(1.3);
    v.push(shimmer);
    let mut dot = sc("overlay_live_dot", 352.0, 140.0, Some(Rect::new(10.0, 13.0, 20.0, 20.0)), 3.0, vec![], vec![], overlay(false));
    dot.period = Some(1.4);
    v.push(dot);

    // Onboarding. 2.0 dropped the Chinese card, so the 1.7.1 click points (Continue at y 573, English
    // at y 418) moved up: the steps target the same controls at their 2.0 positions.
    v.push(sc(
        "onboarding_step",
        1000.0,
        720.0,
        None,
        0.6,
        vec![(0.0, Step::Click(p(500.0, 535.0)))],
        vec![Animation::ease_in_out(0.32)],
        onboarding(),
    ));
    v.push(sc(
        "onboarding_language",
        1000.0,
        720.0,
        Some(Rect::new(270.0, 300.0, 460.0, 240.0)),
        0.5,
        vec![(0.0, Step::Click(p(500.0, 456.0)))],
        vec![Animation::ease_in_out(0.2), Animation::ease_in_out(0.3)],
        onboarding(),
    ));
    v.extend(super::meeting::scenarios());
    // Screens 2.0 changes on purpose: a divergence from the 1.7.1 capture there is reported as a
    // deliberate change, not a failure (a match still counts as a match).
    for s in &mut v {
        s.redesign = match s.name {
            n if n.starts_with("settings_") => Some("Settings screens redesigned for 2.0"),
            "shell_whatsnew_in" => Some("What's New replaced in 2.0"),
            "onboarding_step" | "onboarding_language" => Some("Chinese removed in 2.0: the language step offers English and Русский only"),
            _ => None,
        };
    }
    v
}

/// Engine primitives (plain views, no Ember components): mirrors `Primitives.swift`.
pub fn primitives() -> Vec<Scenario> {
    let mut v = Vec::new();
    // matchedGeometryEffect indicator behind differently sized labels.
    let sel = State::new(0usize);
    let s2 = sel.clone();
    let mut m = sc(
        "prim_matched",
        300.0,
        60.0,
        None,
        0.8,
        vec![(0.0, run("withAnimation(spring 0.35/0.85) i = 2", move || with_animation(Animation::spring(0.35, 0.85), || s2.set(2))))],
        vec![Animation::spring(0.35, 0.85)],
        move || {
            let sel = sel.clone();
            stateful(move |scope| {
                let ns = scope.namespace();
                let cur = sel.get();
                let items: Vec<View> = (0..3usize)
                    .map(|i| {
                        let ind = if cur == i {
                            RoundedRectangle::new(8.0).fill(Color::white(0.3, 1.0)).matched_geometry_effect("ind", ns)
                        } else {
                            EmptyView::new().into_view()
                        };
                        Text::new(["A", "Bbbbbbbb", "Cccc"][i])
                            .font(Font::system(14.0, FontWeight::Regular))
                            .foreground(Color::WHITE)
                            .padding_edges(Edges::HORIZONTAL, 15.0)
                            .height(34.0)
                            .background(ind)
                    })
                    .collect();
                HStack::new(items).spacing(2.0).padding(4.0).background(Color::white(0.12, 1.0))
            })
        },
    );
    m.track = Some(Point::new(150.0, 36.0));
    v.push(m);
    // Text colour + string change under one explicit animation.
    let on = State::new(false);
    let o2 = on.clone();
    let mut text = sc(
        "prim_text",
        160.0,
        80.0,
        None,
        0.7,
        vec![(0.0, run("withAnimation(linear 0.6) on", move || with_animation(Animation::linear(0.6), || o2.set(true))))],
        vec![Animation::linear(0.6)],
        move || {
            let on = on.get();
            VStack::new(views![
                Text::new("Общие").font(Font::system(20.0, FontWeight::Medium)).foreground(if on { Color::white(0.45, 1.0) } else { Color::WHITE }),
                Text::new(if on { "12:35" } else { "12:34" }).font(Font::system(20.0, FontWeight::Medium)).foreground(Color::WHITE),
            ])
            .spacing(6.0)
            .alignment(HAlign::Leading)
            .padding(10.0)
        },
    );
    text.note = "Rust animates both text changes with CATransitions (the colour change too), which the offscreen \
                 CARenderer capture does not advance: its frames jump to the end state. Verified structurally \
                 (CATransition, linear 0.6) and on screen by LiveQA.";
    v.push(text);
    // `.animation(_:value:)` outside an if/else + sizes and stroke width under `.animation`.
    let c = State::new(false);
    let c2 = c.clone();
    v.push(sc(
        "prim_conditional",
        300.0,
        60.0,
        None,
        0.45,
        vec![(0.0, run("on = true (implicit .animation)", move || c2.set(true)))],
        vec![Animation::ease_in_out(0.3)],
        move || {
            let on = c.get();
            let orange = Color::srgb(1.0, 0.5, 0.0, 1.0);
            let gray = Color::white(0.5, 1.0);
            let boxed = if on {
                RoundedRectangle::new(6.0)
                    .fill(orange)
                    .frame(FrameSpec::fixed(60.0, 40.0))
                    .transition(Transition::opacity().combined(Transition::scale(0.5)))
            } else {
                EmptyView::new().into_view()
            };
            let active = if on { 1 } else { 0 };
            let mut row = vec![boxed.frame(FrameSpec::fixed(60.0, 40.0)).animation(Animation::ease_in_out(0.3), on)];
            for i in 0..3 {
                row.push(
                    Capsule::new()
                        .fill(if i == active { orange } else { gray })
                        .frame(FrameSpec::fixed(if i == active { 30.0 } else { 8.0 }, 8.0))
                        .animation(Animation::ease_in_out(0.3), on),
                );
            }
            row.push(Circle::new().stroke_border(Color::WHITE, if on { 4.0 } else { 0.0 }).frame(FrameSpec::fixed(30.0, 30.0)).animation(Animation::ease_in_out(0.3), on));
            HStack::new(row).spacing(20.0).padding(10.0)
        },
    ));
    v
}
