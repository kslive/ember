//! Settings controls inside the ScrollView respond to real clicks (offscreen TestWindow, fixture
//! backend on in-memory prefs). Regression for the live-QA S2 dead clicks: the cards'
//! `.overlay(RoundedRectangle.strokeBorder)` border must not swallow clicks on their contents.
//! Popover cases order the window back far off screen (an NSPopover needs a visible anchor window);
//! nothing is ever made key or activated, and no menu is opened.
//! Runs on the main thread (harness = false).

use ember_app::ui::settings::preview::{PreviewBackend, preview_deps};
use ember_app::ui::settings::{SettingsDeps, SettingsPreview, SettingsTab, settings_view_with};
use ember_core::{AppLanguage, AppTheme};
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;

const SIZE: Size = Size { width: 1100.0, height: 1000.0 };

fn window(deps: &SettingsDeps, tab: SettingsTab) -> (Host, TestWindow) {
    let d = deps.clone();
    let host = Host::new(move || settings_view_with(&d, SettingsPreview { tab: Some(tab), ..Default::default() }));
    let w = TestWindow::new(&host, SIZE);
    w.pump(0.3);
    (host, w)
}

/// Like [`window`], but ordered back off screen so `.popover` can present (never key, never active).
fn visible_window(deps: &SettingsDeps, tab: SettingsTab, height: f64) -> (Host, TestWindow) {
    let d = deps.clone();
    let host = Host::new(move || settings_view_with(&d, SettingsPreview { tab: Some(tab), ..Default::default() }));
    let w = TestWindow::new(&host, Size::new(SIZE.width, height));
    w.window().orderBack(None);
    w.pump(0.3);
    (host, w)
}

/// Visible `NSPopover` windows of this process.
fn shown_popovers() -> usize {
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    objc2_app_kit::NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .filter(|w| w.isVisible() && w.class().name().to_string_lossy().contains("Popover"))
        .count()
}

/// Clicks a select field and checks that its popover is presented, then dismisses it with a
/// second click on the field (the `open.toggle()` path).
fn assert_popover(host: &Host, w: &TestWindow, label: &str) {
    let p = centre(host, label);
    assert_eq!(host.hit_target_at(p).as_deref(), Some("button"), "'{label}': select field not clickable");
    assert_eq!(shown_popovers(), 0, "a popover was already shown before clicking '{label}'");
    w.click(p);
    w.pump(0.6);
    assert_eq!(shown_popovers(), 1, "'{label}': popover not presented");
    w.click(p);
    w.pump(0.6);
    assert_eq!(shown_popovers(), 0, "'{label}': popover not dismissed by the second click");
}

fn centre(host: &Host, text: &str) -> Point {
    let r = host.frame_of_text(text).unwrap_or_else(|| panic!("no text '{text}'"));
    Point::new(r.mid_x(), r.mid_y())
}

/// The toggle (a 44×24 button) on the same card row as `title`.
fn toggle_of(host: &Host, title: &str) -> Point {
    let r = host.frame_of_text(title).unwrap_or_else(|| panic!("no text '{title}'"));
    let b = host
        .button_frames()
        .into_iter()
        .find(|b| b.size.width == 44.0 && b.size.height == 24.0 && b.min_x() > r.max_x() && (b.mid_y() - r.mid_y()).abs() < 30.0)
        .unwrap_or_else(|| panic!("no toggle next to '{title}'"));
    Point::new(b.mid_x(), b.mid_y())
}

fn click(host: &Host, w: &TestWindow, p: Point, what: &str) {
    assert!(host.hit_target_at(p).is_some(), "{what}: nothing interactive at {p:?}");
    // A real click spans run-loop turns, and any state change re-renders the page between down and
    // up (the segments get fresh identities per render): the press must survive that.
    w.mouse(objc2_app_kit::NSEventType::LeftMouseDown, p);
    invalidate();
    w.pump(0.1);
    w.mouse(objc2_app_kit::NSEventType::LeftMouseUp, p);
    w.pump(0.3);
}

fn theme_segment() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Light, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::General);
    click(&host, &w, centre(&host, "Тёмная"), "theme segment");
    assert!(deps.theme.with(|t| t.theme == AppTheme::Dark), "theme segment click did not set dark");
    click(&host, &w, centre(&host, "Светлая"), "theme segment");
    assert!(deps.theme.with(|t| t.theme == AppTheme::Light), "theme segment click did not set light");
}

fn language_segment() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::General);
    click(&host, &w, centre(&host, "English"), "language segment");
    assert_eq!(deps.locale.with(|l| l.language), AppLanguage::En);
}

fn toggles() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::General);
    let p = toggle_of(&host, "Системные уведомления");
    click(&host, &w, p, "notifications toggle");
    assert!(!deps.settings.with(|s| s.notifications_enabled()), "notifications toggle did not flip");

    let (host, w) = window(&deps, SettingsTab::Recording);
    let p = toggle_of(&host, "Обрабатывать после звонков");
    click(&host, &w, p, "deferred-processing toggle");
    assert!(deps.settings.with(|s| s.deferred_processing()), "deferred-processing toggle did not flip");
}

/// Microphone / system-audio device fields (Recording) and the default-template field (Summary):
/// plain Buttons that present an NSPopover (never a menu).
fn select_popovers() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = visible_window(&deps, SettingsTab::Recording, SIZE.height);
    for key in ["settings.recording.micDefault", "settings2.systemDefault"] {
        assert_popover(&host, &w, &ember_core::LocalizedStrings::lookup(AppLanguage::Ru, key));
    }
    w.window().orderOut(None);
    // Tall enough that the template card is laid out without scrolling.
    let (host, w) = visible_window(&deps, SettingsTab::Summary, 2700.0);
    let standard = deps.backend.templates().first().map(|t| t.name.clone()).expect("fixture template");
    assert_popover(&host, &w, &standard);
    w.window().orderOut(None);
    // The live window: the template field is below the fold, the page is scrolled to it first.
    let (host, w) = visible_window(&deps, SettingsTab::Summary, SIZE.height);
    scroll_page_to(&host, &w, &standard);
    assert_popover(&host, &w, &standard);
    w.window().orderOut(None);
}

/// Scrolls the settings page (its NSScrollView) so `text` sits in the middle of the window.
fn scroll_page_to(host: &Host, w: &TestWindow, text: &str) {
    /// The page's vertical scroll view (the tallest one; the tab bar is a short horizontal strip).
    fn find(v: &objc2_app_kit::NSView, best: &mut Option<objc2::rc::Retained<objc2_app_kit::NSScrollView>>) {
        for s in v.subviews().iter() {
            if let Ok(sv) = s.clone().downcast::<objc2_app_kit::NSScrollView>()
                && best.as_ref().is_none_or(|b| sv.frame().size.height > b.frame().size.height)
            {
                *best = Some(sv);
            }
            find(&s, best);
        }
    }
    let mut best = None;
    find(&host.ns_view(), &mut best);
    let sv = best.expect("settings page scroll view");
    let y = host.frame_of_text(text).expect("text below the fold").mid_y();
    let clip = sv.contentView();
    let target = (y - SIZE.height / 2.0).max(0.0);
    clip.scrollToPoint(objc2_foundation::NSPoint::new(0.0, target));
    sv.reflectScrolledClipView(&clip);
    w.pump(0.3);
    let after = host.frame_of_text(text).expect("text").mid_y();
    assert!(after > 0.0 && after < SIZE.height, "'{text}' still off screen after scrolling (y {after})");
}

/// Updates › auto-update toggle writes the setting (Swift `autoUpdate` didSet persists it even
/// when the dev flavor has no update feed).
fn auto_update_toggle() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::Updates);
    let label = ember_core::LocalizedStrings::lookup(AppLanguage::Ru, "settings.autoUpdate");
    assert!(deps.backend.auto_update());
    click(&host, &w, toggle_of(&host, &label), "auto-update toggle");
    assert!(!deps.backend.auto_update(), "auto-update toggle did not write the setting");
    click(&host, &w, toggle_of(&host, &label), "auto-update toggle");
    assert!(deps.backend.auto_update(), "auto-update toggle did not write the setting back");
}

/// Every tab label is clickable and switches the page (a distinctive row of each tab appears).
fn tab_switching() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::General);
    let t = |k: &str| ember_core::LocalizedStrings::lookup(AppLanguage::Ru, k);
    for (tab, marker) in [
        ("settings.tab.recording", "settings2.deferred"),
        ("settings2.tab.speech", "settings2.group.speechModels"),
        ("settings.tab.summary", "settings2.autoSummary"),
        ("settings2.tab.integrations", "settings2.export"),
        ("settings.tab.updates", "settings.autoUpdate"),
        ("settings.tab.general", "settings.theme"),
    ] {
        click(&host, &w, centre(&host, &t(tab)), tab);
        w.pump(0.4);
        assert!(host.frame_of_text(&t(marker)).is_some(), "{tab}: '{}' not shown", t(marker));
    }
}

/// Integrations › calendar titles toggle writes the setting.
fn calendar_toggle() {
    let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
    let (host, w) = window(&deps, SettingsTab::Integrations);
    let label = ember_core::LocalizedStrings::lookup(AppLanguage::Ru, "settings.calendar");
    click(&host, &w, toggle_of(&host, &label), "calendar toggle");
    assert!(deps.settings.with(|s| s.calendar_titles_enabled()), "calendar toggle did not write the setting");
}

/// Speech › model cards by machine. Intel Mac: GigaAM is the default and carries «Рекомендуем»;
/// the TinyASR card is dimmed with «Только для Apple Silicon» and has no button. Apple Silicon:
/// TinyASR is the recommended default and both cards offer a download, as before.
fn speech_cards_by_machine() {
    use ember_core::TranscriptionCatalog;
    let t = |k: &str| ember_core::LocalizedStrings::lookup(AppLanguage::Ru, k);
    let (note, download, recommended) = (t("speech.appleSiliconOnly"), t("model.download"), t("model.badge.recommended"));
    let same_row = |host: &Host, a: &str, b: &str| {
        let (ra, rb) = (host.frame_of_text(a).unwrap(), host.frame_of_text(b).unwrap());
        (ra.mid_y() - rb.mid_y()).abs() < 12.0
    };
    for apple_silicon in [false, true] {
        ember_platform::hw::with_apple_silicon(apple_silicon, || {
            let deps = preview_deps(AppLanguage::Ru, ColorScheme::Dark, PreviewBackend::default(), |_| {});
            let (host, w) = window(&deps, SettingsTab::Speech);
            let selected = deps.settings.with(|s| s.whisper_model_id().to_string());
            if apple_silicon {
                assert_eq!(selected, TranscriptionCatalog::TINY_ASR_ID);
                assert!(host.frame_of_text(&note).is_none(), "no «Apple Silicon only» note on Apple Silicon");
                assert_eq!(host.frames_of_text(&download).len(), 2, "both models downloadable");
                assert!(same_row(&host, &recommended, "tinyasr"), "«Рекомендуем» on TinyASR");
            } else {
                assert_eq!(selected, TranscriptionCatalog::GIGAAM_ID);
                let n = host.frame_of_text(&note).expect("«Apple Silicon only» on the TinyASR card");
                let name = host.frame_of_text("tinyasr").unwrap();
                assert!((n.min_y() - name.min_y()).abs() < 40.0, "note sits on the TinyASR card: {n:?} vs {name:?}");
                assert_eq!(host.frames_of_text(&download).len(), 1, "only GigaAM offers a download");
                assert_ne!(host.hit_target_at(Point::new(n.mid_x(), n.mid_y())).as_deref(), Some("button"));
                assert!(same_row(&host, &recommended, "GigaAM v3"), "«Рекомендуем» moved to GigaAM");
                w.click(Point::new(n.mid_x(), n.mid_y()));
                w.pump(0.3);
                assert_eq!(deps.settings.with(|s| s.whisper_model_id().to_string()), TranscriptionCatalog::GIGAAM_ID);
            }
        });
    }
}

fn main() {
    // Never the app's real defaults domain (the views read LocalizedStrings::current).
    if std::env::var_os("EMBER_DEFAULTS_SUITE").is_none() {
        // SAFETY: single-threaded, before any prefs access.
        unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.SettingsClicks-tests") };
    }
    let tests: [(&str, fn()); 8] = [
        ("theme_segment", theme_segment),
        ("language_segment", language_segment),
        ("toggles", toggles),
        ("select_popovers", select_popovers),
        ("auto_update_toggle", auto_update_toggle),
        ("tab_switching", tab_switching),
        ("calendar_toggle", calendar_toggle),
        ("speech_cards_by_machine", speech_cards_by_machine),
    ];
    for (name, t) in tests {
        t();
        println!("test {name} ... ok");
    }
}
