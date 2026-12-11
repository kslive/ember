//! `ThinkStripper` (`Services/Summary/SummaryService.swift:359-367`).
use regex::Regex;
use std::sync::LazyLock;

static THINK_BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<think>.*?</think>").unwrap());

/// Removes `<think>…</think>` blocks, stray `<think>` / `</think>` / `/no_think`, then trims
/// whitespace and newlines.
pub fn strip(s: &str) -> String {
    let out = THINK_BLOCK.replace_all(s, "");
    let out = out.replace("<think>", "").replace("</think>", "").replace("/no_think", "");
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::strip;

    // SummaryLogicTests.swift:178-184
    #[test]
    fn think_stripper_removes_reasoning() {
        assert_eq!(strip("<think>reasoning…</think>\nИтог"), "Итог");
    }

    #[test]
    fn think_stripper_removes_no_think_and_trims() {
        assert_eq!(strip("  Привет /no_think  "), "Привет");
    }
}
