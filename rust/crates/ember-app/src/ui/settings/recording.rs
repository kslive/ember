//! Recording tab (Ember 2.0): calls (reminder, deferred processing), audio devices, live notes.

use ember_core::models::{ModelDownloadState, SummaryCatalog};
use ember_core::live_context_ids as live;
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;

pub(crate) fn recording_tab(cx: &Ctx) -> Vec<View> {
    let auto_summary = cx.deps.settings.with(|s| s.auto_summary());
    let (mic_uid, sys_uid) = cx.deps.settings.with(|s| (s.preferred_mic_uid().to_string(), s.preferred_system_uid().to_string()));
    let (mic_set, sys_set) = (cx.deps.settings.clone(), cx.deps.settings.clone());
    let notify = store_bool(cx, |s| s.notify_on_start(), |s, v| s.set_notify_on_start(v));
    let deferred = store_bool(cx, |s| s.deferred_processing(), |s, v| s.set_deferred_processing(v));
    let deferred_desc = cx.t(if auto_summary { "settings2.deferred.desc" } else { "settings2.deferred.needsAuto" });
    views![
        section(
            &cx.t("settings2.group.calls"),
            views![
                row(&cx.t("settings2.notifyOnStart"), Some(&cx.t("settings2.notifyOnStart.desc")), ember_toggle(notify)),
                row(&cx.t("settings2.deferred"), Some(&deferred_desc), ember_toggle(deferred).disabled(!auto_summary))
                    .opacity(if auto_summary { 1.0 } else { 0.5 }),
            ],
        ),
        section(
            &cx.t("settings.recording.devices"),
            views![VStack::new(views![
                Text::new(cx.t("settings2.devices.desc")).font(EmberType::regular(12.5)).foreground(EmberColor::TEXT2),
                HStack::new(views![
                    device_select_field(
                        cx.t("settings.recording.microphone"),
                        cx.t("settings.recording.micDefault"),
                        cx.deps.backend.audio_inputs(),
                        mic_uid,
                        move |uid| mic_set.update(|s| s.set_preferred_mic_uid(uid)),
                    ),
                    device_select_field(
                        cx.t("settings2.systemAudio"),
                        cx.t("settings2.systemDefault"),
                        cx.deps.backend.audio_outputs(),
                        sys_uid,
                        move |uid| sys_set.update(|s| s.set_preferred_system_uid(uid)),
                    ),
                ])
                .alignment(VAlign::Top)
                .spacing(12.0),
            ])
            .alignment(HAlign::Leading)
            .spacing(10.0)
            .padding_edges(Edges::VERTICAL, 13.0)
            .into_view()],
        ),
        section(&cx.t("settings2.group.live"), views![live_rows(cx)]),
    ]
}

fn overlay_models() -> Vec<&'static ember_core::models::SummaryModelSpec> {
    SummaryCatalog::ALL.iter().filter(|m| live::ALLOWED_LOCAL_IDS.contains(&m.id)).collect()
}

/// Live notes overlay: toggle + its own model route (auto / cloud / local 1.7B).
fn live_rows(cx: &Ctx) -> View {
    let has_key = {
        let b = &cx.deps.backend;
        cx.deps.settings.with(|s| match s.summary_engine(|p| b.cloud_key(p).is_some()) {
            ember_core::SummaryEngine::Cloud(p) => b.cloud_key(p).is_some(),
            ember_core::SummaryEngine::Local => false,
        })
    };
    let states = cx.deps.backend.summary_states();
    let local_ready = overlay_models().iter().any(|m| states.get(m.id) == Some(&ModelDownloadState::Ready));
    let usable = has_key || local_ready;
    let (live_overlay, route, local_id) =
        cx.deps.settings.with(|s| (s.live_overlay(), s.live_overlay_model().to_string(), s.live_overlay_local_model().to_string()));

    let detail = if !usable {
        Some(overlay_unavailable_note(cx, &states))
    } else if live_overlay {
        let route_item = |key: &str, value: &'static str, allowed: bool| {
            let st = cx.deps.settings.clone();
            SegItem::new(cx.t(key), route == value, move || {
                if allowed {
                    st.update(|s| s.set_live_overlay_model(value));
                }
            })
        };
        let local_set = cx.deps.settings.clone();
        Some(
            VStack::new(views![
                caption(&cx.t("settings2.live.model"), 0.0),
                segmented(
                    cx,
                    vec![
                        route_item("settings.overlay.model.auto", "auto", true),
                        route_item("settings.overlay.model.cloud", "cloud", has_key),
                        route_item("settings.overlay.model.local", "local", true),
                    ],
                    "seg-overlay",
                ),
                (!has_key).then(|| note(&cx.t("settings2.live.cloudNeedsKey"))),
                (route != "cloud").then(|| local_model_select_field(
                    cx.t("settings.overlay.localModel"),
                    overlay_models(),
                    local_id.clone(),
                    move |id| local_set.update(|s| s.set_live_overlay_local_model(id)),
                )),
                (route != "cloud").then(|| overlay_local_model_note(cx, &local_id, &states)),
            ])
            .alignment(HAlign::Leading)
            .spacing(8.0)
            .into_view(),
        )
    } else {
        None
    };

    let toggle = {
        let (g, s) = (cx.deps.settings.clone(), cx.deps.settings.clone());
        Binding::new(move || g.with(|st| st.live_overlay()), move |v| s.update(|st| st.set_live_overlay(v)))
    };
    VStack::new(views![
        row(
            &cx.t("settings2.live"),
            Some(&cx.t("settings2.live.desc")),
            ember_toggle(toggle).disabled(!usable).opacity(if usable { 1.0 } else { 0.45 }),
        ),
        detail.map(|d| d.padding_edges(Edges::BOTTOM, 14.0)),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .into_view()
}

fn download_button(cx: &Ctx, spec: &'static ember_core::models::SummaryModelSpec) -> View {
    let b = cx.deps.backend.clone();
    EmberButton::new(format!("{} · {}", cx.t("model.download"), spec.display_name), move || {
        b.start_summary_download(spec.id, spec.repo_id)
    })
    .kind(EmberButtonKind::Secondary)
    .height(30.0)
    .into_view()
}

fn progress_note(spec: &ember_core::models::SummaryModelSpec, p: f64) -> View {
    note(&format!("{} — {}%", spec.display_name, (p * 100.0) as i64))
}

/// Neither a cloud key nor a downloaded 1.7B: explain + offer the default 1.7B download.
fn overlay_unavailable_note(cx: &Ctx, states: &std::collections::HashMap<String, ModelDownloadState>) -> View {
    let Some(spec) = SummaryCatalog::spec(live::LOCAL_MODEL_ID) else {
        return EmptyView::new();
    };
    match states.get(spec.id) {
        Some(ModelDownloadState::Downloading(p)) => progress_note(spec, *p),
        _ => VStack::new(views![note(&cx.t("settings2.live.unavailable")), download_button(cx, spec)])
            .alignment(HAlign::Leading)
            .spacing(10.0)
            .into_view(),
    }
}

/// Inline status for the overlay's CHOSEN local model.
fn overlay_local_model_note(cx: &Ctx, id: &str, states: &std::collections::HashMap<String, ModelDownloadState>) -> View {
    let Some(spec) = SummaryCatalog::spec(id) else {
        return EmptyView::new();
    };
    match states.get(spec.id).unwrap_or(&ModelDownloadState::Absent) {
        ModelDownloadState::Ready => EmptyView::new(),
        ModelDownloadState::Downloading(p) => progress_note(spec, *p),
        _ => HStack::new(views![note(&cx.t("settings2.live.needsModel")), download_button(cx, spec)])
            .spacing(10.0)
            .into_view(),
    }
}
