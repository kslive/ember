//! «Где делать саммари»: local / DeepSeek / GLM (Ember 2.0). One segmented control picks the
//! summary engine (`ember.summaryEngine`); a cloud choice shows that provider's key + model.
//! Keys go to the SecretStore through [`SettingsBackend`]; only a key that lists models is saved.

use ember_core::{CloudProvider, CloudRegion, SummaryEngine};
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;

/// Why "Verify & save" / the model refresh failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudKeyError {
    /// The provider rejected the key (HTTP 401/403 in every region).
    Invalid,
    /// Network / server trouble: the key may be fine.
    Unreachable,
}

/// Pinned initial state of one provider's key form (previews / visual diff).
#[derive(Clone, Debug)]
pub struct CloudPreview {
    pub provider: CloudProvider,
    pub draft: String,
    pub error: Option<CloudKeyError>,
}

/// `@State` of one provider's form.
#[derive(Clone)]
pub(crate) struct ProviderState {
    draft: State<String>,
    checking: State<bool>,
    error: State<Option<CloudKeyError>>,
    has_key: State<bool>,
    models: State<Vec<String>>,
    list_failed: State<bool>,
}

/// `@State` of the section: one form per provider.
#[derive(Clone)]
pub(crate) struct CloudState {
    deepseek: ProviderState,
    glm: ProviderState,
}

impl CloudState {
    pub fn new(scope: &mut Scope, preview: Option<&CloudPreview>) -> CloudState {
        let mut make = |p: CloudProvider| {
            let pin = preview.filter(|c| c.provider == p);
            ProviderState {
                draft: scope.state(|| pin.map(|c| c.draft.clone()).unwrap_or_default()),
                checking: scope.state(|| false),
                error: scope.state(|| pin.and_then(|c| c.error)),
                has_key: scope.state(|| false),
                models: scope.state(Vec::new),
                list_failed: scope.state(|| false),
            }
        };
        CloudState { deepseek: make(CloudProvider::DeepSeek), glm: make(CloudProvider::Glm) }
    }

    fn of(&self, p: CloudProvider) -> &ProviderState {
        match p {
            CloudProvider::DeepSeek => &self.deepseek,
            CloudProvider::Glm => &self.glm,
        }
    }
}

/// Where Ember sends the transcript (one short sentence).
fn vendor(p: CloudProvider) -> &'static str {
    match p {
        CloudProvider::DeepSeek => "DeepSeek",
        CloudProvider::Glm => "Z.ai (GLM)",
    }
}

fn placeholder(p: CloudProvider) -> &'static str {
    match p {
        CloudProvider::DeepSeek => "sk-…",
        CloudProvider::Glm => "API key",
    }
}

/// The engine shown as selected (resolved like the pipeline: 1.x installs without a stored
/// engine show DeepSeek once its key is known).
fn current_engine(cx: &Ctx) -> SummaryEngine {
    let cloud = &cx.vs.cloud;
    cx.deps.settings.with(|s| s.summary_engine(|p| cloud.of(p).has_key.get()))
}

/// The «Саммари» tab's cloud section: title + one card.
pub(crate) fn cloud_section(cx: &Ctx) -> Vec<View> {
    let engine = current_engine(cx);
    let items = SummaryEngine::ALL
        .iter()
        .map(|&e| {
            let label = match e {
                SummaryEngine::Local => cx.t("settings.cloud.local"),
                SummaryEngine::Cloud(p) => p.display_name().to_string(),
            };
            let set = cx.deps.settings.clone();
            SegItem::new(label, e == engine, move || set.update(|s| s.set_summary_engine(e)))
        })
        .collect();
    let body: Vec<View> = match engine {
        SummaryEngine::Local => vec![note(&cx.t("settings.cloud.localNote"))],
        SummaryEngine::Cloud(p) => vec![
            provider_form(cx, p),
            note(&cx.t_args("settings.cloud.privacy", &[("name", vendor(p))])),
        ],
    };
    let mut children = vec![segmented(cx, items, "seg-summary-engine")];
    children.extend(body);
    let mut c = card(views![VStack::new(children).alignment(HAlign::Leading).spacing(14.0)]);
    {
        let cx2 = cx.clone();
        c = c.on_appear(move || {
            for p in CloudProvider::ALL {
                refresh(&cx2, p);
            }
        });
    }
    views![section_title(&cx.t("settings.cloud.title")), c]
}

/// Key field + verify, or the saved key with its model picker.
fn provider_form(cx: &Ctx, p: CloudProvider) -> View {
    let st = cx.vs.cloud.of(p);
    if st.has_key.get() {
        let models = st.models.get();
        let delete = {
            let cx = cx.clone();
            move || delete_key(&cx, p)
        };
        let model_row = if !models.is_empty() {
            let current = cx.deps.settings.with(|s| s.cloud_model(p).to_string());
            let shown = if models.contains(&current) { current } else { models[0].clone() };
            let set = cx.deps.settings.clone();
            Some(
                HStack::new(views![
                    Text::new(cx.t("settings.cloud.model")).font(EmberType::regular(13.0)).foreground(EmberColor::TEXT2),
                    Menu::new(MenuLabel::text(&shown).font(EmberType::mono(12.5)).color(EmberColor::TEXT), move || {
                        models
                            .iter()
                            .map(|m| {
                                let (set, m2) = (set.clone(), m.clone());
                                MenuItem::action(m, move || set.update(|s| s.set_cloud_model(p, m2.clone())))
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
        } else if st.list_failed.get() {
            Some(
                Text::new(cx.t_args("settings.cloud.offline", &[("name", p.display_name())]))
                    .font(EmberType::regular(12.5))
                    .foreground(EmberColor::WARN)
                    .into_view(),
            )
        } else {
            None
        };
        let region = cx.deps.settings.with(|s| s.cloud_region(p));
        return VStack::new(views![
            HStack::new(views![
                Text::new("••••••••").font(EmberType::mono(13.0)).foreground(EmberColor::TEXT2),
                Text::new(cx.t("settings.cloud.active")).font(EmberType::regular(12.5)).foreground(EmberColor::GOOD),
                (region == CloudRegion::China)
                    .then(|| Text::new("open.bigmodel.cn").font(EmberType::mono(11.5)).foreground(EmberColor::TEXT3)),
                Spacer::new(),
                EmberButton::new(cx.t("settings.cloud.delete"), delete).kind(EmberButtonKind::Secondary).height(30.0),
            ])
            .spacing(10.0),
            model_row,
        ])
        .alignment(HAlign::Leading)
        .spacing(12.0)
        .into_view();
    }
    let checking = st.checking.get();
    let draft_empty = st.draft.with(|d| trim_whitespaces(d).is_empty());
    let save = {
        let cx = cx.clone();
        move || save_key(&cx, p)
    };
    let error = st.error.get().map(|e| {
        let text = match e {
            CloudKeyError::Invalid => cx.t("settings.cloud.invalid"),
            CloudKeyError::Unreachable => cx.t_args("settings.cloud.unreachable", &[("name", p.display_name())]),
        };
        Text::new(text).font(EmberType::regular(12.5)).foreground(EmberColor::REC).fixed_size_axes(false, true)
    });
    VStack::new(views![
        HStack::new(views![
            SecureField::new(placeholder(p), st.draft.binding())
                .font(EmberType::mono(13.0))
                .foreground(EmberColor::TEXT)
                .padding_edges(Edges::HORIZONTAL, 12.0)
                .height(36.0)
                .max_width_infinity()
                .background(EmberColor::SURFACE)
                .overlay(RoundedRectangle::new(9.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
                .clip_shape(RoundedRectangle::new(9.0))
                .id(("cloud-key-field", p.id())),
            EmberButton::new(cx.t(if checking { "settings.cloud.checking" } else { "settings.cloud.save" }), save)
                .kind(EmberButtonKind::Primary)
                .height(36.0)
                .into_view()
                .disabled(checking || draft_empty),
        ])
        .spacing(10.0),
        error,
    ])
    .alignment(HAlign::Leading)
    .spacing(10.0)
    .into_view()
}

/// Validates the key by fetching ITS model list (GLM: Z.ai, then BigModel China); only a
/// working key is stored, and saving makes that provider the summary engine.
fn save_key(cx: &Ctx, p: CloudProvider) {
    let st = cx.vs.cloud.of(p).clone();
    let key = st.draft.with(|d| trim_whitespaces(d));
    if key.is_empty() || st.checking.get() {
        return;
    }
    st.checking.set(true);
    st.error.set(None);
    let cx2 = cx.clone();
    let k = key.clone();
    cx.deps.backend.check_cloud_key(
        p,
        key,
        Box::new(move |r| {
            st.checking.set(false);
            match r {
                Ok((region, models)) => {
                    cx2.deps.backend.set_cloud_key(p, &k);
                    let first = models.first().cloned().unwrap_or_default();
                    cx2.deps.settings.update(|s| {
                        s.set_cloud_region(p, region);
                        s.set_cloud_model(p, first);
                        s.set_summary_engine(SummaryEngine::Cloud(p));
                    });
                    st.models.set(models);
                    st.has_key.set(true);
                    st.draft.set(String::new());
                    st.list_failed.set(false);
                }
                Err(e) => st.error.set(Some(e)),
            }
        }),
    );
}

fn delete_key(cx: &Ctx, p: CloudProvider) {
    cx.deps.backend.delete_cloud_key(p);
    cx.deps.settings.update(|s| {
        s.set_cloud_model(p, "");
        s.set_cloud_region(p, CloudRegion::Global);
    });
    let st = cx.vs.cloud.of(p);
    st.has_key.set(false);
    st.models.set(Vec::new());
    st.error.set(None);
    st.list_failed.set(false);
}

fn refresh(cx: &Ctx, p: CloudProvider) {
    let cx = cx.clone();
    cx.deps.backend.clone().load_cloud_key(
        p,
        Box::new(move |key| {
            let st = cx.vs.cloud.of(p).clone();
            st.has_key.set(key.is_some());
            let Some(key) = key else { return };
            let region = cx.deps.settings.with(|s| s.cloud_region(p));
            cx.deps.backend.list_cloud_models(
                p,
                key,
                region,
                Box::new(move |r| match r {
                    Ok(models) => {
                        st.models.set(models);
                        st.list_failed.set(false);
                    }
                    Err(_) => {
                        st.models.set(Vec::new());
                        st.list_failed.set(true);
                    }
                }),
            );
        }),
    );
}
