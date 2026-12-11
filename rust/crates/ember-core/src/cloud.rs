//! Cloud summary providers (Rust-port 2.0 addition; 1.7.1 only had DeepSeek): which provider
//! exists, where its key / model / region are persisted, and which engine generates summaries.
//!
//! Persistence (all additive — a 1.x install keeps working with zero action):
//! * keys: SecretStore accounts `deepseek-api-key` (1.x) and `glm-api-key`;
//! * models: `ember.deepseekModel` (1.x) and `ember.glmModel`;
//! * GLM region: `ember.glmRegion` (`cn` = open.bigmodel.cn; absent = api.z.ai);
//! * engine: `ember.summaryEngine` = `local` | `deepseek` | `glm`. Absent (every 1.x user) →
//!   DeepSeek when a DeepSeek key exists, else local — exactly the 1.7.1 behaviour.

use crate::settings::keys;

/// A cloud summary provider (OpenAI-compatible chat completions API).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloudProvider {
    DeepSeek,
    /// Zhipu AI GLM (Z.ai international / BigModel China).
    Glm,
}

impl CloudProvider {
    pub const ALL: [CloudProvider; 2] = [CloudProvider::DeepSeek, CloudProvider::Glm];

    /// Persisted id (`ember.summaryEngine` value).
    pub fn id(self) -> &'static str {
        match self {
            CloudProvider::DeepSeek => "deepseek",
            CloudProvider::Glm => "glm",
        }
    }

    pub fn from_id(id: &str) -> Option<CloudProvider> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Brand name shown in the UI and in toasts.
    pub fn display_name(self) -> &'static str {
        match self {
            CloudProvider::DeepSeek => "DeepSeek",
            CloudProvider::Glm => "GLM",
        }
    }

    /// SecretStore account of the API key.
    pub fn account(self) -> &'static str {
        match self {
            CloudProvider::DeepSeek => "deepseek-api-key",
            CloudProvider::Glm => "glm-api-key",
        }
    }

    /// UserDefaults key of the chosen model id.
    pub fn model_key(self) -> &'static str {
        match self {
            CloudProvider::DeepSeek => keys::DEEPSEEK_MODEL,
            CloudProvider::Glm => keys::GLM_MODEL,
        }
    }

    /// Transcript cap (characters, newest kept) sent in one summary request. DeepSeek keeps the
    /// 1.7.1 value; GLM uses the same: ≈100–130k tokens, inside the smallest context window of
    /// the GLM text models (200K; current flagships have 1M).
    pub fn max_transcript_chars(self) -> usize {
        match self {
            CloudProvider::DeepSeek | CloudProvider::Glm => 400_000,
        }
    }
}

/// API region a key belongs to. Only GLM has two (separate accounts and keys):
/// international Z.ai (`api.z.ai`) and mainland-China BigModel (`open.bigmodel.cn`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CloudRegion {
    #[default]
    Global,
    China,
}

impl CloudRegion {
    /// Persisted value of `ember.glmRegion` ("" = global).
    pub fn raw_value(self) -> &'static str {
        match self {
            CloudRegion::Global => "",
            CloudRegion::China => "cn",
        }
    }

    pub fn from_raw(raw: &str) -> CloudRegion {
        if raw == "cn" { CloudRegion::China } else { CloudRegion::Global }
    }
}

/// Where summaries are generated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SummaryEngine {
    Local,
    Cloud(CloudProvider),
}

impl SummaryEngine {
    pub const ALL: [SummaryEngine; 3] =
        [SummaryEngine::Local, SummaryEngine::Cloud(CloudProvider::DeepSeek), SummaryEngine::Cloud(CloudProvider::Glm)];

    pub fn raw_value(self) -> &'static str {
        match self {
            SummaryEngine::Local => "local",
            SummaryEngine::Cloud(p) => p.id(),
        }
    }

    pub fn from_raw(raw: &str) -> Option<SummaryEngine> {
        if raw == "local" { Some(SummaryEngine::Local) } else { CloudProvider::from_id(raw).map(SummaryEngine::Cloud) }
    }

    /// The engine the user chose; with nothing (valid) stored — every 1.x install — DeepSeek
    /// when it has a key, else local (1.7.1: "a DeepSeek key means cloud summaries").
    pub fn resolve(stored: Option<&str>, has_key: impl Fn(CloudProvider) -> bool) -> SummaryEngine {
        match stored.and_then(SummaryEngine::from_raw) {
            Some(e) => e,
            None if has_key(CloudProvider::DeepSeek) => SummaryEngine::Cloud(CloudProvider::DeepSeek),
            None => SummaryEngine::Local,
        }
    }

    /// The cloud provider actually used: the chosen one, and only while it has a key.
    pub fn active_cloud(stored: Option<&str>, has_key: impl Fn(CloudProvider) -> bool) -> Option<CloudProvider> {
        match Self::resolve(stored, &has_key) {
            SummaryEngine::Cloud(p) if has_key(p) => Some(p),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for p in CloudProvider::ALL {
            assert_eq!(CloudProvider::from_id(p.id()), Some(p));
        }
        for e in SummaryEngine::ALL {
            assert_eq!(SummaryEngine::from_raw(e.raw_value()), Some(e));
        }
        assert_eq!(SummaryEngine::from_raw(""), None);
        assert_eq!(SummaryEngine::from_raw("openai"), None);
        assert_eq!(CloudRegion::from_raw("cn"), CloudRegion::China);
        assert_eq!(CloudRegion::from_raw(""), CloudRegion::Global);
        assert_eq!(CloudRegion::from_raw("garbage"), CloudRegion::Global);
    }

    /// 1.x users never stored an engine: a DeepSeek key keeps them on DeepSeek, zero action.
    #[test]
    fn legacy_install_without_engine_key_migrates_by_key_presence() {
        let ds = |p: CloudProvider| p == CloudProvider::DeepSeek;
        let none = |_: CloudProvider| false;
        assert_eq!(SummaryEngine::resolve(None, ds), SummaryEngine::Cloud(CloudProvider::DeepSeek));
        assert_eq!(SummaryEngine::active_cloud(None, ds), Some(CloudProvider::DeepSeek));
        assert_eq!(SummaryEngine::resolve(None, none), SummaryEngine::Local);
        assert_eq!(SummaryEngine::active_cloud(None, none), None);
        // Unknown stored value behaves like "nothing stored".
        assert_eq!(SummaryEngine::active_cloud(Some("x"), ds), Some(CloudProvider::DeepSeek));
        // A GLM-only key without a stored engine stays local (saving a key stores the engine).
        assert_eq!(SummaryEngine::active_cloud(None, |p| p == CloudProvider::Glm), None);
    }

    #[test]
    fn explicit_choice_wins_and_needs_a_key() {
        let both = |_: CloudProvider| true;
        assert_eq!(SummaryEngine::active_cloud(Some("local"), both), None);
        assert_eq!(SummaryEngine::active_cloud(Some("glm"), both), Some(CloudProvider::Glm));
        assert_eq!(SummaryEngine::active_cloud(Some("deepseek"), both), Some(CloudProvider::DeepSeek));
        // Chosen provider without a key → local (never silently another provider).
        assert_eq!(SummaryEngine::active_cloud(Some("glm"), |p| p == CloudProvider::DeepSeek), None);
        assert_eq!(SummaryEngine::resolve(Some("glm"), |_| false), SummaryEngine::Cloud(CloudProvider::Glm));
    }
}
