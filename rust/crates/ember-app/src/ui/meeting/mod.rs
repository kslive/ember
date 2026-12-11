//! Meeting detail screen (`native/Modules/Features/Meetings`) + `AppShell.swift`'s
//! `MeetingDetailContainer` loader. Spec: docs/rust-port/specs/03-meetings-settings.md §1-2.

pub mod details;
pub mod editor_model;
pub mod skeleton;
pub mod web_editor;

use std::cell::OnceCell;
use std::rc::Rc;

use crate::model::AppModel;
use ember_core::{Meeting, MeetingSummary, TranscriptSegment};
use ember_ui::prelude::*;

pub use details::{meeting_details_view, MeetingDetailsProps};
pub use editor_model::SummaryEditorModel;
/// `SageIntegration.isInstalled` (footer button choice).
pub use ember_platform::sage::is_installed as sage_installed;

use crate::ui::shell::ShellCtx;

thread_local! {
    static EDITOR: OnceCell<Rc<SummaryEditorModel>> = const { OnceCell::new() };
}

/// `AppModel.summaryEditor` (one app-wide instance; `onSave` → `saveEditedSummary`).
pub fn editor(model: &Rc<AppModel>) -> Rc<SummaryEditorModel> {
    EDITOR.with(|cell| {
        cell.get_or_init(|| {
            let e = SummaryEditorModel::new();
            let weak = Rc::downgrade(model);
            e.set_on_save(move |id, md| {
                if let Some(m) = weak.upgrade() {
                    m.save_edited_summary(id, md);
                }
            });
            e
        })
        .clone()
    })
}

/// `MeetingDetailContainer`: loads transcript + summary only when the selection or
/// `model.revision` changes (`.task(id: "\(id)#\(revision)")`), then opens the editor.
/// The caller applies `.id(meeting.id)`.
pub fn meeting_detail_container(ctx: &ShellCtx, meeting: Meeting) -> View {
    let ctx = ctx.clone();
    stateful(move |scope| {
        let segments: State<Rc<[TranscriptSegment]>> = scope.state(|| Rc::from(Vec::new()));
        let summary: State<Option<MeetingSummary>> = scope.state(|| None);
        let model = ctx.model.clone();
        let editor = editor(&model);
        let id = meeting.id.clone();
        let task_key = format!("{}#{}", id, model.revision());
        let props = MeetingDetailsProps {
            language: ctx.locale.with(|l| l.language),
            default_template_id: ctx.settings.with(|s| s.summary_template_id().to_string()),
            export_folder_path: ctx.settings.with(|s| s.export_folder_path().to_string()),
            templates: ctx.templates.templates(),
            editor: editor.clone(),
            meeting: meeting.clone(),
            segments: segments.get(),
            summary: summary.get(),
            is_processing: model.is_processing(&id),
            progress: model.processing_stage(&id),
            sage_installed: sage_installed(),
            on_regenerate: {
                let (m, id) = (model.clone(), id.clone());
                Rc::new(move || m.regenerate(&id))
            },
            on_rename: {
                let (m, id) = (model.clone(), id.clone());
                Rc::new(move |t: String| m.rename(&id, &t))
            },
            on_template_change: {
                let (m, id) = (model.clone(), id.clone());
                Rc::new(move |t: String| m.set_meeting_template(&id, &t))
            },
        };
        let (m, mtg) = (model.clone(), meeting.clone());
        meeting_details_view(props).task(task_key, move || {
            segments.set(m.transcript(&mtg.id).into());
            let s = m.summary(&mtg.id);
            summary.set(s.clone());
            if let Some(s) = s.filter(|s| !s.markdown.is_empty()) {
                editor.open(&mtg.id, &s.markdown, m.exported_summary_url(&mtg));
            }
        })
    })
}
