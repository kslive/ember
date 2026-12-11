//! JSON text exactly as Swift `JSONEncoder()` (default options) writes the summary columns
//! (MeetingStore.swift:236-237): compact, `/` escaped as `\/`, non-ASCII raw UTF-8, `"` `\\`
//! and control characters escaped (`\b \f \n \r \t`, others `\u00xx`), synthesized `Codable`
//! key order (declaration order; nil optionals omitted).

use ember_core::SummaryTask;

pub(crate) fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `JSONEncoder().encode([String])`.
pub fn encode_strings(v: &[String]) -> String {
    let mut out = String::from("[");
    for (i, s) in v.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(&mut out, s);
    }
    out.push(']');
    out
}

/// `JSONEncoder().encode([SummaryTask])` — `{"id":…,"text":…[,"assignee":…]}`.
pub fn encode_tasks(v: &[SummaryTask]) -> String {
    let mut out = String::from("[");
    for (i, t) in v.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        string(&mut out, &t.id);
        out.push_str(",\"text\":");
        string(&mut out, &t.text);
        if let Some(a) = &t.assignee {
            out.push_str(",\"assignee\":");
            string(&mut out, a);
        }
        out.push('}');
    }
    out.push(']');
    out
}

/// `(try? JSONDecoder().decode([String].self, …)) ?? []`.
pub fn decode_strings(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

/// `(try? JSONDecoder().decode([SummaryTask].self, …)) ?? []` (`id`, `text` required).
pub fn decode_tasks(s: &str) -> Vec<SummaryTask> {
    serde_json::from_str(s).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swift_encoder_shape() {
        assert_eq!(encode_strings(&[]), "[]");
        assert_eq!(encode_strings(&["a/b".into(), "Привет \"x\"\n".into()]), r#"["a\/b","Привет \"x\"\n"]"#);
        let t = vec![
            SummaryTask { id: "1".into(), text: "t".into(), assignee: None },
            SummaryTask { id: "2".into(), text: "u".into(), assignee: Some("Ann".into()) },
        ];
        let enc = encode_tasks(&t);
        assert_eq!(enc, r#"[{"id":"1","text":"t"},{"id":"2","text":"u","assignee":"Ann"}]"#);
        assert_eq!(decode_tasks(&enc), t);
        assert_eq!(decode_strings(r#"["a\/b"]"#), vec!["a/b".to_string()]);
        assert!(decode_tasks(r#"[{"text":"no id"}]"#).is_empty(), "missing id → whole array []");
        assert!(decode_strings("garbage").is_empty());
    }
}
