//! `WhisperTokenizerWrapper` (Core/Models.swift:1300-1430) over the HF `tokenizers` crate, and
//! `ModelUtilities.loadTokenizer` (Utilities/ModelUtilities.swift:20-87) with swift-transformers'
//! `LanguageModelConfigurationFromHub` local/remote rules (Hub/Hub.swift:142-230).

use std::collections::HashSet;
use std::path::Path;

use super::error::{HubError, WhisperError};
use super::hub::{HubApi, Repo};

/// `Constants.languages` values (Core/Models.swift:1439-1553), in declaration order, deduplicated.
pub(crate) const LANGUAGE_CODES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su", "yue",
];

/// `ModelVariant` (Core/Models.swift) as detected by `ModelUtilities.detectVariant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelVariant {
    Tiny,
    TinyEn,
    Base,
    BaseEn,
    Small,
    SmallEn,
    Medium,
    MediumEn,
    LargeV2,
    LargeV3,
}

impl ModelVariant {
    /// `ModelUtilities.detectVariant(logitsDim:encoderDim:)` (ModelUtilities.swift:154-199).
    pub fn detect(logits_dim: usize, encoder_dim: usize) -> ModelVariant {
        match logits_dim {
            51865 => match encoder_dim {
                384 => ModelVariant::Tiny,
                512 => ModelVariant::Base,
                768 => ModelVariant::Small,
                1024 => ModelVariant::Medium,
                1280 => ModelVariant::LargeV2,
                _ => ModelVariant::Base,
            },
            51864 => match encoder_dim {
                384 => ModelVariant::TinyEn,
                512 => ModelVariant::BaseEn,
                768 => ModelVariant::SmallEn,
                1024 => ModelVariant::MediumEn,
                _ => ModelVariant::BaseEn,
            },
            51866 => ModelVariant::LargeV3,
            _ => ModelVariant::Base,
        }
    }

    /// `ModelUtilities.tokenizerNameForVariant` (ModelUtilities.swift:235-263).
    pub fn tokenizer_name(self) -> &'static str {
        match self {
            ModelVariant::Tiny => "openai/whisper-tiny",
            ModelVariant::TinyEn => "openai/whisper-tiny.en",
            ModelVariant::Base => "openai/whisper-base",
            ModelVariant::BaseEn => "openai/whisper-base.en",
            ModelVariant::Small => "openai/whisper-small",
            ModelVariant::SmallEn => "openai/whisper-small.en",
            ModelVariant::Medium => "openai/whisper-medium",
            ModelVariant::MediumEn => "openai/whisper-medium.en",
            ModelVariant::LargeV2 => "openai/whisper-large-v2",
            ModelVariant::LargeV3 => "openai/whisper-large-v3",
        }
    }
}

/// `WhisperTokenizerWrapper` + `SpecialTokens`.
pub(crate) struct WhisperTokenizer {
    tk: tokenizers::Tokenizer,
    pub(crate) end_token: u32,
    pub(crate) english_token: u32,
    pub(crate) no_timestamps_token: u32,
    pub(crate) special_token_begin: u32,
    pub(crate) start_of_transcript_token: u32,
    pub(crate) time_token_begin: u32,
    pub(crate) transcribe_token: u32,
    pub(crate) translate_token: u32,
    pub(crate) whitespace_token: u32,
    pub(crate) all_language_tokens: HashSet<u32>,
    /// `unknownTokenId` of the BPE model (`unk_token` in tokenizer_config.json; `<|endoftext|>` for Whisper).
    unknown_token_id: Option<u32>,
    /// `cleanUpTokenizationSpaces` (`clean_up_tokenization_spaces`, default true; Tokenizer.swift:332).
    clean_up_tokenization_spaces: bool,
}

impl WhisperTokenizer {
    /// `PreTrainedTokenizer(tokenizerConfig:tokenizerData:)` from a folder holding `tokenizer.json` and
    /// (optionally) `tokenizer_config.json`, then `WhisperTokenizerWrapper.init` (Models.swift:1306-1328)
    /// with the fallback ids (Models.swift:1415-1425).
    pub(crate) fn from_folder(folder: &Path) -> Result<Self, WhisperError> {
        let tk = tokenizers::Tokenizer::from_file(folder.join("tokenizer.json")).map_err(|e| {
            WhisperError::TokenizerUnavailable(format!("Tokenizer is unavailable: {e}"))
        })?;
        let config: serde_json::Value = std::fs::read(folder.join("tokenizer_config.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(serde_json::Value::Null);
        Ok(Self::new(tk, &config))
    }

    fn new(tk: tokenizers::Tokenizer, config: &serde_json::Value) -> Self {
        // `TokenizerModel.unknownToken(from:)`: `unk_token.content` or `unk_token` as a string.
        let unk = config.get("unk_token").and_then(|u| {
            u.get("content")
                .and_then(|c| c.as_str())
                .or_else(|| u.as_str())
        });
        let unknown_token_id = unk.and_then(|u| tk.token_to_id(u));
        let clean_up_tokenization_spaces = config
            .get("clean_up_tokenization_spaces")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        // `tokensToIds[token] ?? unknownTokenId` (BPETokenizer.swift:107-109), then the wrapper's constant.
        let id =
            |s: &str, fallback: u32| tk.token_to_id(s).or(unknown_token_id).unwrap_or(fallback);
        let special_token_begin = id("<|endoftext|>", 50257);
        let all_language_tokens = LANGUAGE_CODES
            .iter()
            .filter_map(|c| tk.token_to_id(&format!("<|{c}|>")).or(unknown_token_id))
            .filter(|&t| t > special_token_begin)
            .collect();
        WhisperTokenizer {
            end_token: id("<|endoftext|>", 50257),
            english_token: id("<|en|>", 50259),
            no_timestamps_token: id("<|notimestamps|>", 50363),
            special_token_begin,
            start_of_transcript_token: id("<|startoftranscript|>", 50258),
            time_token_begin: id("<|0.00|>", 50364),
            transcribe_token: id("<|transcribe|>", 50359),
            translate_token: id("<|translate|>", 50358),
            whitespace_token: id(" ", 220),
            all_language_tokens,
            unknown_token_id,
            clean_up_tokenization_spaces,
            tk,
        }
    }

    /// swift-transformers `decode(tokens:)` (skipSpecialTokens = false) incl. `cleanUp(text:)`
    /// (Tokenizer.swift:368-381, 436).
    pub(crate) fn decode(&self, ids: &[u32]) -> String {
        let text = self.tk.decode(ids, false).unwrap_or_default();
        if self.clean_up_tokenization_spaces {
            clean_up(&text)
        } else {
            text
        }
    }

    /// `convertTokenToId`: vocabulary id, else the unknown-token id.
    pub(crate) fn convert_token_to_id(&self, token: &str) -> Option<u32> {
        self.tk.token_to_id(token).or(self.unknown_token_id)
    }

    /// Language code of a language token: `decode([token])` with `<|`/`|>` trimmed.
    pub(crate) fn language_of(&self, token: u32) -> String {
        self.decode(&[token])
            .trim_matches(|c| c == '<' || c == '|' || c == '>')
            .to_owned()
    }
}

/// `PreTrainedTokenizer.cleanUp(text:)` — same replacements, same order.
fn clean_up(text: &str) -> String {
    text.replace(" .", ".")
        .replace(" ?", "?")
        .replace(" !", "!")
        .replace(" ,", ",")
        .replace(" ' ", "'")
        .replace(" n't", "n't")
        .replace(" 'm", "'m")
        .replace(" 's", "'s")
        .replace(" 've", "'ve")
        .replace(" 're", "'re")
}

/// `LanguageModelConfigurationFromHub.loadConfig(modelFolder:)` + the `tokenizerConfig != nil` check of
/// `loadTokenizer`: needs `config.json` and `tokenizer.json`; `tokenizer_config.json` must exist because
/// swift-transformers has no fallback tokenizer config for `model_type: "whisper"`
/// (FallbackConfigs has only gpt2/t5). All three must parse as JSON.
fn local_config_usable(folder: &Path) -> bool {
    let parses = |name: &str| {
        std::fs::read(folder.join(name))
            .ok()
            .is_some_and(|b| serde_json::from_slice::<serde_json::Value>(&b).is_ok())
    };
    parses("config.json") && parses("tokenizer.json") && parses("tokenizer_config.json")
}

/// `ModelUtilities.loadTokenizer(for:tokenizerFolder:additionalSearchPaths:)` (ModelUtilities.swift:20-87).
/// Ember: `tokenizerFolder = downloadBase`; WhisperKit adds `[modelFolder, modelFolder/models/<repo>]`
/// as extra search paths (WhisperKit.swift:466-486). A local tokenizer that fails to load falls back to
/// the Hub (ModelUtilities.swift:61-77).
pub(crate) fn load_tokenizer(
    variant: ModelVariant,
    tokenizer_folder: &Path,
    model_folder: &Path,
) -> Result<WhisperTokenizer, WhisperError> {
    let name = variant.tokenizer_name();
    let hub = HubApi::new(tokenizer_folder.to_path_buf());
    let repo = Repo::model(name);
    let hub_folder = hub.local_repo_location(&repo);
    let hub_folder_in_model = HubApi::new(model_folder.to_path_buf()).local_repo_location(&repo);

    let search = [
        hub_folder,
        tokenizer_folder.to_path_buf(),
        model_folder.to_path_buf(),
        hub_folder_in_model,
    ];
    if let Some(local) = search.iter().find(|f| f.join("tokenizer.json").exists())
        && local_config_usable(local)
        && let Ok(t) = WhisperTokenizer::from_folder(local)
    {
        return Ok(t);
    }

    // `AutoTokenizer.from(pretrained:hubApi:)` → `loadConfig(modelName:)` (Hub.swift:142-168).
    let files = [
        "config.json",
        "tokenizer_config.json",
        "chat_template.jinja",
        "chat_template.json",
        "tokenizer.json",
    ];
    let folder = hub.snapshot(&repo, &files, &|_| {}, None)?;
    if !folder.join("config.json").exists() {
        return Err(HubError::ConfigurationMissing("config.json".into()).into());
    }
    if !folder.join("tokenizer.json").exists() {
        return Err(HubError::ConfigurationMissing("tokenizer.json".into()).into());
    }
    WhisperTokenizer::from_folder(&folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn variant_detection_and_tokenizer_repo() {
        assert_eq!(ModelVariant::detect(51865, 768), ModelVariant::Small);
        assert_eq!(ModelVariant::detect(51865, 1024), ModelVariant::Medium);
        assert_eq!(ModelVariant::detect(51866, 1280), ModelVariant::LargeV3);
        assert_eq!(ModelVariant::detect(51864, 768), ModelVariant::SmallEn);
        assert_eq!(ModelVariant::detect(1, 1), ModelVariant::Base);
        assert_eq!(
            ModelVariant::LargeV3.tokenizer_name(),
            "openai/whisper-large-v3"
        );
        assert_eq!(ModelVariant::Small.tokenizer_name(), "openai/whisper-small");
    }

    #[test]
    fn language_codes_count() {
        assert_eq!(LANGUAGE_CODES.len(), 100);
    }

    #[test]
    fn clean_up_matches_swift_transformers_order() {
        assert_eq!(
            clean_up(" Hello , world ... ok ? yes !"),
            " Hello, world... ok? yes!"
        );
        assert_eq!(
            clean_up(" I do n't know , it 's fine"),
            " I don't know, it's fine"
        );
        assert_eq!(clean_up("a ' b"), "a'b");
    }

    /// Uses the lab tokenizer fixture when present (`$EMBER_WHISPER_LAB/base/models/openai/whisper-small`).
    #[test]
    fn fixture_tokenizer_cleans_spaces_and_resolves_unknown_tokens() {
        let lab = std::env::var_os("EMBER_WHISPER_LAB")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/Users/kslff/ember-rs-lab/Whisper"));
        let folder = lab.join("base/models/openai/whisper-small");
        if !folder.join("tokenizer.json").exists() {
            eprintln!("skip: tokenizer fixture absent");
            return;
        }
        let t = WhisperTokenizer::from_folder(&folder).unwrap();
        // `Ġ,` = 3182, `Ġ.` = 2411, `Ġ?` = 2506 in the Whisper v2 vocabulary.
        let raw = t.tk.decode(&[3182, 2411, 2506], false).unwrap();
        assert_eq!(raw, " , . ?");
        assert_eq!(t.decode(&[3182, 2411, 2506]), ",.?");
        assert_eq!(t.unknown_token_id, Some(50257));
        assert_eq!(t.whitespace_token, 50257); // " " is not a vocabulary token → unk
        assert_eq!(t.convert_token_to_id("<|xx|>"), Some(50257));
        assert_eq!(t.time_token_begin, 50364);
    }
}
