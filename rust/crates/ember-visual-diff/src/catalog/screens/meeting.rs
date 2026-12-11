//! Meeting screens (owner: Meeting, T18). Contract: ../mod.rs. References: rust/tools/swiftui-ref-meeting
//! (original MeetingDetailsView / SummaryEditorModel / SummaryWebEditor / SummarySkeleton with the
//! same fixtures; render with its build.sh + run.sh, then pass
//! `--refs rust/target/Meeting/swiftui-ref-meeting`).
//!
//! The web editor itself is not compared (offscreen renders cannot capture WKWebView); the ready
//! state is diffed while the skeleton covers it (editor not ready), exactly what both sides draw.
//! The bridge is verified separately by `cargo test -p ember-app --test editor_bridge`.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ember_app::ui::meeting::skeleton::summary_skeleton;
use ember_app::ui::meeting::{meeting_details_view, MeetingDetailsProps, SummaryEditorModel};
use ember_core::{
    AccentPreset, AppLanguage, Meeting, MeetingSummary, MemoryPrefs, ProcessingProgress, ProcessingStage, SummaryTemplate,
    SummaryTemplates, ThemeManager, TranscriptSegment, TranscriptSource,
};
use ember_ui::prelude::*;

use crate::catalog::Case;

const MEETING_ID: &str = "M-FIXTURE";
const MARKDOWN: &str = "# Планёрка\n\n> [!tip] Итог\n> Релиз 1.7.1 в пятницу.\n\n## Задачи\n- [ ] Регрессия macOS 26";

fn setup() {
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
}

fn meeting(lang: AppLanguage) -> Meeting {
    let created = SystemTime::UNIX_EPOCH + Duration::from_secs(1_784_109_600);
    Meeting {
        id: MEETING_ID.into(),
        title: if lang == AppLanguage::Ru { "Планёрка · Sprint review" } else { "Sprint review" }.into(),
        created_at: created,
        updated_at: created,
        duration_seconds: Some(2537.0),
        participant_count: Some(3),
        folder_path: None,
        template_id: String::new(),
    }
}

fn segments(lang: AppLanguage) -> Vec<TranscriptSegment> {
    let ru = [
        "Всем привет, начинаем планёрку. Сегодня обсуждаем релиз 1.7.1 и сроки.",
        "Сборка готова, осталось проверить обновление и экспорт в Obsidian.",
        "Хорошо. Кто возьмёт регрессию на macOS 26?",
        "Я возьму, к пятнице будет отчёт.",
    ];
    let en = [
        "Hi everyone, let's start. Today we discuss the 1.7.1 release and the timeline.",
        "The build is ready, we still need to check the updater and the Obsidian export.",
        "Good. Who takes the regression pass on macOS 26?",
        "I will, the report will be ready by Friday.",
    ];
    let texts = if lang == AppLanguage::Ru { ru } else { en };
    let starts = [0.0, 14.4, 75.0, 3725.0];
    let sources = [TranscriptSource::Mic, TranscriptSource::System, TranscriptSource::Unknown, TranscriptSource::Mic];
    (0..4)
        .map(|i| TranscriptSegment {
            id: format!("S{i}"),
            meeting_id: MEETING_ID.into(),
            text: texts[i].into(),
            start_seconds: starts[i],
            end_seconds: starts[i] + 10.0,
            source: sources[i],
        })
        .collect()
}

/// The reference tool seeds built-in templates in Russian (its `ember.language` = ru).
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

thread_local! {
    static EDITOR: Rc<SummaryEditorModel> = SummaryEditorModel::new();
}

fn details(lang: AppLanguage, with_segments: bool, summary: bool, processing: bool, progress: Option<ProcessingProgress>) -> View {
    setup();
    let editor = EDITOR.with(Rc::clone);
    if summary {
        editor.open(MEETING_ID, MARKDOWN, None);
    }
    meeting_details_view(MeetingDetailsProps {
        language: lang,
        default_template_id: SummaryTemplates::STANDARD_ID.into(),
        export_folder_path: String::new(),
        templates: templates(),
        editor,
        meeting: meeting(lang),
        segments: if with_segments { segments(lang) } else { Vec::new() }.into(),
        summary: summary.then(|| MeetingSummary { markdown: MARKDOWN.into(), ..Default::default() }),
        is_processing: processing,
        progress,
        sage_installed: ember_app::ui::meeting::sage_installed(),
        on_regenerate: Rc::new(|| {}),
        on_rename: Rc::new(|_| {}),
        on_template_change: Rc::new(|_| {}),
    })
}

pub fn cases() -> Vec<Case> {
    use AppLanguage::{En, Ru};
    vec![
        Case::new("meeting_empty_ru_dark", 1000.0, 640.0, || details(Ru, true, false, false, None)),
        Case::new("meeting_empty_en_light", 1000.0, 640.0, || details(En, true, false, false, None)).light(),
        Case::new("meeting_no_transcript_ru_dark", 900.0, 560.0, || details(Ru, false, false, false, None)),
        Case::new("meeting_processing_step_ru_dark", 1000.0, 640.0, || {
            details(Ru, false, false, true, Some(ProcessingProgress { stage: ProcessingStage::Transcribe, step: 1, total: 2 }))
        }),
        Case::new("meeting_processing_queued_en_light", 1000.0, 640.0, || {
            details(En, false, false, true, Some(ProcessingProgress { stage: ProcessingStage::Queued, step: 2, total: 3 }))
        })
        .light(),
        Case::new("meeting_generating_ru_dark", 1000.0, 640.0, || details(Ru, true, false, true, None)),
        Case::new("meeting_summary_skeleton_ru_dark", 1000.0, 640.0, || details(Ru, true, true, false, None)),
        Case::new("meeting_summary_skeleton_en_light", 1000.0, 640.0, || details(En, true, true, false, None)).light(),
        Case::new("meeting_narrow_ru_dark", 700.0, 520.0, || details(Ru, true, false, false, None)),
        Case::new("summary_skeleton_dark", 420.0, 360.0, || summary_skeleton().padding(16.0)),
    ]
}
