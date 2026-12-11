//! `Core/Models/*` (except `ModelPaths.swift`, which is `ember_platform::paths`).

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::localization::AppLanguage;

/// Swift `UUID().uuidString` (uppercase, hyphenated).
pub fn new_uuid_string() -> String {
    uuid::Uuid::new_v4().hyphenated().encode_upper(&mut uuid::Uuid::encode_buffer()).to_string()
}

// MARK: - TranscriptSegment.swift

/// Capture channel a transcript segment came from. Raw values are persisted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptSource {
    /// The user's microphone.
    Mic,
    /// System audio — the other side of the call.
    System,
    /// No channel info (e.g. segments saved before it was tracked).
    Unknown,
}

impl TranscriptSource {
    pub fn raw_value(self) -> &'static str {
        match self {
            TranscriptSource::Mic => "mic",
            TranscriptSource::System => "system",
            TranscriptSource::Unknown => "unknown",
        }
    }

    pub fn from_raw(raw: &str) -> Option<TranscriptSource> {
        match raw {
            "mic" => Some(TranscriptSource::Mic),
            "system" => Some(TranscriptSource::System),
            "unknown" => Some(TranscriptSource::Unknown),
            _ => None,
        }
    }

    /// Channel tag of the live transcript timeline.
    pub fn tag(self) -> Option<&'static str> {
        match self {
            TranscriptSource::Mic => Some("[mic]"),
            TranscriptSource::System => Some("[mac]"),
            TranscriptSource::Unknown => None,
        }
    }
}

/// One timed line of a meeting transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptSegment {
    pub id: String,
    pub meeting_id: String,
    pub text: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub source: TranscriptSource,
}

impl TranscriptSegment {
    /// `init(id: UUID().uuidString, …, source:)`.
    pub fn new(
        meeting_id: impl Into<String>,
        text: impl Into<String>,
        start_seconds: f64,
        end_seconds: f64,
        source: TranscriptSource,
    ) -> TranscriptSegment {
        TranscriptSegment {
            id: new_uuid_string(),
            meeting_id: meeting_id.into(),
            text: text.into(),
            start_seconds,
            end_seconds,
            source,
        }
    }

    /// `mm:ss` of the segment start (`Format.timecode`).
    pub fn timecode(&self) -> String {
        ember_platform::format::timecode(self.start_seconds)
    }
}

// MARK: - Meeting.swift

/// A recorded meeting. Its transcript segments and summary are stored separately, keyed by `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    pub id: String,
    pub title: String,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    pub duration_seconds: Option<f64>,
    pub participant_count: Option<i64>,
    pub folder_path: Option<String>,
    /// Summary template the meeting was summarized with; empty until one is applied.
    pub template_id: String,
}

impl Meeting {
    /// `Meeting(title:)` with the Swift defaults: new uppercase UUID, `createdAt = updatedAt = Date()`,
    /// no duration/participants/folder, `templateId = ""`.
    pub fn new(title: impl Into<String>) -> Meeting {
        let now = SystemTime::now();
        Meeting {
            id: new_uuid_string(),
            title: title.into(),
            created_at: now,
            updated_at: now,
            duration_seconds: None,
            participant_count: None,
            folder_path: None,
            template_id: String::new(),
        }
    }
}

// MARK: - MeetingSummary.swift

/// An action item of a summary. JSON shape = Swift `Codable` (`assignee` omitted when nil).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SummaryTask {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
}

impl SummaryTask {
    pub fn new(text: impl Into<String>, assignee: Option<String>) -> SummaryTask {
        SummaryTask { id: new_uuid_string(), text: text.into(), assignee }
    }
}

/// A meeting's summary: the Markdown document plus its structured parts.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MeetingSummary {
    pub tldr: String,
    pub decisions: Vec<String>,
    pub tasks: Vec<SummaryTask>,
    pub markdown: String,
    /// Set when the user edited the summary by hand; `None` for a generated one.
    pub edited_at: Option<SystemTime>,
}

// MARK: - ModelBadge.swift / ModelDownloadState.swift

/// Optional highlight on a model card (`model.badge.*` localization keys).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelBadge {
    Recommended,
    Balanced,
}

/// Download state of one catalog model (transcription or summary).
#[derive(Clone, Debug, PartialEq)]
pub enum ModelDownloadState {
    Absent,
    /// Progress in 0...1.
    Downloading(f64),
    Ready,
    /// Error message for the model card; may be empty.
    Failed(String),
}

// MARK: - OnboardingLogic.swift

/// Pure onboarding rules — language picker table and step gating.
pub struct OnboardingLogic;

impl OnboardingLogic {
    /// Language cards, in picker order (Ember 2.0: Russian and English only).
    pub const LANG_ORDER: [AppLanguage; 2] = [AppLanguage::Ru, AppLanguage::En];

    /// Card title: the language's own name.
    pub fn title(lang: AppLanguage) -> &'static str {
        match lang {
            AppLanguage::En => "English",
            AppLanguage::Ru => "Русский",
        }
    }

    /// Card subtitle in the current UI language. When the card is the UI language itself,
    /// Russian shows its English name instead of repeating the title.
    pub fn subtitle(ui: AppLanguage, card: AppLanguage) -> &'static str {
        use AppLanguage::{En, Ru};
        match (ui, card) {
            (Ru, Ru) => "Russian",
            (Ru, En) => "Английский",
            (En, Ru) => "Russian",
            (En, En) => "English",
        }
    }

    pub fn flag(lang: AppLanguage) -> &'static str {
        match lang {
            AppLanguage::En => "🇬🇧",
            AppLanguage::Ru => "🇷🇺",
        }
    }

    /// A model step unlocks "Next" only once its model is fully downloaded.
    pub fn next_enabled(state: Option<&ModelDownloadState>) -> bool {
        state == Some(&ModelDownloadState::Ready)
    }
}

// MARK: - ProcessingStage.swift

/// Post-recording pipeline stage shown on a meeting while it is being processed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProcessingStage {
    /// Waiting for the calls to end (deferred processing).
    Queued,
    Transcribe,
    Summarize,
}

impl ProcessingStage {
    pub fn raw_value(self) -> &'static str {
        match self {
            ProcessingStage::Queued => "queued",
            ProcessingStage::Transcribe => "transcribe",
            ProcessingStage::Summarize => "summarize",
        }
    }

    pub fn from_raw(raw: &str) -> Option<ProcessingStage> {
        match raw {
            "queued" => Some(ProcessingStage::Queued),
            "transcribe" => Some(ProcessingStage::Transcribe),
            "summarize" => Some(ProcessingStage::Summarize),
            _ => None,
        }
    }

    /// `processing.stage.<raw>`.
    pub fn title_key(self) -> String {
        format!("processing.stage.{}", self.raw_value())
    }

    /// The stages a finished recording runs through, in order.
    pub fn plan(summarize: bool) -> Vec<ProcessingStage> {
        let mut stages = vec![ProcessingStage::Transcribe];
        if summarize {
            stages.push(ProcessingStage::Summarize);
        }
        stages
    }
}

/// The current stage plus "step N of total" for the processing indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessingProgress {
    pub stage: ProcessingStage,
    pub step: i64,
    pub total: i64,
}

// MARK: - RecordingStatus.swift

/// Lifecycle of the recording engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingStatus {
    Idle,
    Starting,
    Recording,
    Paused,
    Completed,
}

impl RecordingStatus {
    pub fn raw_value(self) -> &'static str {
        match self {
            RecordingStatus::Idle => "idle",
            RecordingStatus::Starting => "starting",
            RecordingStatus::Recording => "recording",
            RecordingStatus::Paused => "paused",
            RecordingStatus::Completed => "completed",
        }
    }

    pub fn from_raw(raw: &str) -> Option<RecordingStatus> {
        match raw {
            "idle" => Some(RecordingStatus::Idle),
            "starting" => Some(RecordingStatus::Starting),
            "recording" => Some(RecordingStatus::Recording),
            "paused" => Some(RecordingStatus::Paused),
            "completed" => Some(RecordingStatus::Completed),
            _ => None,
        }
    }
}

// MARK: - SummaryCatalog.swift

/// A local summary LLM: an MLX 4-bit conversion fetched from Hugging Face into
/// `ember_platform::paths::mlx_model_dir(repo_id)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SummaryModelSpec {
    /// Persisted in settings (e.g. "qwen3:4b-2507").
    pub id: &'static str,
    pub repo_id: &'static str,
    pub display_name: &'static str,
    /// Approximate download size; also the denominator of the download progress.
    pub size_mb: i64,
    pub context_tokens: i64,
    /// Physical RAM the model needs; summaries refuse to load it on smaller Macs.
    pub ram_hint_gb: i64,
    pub badge: Option<ModelBadge>,
    /// Localization key of a short note prepended to the card description.
    pub note_key: Option<&'static str>,
    /// Pinned Hugging Face commit (Rust-port addition) for third-party repos: listing and files
    /// are fetched at this sha and verified (size + LFS SHA-256), so a changed repo can't swap
    /// the weights. `None` = `main` (mlx-community, as in Swift 1.7.1).
    pub revision: Option<&'static str>,
}

/// A titled section of a model picker (onboarding + settings).
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogGroup<S: 'static> {
    pub title_key: &'static str,
    pub models: Vec<&'static S>,
}

pub struct SummaryCatalog;

impl SummaryCatalog {
    /// Implicit model of a new install (Rust port: Qwen3.5 4B, carries the Recommended badge).
    pub const DEFAULT_ID: &'static str = "qwen3.5:4b";
    /// Swift 1.7.1's default: the implicit model of an already-onboarded install that never
    /// stored a choice (see `SettingsStore::default_summary_model_id`).
    pub const SWIFT_DEFAULT_ID: &'static str = "qwen3:4b-2507";

    /// Sorted by size and by RAM, ascending.
    pub const ALL: &'static [SummaryModelSpec] = &[
        SummaryModelSpec {
            id: "qwen3:1.7b-dwq",
            repo_id: "mlx-community/Qwen3-1.7B-4bit-DWQ",
            display_name: "Qwen3 1.7B DWQ",
            size_mb: 1000,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: None,
            note_key: Some("model.dwq.desc"),
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3:1.7b",
            repo_id: "mlx-community/Qwen3-1.7B-4bit",
            display_name: "Qwen3 1.7B",
            size_mb: 1050,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: None,
            note_key: None,
            revision: None,
        },
        // Rust-port additions (2026 generation, `qwen3_5` architecture). Sizes include the
        // vision tower shipped in the conversion; it is never loaded into memory.
        SummaryModelSpec {
            id: "qwen3.5:2b",
            repo_id: "mlx-community/Qwen3.5-2B-4bit",
            display_name: "Qwen3.5 2B",
            size_mb: 1750,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: None,
            note_key: Some("model.qwen35.desc"),
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3:4b-2507",
            repo_id: "mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510",
            display_name: "Qwen3 4B Instruct",
            size_mb: 2300,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: None,
            note_key: Some("model.qwen2507.desc"),
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3:4b",
            repo_id: "mlx-community/Qwen3-4B-4bit",
            display_name: "Qwen3 4B",
            size_mb: 2400,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: None,
            note_key: None,
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3.5:4b",
            repo_id: "mlx-community/Qwen3.5-4B-4bit",
            display_name: "Qwen3.5 4B",
            size_mb: 3060,
            context_tokens: 40960,
            ram_hint_gb: 8,
            badge: Some(ModelBadge::Recommended),
            note_key: Some("model.qwen35.desc"),
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3:8b-dwq",
            repo_id: "mlx-community/Qwen3-8B-4bit-DWQ",
            display_name: "Qwen3 8B DWQ",
            size_mb: 4650,
            context_tokens: 40960,
            ram_hint_gb: 16,
            badge: Some(ModelBadge::Balanced),
            note_key: Some("model.dwq.desc"),
            revision: None,
        },
        SummaryModelSpec {
            id: "qwen3:8b",
            repo_id: "mlx-community/Qwen3-8B-4bit",
            display_name: "Qwen3 8B",
            size_mb: 4700,
            context_tokens: 40960,
            ram_hint_gb: 16,
            badge: None,
            note_key: None,
            revision: None,
        },
        // Rust-port addition: Qwen3.5 9B (smoke-tested 2026-12-11: ~4.8 GB resident weights,
        // ~6.5 GB MLX peak while summarizing) → 16 GB Macs only.
        SummaryModelSpec {
            id: "qwen3.5:9b",
            repo_id: "mlx-community/Qwen3.5-9B-4bit",
            display_name: "Qwen3.5 9B",
            size_mb: 5980,
            context_tokens: 40960,
            ram_hint_gb: 16,
            badge: None,
            note_key: Some("model.qwen35_9b.desc"),
            revision: None,
        },
        // Rust-port addition: Sber GigaChat 3.1 Lightning (`deepseek_v3`: MLA + MoE, 1.8B active).
        // Third-party conversion → pinned to the commit evaluated on 2026-12-11.
        SummaryModelSpec {
            id: "gigachat3.1:10b-a1.8b",
            repo_id: "Rocktalkai/GigaChat3.1-10B-A1.8B-MLX-4bit",
            display_name: "GigaChat 3.1 Lightning",
            size_mb: 6020,
            context_tokens: 40960,
            ram_hint_gb: 16,
            badge: None,
            note_key: Some("model.gigachat.desc"),
            revision: Some("8b028531cd856d0b558c0c26d273dc298b4bc3a4"),
        },
    ];

    /// Every model of `ALL` sits in exactly one group: Swift 1.7.1's three Qwen3 size classes,
    /// then the Rust port's newer families.
    pub fn groups() -> Vec<CatalogGroup<SummaryModelSpec>> {
        let by_prefix = |p: &str| Self::ALL.iter().filter(|m| m.id.starts_with(p)).collect::<Vec<_>>();
        let next = Self::ALL.iter().filter(|m| !m.id.starts_with("qwen3:")).collect::<Vec<_>>();
        vec![
            CatalogGroup { title_key: "models.group.light", models: by_prefix("qwen3:1.7b") },
            CatalogGroup { title_key: "models.group.standard", models: by_prefix("qwen3:4b") },
            CatalogGroup { title_key: "models.group.max", models: by_prefix("qwen3:8b") },
            CatalogGroup { title_key: "models.group.next", models: next },
        ]
    }

    /// `spec(for:)`.
    pub fn spec(id: &str) -> Option<&'static SummaryModelSpec> {
        Self::ALL.iter().find(|m| m.id == id)
    }
}

// MARK: - TranscriptionCatalog.swift

/// Speech-to-text backend a transcription model runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TranscriptionEngine {
    /// GigaAM v3 via sherpa-onnx, Russian only.
    GigaAM,
    /// Compact local recognition for English, Russian, and Ukrainian.
    TinyASR,
}

/// A downloadable speech-to-text model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TranscriptionModelSpec {
    /// Persisted in settings (`ember.whisperModel`) and used as the model folder name.
    pub id: &'static str,
    pub display_name: &'static str,
    /// Approximate download size; also the denominator of the download progress.
    pub size_mb: i64,
    pub ram_hint_gb: i64,
    pub engine: TranscriptionEngine,
}

pub struct TranscriptionCatalog;

impl TranscriptionCatalog {
    pub const TINY_ASR_ID: &'static str = "tinyasr-en-ru-uk";
    pub const GIGAAM_ID: &'static str = "gigaam-v3-rnnt";

    /// Sorted by size, ascending.
    pub const ALL: &'static [TranscriptionModelSpec] = &[
        TranscriptionModelSpec {
            id: Self::TINY_ASR_ID,
            display_name: "tinyasr",
            size_mb: 37,
            ram_hint_gb: 1,
            engine: TranscriptionEngine::TinyASR,
        },
        TranscriptionModelSpec {
            id: Self::GIGAAM_ID,
            display_name: "GigaAM v3",
            size_mb: 230,
            ram_hint_gb: 1,
            engine: TranscriptionEngine::GigaAM,
        },
    ];

    /// Every model of `ALL` sits in exactly one group.
    pub fn groups() -> Vec<CatalogGroup<TranscriptionModelSpec>> {
        let by_engine = |e: TranscriptionEngine| Self::ALL.iter().filter(|m| m.engine == e).collect::<Vec<_>>();
        vec![
            CatalogGroup { title_key: "models.group.compact", models: by_engine(TranscriptionEngine::TinyASR) },
            CatalogGroup { title_key: "models.group.russian", models: by_engine(TranscriptionEngine::GigaAM) },
        ]
    }

    /// `spec(for:)`.
    pub fn spec(id: &str) -> Option<&'static TranscriptionModelSpec> {
        Self::ALL.iter().find(|m| m.id == id)
    }

    /// Engine of a catalog model; `None` for ids outside the catalog (e.g. pre-2.0 Whisper ids).
    pub fn engine(id: &str) -> Option<TranscriptionEngine> {
        Self::spec(id).map(|s| s.engine)
    }

    /// Ember 2.0 default speech model (Whisper was dropped, PLAN.md §10): TinyASR (en/ru/uk) on
    /// Apple Silicon; GigaAM on Intel Macs, where the arm64-only TinyASR helper cannot run.
    pub fn default_id() -> &'static str {
        if ember_platform::hw::is_apple_silicon() { Self::TINY_ASR_ID } else { Self::GIGAAM_ID }
    }

    /// The model can run on this Mac: TinyASR needs Apple Silicon, GigaAM runs everywhere.
    pub fn is_available(id: &str) -> bool {
        Self::engine(id) != Some(TranscriptionEngine::TinyASR) || ember_platform::hw::is_apple_silicon()
    }

    /// Card badge: «Recommended» on [`default_id`](Self::default_id) only.
    pub fn badge(m: &TranscriptionModelSpec) -> Option<ModelBadge> {
        (m.id == Self::default_id()).then_some(ModelBadge::Recommended)
    }
}

// MARK: - GigaAMFiles.swift

/// The sherpa-onnx export of GigaAM v3 (RNN-T, Russian) that Ember downloads file by file
/// into `ember_platform::paths::gigaam_dir()`.
pub struct GigaAMFiles;

impl GigaAMFiles {
    pub const REPO: &'static str = "csukuangfj/sherpa-onnx-nemo-transducer-giga-am-v3-russian-2025-12-16";

    /// Everything the recognizer needs; the model counts as downloaded only when all are present.
    pub const NAMES: [&'static str; 4] = ["encoder.int8.onnx", "decoder.onnx", "joiner.onnx", "tokens.txt"];

    pub fn url(name: &str) -> String {
        format!("https://huggingface.co/{}/resolve/main/{name}", Self::REPO)
    }
}

#[cfg(test)]
mod tests {
    //! OnboardingTests (logic parts), EmberTests.testCatalogs, MainFlowTests.ProcessingStageTests.
    use super::*;
    use crate::localization::LocalizedStrings;
    use std::collections::HashSet;

    #[test]
    fn test_language_order_is_ru_en() {
        assert_eq!(OnboardingLogic::LANG_ORDER, [AppLanguage::Ru, AppLanguage::En]);
    }

    #[test]
    fn test_language_titles_are_endonyms() {
        assert_eq!(OnboardingLogic::title(AppLanguage::Ru), "Русский");
        assert_eq!(OnboardingLogic::title(AppLanguage::En), "English");
    }

    #[test]
    fn test_language_flags() {
        assert_eq!(OnboardingLogic::flag(AppLanguage::Ru), "🇷🇺");
        assert_eq!(OnboardingLogic::flag(AppLanguage::En), "🇬🇧");
    }

    #[test]
    fn test_language_subtitles_all_four_combos() {
        use AppLanguage::{En, Ru};
        assert_eq!(OnboardingLogic::subtitle(Ru, Ru), "Russian");
        assert_eq!(OnboardingLogic::subtitle(Ru, En), "Английский");
        assert_eq!(OnboardingLogic::subtitle(En, Ru), "Russian");
        assert_eq!(OnboardingLogic::subtitle(En, En), "English");
    }

    #[test]
    fn test_next_enabled_only_when_ready() {
        assert!(OnboardingLogic::next_enabled(Some(&ModelDownloadState::Ready)));
        assert!(!OnboardingLogic::next_enabled(Some(&ModelDownloadState::Absent)));
        assert!(!OnboardingLogic::next_enabled(Some(&ModelDownloadState::Downloading(0.9))));
        assert!(!OnboardingLogic::next_enabled(Some(&ModelDownloadState::Failed("e".into()))));
        assert!(!OnboardingLogic::next_enabled(None));
    }

    #[test]
    fn test_summary_catalog() {
        assert_eq!(SummaryCatalog::DEFAULT_ID, "qwen3.5:4b");
        assert_eq!(SummaryCatalog::spec(SummaryCatalog::DEFAULT_ID).and_then(|m| m.badge), Some(ModelBadge::Recommended));
        assert!(SummaryCatalog::spec(SummaryCatalog::SWIFT_DEFAULT_ID).is_some());
        assert!(SummaryCatalog::spec(SummaryCatalog::DEFAULT_ID).is_some());
        assert!(SummaryCatalog::spec("nope").is_none());
        for m in SummaryCatalog::ALL {
            assert!(!m.id.is_empty());
            // Swift 1.7.1's Qwen3 lineup is all mlx-community; GigaChat (Rust-port addition) has
            // no mlx-community conversion and comes from its MLX converter's repo.
            assert!(m.repo_id.starts_with("mlx-community/") || m.id.starts_with("gigachat"), "{}", m.repo_id);
            assert_eq!(m.repo_id.split('/').count(), 2);
            // Third-party repos must be pinned to a full commit sha.
            if !m.repo_id.starts_with("mlx-community/") {
                let rev = m.revision.unwrap_or_else(|| panic!("{} must pin a revision", m.repo_id));
                assert!(rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()), "{rev}");
            }
            assert!(m.size_mb > 0);
            assert!(m.ram_hint_gb > 0);
        }
        assert_eq!(SummaryCatalog::ALL.iter().filter(|m| m.badge == Some(ModelBadge::Recommended)).count(), 1);
        let sizes: Vec<_> = SummaryCatalog::ALL.iter().map(|m| m.size_mb).collect();
        assert!(sizes.is_sorted(), "summary models must be sorted by size ascending");
        let rams: Vec<_> = SummaryCatalog::ALL.iter().map(|m| m.ram_hint_gb).collect();
        assert!(rams.is_sorted(), "summary models must be sorted by RAM ascending");
    }

    #[test]
    fn test_catalog_groups_partition_all() {
        let mut sum_grouped: Vec<_> = SummaryCatalog::groups().iter().flat_map(|g| g.models.clone()).map(|m| m.id).collect();
        assert_eq!(sum_grouped.iter().collect::<HashSet<_>>().len(), sum_grouped.len());
        sum_grouped.sort();
        let mut all: Vec<_> = SummaryCatalog::ALL.iter().map(|m| m.id).collect();
        all.sort();
        assert_eq!(sum_grouped, all);
        let mut tr_grouped: Vec<_> =
            TranscriptionCatalog::groups().iter().flat_map(|g| g.models.clone()).map(|m| m.id).collect();
        assert_eq!(tr_grouped.iter().collect::<HashSet<_>>().len(), tr_grouped.len());
        tr_grouped.sort();
        let mut all: Vec<_> = TranscriptionCatalog::ALL.iter().map(|m| m.id).collect();
        all.sort();
        assert_eq!(tr_grouped, all);
        assert!(SummaryCatalog::groups().iter().all(|g| !g.models.is_empty()));
        assert!(TranscriptionCatalog::groups().iter().all(|g| !g.models.is_empty()));
    }

    #[test]
    fn test_transcription_catalog() {
        ember_platform::hw::with_apple_silicon(true, || assert_eq!(TranscriptionCatalog::default_id(), "tinyasr-en-ru-uk"));
        assert_eq!(
            TranscriptionCatalog::ALL.iter().map(|m| m.id).collect::<Vec<_>>(),
            ["tinyasr-en-ru-uk", "gigaam-v3-rnnt"]
        );
        let badges = || TranscriptionCatalog::ALL.iter().map(|m| (m.id, TranscriptionCatalog::badge(m))).collect::<Vec<_>>();
        ember_platform::hw::with_apple_silicon(true, || {
            assert_eq!(badges(), [("tinyasr-en-ru-uk", Some(ModelBadge::Recommended)), ("gigaam-v3-rnnt", None)]);
        });
        assert_eq!(
            TranscriptionCatalog::groups().iter().map(|g| g.title_key).collect::<Vec<_>>(),
            ["models.group.compact", "models.group.russian"]
        );
        assert!(TranscriptionCatalog::spec(TranscriptionCatalog::default_id()).is_some());
        for m in TranscriptionCatalog::ALL {
            match m.engine {
                TranscriptionEngine::GigaAM => assert!(m.id.starts_with("gigaam-")),
                TranscriptionEngine::TinyASR => assert_eq!(m.id, "tinyasr-en-ru-uk"),
            }
            assert!(m.size_mb > 0);
        }
        assert_eq!(TranscriptionCatalog::ALL.iter().filter(|m| m.engine == TranscriptionEngine::GigaAM).count(), 1);
        assert_eq!(TranscriptionCatalog::ALL.iter().filter(|m| m.engine == TranscriptionEngine::TinyASR).count(), 1);
        assert_eq!(TranscriptionCatalog::spec("tinyasr-en-ru-uk").map(|m| m.size_mb), Some(37));
        let sizes: Vec<_> = TranscriptionCatalog::ALL.iter().map(|m| m.size_mb).collect();
        assert!(sizes.is_sorted(), "transcription models must be sorted by size ascending");
        assert!(TranscriptionCatalog::ALL.iter().all(|m| m.ram_hint_gb > 0));
    }

    /// Intel Macs: TinyASR (arm64-only helper) is unavailable, GigaAM is the default and carries
    /// the «Recommended» badge. Apple Silicon: TinyASR as before.
    #[test]
    fn test_transcription_catalog_by_machine() {
        use ember_platform::hw::with_apple_silicon;
        with_apple_silicon(false, || {
            assert_eq!(TranscriptionCatalog::default_id(), TranscriptionCatalog::GIGAAM_ID);
            assert!(!TranscriptionCatalog::is_available(TranscriptionCatalog::TINY_ASR_ID));
            assert!(TranscriptionCatalog::is_available(TranscriptionCatalog::GIGAAM_ID));
            let badges: Vec<_> = TranscriptionCatalog::ALL.iter().map(|m| (m.id, TranscriptionCatalog::badge(m))).collect();
            assert_eq!(badges, [("tinyasr-en-ru-uk", None), ("gigaam-v3-rnnt", Some(ModelBadge::Recommended))]);
        });
        with_apple_silicon(true, || {
            assert_eq!(TranscriptionCatalog::default_id(), TranscriptionCatalog::TINY_ASR_ID);
            assert!(TranscriptionCatalog::ALL.iter().all(|m| TranscriptionCatalog::is_available(m.id)));
        });
        // Ids outside the catalog are not engine-gated.
        with_apple_silicon(false, || assert!(TranscriptionCatalog::is_available("openai_whisper-small")));
    }

    /// TranscriptionLogicTests.testCatalogEngineMapping (catalog part).
    #[test]
    fn test_catalog_engine_mapping() {
        assert_eq!(TranscriptionCatalog::engine("gigaam-v3-rnnt"), Some(TranscriptionEngine::GigaAM));
        assert_eq!(TranscriptionCatalog::engine("openai_whisper-large-v3_turbo"), None);
        assert_eq!(TranscriptionCatalog::engine("unknown-id"), None);
        assert_eq!(TranscriptionCatalog::engine(TranscriptionCatalog::TINY_ASR_ID), Some(TranscriptionEngine::TinyASR));
        assert_eq!(GigaAMFiles::NAMES.len(), 4);
    }

    #[test]
    fn test_onboarding_localization_keys_present() {
        let keys = [
            "onb.lang.title", "onb.lang.subtitle", "onb.welcome.title", "onb.welcome.cta",
            "onb.welcome.f1", "onb.welcome.f1sub", "onb.summary.title", "onb.whisper.title", "onb.step",
            "model.download", "model.downloading", "model.failed", "model.retry", "model.select",
            "model.ready", "model.selected", "common.continue", "common.back", "common.next", "common.done",
            "meeting.model", "meeting.regenerate", "meeting.generate", "models.group.compact", "model.tinyasr.desc",
        ];
        for key in keys {
            for lang in AppLanguage::ALL_CASES {
                assert!(LocalizedStrings::get(lang, key).is_some(), "{} missing {key}", lang.raw_value());
            }
        }
    }

    /// EmberTests.testCatalogs.
    #[test]
    fn test_catalogs() {
        assert!(SummaryCatalog::spec(SummaryCatalog::DEFAULT_ID).is_some());
        // 6 Swift 1.7.1 models + 4 Rust-port additions (Qwen3.5 2B/4B/9B, GigaChat 3.1).
        assert_eq!(SummaryCatalog::ALL.len(), 10);
        assert_eq!(SummaryCatalog::ALL.iter().filter(|m| m.id.starts_with("qwen3:")).count(), 6);
        assert!(SummaryCatalog::ALL.iter().any(|m| m.badge == Some(ModelBadge::Recommended)));
        assert!(TranscriptionCatalog::ALL.iter().any(|m| m.id == TranscriptionCatalog::default_id()));
    }

    /// ProcessingStageTests.testPlanVariants.
    #[test]
    fn test_plan_variants() {
        assert_eq!(ProcessingStage::plan(true), vec![ProcessingStage::Transcribe, ProcessingStage::Summarize]);
        assert_eq!(ProcessingStage::plan(false), vec![ProcessingStage::Transcribe]);
    }

    /// ProcessingStageTests.testTitleKeysExistInAllLanguages.
    #[test]
    fn test_title_keys_exist_in_all_languages() {
        for stage in [ProcessingStage::Queued, ProcessingStage::Transcribe, ProcessingStage::Summarize] {
            for lang in AppLanguage::ALL_CASES {
                assert!(LocalizedStrings::get(lang, &stage.title_key()).is_some(), "{lang:?} {}", stage.title_key());
            }
        }
    }

    #[test]
    fn gigaam_files_and_ids() {
        assert_eq!(
            GigaAMFiles::url("tokens.txt"),
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-transducer-giga-am-v3-russian-2025-12-16/resolve/main/tokens.txt"
        );
        let id = new_uuid_string();
        assert_eq!(id.len(), 36);
        assert_eq!(id, id.to_uppercase());
        let task = SummaryTask { id: "A".into(), text: "t".into(), assignee: None };
        assert_eq!(serde_json::to_string(&task).unwrap(), r#"{"id":"A","text":"t"}"#);
    }
}
