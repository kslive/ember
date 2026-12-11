//! Text post-filters shared by every engine (`TranscriptionService.swift:656-717`).

use std::sync::LazyLock;

use ember_core::TranscriptSegment;
use regex::Regex;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

use crate::service::TranscriptionService;

/// `CharacterSet.alphanumerics` = Unicode general categories L*, M*, N*.
fn is_alphanumeric(c: char) -> bool {
    matches!(
        c.general_category_group(),
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Mark | GeneralCategoryGroup::Number
    )
}

/// `CharacterSet.punctuationCharacters` = Unicode general category P*.
fn is_punctuation(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Punctuation
}

/// `CharacterSet.whitespacesAndNewlines` (Zs + tab + U+000A–000D, U+0085, U+2028, U+2029) — identical
/// membership to Rust's `White_Space`.
pub(crate) fn is_ws(c: char) -> bool {
    c.is_whitespace()
}

/// Swift `String.count` (extended grapheme clusters).
pub(crate) fn grapheme_count(s: &str) -> usize {
    s.graphemes(true).count()
}

static CONTROL_TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<\|[^>]*\|>").expect("static regex"));

/// Well-known Whisper silence hallucinations (`:694-699`).
const HALLUCINATION_MARKERS: [&str; 14] = [
    "музыка", "music", "аплодисменты", "applause",
    "субтитры", "субтитров", "редактор субтитров", "корректор",
    "продолжение следует", "спасибо за просмотр", "спасибо за внимание",
    "подписывайтесь", "thanks for watching", "subscribe",
];

/// YouTube-credits tokens that mark a hallucination anywhere in the text (`:703-705`).
const HALLUCINATION_SUBSTRINGS: [&str; 5] = ["dimatorzok", "торзок", "amara.org", "субтитры создавал", "субтитры сделал"];

/// Trim set of `isHallucination` (`:707`).
const HALLUCINATION_TRIM: &[char] = &[
    ' ', '[', ']', '(', ')', '【', '】', '.', ',', '!', '?', '…', '—', '-', '*', '"', '\'', '«', '»', '\n', '\t',
];

impl TranscriptionService {
    /// Strips WhisperKit control/timestamp tokens (`<|...|>`) and trims whitespace (`:686-689`).
    pub fn clean_text(s: &str) -> String {
        CONTROL_TOKENS.replace_all(s, "").trim_matches(is_ws).to_string()
    }

    /// True when the text carries at least one letter/mark/digit (`:659-661`).
    pub fn has_speech(text: &str) -> bool {
        text.chars().any(is_alphanumeric)
    }

    /// Whisper silence/non-speech hallucination detector (`:706-717`).
    pub fn is_hallucination(text: &str) -> bool {
        let lower = text.to_lowercase();
        let n = lower.trim_matches(HALLUCINATION_TRIM);
        let n_count = grapheme_count(n);
        for m in HALLUCINATION_MARKERS {
            if n == m {
                return true;
            }
            if n.starts_with(m) && n_count <= grapheme_count(m) + 18 {
                return true;
            }
        }
        HALLUCINATION_SUBSTRINGS.iter().any(|s| n.contains(s))
    }

    /// Collapses runs of consecutive segments with identical normalized text (`:668-682`).
    pub fn collapse_repeats(segs: Vec<TranscriptSegment>) -> Vec<TranscriptSegment> {
        let mut out: Vec<TranscriptSegment> = Vec::with_capacity(segs.len());
        let mut last_norm = String::new();
        for seg in segs {
            let lower = seg.text.to_lowercase();
            let norm = lower.trim_matches(|c: char| is_punctuation(c) || is_ws(c));
            if let Some(last) = out.last_mut()
                && norm == last_norm
            {
                last.end_seconds = last.end_seconds.max(seg.end_seconds);
                continue;
            }
            last_norm = norm.to_string();
            out.push(seg);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    //! Port of `Tests/TranscriptionLogicTests.swift` (text filter parts).
    use super::*;
    use crate::segment::new_segment;

    type S = TranscriptionService;

    fn seg(text: &str, start: f64, end: f64) -> TranscriptSegment {
        new_segment("m", text, start, end)
    }

    #[test]
    fn strips_control_tokens() {
        assert_eq!(S::clean_text("<|startoftranscript|>Привет<|0.00|>"), "Привет");
    }

    #[test]
    fn strips_multiple_tokens_and_trims() {
        assert_eq!(S::clean_text("  <|ru|><|transcribe|> Привет мир <|endoftext|> "), "Привет мир");
    }

    #[test]
    fn only_tokens_becomes_empty() {
        assert_eq!(S::clean_text("<|nospeech|>"), "");
    }

    #[test]
    fn plain_text_unchanged() {
        assert_eq!(S::clean_text("обычный текст"), "обычный текст");
    }

    #[test]
    fn hallucinations_are_detected() {
        assert!(S::is_hallucination("[музыка]"));
        assert!(S::is_hallucination("Музыка"));
        assert!(S::is_hallucination("Редактор субтитров А.Семкин"));
        assert!(S::is_hallucination("Продолжение следует..."));
        assert!(S::is_hallucination("[Music]"));
        assert!(S::is_hallucination("Подписывайтесь"));
    }

    #[test]
    fn real_speech_is_not_hallucination() {
        assert!(!S::is_hallucination("давай обсудим бюджет на квартал"));
        assert!(!S::is_hallucination("мне нравится эта музыка в проекте"));
        assert!(!S::is_hallucination("Привет, как дела"));
    }

    #[test]
    fn hallucination_prefix_boundary() {
        assert!(S::is_hallucination("музыка слышна"));
        assert!(!S::is_hallucination("музыка для релаксации и хорошего настроения вечером"));
    }

    #[test]
    fn hallucination_substring_markers() {
        assert!(S::is_hallucination("Субтитры создавал DimaTorzok"));
        assert!(S::is_hallucination("Субтитры сделал DimaTorzok"));
        assert!(S::is_hallucination("Subtitles by the Amara.org community"));
        assert!(!S::is_hallucination("нужно поправить субтитры к ролику до пятницы обязательно"));
    }

    #[test]
    fn collapse_repeats_degenerate_run() {
        let run: Vec<_> = (0..12).map(|i| seg("и", i as f64, i as f64 + 0.5)).collect();
        let out = S::collapse_repeats(run);
        assert_eq!(out.len(), 1);
        assert!((out[0].start_seconds - 0.0).abs() < 0.001);
        assert!((out[0].end_seconds - 11.5).abs() < 0.001);
    }

    #[test]
    fn collapse_repeats_normalizes_case_and_punctuation() {
        let out = S::collapse_repeats(vec![seg("И.", 0.0, 1.0), seg("и", 1.0, 2.0), seg(" и ", 2.0, 3.0)]);
        assert_eq!(out.len(), 1);
        assert!((out[0].end_seconds - 3.0).abs() < 0.001);
    }

    #[test]
    fn collapse_repeats_keeps_alternating_and_normal_speech() {
        let alt = vec![seg("и", 0.0, 1.0), seg("да", 1.0, 2.0), seg("и", 2.0, 3.0)];
        assert_eq!(S::collapse_repeats(alt).len(), 3);
        let speech = vec![seg("привет как дела", 0.0, 2.0), seg("нормально а у тебя", 2.0, 4.0)];
        assert_eq!(S::collapse_repeats(speech).len(), 2);
        assert!(S::collapse_repeats(vec![]).is_empty());
        assert_eq!(S::collapse_repeats(vec![seg("одно", 0.0, 1.0)]).len(), 1);
    }

    #[test]
    fn has_speech_filters_punctuation_only() {
        assert!(!S::has_speech("-"));
        assert!(!S::has_speech("—"));
        assert!(!S::has_speech("..."));
        assert!(!S::has_speech("   "));
        assert!(!S::has_speech(""));
        assert!(S::has_speech("привет"));
        assert!(S::has_speech("АЗС 2025"));
        assert!(S::has_speech("- Выложи"));
    }
}
