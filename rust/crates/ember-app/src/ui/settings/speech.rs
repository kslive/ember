//! Speech tab (Ember 2.0): recognition language + the on-device recognition models
//! (TinyASR, GigaAM). Whisper is gone in 2.0.

use ember_core::TinyASRLanguage;
use ember_core::models::{ModelDownloadState, TranscriptionCatalog, TranscriptionEngine, TranscriptionModelSpec};
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::PendingModelDelete;
use super::components::*;

pub(crate) fn speech_tab(cx: &Ctx) -> Vec<View> {
    let states = cx.deps.backend.transcription_states();
    let selected = cx.deps.settings.with(|s| s.whisper_model_id().to_string());
    let mut out = vec![group(views![language_row(cx, &selected)])];
    out.push(section_title(&cx.t("settings2.group.speechModels")).padding_edges(Edges::TOP, 10.0));
    for g in TranscriptionCatalog::groups() {
        out.push(model_group_label(cx, g.title_key));
        for m in g.models {
            out.push(model_card(cx, m, &states, &selected));
        }
    }
    out
}

/// «Язык речи»: only TinyASR takes a language; GigaAM is Russian-only.
fn language_row(cx: &Ctx, selected: &str) -> View {
    let label = cx.t("settings.tinyasr.language");
    if TranscriptionCatalog::engine(selected) == Some(TranscriptionEngine::GigaAM) {
        return row(&label, Some(&cx.t("settings2.gigaam.ruOnly")), EmptyView::new());
    }
    let (g, s) = (cx.deps.settings.clone(), cx.deps.settings.clone());
    let selection = Binding::new(move || g.with(|st| st.tiny_asr_language()), move |v| s.update(|st| st.set_tiny_asr_language(v)));
    let options = TinyASRLanguage::ALL_CASES
        .iter()
        .map(|&l| (l, cx.t(&format!("settings.tinyasr.language.{}", l.raw_value()))))
        .collect();
    row(
        &label,
        Some(&cx.t("settings2.speechLanguage.desc")),
        Picker::menu(selection, options).accessibility_label(&label).fixed_size().hover_cursor(),
    )
}

/// Short 2.0 group heading for a catalog group (falls back to the catalog title).
fn model_group_label(cx: &Ctx, title_key: &str) -> View {
    caption(&cx.t(speech_group_key(title_key)), 0.0).padding_edges(Edges::TOP, 4.0)
}

fn model_card(
    cx: &Ctx,
    m: &'static TranscriptionModelSpec,
    states: &std::collections::HashMap<String, ModelDownloadState>,
    selected: &str,
) -> View {
    let st = states.get(m.id).cloned().unwrap_or(ModelDownloadState::Absent);
    let card_state = ModelCardState::from(&st, m.id == selected);
    let size = format!("{} {}", m.size_mb, cx.size_unit());
    let action = {
        let cx = cx.clone();
        move || model_action(&cx, m.id)
    };
    let available = TranscriptionCatalog::is_available(m.id);
    let card = EmberModelCard::new(m.display_name, &speech_model_desc(cx.language(), m), &size, card_state, cx.language(), move || {
        if available {
            action()
        }
    })
    .badge(cx.badge_text(TranscriptionCatalog::badge(m)).as_deref())
    .total_mb(m.size_mb)
    .error_text(failed_text(Some(&st)).as_deref())
    .unavailable((!available).then(|| cx.t("speech.appleSiliconOnly")).as_deref());
    let delete = is_deletable(card_state).then(|| {
        delete_link(cx, PendingModelDelete {
            name: m.display_name.into(),
            size,
            is_whisper: true,
            id: m.id.into(),
            repo_id: String::new(),
        })
    });
    VStack::new(views![card, delete]).alignment(HAlign::Trailing).spacing(4.0).into_view()
}

/// Ready → select; absent/failed → select + download; downloading → cancel.
fn model_action(cx: &Ctx, id: &str) {
    let b = &cx.deps.backend;
    match b.transcription_states().get(id).cloned().unwrap_or(ModelDownloadState::Absent) {
        ModelDownloadState::Ready => cx.deps.settings.update(|s| s.set_whisper_model_id(id)),
        ModelDownloadState::Absent | ModelDownloadState::Failed(_) => {
            cx.deps.settings.update(|s| s.set_whisper_model_id(id));
            b.start_transcription_download(id);
        }
        ModelDownloadState::Downloading(_) => b.cancel_transcription_download(id),
    }
}
