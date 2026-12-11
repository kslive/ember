//! Meeting summary pane animations (owner: Meeting): the Rust side of
//! rust/tools/swiftui-ref-anim/Sources/MeetingScenarios.swift. Fixtures, sizes, ROIs and step
//! times are the contract. Covers what moves while a summary is generated (MeetingDetailsView.swift
//! `processingState` + `Spinner`) and once it is ready (summary label `softPulse`, skeleton shimmer).

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ember_app::ui::meeting::skeleton::summary_skeleton;
use ember_app::ui::meeting::{meeting_details_view, MeetingDetailsProps, SummaryEditorModel};
use ember_core::{
    AccentPreset, AppLanguage, Meeting, MeetingSummary, MemoryPrefs, ProcessingProgress, ProcessingStage, SummaryTemplates, ThemeManager,
    TranscriptSegment, TranscriptSource,
};
use ember_ui::prelude::*;

use super::scenarios::{Scenario, Step};

const W: f64 = 1000.0;
const H: f64 = 640.0;
/// The processing block (spinner, step line, stage title, dots) in the summary pane.
const PROCESSING_ROI: Rect = Rect { origin: Point { x: 568.0, y: 250.0 }, size: Size { width: 400.0, height: 220.0 } };
/// The summary label row (pulsing sparkle + «САММАРИ»).
const LABEL_ROI: Rect = Rect { origin: Point { x: 560.0, y: 96.0 }, size: Size { width: 160.0, height: 40.0 } };

fn meeting() -> Meeting {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_109_600);
    Meeting {
        id: "M-ANIM".into(),
        title: "Планёрка · Sprint review".into(),
        created_at: t,
        updated_at: t,
        duration_seconds: Some(30.0),
        participant_count: None,
        folder_path: None,
        template_id: String::new(),
    }
}

fn segments() -> Vec<TranscriptSegment> {
    ["Наблюдаем за поведением участников на встрече.", "Отмечаем, кто говорит чаще всего.", "Итоги соберём в саммари."]
        .iter()
        .enumerate()
        .map(|(i, t)| TranscriptSegment {
            id: format!("S{i}"),
            meeting_id: "M-ANIM".into(),
            text: (*t).into(),
            start_seconds: i as f64 * 9.0,
            end_seconds: i as f64 * 9.0 + 8.0,
            source: TranscriptSource::Mic,
        })
        .collect()
}

const MARKDOWN: &str = "# План\n\n> [!tip] Итог\n> Наблюдение за поведением участников.\n\n## Задачи\n- [ ] Свести заметки";

#[derive(Clone)]
struct PaneState {
    processing: State<bool>,
    progress: State<Option<ProcessingProgress>>,
    summary: State<bool>,
}

fn pane(s: PaneState) -> impl Fn() -> View + 'static {
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    let editor = SummaryEditorModel::new();
    move || {
        let summary = s.summary.get().then(|| MeetingSummary { markdown: MARKDOWN.into(), ..Default::default() });
        meeting_details_view(MeetingDetailsProps {
            language: AppLanguage::Ru,
            default_template_id: SummaryTemplates::STANDARD_ID.into(),
            export_folder_path: String::new(),
            templates: Vec::new(),
            editor: editor.clone(),
            meeting: meeting(),
            segments: segments().into(),
            summary,
            is_processing: s.processing.get(),
            progress: s.progress.get(),
            sage_installed: ember_app::ui::meeting::sage_installed(),
            on_regenerate: Rc::new(|| {}),
            on_rename: Rc::new(|_| {}),
            on_template_change: Rc::new(|_| {}),
        })
    }
}

fn progress(stage: ProcessingStage, step: i64, total: i64) -> Option<ProcessingProgress> {
    Some(ProcessingProgress { stage, step, total })
}

fn state(processing: bool, p: Option<ProcessingProgress>, summary: bool) -> PaneState {
    PaneState { processing: State::new(processing), progress: State::new(p), summary: State::new(summary) }
}

fn scenario(name: &'static str, roi: Rect, duration: f64, steps: Vec<(f64, Step)>, expect: Vec<Animation>, build: impl Fn() -> View + 'static) -> Scenario {
    Scenario {
        name,
        width: W,
        height: H,
        roi,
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

pub fn scenarios() -> Vec<Scenario> {
    let spin = Animation::linear(0.8).repeat_forever(false);
    let mut v = Vec::new();

    // (a)/(b) Waiting for the model / generating: `Spinner` rotates (linear 0.8 s forever).
    let mut s = scenario(
        "meeting_generating_spinner",
        PROCESSING_ROI,
        1.6,
        vec![],
        vec![spin],
        pane(state(true, progress(ProcessingStage::Summarize, 2, 2), false)),
    );
    s.period = Some(0.8);
    s.note = "auto summary after a recording: summarize 2/2 while the model loads and generates";
    v.push(s);

    // (d) Regenerate over an existing summary: single-step progress, only the stage title.
    let mut s = scenario(
        "meeting_regenerate_spinner",
        PROCESSING_ROI,
        1.6,
        vec![],
        vec![spin],
        pane(state(true, progress(ProcessingStage::Summarize, 1, 1), true)),
    );
    s.period = Some(0.8);
    s.note = "regenerate over an existing summary: the processing state replaces the editor";
    v.push(s);

    // (c) Stage advance transcribe 1/2 → summarize 2/2: the step block re-keyed by `progress.step`
    // (asymmetric move + opacity transition) under spring(0.45, 0.85); dots spring(0.4, 0.85).
    let st = state(true, progress(ProcessingStage::Transcribe, 1, 2), false);
    let p2 = st.progress.clone();
    v.push(scenario(
        "meeting_processing_step",
        PROCESSING_ROI,
        0.9,
        vec![(0.0, Step::Run("progress → summarize 2/2", Rc::new(move || p2.set(progress(ProcessingStage::Summarize, 2, 2)))))],
        vec![Animation::spring(0.45, 0.85), Animation::spring(0.4, 0.85), spin],
        pane(st),
    ));

    // Generation finished: processing → ready (no animation in Swift: the pane swaps).
    let st = state(true, progress(ProcessingStage::Summarize, 2, 2), false);
    let (pr, sm) = (st.processing.clone(), st.summary.clone());
    v.push(scenario(
        "meeting_generation_done",
        Rect::new(536.0, 80.0, 464.0, 560.0),
        0.6,
        vec![(0.0, Step::Run("summary saved, processing ends", Rc::new(move || {
            sm.set(true);
            pr.set(false);
        })))],
        vec![Animation::ease_in_out(1.5).repeat_forever(true), Animation::linear(1.3).repeat_forever(false)],
        pane(st),
    ));

    // Ready: the summary label's sparkle `softPulse` (easeInOut 1.5 s autoreversing).
    let mut s = scenario(
        "meeting_ready_pulse",
        LABEL_ROI,
        3.2,
        vec![],
        vec![Animation::ease_in_out(1.5).repeat_forever(true)],
        pane(state(false, None, true)),
    );
    s.period = Some(3.0);
    v.push(s);

    // The skeleton's shimmer sweep (linear 1.3 s forever) while the editor settles.
    let mut s = scenario(
        "meeting_skeleton_shimmer",
        Rect::new(0.0, 0.0, 420.0, 360.0),
        2.6,
        vec![],
        vec![Animation::linear(1.3).repeat_forever(false)],
        || {
            ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
            summary_skeleton().padding(16.0).frame(FrameSpec::fixed(420.0, 360.0).alignment(Alignment::TOP_LEADING))
        },
    );
    s.width = 420.0;
    s.height = 360.0;
    s.period = Some(1.3);
    v.push(s);
    v
}
