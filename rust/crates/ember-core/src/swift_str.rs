//! Swift `String` / Foundation `CharacterSet` semantics used by the ported logic.
//!
//! - Swift `Character` is an extended grapheme cluster → [`count`], [`prefix`], [`drop_first`],
//!   [`split_graphemes`], [`first_index_of`] work on graphemes.
//! - `CharacterSet.alphanumerics` = General_Category L*, M*, N*; `.decimalDigits` = Nd;
//!   `.whitespaces` = Zs + U+0009; `.whitespacesAndNewlines` = Z* + U+000A…U+000D + U+0085.
//! - `String.lowercased()` maps every scalar through its full, context-free lowercase mapping
//!   (no final-sigma rule, unlike `str::to_lowercase`).
//! - Swift `String ==`/hashing use canonical equivalence → [`nfc`] keys.

use std::borrow::Cow;

use icu_normalizer::ComposingNormalizerBorrowed;
use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup, NumericType};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// `CharacterSet.alphanumerics.contains(scalar)`.
pub fn is_alphanumeric(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let gc = CodePointMapData::<GeneralCategory>::new().get(c);
    GeneralCategoryGroup::Letter.contains(gc)
        || GeneralCategoryGroup::Mark.contains(gc)
        || GeneralCategoryGroup::Number.contains(gc)
}

/// `CharacterSet.decimalDigits.contains(scalar)` (General_Category Nd).
pub fn is_decimal_digit(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_digit();
    }
    CodePointMapData::<GeneralCategory>::new().get(c) == GeneralCategory::DecimalNumber
}

/// `CharacterSet.whitespaces`: General_Category Zs plus U+0009.
pub fn is_whitespace(c: char) -> bool {
    c == '\t' || c == ' ' || (!c.is_ascii() && CodePointMapData::<GeneralCategory>::new().get(c) == GeneralCategory::SpaceSeparator)
}

/// `CharacterSet.whitespacesAndNewlines`: General_Category Z*, U+000A…U+000D, U+0085.
pub fn is_whitespace_or_newline(c: char) -> bool {
    if c.is_ascii() {
        return matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r');
    }
    c == '\u{85}' || GeneralCategoryGroup::Separator.contains(CodePointMapData::<GeneralCategory>::new().get(c))
}

/// Swift `Character.isNumber`: the first scalar has a Numeric_Type.
pub fn character_is_number(grapheme: &str) -> bool {
    grapheme
        .chars()
        .next()
        .is_some_and(|c| CodePointMapData::<NumericType>::new().get(c) != NumericType::None)
}

/// Swift `String.lowercased()`.
pub fn lowercased(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.chars().flat_map(char::to_lowercase).collect()
}

/// NFC form — the key under which Swift's canonical-equivalence `==` / `Hashable` agree.
pub fn nfc(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        return Cow::Borrowed(s);
    }
    ComposingNormalizerBorrowed::new_nfc().normalize(s)
}

/// Swift `==` on strings (canonical equivalence).
pub fn swift_eq(a: &str, b: &str) -> bool {
    a == b || nfc(a) == nfc(b)
}

/// `trimmingCharacters(in:)` with a scalar predicate.
pub fn trim_by(s: &str, set: impl Fn(char) -> bool) -> &str {
    s.trim_matches(set)
}

/// `trimmingCharacters(in: .whitespaces)`.
pub fn trim_ws(s: &str) -> &str {
    trim_by(s, is_whitespace)
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trim_wsnl(s: &str) -> &str {
    trim_by(s, is_whitespace_or_newline)
}

/// `trimmingCharacters(in: CharacterSet(charactersIn: chars))`.
pub fn trim_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    trim_by(s, |c| chars.contains(c))
}

/// `true` when `idx` is a grapheme-cluster boundary of `s`.
pub fn is_grapheme_boundary(s: &str, idx: usize) -> bool {
    if idx == 0 || idx == s.len() {
        return true;
    }
    if !s.is_char_boundary(idx) {
        return false;
    }
    GraphemeCursor::new(idx, s.len(), true).is_boundary(s, 0).unwrap_or(false)
}

/// Swift `String.hasPrefix` (Character-wise: the prefix must end on a grapheme boundary).
pub fn has_prefix(s: &str, prefix: &str) -> bool {
    s.starts_with(prefix) && is_grapheme_boundary(s, prefix.len())
}

/// Swift `String.count`.
pub fn count(s: &str) -> usize {
    if s.is_ascii() && !s.contains('\r') {
        return s.len();
    }
    s.graphemes(true).count()
}

/// Swift `prefix(n)` on a String (first `n` Characters).
pub fn prefix(s: &str, n: usize) -> &str {
    match s.grapheme_indices(true).nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Swift `dropFirst(n)` on a String.
pub fn drop_first(s: &str, n: usize) -> &str {
    match s.grapheme_indices(true).nth(n) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// Byte offset of the first Character equal to `ch` (`firstIndex(of:)`).
pub fn first_index_of(s: &str, ch: &str) -> Option<usize> {
    s.grapheme_indices(true).find(|(_, g)| *g == ch).map(|(i, _)| i)
}

/// Swift `split(whereSeparator:)` / `split(separator:)` on a String: Character-wise, empty
/// subsequences omitted.
pub fn split_graphemes(s: &str, is_sep: impl Fn(&str) -> bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, g) in s.grapheme_indices(true) {
        if is_sep(g) {
            if i > start {
                out.push(&s[start..i]);
            }
            start = i + g.len();
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `components(separatedBy: CharacterSet.alphanumerics.inverted)` filtered to non-empty.
pub fn alphanumeric_words(s: &str) -> Vec<&str> {
    s.split(|c: char| !is_alphanumeric(c)).filter(|w| !w.is_empty()).collect()
}

/// Foundation `range(of:options: .caseInsensitive)` for an ASCII needle: byte range of the
/// first case-insensitive occurrence.
pub fn find_case_insensitive(haystack: &str, needle: &str) -> Option<std::ops::Range<usize>> {
    debug_assert!(needle.is_ascii());
    let n: Vec<char> = needle.chars().map(|c| c.to_ascii_lowercase()).collect();
    for (start, _) in haystack.char_indices() {
        let mut it = haystack[start..].char_indices();
        let mut ok = true;
        for want in &n {
            match it.next() {
                Some((_, c)) if c.to_lowercase().eq(std::iter::once(*want)) => {}
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            let end = it.next().map_or(haystack.len(), |(i, _)| start + i);
            return Some(start..end);
        }
    }
    None
}

/// Foundation `localizedCaseInsensitiveCompare` (current locale), via NSString.
pub fn localized_case_insensitive_compare(a: &str, b: &str) -> std::cmp::Ordering {
    use objc2_foundation::{NSComparisonResult, NSString};
    let (na, nb) = (NSString::from_str(a), NSString::from_str(b));
    match na.localizedCaseInsensitiveCompare(&nb) {
        NSComparisonResult::Ascending => std::cmp::Ordering::Less,
        NSComparisonResult::Descending => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    }
}

/// Foundation `localizedCaseInsensitiveContains` (current locale), via NSString.
pub fn localized_case_insensitive_contains(haystack: &str, needle: &str) -> bool {
    use objc2_foundation::NSString;
    NSString::from_str(haystack).localizedCaseInsensitiveContainsString(&NSString::from_str(needle))
}

/// Sort with a Swift `areInIncreasingOrder` predicate (stable, like Swift's `sorted(by:)`).
pub fn sort_by_less<T>(v: &mut [T], less: impl Fn(&T, &T) -> bool) {
    v.sort_by(|a, b| {
        if less(a, b) {
            std::cmp::Ordering::Less
        } else if less(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_classes() {
        assert!(is_alphanumeric('ё'));
        assert!(is_alphanumeric('微'));
        assert!(is_alphanumeric('\u{301}'));
        assert!(!is_alphanumeric('-'));
        assert!(is_whitespace('\u{A0}'));
        assert!(!is_whitespace('\n'));
        assert!(is_whitespace_or_newline('\u{2028}'));
        assert!(character_is_number("5"));
        assert!(character_is_number("½"));
        assert!(!character_is_number(":"));
    }

    #[test]
    fn graphemes_and_case() {
        assert_eq!(lowercased("ΣΑΣ"), "σασ");
        assert_eq!(count("e\u{301}x"), 2);
        assert_eq!(prefix("ab\r\ncd", 3), "ab\r\n");
        assert!(!has_prefix("# \u{301}x", "# "));
        assert!(has_prefix("# x", "# "));
        assert_eq!(split_graphemes(" a  b ", |g| g == " "), vec!["a", "b"]);
        assert!(swift_eq("e\u{301}", "é"));
        assert_eq!(find_case_insensitive("x TL;DR y", "tl;dr"), Some(2..7));
    }
}
