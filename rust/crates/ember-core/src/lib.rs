//! Pure app logic ported from Ember's Swift `Core` module: models, settings, localization,
//! templates, transcript/summary logic, export. Public API: `API.md`; parity notes:
//! `PORTING_NOTES.md`.

mod generated {
    pub(crate) mod builtin_templates;
    pub(crate) mod strings;
}

pub mod chinese_removal;
pub mod cloud;
pub mod export;
pub mod grounding;
pub mod localization;
pub mod logic;
pub mod models;
pub mod prefs;
pub mod settings;
pub mod summary_templates;
pub mod swift_str;
pub mod theme;
pub mod toast;

#[cfg(test)]
mod test_support;

pub use cloud::{CloudProvider, CloudRegion, SummaryEngine};
pub use export::SummaryExport;
pub use grounding::SummaryGrounding;
pub use localization::{AppLanguage, LocaleManager, LocalizedStrings};
pub use logic::{
    LiveMerge, LiveMergeResult, MeetingSearch, MergeParams, Nav, SpeakerLabel, SummaryMarkdown, SummarySanitize,
    TranscriptMerge,
};
pub use models::{
    CatalogGroup, GigaAMFiles, Meeting, MeetingSummary, ModelBadge, ModelDownloadState, OnboardingLogic,
    ProcessingProgress, ProcessingStage, RecordingStatus, SummaryCatalog, SummaryModelSpec, SummaryTask,
    TranscriptSegment, TranscriptSource, TranscriptionCatalog, TranscriptionEngine, TranscriptionModelSpec,
};
pub use prefs::{MemoryPrefs, PrefsBackend, UserDefaultsPrefs};
pub use settings::{SettingsField, SettingsStore, TinyASRLanguage, keys, live_context_ids};
pub use summary_templates::{Builtin, BuiltinVariant, ParsedTemplate, SummaryTemplate, SummaryTemplates};
pub use theme::{AccentPreset, AppTheme, ColorScheme, ThemeManager};
pub use toast::{ToastInfo, ToastTone};
