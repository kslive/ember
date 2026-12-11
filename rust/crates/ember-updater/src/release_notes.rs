//! Port of `Core/Sources/Logic/ReleaseNotes.swift`: the app-language section of trilingual
//! GitHub release notes, footer stripped (drives the one-time "What's new" card).

use ember_core::AppLanguage;

pub struct ReleaseNotes;

const ALL_MARKERS: [&str; 6] = ["🇬🇧", "English", "🇷🇺", "Русск", "🇨🇳", "中文"];

fn markers(language: AppLanguage) -> [&'static str; 2] {
    match language {
        AppLanguage::En => ["🇬🇧", "English"],
        AppLanguage::Ru => ["🇷🇺", "Русск"],
        AppLanguage::Zh => ["🇨🇳", "中文"],
    }
}

/// Swift `trimmingCharacters(in: .whitespacesAndNewlines)`.
fn trim_ws_nl(s: &str) -> &str {
    s.trim_matches(char::is_whitespace)
}

impl ReleaseNotes {
    /// Localized section (footer stripped); whole stripped body when no section is found.
    pub fn localized_section(body: &str, language: AppLanguage) -> String {
        let stripped = Self::strip_footer(body);
        let wanted = markers(language);
        let mut collected: Vec<&str> = Vec::new();
        let mut in_section = false;
        for line in stripped.split('\n') {
            let is_heading = line.starts_with("## ");
            if is_heading && wanted.iter().any(|m| line.contains(m)) {
                in_section = true;
                continue;
            }
            if is_heading && ALL_MARKERS.iter().any(|m| line.contains(m)) {
                if in_section {
                    break;
                }
                continue;
            }
            if in_section {
                collected.push(line);
            }
        }
        let joined = collected.join("\n");
        let section = trim_ws_nl(&joined);
        if section.is_empty() { stripped } else { section.to_string() }
    }

    /// Drops everything from the LAST line equal to `---` (trimmed of spaces/tabs).
    pub fn strip_footer(body: &str) -> String {
        let lines: Vec<&str> = body.split('\n').collect();
        let is_sep = |l: &&str| l.trim_matches(|c: char| c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')) == "---";
        if let Some(cut) = lines.iter().rposition(is_sep) {
            return trim_ws_nl(&lines[..cut].join("\n")).to_string();
        }
        trim_ws_nl(body).to_string()
    }
}

#[cfg(test)]
mod tests {
    //! Port of `native/Tests/ReleaseNotesTests.swift`.
    use super::*;

    const BODY: &str = "## 🇬🇧 English — Ember 1.5.0 — DeepSeek cloud summaries

- **NEW: optional DeepSeek API key** for summaries.
- **NEW: narrative summaries.**

## 🇷🇺 Русский — Ember 1.5.0 — Саммари через DeepSeek

- **НОВОЕ: опциональный ключ DeepSeek API** для саммари.
- **НОВОЕ: повествовательные саммари.**

## 🇨🇳 中文 — Ember 1.5.0 — DeepSeek 云端摘要

- **新功能：可选的 DeepSeek API 密钥**。

---
Requires macOS 14.4+ (Apple Silicon). Ad-hoc signed.

SHA256: abc123";

    #[test]
    fn test_extracts_russian_section() {
        let s = ReleaseNotes::localized_section(BODY, AppLanguage::Ru);
        assert!(s.contains("повествовательные саммари"));
        assert!(!s.contains("NEW: optional DeepSeek"));
        assert!(!s.contains("新功能"));
        assert!(!s.contains("SHA256"));
        assert!(!s.contains("Requires macOS"));
    }

    #[test]
    fn test_extracts_english_section() {
        let s = ReleaseNotes::localized_section(BODY, AppLanguage::En);
        assert!(s.contains("narrative summaries"));
        assert!(!s.contains("НОВОЕ"));
    }

    #[test]
    fn test_extracts_chinese_section() {
        let s = ReleaseNotes::localized_section(BODY, AppLanguage::Zh);
        assert!(s.contains("新功能"));
        assert!(!s.contains("narrative"));
    }

    #[test]
    fn test_falls_back_to_whole_body_without_language_sections() {
        let s = ReleaseNotes::localized_section("Just some notes\n\n- one fix\n\n---\nSHA256: def", AppLanguage::Ru);
        assert!(s.contains("one fix"));
        assert!(!s.contains("SHA256"));
    }

    #[test]
    fn test_strip_footer_without_separator_keeps_all() {
        assert_eq!(ReleaseNotes::strip_footer("  hello\nworld  "), "hello\nworld");
    }
}
