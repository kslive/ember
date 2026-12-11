//! Template chip popover of the meeting screen (MeetingDetailsView.swift `templateChip`), in an
//! offscreen test window: a click on the chip must present the `NSPopover` (popover window
//! visible) and a second click must close it again (binding toggle). No app launch, no
//! activation; prefs go to a test suite.
//!
//! AppKit only shows an `NSPopover` whose anchor view sits in a window that is ordered in
//! (`isVisible`); `-showRelativeToRect:` on a never-ordered window is a silent no-op. The test
//! window is therefore ordered in (back, never key) at (-30000, -30000) — off every screen, so
//! nothing appears — and ordered out at the end.

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use ember_app::ui::meeting::{meeting_details_view, MeetingDetailsProps, SummaryEditorModel};
use ember_core::{AppLanguage, Meeting, SummaryTemplate, SummaryTemplates};
use ember_design::prelude::EmberFonts;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

fn templates() -> Vec<SummaryTemplate> {
    SummaryTemplates::builtins()
        .iter()
        .map(|b| {
            let v = b.variant(AppLanguage::Ru);
            let id = SummaryTemplates::slug(b.file.trim_end_matches(".md"));
            SummaryTemplate {
                is_standard: id == SummaryTemplates::STANDARD_ID,
                id,
                name: v.name.to_string(),
                description: v.description.to_string(),
                body: String::new(),
                file_url: None,
            }
        })
        .collect()
}

/// (popover windows, visible popover windows) of this process.
fn popover_windows(mtm: MainThreadMarker) -> (usize, usize) {
    let wins = NSApplication::sharedApplication(mtm).windows();
    let pops: Vec<_> = wins.iter().filter(|w| w.class().name().to_string_lossy().contains("Popover")).collect();
    (pops.len(), pops.iter().filter(|w| w.isVisible()).count())
}

fn main() {
    // SAFETY: single-threaded, before any prefs access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.Meeting-tests") };
    let mtm = MainThreadMarker::new().expect("main thread");
    EmberFonts::register().expect("fonts");
    let created = SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_109_600);
    let meeting = Meeting {
        id: "M-POPOVER".into(),
        title: "Планёрка".into(),
        created_at: created,
        updated_at: created,
        duration_seconds: Some(600.0),
        participant_count: None,
        folder_path: None,
        template_id: String::new(),
    };
    let editor = SummaryEditorModel::new();
    let changed: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let ch = changed.clone();
    let props = MeetingDetailsProps {
        language: AppLanguage::Ru,
        default_template_id: SummaryTemplates::STANDARD_ID.into(),
        export_folder_path: String::new(),
        templates: templates(),
        editor,
        meeting,
        segments: Rc::from(Vec::new()),
        summary: None,
        is_processing: false,
        progress: None,
        sage_installed: false,
        on_regenerate: Rc::new(|| {}),
        on_rename: Rc::new(|_| {}),
        on_template_change: Rc::new(move |id| ch.borrow_mut().push(id)),
    };
    let host = Host::new(move || meeting_details_view(props.clone()));
    let win = TestWindow::new(&host, Size::new(1000.0, 640.0));
    win.window().setFrameOrigin(objc2_foundation::NSPoint::new(-30000.0, -30000.0));
    win.window().orderBack(None);
    win.pump(0.2);

    let chip = templates().into_iter().find(|t| t.id == SummaryTemplates::STANDARD_ID).expect("standard").name;
    let mut failures = Vec::new();
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(name.to_string());
        }
    };

    check("closed before the click", popover_windows(mtm).1 == 0);
    check(&format!("chip text '{chip}' found and clicked"), win.click_text(&chip));
    win.pump(0.6);
    let (n, visible) = popover_windows(mtm);
    println!("     popover windows: {n}, visible: {visible}");
    check("click on the chip presents the popover", visible == 1);

    check("second click toggles it closed", win.click_text(&chip));
    win.pump(0.6);
    check("popover closed after the second click", popover_windows(mtm).1 == 0);
    check("no template change without a pick", changed.borrow().is_empty());

    win.window().orderOut(None);
    if failures.is_empty() {
        println!("meeting_popover: all checks passed");
    } else {
        eprintln!("meeting_popover: {} failed: {failures:?}", failures.len());
        std::process::exit(1);
    }
}
