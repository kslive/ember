//! Transcription / Summary tabs: model cards (download / cancel / select / delete),
//! TinyASR language, templates and the DeepSeek cloud key.

use ember_core::models::{ModelDownloadState, SummaryCatalog, TranscriptionCatalog, TranscriptionEngine};
use ember_core::toast::ToastTone;
use ember_core::TinyASRLanguage;
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;
use super::PendingModelDelete;

pub(crate) fn models_tab(cx: &Ctx, is_whisper: bool) -> Vec<View> {
    let mut out = Vec::new();
    if !is_whisper {
        let (g, s) = (cx.deps.settings.clone(), cx.deps.settings.clone());
        out.push(setting_row(
            &cx.t("settings.autoSummary"),
            Some(&cx.t("settings.autoSummary.desc")),
            ember_toggle(Binding::new(move || g.with(|st| st.auto_summary()), move |v| s.update(|st| st.set_auto_summary(v)))),
        ));
    }
    out.push(section_title(&cx.t(if is_whisper { "settings.transcription.title" } else { "settings.summary.title" })));
    let unit = cx.size_unit();
    let lang = cx.language();
    if is_whisper {
        let states = cx.deps.backend.transcription_states();
        let selected = cx.deps.settings.with(|s| s.whisper_model_id().to_string());
        for g in TranscriptionCatalog::groups() {
            out.push(model_group_label(cx, g.title_key));
            for m in g.models {
                let st = states.get(m.id).cloned().unwrap_or(ModelDownloadState::Absent);
                let card_state = ModelCardState::from(&st, m.id == selected);
                let size = format!("{} {unit}", m.size_mb);
                let action = {
                    let cx = cx.clone();
                    move || whisper_action(&cx, m.id)
                };
                let card = EmberModelCard::new(
                    m.display_name,
                    &cx.deps.locale.with(|l| l.transcription_model_description(m)),
                    &size,
                    card_state,
                    lang,
                    action,
                )
                .badge(cx.badge_text(m.badge).as_deref())
                .total_mb(m.size_mb)
                .error_text(failed_text(Some(&st)).as_deref());
                let delete = is_deletable(card_state).then(|| {
                    delete_link(cx, PendingModelDelete {
                        name: m.display_name.into(),
                        size: size.clone(),
                        is_whisper: true,
                        id: m.id.into(),
                        repo_id: String::new(),
                    })
                });
                out.push(VStack::new(views![card, delete]).alignment(HAlign::Trailing).spacing(4.0).into_view());
                if m.engine == TranscriptionEngine::TinyASR && selected == m.id {
                    out.push(tiny_asr_language_row(cx));
                }
            }
        }
    } else {
        let states = cx.deps.backend.summary_states();
        let selected = cx.deps.settings.with(|s| s.summary_model_id().to_string());
        for g in SummaryCatalog::groups() {
            out.push(model_group_label(cx, g.title_key));
            for m in g.models {
                let st = states.get(m.id).cloned().unwrap_or(ModelDownloadState::Absent);
                let card_state = ModelCardState::from(&st, m.id == selected);
                let size = format!("{} {unit}", m.size_mb);
                let desc = m.note_key.map(|k| cx.t(k) + " · ").unwrap_or_default()
                    + &cx.t_args("model.ramHint", &[("g", &m.ram_hint_gb.to_string())]);
                let meta = format!("{size} · {} {}", m.context_tokens, cx.t("model.tokens"));
                let action = {
                    let cx = cx.clone();
                    move || summary_action(&cx, m.id)
                };
                let card = EmberModelCard::new(m.display_name, &desc, &meta, card_state, lang, action)
                    .badge(cx.badge_text(m.badge).as_deref())
                    .total_mb(m.size_mb)
                    .error_text(failed_text(Some(&st)).as_deref());
                let delete = is_deletable(card_state).then(|| {
                    delete_link(cx, PendingModelDelete {
                        name: m.display_name.into(),
                        size: size.clone(),
                        is_whisper: false,
                        id: m.id.into(),
                        repo_id: m.repo_id.into(),
                    })
                });
                out.push(VStack::new(views![card, delete]).alignment(HAlign::Trailing).spacing(4.0).into_view());
            }
        }
        out.extend(template_section(cx));
        out.extend(deepseek_section(cx));
    }
    out
}

fn is_deletable(s: ModelCardState) -> bool {
    matches!(s, ModelCardState::Ready | ModelCardState::Selected)
}

/// Small mono sub-heading between model groups.
fn model_group_label(cx: &Ctx, key: &str) -> View {
    caption(&cx.t(key), 1.2).padding_edges(Edges::TOP, 6.0)
}

/// Small trailing "Delete" link under a downloaded model card.
fn delete_link(cx: &Ctx, pd: PendingModelDelete) -> View {
    let pending = cx.vs.pending_delete.clone();
    Button::new(
        move || pending.set(Some(pd.clone())),
        Text::new(cx.t("settings.model.delete"))
            .font(EmberType::regular(12.0))
            .foreground(EmberColor::TEXT3)
            .content_shape(Rectangle::new()),
    )
    .button_style(press_style(None))
    .hover_cursor()
    .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::TRAILING))
}

fn whisper_action(cx: &Ctx, id: &str) {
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

fn summary_action(cx: &Ctx, id: &str) {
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

fn tiny_asr_language_row(cx: &Ctx) -> View {
    let label = cx.t("settings.tinyasr.language");
    let (g, s) = (cx.deps.settings.clone(), cx.deps.settings.clone());
    let selection = Binding::new(move || g.with(|st| st.tiny_asr_language()), move |v| s.update(|st| st.set_tiny_asr_language(v)));
    let options = TinyASRLanguage::ALL_CASES
        .iter()
        .map(|&l| (l, cx.t(&format!("settings.tinyasr.language.{}", l.raw_value()))))
        .collect();
    setting_row(&label, None, Picker::menu(selection, options).accessibility_label(&label).fixed_size().hover_cursor())
}

/// Summary template picker + the Templates folder (open / import / restore).
fn template_section(cx: &Ctx) -> Vec<View> {
    let b = &cx.deps.backend;
    let set = cx.deps.settings.clone();
    let (reveal, restore) = (b.clone(), b.clone());
    let import = {
        let cx = cx.clone();
        move || import_template(&cx)
    };
    views![
        section_title(&cx.t("settings.template.title")).padding_edges(Edges::TOP, 14.0),
        card(views![VStack::new(views![
            desc_text(&cx.t("settings.template.desc")).line_spacing(3.0),
            template_picker_field(
                cx.t("settings.template.picker"),
                b.templates(),
                cx.deps.settings.with(|s| s.summary_template_id().to_string()),
                move |id| set.update(|s| s.set_summary_template_id(id)),
            ),
            HStack::new(views![
                EmberButton::new(cx.t("settings.template.open"), move || reveal.reveal_templates_folder())
                    .kind(EmberButtonKind::Secondary)
                    .height(34.0),
                EmberButton::new(cx.t("common.import"), import).kind(EmberButtonKind::Secondary).height(34.0),
                EmberButton::new(cx.t("settings.template.restore"), move || restore.restore_standard_templates())
                    .kind(EmberButtonKind::Secondary)
                    .height(34.0),
                Spacer::new(),
            ])
            .spacing(8.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(12.0)]),
    ]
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

/// Optional DeepSeek cloud path: key in the secret store; model picked from GET /models.
fn deepseek_section(cx: &Ctx) -> Vec<View> {
    let vs = &cx.vs;
    let body: View = if vs.deepseek_has_key.get() {
        let models = vs.deepseek_models.get();
        let delete = {
            let cx = cx.clone();
            move || {
                cx.deps.backend.delete_deepseek_key();
                cx.deps.settings.update(|s| s.set_deepseek_model(""));
                cx.vs.deepseek_has_key.set(false);
                cx.vs.deepseek_models.set(Vec::new());
                cx.vs.deepseek_error.set(None);
                cx.vs.deepseek_list_failed.set(false);
            }
        };
        let model_row = if !models.is_empty() {
            let current = cx.deps.settings.with(|s| s.deepseek_model().to_string());
            let shown = if current.is_empty() { models.first().cloned().unwrap_or_else(|| "—".into()) } else { current };
            let set = cx.deps.settings.clone();
            let items_models = models.clone();
            Some(
                HStack::new(views![
                    Text::new(cx.t("settings.deepseek.model")).font(EmberType::regular(13.0)).foreground(EmberColor::TEXT2),
                    Menu::new(MenuLabel::text(&shown).font(EmberType::mono(12.5)).color(EmberColor::TEXT), move || {
                        items_models
                            .iter()
                            .map(|m| {
                                let (set, m2) = (set.clone(), m.clone());
                                MenuItem::action(m, move || set.update(|s| s.set_deepseek_model(m2.clone())))
                            })
                            .collect()
                    })
                    .menu_style(MenuStyle::BorderlessButton)
                    .fixed_size()
                    .hover_cursor(),
                ])
                .spacing(10.0)
                .into_view(),
            )
        } else if vs.deepseek_list_failed.get() {
            Some(Text::new(cx.t("settings.deepseek.unavailable")).font(EmberType::regular(12.5)).foreground(EmberColor::WARN).into_view())
        } else {
            None
        };
        Group::new(views![
            HStack::new(views![
                Text::new("••••••••").font(EmberType::mono(13.0)).foreground(EmberColor::TEXT2),
                Text::new(cx.t("settings.deepseek.valid")).font(EmberType::regular(12.5)).foreground(EmberColor::GOOD),
                Spacer::new(),
                EmberButton::new(cx.t("settings.deepseek.delete"), delete).kind(EmberButtonKind::Secondary).height(30.0),
            ])
            .spacing(10.0),
            model_row,
        ])
    } else {
        let checking = vs.deepseek_checking.get();
        let draft_empty = vs.deepseek_draft.with(|d| trim_whitespaces(d).is_empty());
        let save = {
            let cx = cx.clone();
            move || save_deepseek_key(&cx)
        };
        Group::new(views![
            HStack::new(views![
                SecureField::new(&cx.t("settings.deepseek.placeholder"), vs.deepseek_draft.binding())
                    .font(EmberType::mono(13.0))
                    .foreground(EmberColor::TEXT)
                    .padding_edges(Edges::HORIZONTAL, 12.0)
                    .height(36.0)
                    .max_width_infinity()
                    .background(EmberColor::SURFACE)
                    .overlay(RoundedRectangle::new(9.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
                    .clip_shape(RoundedRectangle::new(9.0)),
                EmberButton::new(
                    cx.t(if checking { "settings.deepseek.checking" } else { "settings.deepseek.save" }),
                    save,
                )
                .kind(EmberButtonKind::Primary)
                .height(36.0)
                .into_view()
                .disabled(checking || draft_empty),
            ])
            .spacing(10.0),
            vs.deepseek_error.get().map(|err| Text::new(err)
                .font(EmberType::regular(12.5))
                .foreground(EmberColor::REC)
                .fixed_size_axes(false, true)),
        ])
    };
    let mut c = card(views![VStack::new(views![body, note(&cx.t("settings.deepseek.desc"))])
        .alignment(HAlign::Leading)
        .spacing(12.0)]);
    {
        let cx2 = cx.clone();
        c = c.on_appear(move || refresh_deepseek(&cx2));
    }
    views![section_title(&cx.t("settings.deepseek.title")), c]
}

/// Validates the key by fetching ITS model list; only a working key is stored.
fn save_deepseek_key(cx: &Ctx) {
    let key = cx.vs.deepseek_draft.with(|d| trim_whitespaces(d));
    if key.is_empty() || cx.vs.deepseek_checking.get() {
        return;
    }
    cx.vs.deepseek_checking.set(true);
    cx.vs.deepseek_error.set(None);
    let cx2 = cx.clone();
    let k = key.clone();
    cx.deps.backend.list_deepseek_models(
        key,
        Box::new(move |r| {
            cx2.vs.deepseek_checking.set(false);
            match r {
                Ok(models) => {
                    cx2.deps.backend.set_deepseek_key(&k);
                    let first = models.first().cloned().unwrap_or_default();
                    cx2.deps.settings.update(|s| s.set_deepseek_model(first));
                    cx2.vs.deepseek_models.set(models);
                    cx2.vs.deepseek_has_key.set(true);
                    cx2.vs.deepseek_draft.set(String::new());
                    cx2.vs.deepseek_list_failed.set(false);
                }
                Err(()) => cx2.vs.deepseek_error.set(Some(cx2.t("settings.deepseek.invalid"))),
            }
        }),
    );
}

fn refresh_deepseek(cx: &Ctx) {
    let cx = cx.clone();
    cx.deps.backend.clone().load_deepseek_key(Box::new(move |key| {
        cx.vs.deepseek_has_key.set(key.is_some());
        let Some(key) = key else { return };
        let cx2 = cx.clone();
        cx.deps.backend.list_deepseek_models(
            key,
            Box::new(move |r| match r {
                Ok(models) => {
                    cx2.vs.deepseek_models.set(models);
                    cx2.vs.deepseek_list_failed.set(false);
                }
                Err(()) => {
                    cx2.vs.deepseek_models.set(Vec::new());
                    cx2.vs.deepseek_list_failed.set(true);
                }
            }),
        );
    }));
}
