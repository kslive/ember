//! Foundation string semantics used by the ported Swift code.

use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

/// Swift `String.count` (grapheme clusters).
pub fn gcount(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Swift `String(s.suffix(n))` over graphemes.
pub fn gsuffix(s: &str, n: usize) -> &str {
    let total = gcount(s);
    if total <= n {
        return s;
    }
    gdrop_first(s, total - n)
}

/// Swift `String(s.dropFirst(n))` over graphemes.
pub fn gdrop_first(s: &str, n: usize) -> &str {
    match s.grapheme_indices(true).nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// Swift `String(s.prefix(n))` over graphemes.
pub fn gprefix(s: &str, n: usize) -> &str {
    match s.grapheme_indices(true).nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `CharacterSet.whitespaces` (Zs + tab; no newlines).
pub fn is_ws(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'))
}

/// `trimmingCharacters(in: .whitespaces)`.
pub fn trim_ws(s: &str) -> &str {
    s.trim_matches(is_ws)
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trim_wsnl(s: &str) -> &str {
    s.trim()
}

/// `CharacterSet.alphanumerics` (Unicode L*, M*, N*).
pub fn is_alnum(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

/// `s.components(separatedBy: CharacterSet.alphanumerics.inverted)` without empties.
pub fn alnum_words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !is_alnum(c)).filter(|w| !w.is_empty())
}
