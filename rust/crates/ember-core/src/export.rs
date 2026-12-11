//! `Export/SummaryExport.swift`: Obsidian-flavoured `.md` export of a meeting summary.
//! Dates use a `DateFormatter()` with only `dateFormat` set (current locale/time zone),
//! via `ember_platform::format::date_current_locale`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ember_platform::format::date_current_locale;

use crate::swift_str as ss;

pub struct SummaryExport;

impl SummaryExport {
    /// YAML front-matter + markdown body (+ trailing newline). The title is unused (Swift `title _:`).
    pub fn front_matter(markdown: &str, _title: &str, created_at: SystemTime, type_label: &str) -> String {
        let d = date_current_locale(created_at, "yyyy-MM-dd");
        let t = date_current_locale(created_at, "HH:mm");
        format!(
            "---\ndate: {d}\ntime: \"{t}\"\ndevice: \"Mac\"\ntype: \"{type_label}\"\ntags: [meeting]\n---\n\n{markdown}\n"
        )
    }

    /// Inverse of `front_matter`: the markdown body of an exported file (trimmed); files
    /// without front matter pass through unchanged.
    pub fn strip_front_matter(content: &str) -> String {
        if !ss::has_prefix(content, "---\n") {
            return content.to_string();
        }
        let rest = &content[4..];
        match rest.find("\n---\n") {
            Some(i) => ss::trim_wsnl(&rest[i + 5..]).to_string(),
            None => content.to_string(),
        }
    }

    /// Per-day subfolder `dd.MM.yyyy`.
    pub fn date_folder(created_at: SystemTime) -> String {
        date_current_locale(created_at, "dd.MM.yyyy")
    }

    /// `<title>.md` with `/\:*?"<>|\n\r\t` → `-`, trimmed, ≤ 100 Characters; `HH-mm.md` when empty.
    pub fn file_name(title: &str, created_at: SystemTime) -> String {
        let replaced: String =
            title.chars().map(|c| if "/\\:*?\"<>|\n\r\t".contains(c) { '-' } else { c }).collect();
        let safe = ss::trim_wsnl(&replaced);
        if !safe.is_empty() {
            return format!("{}.md", ss::prefix(safe, 100));
        }
        date_current_locale(created_at, "HH-mm") + ".md"
    }

    /// Writes the summary to `<folder>/<dd.MM.yyyy>/<file>` and returns its path (`None` on
    /// failure / empty folder / empty markdown).
    pub fn write(markdown: &str, title: &str, created_at: SystemTime, type_label: &str, folder: &str) -> Option<PathBuf> {
        if folder.is_empty() || markdown.is_empty() {
            return None;
        }
        let dir = Path::new(folder).join(Self::date_folder(created_at));
        let _ = std::fs::create_dir_all(&dir);
        let url = dir.join(Self::file_name(title, created_at));
        let content = Self::front_matter(markdown, title, created_at, type_label);
        crate::summary_templates::write_atomic(&url, &content).ok().map(|_| url)
    }
}

#[cfg(test)]
mod tests {
    //! SummaryExportTests.swift.
    use super::*;
    use crate::test_support::local_date;

    #[test]
    fn test_file_name_from_title() {
        assert_eq!(SummaryExport::file_name("Планёрка по релизу", local_date(2026, 6, 1, 10, 0)), "Планёрка по релизу.md");
    }

    #[test]
    fn test_file_name_sanitizes_illegal_chars() {
        assert_eq!(SummaryExport::file_name("a/b:c*d?", local_date(2026, 6, 1, 10, 0)), "a-b-c-d-.md");
    }

    #[test]
    fn test_file_name_empty_falls_back_to_time() {
        assert_eq!(SummaryExport::file_name("   ", local_date(2026, 6, 1, 9, 7)), "09-07.md");
    }

    #[test]
    fn test_date_folder_format() {
        assert_eq!(SummaryExport::date_folder(local_date(2026, 2, 1, 10, 0)), "01.02.2026");
        assert_eq!(SummaryExport::date_folder(local_date(2026, 12, 31, 0, 0)), "31.12.2026");
    }

    #[test]
    fn test_front_matter_contains_yaml_and_body() {
        let fm = SummaryExport::front_matter("# Тема\nтекст", "Тема", local_date(2026, 6, 1, 9, 7), "Встреча");
        assert!(fm.contains("date: 2026-06-01"));
        assert!(fm.contains("time: \"09:07\""));
        assert!(fm.contains("type: \"Встреча\""));
        assert!(fm.contains("tags: [meeting]"));
        assert!(fm.contains("# Тема"));
    }

    #[test]
    fn test_write_creates_file_in_date_subfolder() {
        let dir = std::env::temp_dir().join(format!("ember-export-{}", crate::models::new_uuid_string()));
        let url = SummaryExport::write("# X\nbody", "X", local_date(2026, 6, 1, 10, 0), "Meeting", dir.to_str().unwrap());
        assert!(url.is_some());
        let url = url.unwrap();
        assert_eq!(url.file_name().unwrap(), "X.md");
        assert_eq!(url.parent().unwrap().file_name().unwrap(), "01.06.2026");
        assert_eq!(url.parent().unwrap().parent().unwrap(), dir);
        assert!(url.exists());
        let content = std::fs::read_to_string(&url).unwrap_or_default();
        assert!(content.contains("tags: [meeting]"));
        assert!(content.contains("body"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_write_empty_folder_returns_nil() {
        assert!(SummaryExport::write("x", "t", SystemTime::now(), "m", "").is_none());
    }

    #[test]
    fn test_write_empty_markdown_returns_nil() {
        assert!(SummaryExport::write("", "t", SystemTime::now(), "m", std::env::temp_dir().to_str().unwrap()).is_none());
    }

    #[test]
    fn strip_front_matter_round_trip() {
        let fm = SummaryExport::front_matter("# T\nbody", "T", local_date(2026, 6, 1, 9, 7), "M");
        assert_eq!(SummaryExport::strip_front_matter(&fm), "# T\nbody");
        assert_eq!(SummaryExport::strip_front_matter("plain"), "plain");
        assert_eq!(SummaryExport::strip_front_matter("---\nno end"), "---\nno end");
    }
}
