//! Settings (Ember 2.0 redesign of 1.7.1 `SettingsView.swift`): six tabs, the sliding tab/segment
//! highlight (matched geometry) and the model-delete confirm dialog.
//!
//! Every side effect goes through [`SettingsBackend`]: the app uses [`SettingsDeps::from_ctx`]
//! (AppModel / UpdaterModel / TemplateStore / platform), the visual-diff catalog feeds fixtures.

mod backend;
mod cloud;
mod components;
mod general;
mod integrations;
pub mod mcp;
pub mod preview;
mod recording;
mod speech;
mod summary;
mod updates;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ember_core::models::ModelDownloadState;
use ember_core::summary_templates::SummaryTemplate;
use ember_core::toast::ToastTone;
use ember_core::{CloudProvider, CloudRegion, LocaleManager, SettingsStore, ThemeManager};
use ember_design::prelude::*;
use ember_ui::prelude::*;

pub use backend::AppBackend;
pub use ember_platform::calendar::Access as CalendarAccess;
pub use cloud::{CloudKeyError, CloudPreview};
pub use ember_updater::{UpdateRelease, UpdaterPhase};

use components::Ctx;
pub(crate) use components::{speech_group_key, speech_model_desc, summary_groups, summary_model_desc};

/// One selectable audio device (`AudioDeviceInfo` uid + name).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeviceOption {
    pub uid: String,
    pub name: String,
}

/// `check_cloud_key` completion: the working region + that key's model list.
pub type KeyCheckDone = Box<dyn FnOnce(Result<(CloudRegion, Vec<String>), CloudKeyError>)>;

/// Everything Settings and Onboarding read or do outside their own `@State`.
pub trait SettingsBackend {
    // TranscriptionService / SummaryService (via AppModel)
    fn transcription_states(&self) -> HashMap<String, ModelDownloadState>;
    fn summary_states(&self) -> HashMap<String, ModelDownloadState>;
    fn start_transcription_download(&self, id: &str);
    fn cancel_transcription_download(&self, id: &str);
    fn cancel_all_transcription_downloads(&self);
    fn delete_transcription_model(&self, id: &str);
    fn start_summary_download(&self, id: &str, repo_id: &str);
    fn cancel_summary_download(&self, id: &str, repo_id: &str);
    fn cancel_all_summary_downloads(&self);
    fn delete_summary_model(&self, id: &str, repo_id: &str);
    /// `onToast` (AppModel.showToast).
    fn show_toast(&self, text: String, tone: ToastTone);
    // UpdaterService
    fn updater_phase(&self) -> UpdaterPhase;
    fn auto_update(&self) -> bool;
    fn set_auto_update(&self, on: bool);
    fn check_now(&self);
    fn update(&self);
    fn restart(&self);
    /// `CFBundleShortVersionString`.
    fn app_version(&self) -> String;
    // TemplateStore
    fn templates(&self) -> Vec<SummaryTemplate>;
    fn reveal_templates_folder(&self);
    fn import_template(&self, from: &Path) -> bool;
    fn restore_standard_templates(&self);
    // AudioDevicesModel
    fn audio_inputs(&self) -> Vec<DeviceOption>;
    fn audio_outputs(&self) -> Vec<DeviceOption>;
    // SecretStore cloud keys + CloudClient (DeepSeek / GLM)
    /// Cached "`provider` has a key" view: never blocks the main thread (the first read
    /// returns `None` until the background load lands, then invalidates).
    fn cloud_key(&self, provider: CloudProvider) -> Option<String>;
    /// Fresh read of the key off the main thread; `done` runs on the main thread.
    fn load_cloud_key(&self, provider: CloudProvider, done: Box<dyn FnOnce(Option<String>)>);
    fn set_cloud_key(&self, provider: CloudProvider, key: &str);
    /// Deletes the key (and the provider's stored model / region).
    fn delete_cloud_key(&self, provider: CloudProvider);
    /// "Verify & save": `CloudClient::validate_key` (GLM also tries the China region);
    /// `done(region, models)` runs on the main thread.
    fn check_cloud_key(
        &self,
        provider: CloudProvider,
        key: String,
        done: KeyCheckDone,
    );
    /// `CloudClient::list_models` for a stored key; `done` runs on the main thread.
    fn list_cloud_models(
        &self,
        provider: CloudProvider,
        key: String,
        region: CloudRegion,
        done: Box<dyn FnOnce(Result<Vec<String>, CloudKeyError>)>,
    );
    // LaunchAtLogin (SMAppService status = XPC: always off the main thread)
    /// `(LaunchAtLogin.isEnabled, LaunchAtLogin.needsApproval)`; `done` runs on the main thread.
    fn load_launch_at_login(&self, done: Box<dyn FnOnce(bool, bool)>);
    /// `LaunchAtLogin.setEnabled(on)`, then the ACTUAL `(isEnabled, needsApproval)` on the main thread.
    fn set_launch_at_login(&self, on: bool, done: Box<dyn FnOnce(bool, bool)>);
    fn open_login_items_settings(&self);
    // CalendarTitles
    /// `CalendarTitles.accessStatus()`; `done` runs on the main thread.
    fn load_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>);
    /// `requestAccess()` when still undetermined, then `accessStatus()`; `done` runs on the main thread.
    fn request_calendar_access(&self, done: Box<dyn FnOnce(CalendarAccess)>);
    fn open_calendar_privacy(&self);
    // Files
    /// `NSOpenPanel` (folder when `directory`, else one `.md` file).
    fn choose_path(&self, directory: bool, prompt: Option<String>) -> Option<PathBuf>;
    /// `Application Support/Ember` (holds `ember.sqlite`).
    fn data_path(&self) -> String;
    fn open_data_folder(&self);
    /// Re-opens the full-window «Что нового в 2.0» showcase (`UpdaterModel::show_whats_new`).
    fn show_whats_new(&self);
    /// Puts `text` on the general pasteboard (MCP connection snippets). Previews/tests override it.
    fn copy_text(&self, text: &str) {
        ember_platform::pasteboard::set_string(text);
    }
}

/// Environment objects + backend for Settings / Onboarding.
#[derive(Clone)]
pub struct SettingsDeps {
    pub locale: State<LocaleManager>,
    pub theme: State<ThemeManager>,
    pub settings: State<SettingsStore>,
    pub backend: Rc<dyn SettingsBackend>,
}

impl SettingsDeps {
    pub fn from_ctx(ctx: &crate::lifecycle::AppContext) -> SettingsDeps {
        SettingsDeps {
            locale: ctx.locale.clone(),
            theme: ctx.theme.clone(),
            settings: ctx.settings.clone(),
            backend: AppBackend::new(ctx.model.clone(), ctx.updater.clone(), ctx.templates.clone()),
        }
    }
}

/// Settings tabs (Ember 2.0: «Общие · Запись · Речь · Саммари · Интеграции · Обновления»).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    General,
    Recording,
    Speech,
    Summary,
    Integrations,
    Updates,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::General,
        SettingsTab::Recording,
        SettingsTab::Speech,
        SettingsTab::Summary,
        SettingsTab::Integrations,
        SettingsTab::Updates,
    ];

    fn key(self) -> &'static str {
        match self {
            SettingsTab::General => "settings.tab.general",
            SettingsTab::Recording => "settings.tab.recording",
            SettingsTab::Speech => "settings2.tab.speech",
            SettingsTab::Summary => "settings.tab.summary",
            SettingsTab::Integrations => "settings2.tab.integrations",
            SettingsTab::Updates => "settings.tab.updates",
        }
    }
}

/// A downloaded model queued for deletion (confirm dialog payload).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingModelDelete {
    pub name: String,
    pub size: String,
    pub is_whisper: bool,
    pub id: String,
    pub repo_id: String,
}

/// Per-view `@State` of `SettingsView` (initial values = Swift defaults).
#[derive(Clone)]
pub(crate) struct ViewState {
    pub tab: State<SettingsTab>,
    pub calendar_access: State<CalendarAccess>,
    pub launch_at_login: State<bool>,
    pub launch_needs_approval: State<bool>,
    pub pending_delete: State<Option<PendingModelDelete>>,
    pub cloud: cloud::CloudState,
    pub tab_ns: Namespace,
    pub seg_ns: Namespace,
}

/// Initial `@State` for previews / visual diff (the Swift reference patches the same initialisers).
#[derive(Clone, Debug, Default)]
pub struct SettingsPreview {
    pub tab: Option<SettingsTab>,
    /// Pinned key form of one cloud provider.
    pub cloud: Option<CloudPreview>,
    /// Show the delete-confirm dialog for this model id.
    pub pending_delete: Option<String>,
}

/// `SettingsView(transcription:summary:onToast:)`.
pub fn settings_view(deps: &SettingsDeps) -> View {
    settings_view_with(deps, SettingsPreview::default())
}

/// [`settings_view`] with pinned initial `@State` (previews / visual diff).
pub fn settings_view_with(deps: &SettingsDeps, preview: SettingsPreview) -> View {
    let deps = deps.clone();
    let preview = Rc::new(preview);
    stateful(move |scope| {
        let p = preview.clone();
        let vs = ViewState {
            tab: scope.state(|| p.tab.unwrap_or(SettingsTab::General)),
            calendar_access: scope.state(|| CalendarAccess::NotDetermined),
            launch_at_login: scope.state(|| false),
            launch_needs_approval: scope.state(|| false),
            pending_delete: scope.state(|| p.pending_delete.as_deref().and_then(|id| pending_for(&deps, id))),
            cloud: cloud::CloudState::new(scope, p.cloud.as_ref()),
            tab_ns: scope.namespace(),
            seg_ns: scope.namespace(),
        };
        body(&Ctx { deps: deps.clone(), vs })
    })
}

fn pending_for(deps: &SettingsDeps, id: &str) -> Option<PendingModelDelete> {
    let unit = components::size_unit(deps.locale.with(|l| l.language));
    if let Some(m) = ember_core::models::TranscriptionCatalog::spec(id) {
        return Some(PendingModelDelete {
            name: m.display_name.into(),
            size: format!("{} {unit}", m.size_mb),
            is_whisper: true,
            id: m.id.into(),
            repo_id: String::new(),
        });
    }
    ember_core::models::SummaryCatalog::spec(id).map(|m| PendingModelDelete {
        name: m.display_name.into(),
        size: format!("{} {unit}", m.size_mb),
        is_whisper: false,
        id: m.id.into(),
        repo_id: m.repo_id.into(),
    })
}

fn body(cx: &Ctx) -> View {
    let header = VStack::new(views![
        Text::new(cx.t("settings.title")).font(EmberType::semibold(26.0)).tracking(-0.52).foreground(EmberColor::TEXT),
        tab_bar(cx),
    ])
    .alignment(HAlign::Leading)
    .spacing(18.0)
    .padding_edges(Edges::HORIZONTAL, 36.0)
    .padding_edges(Edges::TOP, 40.0)
    .padding_edges(Edges::BOTTOM, 8.0);

    let scroll = ScrollView::vertical(
        VStack::new(content(cx))
            .alignment(HAlign::Leading)
            .spacing(14.0)
            .frame(FrameSpec::new().max_width(760.0).alignment(Alignment::LEADING))
            .padding_edges(Edges::HORIZONTAL, 36.0)
            .padding_edges(Edges::VERTICAL, 20.0),
    )
    .shows_indicators(false);

    let dialog = cx.vs.pending_delete.get().map(|pd| {
        let pending = cx.vs.pending_delete.clone();
        let cx2 = cx.clone();
        ember_dialog(
            DialogTone::Danger,
            &cx.t("dialog.deleteModel.title"),
            &cx.t_args("dialog.deleteModel.msg", &[("name", &pd.name), ("size", &pd.size)]),
            &cx.t("common.delete"),
            &cx.t("common.cancel"),
            move || confirm_model_delete(&cx2, &pd),
            move || pending.set(None),
        )
        .transition(Transition::opacity().combined(Transition::scale(0.97)))
    });

    ZStack::new(views![
        VStack::new(views![header, scroll]).alignment(HAlign::Leading).spacing(0.0),
        dialog,
    ])
    .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    .background(EmberColor::BG)
}

/// Deletes the model from disk; a deleted SELECTED model falls back to the catalog default so
/// the pipeline never silently re-downloads the deleted one.
fn confirm_model_delete(cx: &Ctx, pd: &PendingModelDelete) {
    cx.vs.pending_delete.set(None);
    let b = &cx.deps.backend;
    if pd.is_whisper {
        b.delete_transcription_model(&pd.id);
        if cx.deps.settings.with(|s| s.whisper_model_id() == pd.id) {
            cx.deps.settings.update(|s| s.set_whisper_model_id(ember_core::models::TranscriptionCatalog::default_id()));
        }
    } else {
        b.delete_summary_model(&pd.id, &pd.repo_id);
        if cx.deps.settings.with(|s| s.summary_model_id() == pd.id) {
            cx.deps.settings.update(|s| s.set_summary_model_id(ember_core::models::SummaryCatalog::DEFAULT_ID));
        }
    }
}

/// The tab bar never truncates a label: six text-only segments fit the minimum window (920 pt,
/// default sidebar) in ru and en; a very wide sidebar scrolls the strip horizontally instead.
/// One structure at every width, so live resize never re-creates the bar.
fn tab_bar(cx: &Ctx) -> View {
    ScrollView::horizontal(tab_strip(cx)).shows_indicators(false).into_view()
}

fn tab_strip(cx: &Ctx) -> View {
    let current = cx.vs.tab.get();
    let items: Vec<View> = SettingsTab::ALL
        .iter()
        .map(|&t| {
            let active = current == t;
            let color = if active { EmberColor::TEXT } else { EmberColor::TEXT2 };
            let tab = cx.vs.tab.clone();
            let indicator = if active {
                RoundedRectangle::new(8.0)
                    .fill(EmberColor::SURFACE2)
                    .shadow(Color::BLACK.opacity(0.18), 2.0, 0.0, 1.0)
                    .matched_geometry_effect("tabIndicator", cx.vs.tab_ns)
            } else {
                EmptyView::new()
            };
            Button::new(
                move || with_animation(Animation::spring(0.35, 0.85), || tab.set(t)),
                Text::new(cx.t(t.key()))
                    .font(EmberType::medium(13.5))
                    .foreground(color)
                    .line_limit(Some(1))
                    .fixed_size()
                    .padding_edges(Edges::HORIZONTAL, 14.0)
                .height(34.0)
                .background(indicator)
                .content_shape(Rectangle::new()),
            )
            .button_style(ButtonStyle::Plain)
            .hover_cursor()
        })
        .collect();
    HStack::new(items)
        .spacing(2.0)
        .padding(4.0)
        .background(EmberColor::SURFACE)
        .clip_shape(RoundedRectangle::new(11.0))
        .fixed_size()
}

/// `switch tab { … }`: each tab is its own branch identity, so a tab switch removes the old tab's
/// cards and inserts the new ones (cross-fade) instead of morphing the card at each position.
fn content(cx: &Ctx) -> Vec<View> {
    let tab = cx.vs.tab.get();
    let views = match tab {
        SettingsTab::General => general::general_tab(cx),
        SettingsTab::Recording => recording::recording_tab(cx),
        SettingsTab::Speech => speech::speech_tab(cx),
        SettingsTab::Summary => summary::summary_tab(cx),
        SettingsTab::Integrations => integrations::integrations_tab(cx),
        SettingsTab::Updates => updates::updates_tab(cx),
    };
    let tag = tab as u8;
    views.into_iter().map(|v| v.branch(tag)).collect()
}
