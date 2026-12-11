//! Summary tab (Ember 2.0): where summaries are made (local / cloud, `cloud.rs`), the automatic
//! summary toggle, the local models and the summary template.

use std::collections::HashMap;

use ember_core::models::{ModelDownloadState, SummaryCatalog, SummaryModelSpec};
use ember_core::toast::ToastTone;
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::PendingModelDelete;
use super::components::*;

pub(crate) fn summary_tab(cx: &Ctx) -> Vec<View> {
    let mut out = super::cloud::cloud_section(cx);
    let auto = store_bool(cx, |s| s.auto_summary(), |s, v| s.set_auto_summary(v));
    out.push(group(views![row(&cx.t("settings2.autoSummary"), Some(&cx.t("settings2.autoSummary.desc")), ember_toggle(auto))]));
    out.push(section_title(&cx.t("settings2.group.localModels")).padding_edges(Edges::TOP, 10.0));
    let states = cx.deps.backend.summary_states();
    let selected = cx.deps.settings.with(|s| s.summary_model_id().to_string());
    for g in summary_groups() {
        out.push(caption(&cx.t(g.title_key), 0.0).padding_edges(Edges::TOP, 4.0));
        for m in g.models {
            out.push(model_card(cx, m, &states, &selected));
        }
    }
    out.push(template_section(cx));
    out
}

fn model_card(cx: &Ctx, m: &'static SummaryModelSpec, states: &HashMap<String, ModelDownloadState>, selected: &str) -> View {
    let st = states.get(m.id).cloned().unwrap_or(ModelDownloadState::Absent);
    let card_state = ModelCardState::from(&st, m.id == selected);
    let size = format!("{} {}", m.size_mb, cx.size_unit());
    let meta = format!("{size} · {} {}", m.context_tokens, cx.t("model.tokens"));
    let action = {
        let cx = cx.clone();
        move || model_action(&cx, m.id)
    };
    let card = EmberModelCard::new(m.display_name, &summary_model_desc(cx.language(), m), &meta, card_state, cx.language(), action)
        .badge(cx.badge_text(m.badge).as_deref())
        .total_mb(m.size_mb)
        .error_text(failed_text(Some(&st)).as_deref());
    let delete = is_deletable(card_state).then(|| {
        delete_link(cx, PendingModelDelete {
            name: m.display_name.into(),
            size,
            is_whisper: false,
            id: m.id.into(),
            repo_id: m.repo_id.into(),
        })
    });
    VStack::new(views![card, delete]).alignment(HAlign::Trailing).spacing(4.0).into_view()
}

/// Ready → select; absent/failed → select + download; downloading → cancel.
fn model_action(cx: &Ctx, id: &str) {
    let b = &cx.deps.backend;
    let repo = SummaryCatalog::spec(id).map(|s| s.repo_id);
    match b.summary_states().get(id).cloned().unwrap_or(ModelDownloadState::Absent) {
        ModelDownloadState::Ready => cx.deps.settings.update(|s| s.set_summary_model_id(id)),
        ModelDownloadState::Absent | ModelDownloadState::Failed(_) => {
            cx.deps.settings.update(|s| s.set_summary_model_id(id));
            if let Some(repo) = repo {
                b.start_summary_download(id, repo);
            }
        }
        ModelDownloadState::Downloading(_) => {
            if let Some(repo) = repo {
                b.cancel_summary_download(id, repo);
            }
        }
    }
}

/// Summary template picker + the Templates folder (open / import / restore).
fn template_section(cx: &Ctx) -> View {
    let b = &cx.deps.backend;
    let set = cx.deps.settings.clone();
    let (reveal, restore) = (b.clone(), b.clone());
    let import = {
        let cx = cx.clone();
        move || import_template(&cx)
    };
    let controls = VStack::new(views![
        template_picker_field(
            String::new(),
            b.templates(),
            cx.deps.settings.with(|s| s.summary_template_id().to_string()),
            move |id| set.update(|s| s.set_summary_template_id(id)),
        ),
        HStack::new(views![
            EmberButton::new(cx.t("settings.template.open"), move || reveal.reveal_templates_folder())
                .kind(EmberButtonKind::Secondary)
                .height(30.0),
            EmberButton::new(cx.t("common.import"), import).kind(EmberButtonKind::Secondary).height(30.0),
            EmberButton::new(cx.t("settings.template.restore"), move || restore.restore_standard_templates())
                .kind(EmberButtonKind::Secondary)
                .height(30.0),
            Spacer::new(),
        ])
        .spacing(8.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(10.0)
    .into_view();
    section(
        &cx.t("settings.template.title"),
        views![block_row(&cx.t("settings.template.picker"), Some(&cx.t("settings2.template.desc")), controls)],
    )
}

/// Import only ADDS to the library — never changes the global default.
fn import_template(cx: &Ctx) {
    let b = &cx.deps.backend;
    let Some(path) = b.choose_path(false, None) else { return };
    if b.import_template(&path) {
        b.show_toast(cx.t("settings.template.imported"), ToastTone::Good);
    } else {
        b.show_toast(cx.t("settings.template.importFailed"), ToastTone::Error);
    }
}
