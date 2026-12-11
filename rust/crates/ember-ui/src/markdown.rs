//! Inline Markdown → text spans, mirroring `AttributedString(markdown:options:
//! .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))`: `**strong**` / `__strong__`,
//! `*emphasis*` / `_emphasis_`, `` `code` ``, `~~strike~~`, `[text](url)`, `<url>` autolinks and
//! backslash escapes; whitespace and newlines are preserved; unmatched delimiters stay literal.

use crate::text::TextSpan;

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
}

pub(crate) fn parse_inline(s: &str) -> Vec<TextSpan> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<TextSpan> = Vec::new();
    parse_range(&chars, Style::default(), None, &mut out);
    if out.is_empty() {
        out.push(TextSpan { text: String::new(), ..Default::default() });
    }
    out
}

fn push(out: &mut Vec<TextSpan>, text: &str, st: Style, code: bool, link: &Option<String>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.bold == st.bold && last.italic == st.italic && last.strikethrough == st.strike && last.code == code && last.link == *link {
            last.text.push_str(text);
            return;
        }
    }
    out.push(TextSpan { text: text.to_string(), bold: st.bold, italic: st.italic, strikethrough: st.strike, code, link: link.clone(), ..Default::default() });
}

fn find_closing(chars: &[char], from: usize, delim: &[char]) -> Option<usize> {
    let mut i = from;
    while i + delim.len() <= chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '`' {
            // Skip code spans.
            if let Some(e) = chars[i + 1..].iter().position(|c| *c == '`') {
                i += e + 2;
                continue;
            }
        }
        if chars[i..i + delim.len()] == *delim && i > from && !chars[i - 1].is_whitespace() {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_range(chars: &[char], st: Style, link: Option<String>, out: &mut Vec<TextSpan>) {
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<TextSpan>| {
        push(out, buf, st, false, &link);
        buf.clear();
    };
    while i < chars.len() {
        let c = chars[i];
        // Escapes.
        if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        // Code span.
        if c == '`' {
            if let Some(e) = chars[i + 1..].iter().position(|x| *x == '`') {
                flush(&mut buf, out);
                let code: String = chars[i + 1..i + 1 + e].iter().collect();
                push(out, &code, st, true, &link);
                i += e + 2;
                continue;
            }
        }
        // Strong / strike (double delimiters).
        if i + 1 < chars.len() && ((c == '*' && chars[i + 1] == '*') || (c == '_' && chars[i + 1] == '_') || (c == '~' && chars[i + 1] == '~')) {
            let delim = [c, c];
            if i + 2 < chars.len() && !chars[i + 2].is_whitespace() {
                if let Some(e) = find_closing(chars, i + 2, &delim) {
                    flush(&mut buf, out);
                    let mut s2 = st;
                    if c == '~' {
                        s2.strike = true;
                    } else {
                        s2.bold = true;
                    }
                    parse_range(&chars[i + 2..e], s2, link.clone(), out);
                    i = e + 2;
                    continue;
                }
            }
        }
        // Emphasis.
        if (c == '*' || c == '_') && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
            let intraword_underscore = c == '_' && i > 0 && chars[i - 1].is_alphanumeric();
            if !intraword_underscore {
                if let Some(e) = find_closing(chars, i + 1, &[c]) {
                    let closes_word = c != '_' || e + 1 >= chars.len() || !chars[e + 1].is_alphanumeric();
                    if closes_word {
                        flush(&mut buf, out);
                        let mut s2 = st;
                        s2.italic = true;
                        parse_range(&chars[i + 1..e], s2, link.clone(), out);
                        i = e + 1;
                        continue;
                    }
                }
            }
        }
        // Links [text](url).
        if c == '[' && link.is_none() {
            if let Some(close) = find_bracket(chars, i) {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(pe) = chars[close + 2..].iter().position(|x| *x == ')') {
                        flush(&mut buf, out);
                        let url: String = chars[close + 2..close + 2 + pe].iter().collect();
                        parse_range(&chars[i + 1..close], st, Some(url.trim().to_string()), out);
                        i = close + 3 + pe;
                        continue;
                    }
                }
            }
        }
        // Autolinks <scheme:...>.
        if c == '<' && link.is_none() {
            if let Some(e) = chars[i + 1..].iter().position(|x| *x == '>') {
                let inner: String = chars[i + 1..i + 1 + e].iter().collect();
                if inner.contains("://") && !inner.contains(char::is_whitespace) {
                    flush(&mut buf, out);
                    push(out, &inner, st, false, &Some(inner.clone()));
                    i += e + 2;
                    continue;
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, out);
}

fn find_bracket(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &str) -> Vec<(String, bool, bool, bool, bool)> {
        parse_inline(s).into_iter().map(|t| (t.text, t.bold, t.italic, t.code, t.link.is_some())).collect()
    }

    #[test]
    fn basic_inline() {
        let k = kinds("Plain **bold** and *italic* and `code` and [link](https://x.y)");
        assert_eq!(k[0], ("Plain ".into(), false, false, false, false));
        assert_eq!(k[1], ("bold".into(), true, false, false, false));
        assert_eq!(k[3], ("italic".into(), false, true, false, false));
        assert_eq!(k[5], ("code".into(), false, false, true, false));
        assert_eq!(k[7], ("link".into(), false, false, false, true));
    }

    #[test]
    fn preserves_whitespace_and_literals() {
        assert_eq!(parse_inline("a  *  b\nc").iter().map(|s| s.text.clone()).collect::<String>(), "a  *  b\nc");
        assert_eq!(parse_inline("snake_case_name").iter().map(|s| s.text.clone()).collect::<String>(), "snake_case_name");
        assert_eq!(parse_inline(r"\*not\*").iter().map(|s| s.text.clone()).collect::<String>(), "*not*");
    }

    #[test]
    fn strike() {
        let s = parse_inline("x ~~y~~");
        assert!(s[1].strikethrough);
    }
}
