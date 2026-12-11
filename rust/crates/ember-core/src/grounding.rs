//! `Logic/SummaryGrounding.swift`: speaker roster, verbatim key numbers and the literal-support
//! fact verifier for the facts-then-write summary pipeline.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::swift_str::{self as ss, nfc};

pub struct SummaryGrounding;

/// `(?:[а-яёa-z]+[ \t]+)?\d+(?:[.,]\d+)?%?(?:[ \t]+[а-яёa-z]+)?`, `.caseInsensitive`.
static KEY_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[а-яёa-z]+[ \t]+)?\d+(?:[.,]\d+)?%?(?:[ \t]+[а-яёa-z]+)?").expect("static regex")
});

/// `\[[^\]]*\]` (extractor tags like `[Задача]`).
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]").expect("static regex"));

impl SummaryGrounding {
    /// Unique speaker labels in order of first appearance, parsed from "Label: text" lines
    /// (label ≤ 24 Characters, no `[`). SummaryGrounding.swift:12-24.
    pub fn roster(transcript: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for line in transcript.split('\n') {
            let Some(colon) = ss::first_index_of(line, ":") else { continue };
            let label = ss::trim_ws(&line[..colon]);
            if label.is_empty()
                || ss::count(label) > 24
                || ss::first_index_of(label, "[").is_some()
                || !seen.insert(nfc(label).into_owned())
            {
                continue;
            }
            out.push(label.to_string());
        }
        out
    }

    /// Verbatim numeric mentions with a word of context on each side; deduped
    /// (case-insensitively), capped. SummaryGrounding.swift:29-43.
    pub fn key_numbers(transcript: &str, cap: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for m in KEY_NUMBER.find_iter(transcript) {
            let snippet = ss::trim_wsnl(m.as_str());
            if !snippet.chars().any(ss::is_decimal_digit) || !seen.insert(nfc(&ss::lowercased(snippet)).into_owned()) {
                continue;
            }
            out.push(snippet.to_string());
            if out.len() >= cap {
                break;
            }
        }
        out
    }

    /// `keyNumbers(fromTranscript:)` with the default cap of 20.
    pub fn key_numbers_default(transcript: &str) -> Vec<String> {
        Self::key_numbers(transcript, 20)
    }

    /// Keeps only fact lines the transcript supports: content words compare by 5-Character
    /// prefix (≥ 60 % supported), every digit token must occur literally. SummaryGrounding.swift:51-66.
    pub fn verified_facts(facts: &str, transcript: &str) -> String {
        let exact: HashSet<String> = words(transcript).into_iter().collect();
        let prefixes: HashSet<String> = exact.iter().map(|w| ss::prefix(w, 5).to_string()).collect();
        let kept: Vec<&str> = facts
            .split('\n')
            .filter(|line| {
                let untagged = TAG.replace_all(line, "");
                let tokens = words(&untagged);
                if tokens.len() < 3 {
                    return !ss::trim_ws(&untagged).is_empty();
                }
                if !tokens.iter().filter(|t| t.chars().any(ss::is_decimal_digit)).all(|t| exact.contains(t)) {
                    return false;
                }
                let content: Vec<&String> = tokens.iter().filter(|t| ss::count(t) >= 3).collect();
                if content.is_empty() {
                    return true;
                }
                let supported = content.iter().filter(|t| prefixes.contains(ss::prefix(t, 5))).count();
                supported as f64 / content.len() as f64 >= 0.6
            })
            .collect();
        ss::trim_wsnl(&kept.join("\n")).to_string()
    }
}

/// Lowercased alphanumeric words (NFC keys).
fn words(text: &str) -> Vec<String> {
    let lowered = ss::lowercased(text);
    ss::alphanumeric_words(&lowered).into_iter().map(|w| nfc(w).into_owned()).collect()
}

#[cfg(test)]
mod tests {
    //! SummaryLogicTests.swift › SummaryGroundingTests.
    use super::*;

    const TRANSCRIPT: &str = "Я: давай накинем четыре дня на задачу\n\
Собеседник 1: у меня выходит шесть с половиной дней, точнее 6,5\n\
Собеседник 2: тарифы это 0,5 дня и еще 80 процентов готово\n\
Я: окей, бэк-офис ходит на стейдж и на прод";

    #[test]
    fn test_roster_in_order_of_appearance() {
        assert_eq!(SummaryGrounding::roster(TRANSCRIPT), vec!["Я", "Собеседник 1", "Собеседник 2"]);
    }

    #[test]
    fn test_roster_ignores_timecodes_and_long_prefixes() {
        let t = "[00:01] длинный текст без метки: с двоеточием\nЯ: привет";
        assert_eq!(SummaryGrounding::roster(t), vec!["Я"]);
    }

    #[test]
    fn test_key_numbers_find_verbatim_mentions() {
        let numbers = SummaryGrounding::key_numbers_default(TRANSCRIPT);
        assert!(numbers.iter().any(|n| n.contains("6,5")));
        assert!(numbers.iter().any(|n| n.contains("80")));
        assert!(!numbers.is_empty());
    }

    #[test]
    fn test_key_numbers_cap() {
        let many = (1..=40).map(|i| format!("число {i} штук")).collect::<Vec<_>>().join("\n");
        assert_eq!(SummaryGrounding::key_numbers(&many, 20).len(), 20);
    }

    #[test]
    fn test_verified_facts_keeps_supported_drops_invented() {
        let facts = "- [Задача] Собеседник 1 оценил задачу в шесть с половиной дней\n\
- [Факт] Обсудили квартальный бюджет маркетинга на миллион\n\
- [Решение] бэк-офис должен ходить только на прод";
        let verified = SummaryGrounding::verified_facts(facts, TRANSCRIPT);
        assert!(verified.contains("шесть с половиной"));
        assert!(verified.contains("бэк-офис"));
        assert!(!verified.contains("маркетинга"));
    }

    #[test]
    fn test_verified_facts_drops_unsupported_digits() {
        let facts = "- [Факт] оценка составила 99 дней";
        assert!(SummaryGrounding::verified_facts(facts, TRANSCRIPT).is_empty());
    }

    #[test]
    fn test_verified_facts_empty_input() {
        assert!(SummaryGrounding::verified_facts("", TRANSCRIPT).is_empty());
    }
}
