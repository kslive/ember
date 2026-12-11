//! Main-thread cost of opening / switching meetings with the REAL summary editor (WKWebView with
//! the Sage bundle), in-process: the details view is hosted in an offscreen test window ordered
//! in at (-30000, -30000) (WebKit and NSPopover need an ordered-in window; it is on no screen and
//! never key). A 1 ms heartbeat timer measures main-thread blocking: every gap above 4 ms is a
//! block, reported as max gap and summed blocked time per phase (open A, switch to B, back to A).
//! Like the app: the container is re-created per meeting (`.id`), `editor.open` runs in its
//! `.task`; the editor web view is shared across switches. Run in release for meaningful numbers:
//! `cargo test --release -p ember-app --test meeting_open_bench`. Fails when a switch blocks the
//! main thread for more than `EMBER_BENCH_MAX_MS` (default 16) in one piece, or the cold first
//! open for more than `EMBER_BENCH_COLD_MAX_MS` (default 50). `ROWS` sets the transcript length.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use ember_app::ui::meeting::{meeting_details_view, MeetingDetailsProps, SummaryEditorModel};
use ember_core::{AppLanguage, Meeting, MeetingSummary, TranscriptSegment, TranscriptSource};
use ember_design::prelude::EmberFonts;
use ember_ui::prelude::*;
use ember_ui::testing::TestWindow;

fn rows() -> usize { std::env::var("ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(310) }

fn meeting(id: &str) -> Meeting {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_109_600);
    Meeting {
        id: id.into(),
        title: format!("Встреча {id}"),
        created_at: t,
        updated_at: t,
        duration_seconds: Some(3600.0),
        participant_count: Some(4),
        folder_path: None,
        template_id: String::new(),
    }
}

fn segments(id: &str) -> Vec<TranscriptSegment> {
    (0..rows())
        .map(|i| TranscriptSegment {
            id: format!("{id}-{i}"),
            meeting_id: id.into(),
            text: format!("{id}{i}. Сборка готова, осталось проверить обновление и экспорт в Obsidian, а потом обсудить сроки релиза и регрессию."),
            start_seconds: i as f64 * 11.0,
            end_seconds: i as f64 * 11.0 + 10.0,
            source: if i % 3 == 0 { TranscriptSource::Unknown } else if i % 2 == 0 { TranscriptSource::Mic } else { TranscriptSource::System },
        })
        .collect()
}

/// ~24 k chars, like the real long summary LiveQA uses.
fn markdown(id: &str) -> String {
    let mut s = format!("# Встреча {id}\n\n> [!tip] Итог\n> Релиз в пятницу.\n\n");
    for i in 0..120 {
        s.push_str(&format!("## Раздел {i}\n- [ ] Задача {i}: проверить экспорт и обновление\n- Решение: **оставить** как есть\n\n"));
    }
    s
}

/// Meeting id → (transcript, summary markdown).
type Fixtures = std::collections::HashMap<String, (Vec<TranscriptSegment>, String)>;

#[derive(Default)]
struct Beat {
    last: Cell<Option<Instant>>,
    max_gap: Cell<f64>,
    blocked: Cell<f64>,
    blocks: Cell<usize>,
}

impl Beat {
    fn reset(&self) {
        self.last.set(None);
        self.max_gap.set(0.0);
        self.blocked.set(0.0);
        self.blocks.set(0);
    }
    fn tick(&self) {
        let now = Instant::now();
        if let Some(prev) = self.last.get() {
            let gap = now.duration_since(prev).as_secs_f64() * 1000.0;
            if gap > 4.0 {
                self.blocked.set(self.blocked.get() + gap);
                self.blocks.set(self.blocks.get() + 1);
            }
            if gap > self.max_gap.get() {
                self.max_gap.set(gap);
            }
        }
        self.last.set(Some(now));
    }
}

fn main() {
    // SAFETY: single-threaded, before any prefs access.
    unsafe { std::env::set_var("EMBER_DEFAULTS_SUITE", "com.kslff.ember.rs.Meeting-tests") };
    EmberFonts::register().expect("fonts");
    let limit: f64 = std::env::var("EMBER_BENCH_MAX_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(16.0);
    // The first web view of the process pays WebKit's cold start (WKWebView init ~30-40 ms,
    // loadFileURL ~25-30 ms, each in its own run-loop turn); bounded separately.
    let cold_limit: f64 = std::env::var("EMBER_BENCH_COLD_MAX_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(50.0);
    let editor = SummaryEditorModel::new();
    let selected: State<Option<String>> = State::new(None);
    let data: Rc<RefCell<Fixtures>> = Rc::default();
    for id in ["A", "B"] {
        data.borrow_mut().insert(id.into(), (segments(id), markdown(id)));
    }
    let (sel, ed, d) = (selected.clone(), editor.clone(), data.clone());
    let host = Host::new(move || {
        let Some(id) = sel.get() else { return Color::CLEAR.into_view() };
        let (segs, md) = d.borrow().get(&id).cloned().expect("fixture");
        let props = MeetingDetailsProps {
            language: AppLanguage::Ru,
            default_template_id: "standard".into(),
            export_folder_path: String::new(),
            templates: Vec::new(),
            editor: ed.clone(),
            meeting: meeting(&id),
            segments: segs.into(),
            summary: Some(MeetingSummary { markdown: md.clone(), ..Default::default() }),
            is_processing: false,
            progress: None,
            sage_installed: false,
            on_regenerate: Rc::new(|| {}),
            on_rename: Rc::new(|_| {}),
            on_template_change: Rc::new(|_| {}),
        };
        let (e2, id2) = (ed.clone(), id.clone());
        meeting_details_view(props).task(id.clone(), move || e2.open(&id2, &md, None)).id(id)
    });
    let win = TestWindow::new(&host, Size::new(920.0, 600.0));
    win.window().setFrameOrigin(objc2_foundation::NSPoint::new(-30000.0, -30000.0));
    win.window().orderBack(None);
    win.pump(0.3);

    let beat = Rc::new(Beat::default());
    let b = beat.clone();
    let _hb = Timer::repeating(0.001, move || b.tick());
    let trace = std::env::var_os("BENCH_TRACE").is_some();
    ember_ui::host::record_render_stats(trace);
    let (mut worst_cold, mut worst_switch) = (0.0_f64, 0.0_f64);
    for (phase, id) in [("open A (cold web view)", "A"), ("switch to B", "B"), ("switch back to A", "A"), ("switch to B again", "B")] {
        win.pump(0.2);
        beat.reset();
        beat.tick();
        selected.set(Some(id.into()));
        let start = Instant::now();
        let ready = Rc::new(Cell::new(false));
        while start.elapsed() < Duration::from_millis(2500) {
            win.pump(0.02);
            if !ready.get() && editor.controller().is_ready() && editor.settled_id().as_deref() == Some(id) {
                ready.set(true);
            }
        }
        if trace {
            for st in ember_ui::host::take_render_stats() {
                if st.total > Duration::from_millis(4) {
                    println!("  render {st:?}");
                }
            }
        }
        println!(
            "{phase:<24} max main-thread block {:6.1} ms | blocks>4ms {:2} totalling {:6.1} ms | editor ready+settled: {}",
            beat.max_gap.get(),
            beat.blocks.get(),
            beat.blocked.get(),
            ready.get()
        );
        if phase.starts_with("open") {
            worst_cold = worst_cold.max(beat.max_gap.get());
        } else {
            worst_switch = worst_switch.max(beat.max_gap.get());
        }
    }
    win.window().orderOut(None);
    println!("meeting_open_bench: worst switch block {worst_switch:.1} ms (limit {limit}), worst cold-open block {worst_cold:.1} ms (limit {cold_limit})");
    if worst_switch > limit || worst_cold > cold_limit {
        eprintln!("meeting_open_bench: over the limit");
        std::process::exit(1);
    }
}
