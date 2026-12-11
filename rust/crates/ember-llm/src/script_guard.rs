//! Generation-time script guard (Rust-port addition): the vocabulary entries that would put CJK
//! text into the output. Qwen-family models occasionally code-switch into Chinese inside Russian
//! or English summaries (observed: «可能存在» from Qwen3.5 4B at temperature 0.5); banning these
//! ids as a logit mask makes that impossible at zero quality cost for ru/en output.
//!
//! A token is banned when its raw bytes contain a CJK code point, or end in an incomplete UTF-8
//! sequence that can only complete to one (byte-level BPE splits rare ideographs into byte
//! pieces, e.g. a lone `0xE4` lead byte). Lead bytes that also start non-CJK characters (`0xE2`
//! starts «—» and «…», `0xEF` the BOM) are kept, so a CJK radical / fullwidth form reachable only
//! through such a byte prefix plus a continuation-only token stays possible — far below the
//! probability mass of the whole-character tokens this removes.
use std::collections::HashMap;

/// Inclusive code-point ranges treated as CJK (Han, kana, Hangul, CJK punctuation and
/// fullwidth forms). Sorted, non-overlapping.
const CJK_RANGES: &[(u32, u32)] = &[
    (0x1100, 0x11FF),   // Hangul Jamo
    (0x2E80, 0x9FFF),   // CJK radicals … CJK punctuation, kana, bopomofo, Ext A, unified ideographs
    (0xA960, 0xA97F),   // Hangul Jamo Extended-A
    (0xAC00, 0xD7FF),   // Hangul syllables + Jamo Extended-B
    (0xF900, 0xFAFF),   // CJK compatibility ideographs
    (0xFE30, 0xFE4F),   // CJK compatibility forms
    (0xFF00, 0xFFEF),   // halfwidth / fullwidth forms (「，」「。」…)
    (0x20000, 0x3FFFF), // ideograph extensions B–H, compatibility supplement
];

pub fn is_cjk(cp: u32) -> bool {
    CJK_RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp))
}

/// Every code point in `lo..=hi` is CJK (the ranges never touch, so one range must cover it).
fn all_cjk(lo: u32, hi: u32) -> bool {
    CJK_RANGES.iter().any(|&(a, b)| a <= lo && hi <= b)
}

/// The code points an incomplete trailing UTF-8 sequence (`lead` + 0–2 continuation bytes) can
/// still complete to; `None` for 2-byte leads (all < U+0800, never CJK) and invalid bytes.
fn pending_range(tail: &[u8]) -> Option<(u32, u32)> {
    let (&lead, cont) = tail.split_first()?;
    let (len, mut lo) = match lead {
        0xE0..=0xEF => (3u32, (lead as u32 & 0x0F) << 12),
        0xF0..=0xF4 => (4u32, (lead as u32 & 0x07) << 18),
        _ => return None,
    };
    if cont.len() as u32 >= len - 1 || cont.iter().any(|&c| c & 0xC0 != 0x80) {
        return None;
    }
    for (i, &c) in cont.iter().enumerate() {
        lo |= (c as u32 & 0x3F) << (6 * (len - 2 - i as u32));
    }
    let free_bits = 6 * (len - 1 - cont.len() as u32);
    Some((lo, lo | ((1 << free_bits) - 1)))
}

/// `bytes` (one token's raw bytes) contains a CJK character or ends in a prefix of one.
pub fn bytes_contain_cjk(bytes: &[u8]) -> bool {
    let mut chunks = bytes.utf8_chunks().peekable();
    while let Some(chunk) = chunks.next() {
        if chunk.valid().chars().any(|c| is_cjk(c as u32)) {
            return true;
        }
        if chunks.peek().is_none()
            && let Some((lo, hi)) = pending_range(chunk.invalid())
            && all_cjk(lo, hi)
        {
            return true;
        }
    }
    false
}

/// GPT-2 `bytes_to_unicode` inverse: byte-level BPE vocabulary char → raw byte.
fn byte_level_alphabet() -> HashMap<char, u8> {
    let mut map = HashMap::with_capacity(256);
    let mut shifted = 0u32;
    for b in 0u32..=255 {
        let printable = (0x21..=0x7E).contains(&b) || (0xA1..=0xAC).contains(&b) || (0xAE..=0xFF).contains(&b);
        let c = if printable {
            b
        } else {
            shifted += 1;
            255 + shifted
        };
        map.insert(char::from_u32(c).expect("valid scalar"), b as u8);
    }
    map
}

/// `<0xHH>` byte-fallback piece (SentencePiece / Llama-style BPE).
fn byte_fallback(token: &str) -> Option<u8> {
    let hex = token.strip_prefix("<0x")?.strip_suffix('>')?;
    (hex.len() == 2).then(|| u8::from_str_radix(hex, 16).ok())?
}

/// Ids of `tokenizer` whose text is (or starts) CJK; special/control added tokens are never
/// banned. Byte-level vocabularies are mapped back to raw bytes; others are read as UTF-8 with
/// `<0xHH>` pieces as single bytes.
pub fn cjk_token_ids(tokenizer: &tokenizers::Tokenizer) -> Vec<u32> {
    let byte_level = tokenizer
        .get_decoder()
        .and_then(|d| serde_json::to_string(d).ok())
        .is_some_and(|json| json.contains("\"ByteLevel\""));
    let alphabet = byte_level.then(byte_level_alphabet);
    let special: std::collections::HashSet<u32> =
        tokenizer.get_added_tokens_decoder().into_iter().filter(|(_, t)| t.special).map(|(id, _)| id).collect();
    let mut ids = Vec::new();
    let mut bytes = Vec::new();
    for id in 0..tokenizer.get_vocab_size(true) as u32 {
        if special.contains(&id) {
            continue;
        }
        let Some(token) = tokenizer.id_to_token(id) else { continue };
        bytes.clear();
        if let Some(b) = byte_fallback(&token) {
            bytes.push(b);
        } else if let Some(alphabet) = &alphabet
            && token.chars().all(|c| alphabet.contains_key(&c))
        {
            bytes.extend(token.chars().map(|c| alphabet[&c]));
        } else {
            // Added (non-byte-level) tokens and SentencePiece pieces are plain text.
            bytes.extend_from_slice(token.as_bytes());
        }
        if bytes_contain_cjk(&bytes) {
            ids.push(id);
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_and_partial_cjk_sequences() {
        assert!(bytes_contain_cjk("可能存在".as_bytes()));
        assert!(bytes_contain_cjk("能".as_bytes()));
        assert!(bytes_contain_cjk("，".as_bytes())); // fullwidth comma
        assert!(bytes_contain_cjk("한국".as_bytes()));
        assert!(bytes_contain_cjk("カタ".as_bytes()));
        assert!(bytes_contain_cjk(&"可".as_bytes()[..1])); // lone 0xE5 lead byte
        assert!(bytes_contain_cjk(&"可".as_bytes()[..2]));
        assert!(bytes_contain_cjk(&"𠀀".as_bytes()[..2])); // Ext B prefix F0 A0
        assert!(!bytes_contain_cjk("Привет, мир — ok…".as_bytes()));
        assert!(!bytes_contain_cjk(&"—".as_bytes()[..1])); // 0xE2 also starts «—», «…»
        assert!(!bytes_contain_cjk(&"😀".as_bytes()[..1])); // F0 alone: emoji too
        assert!(!bytes_contain_cjk(&"可".as_bytes()[1..])); // continuation-only bytes
        assert!(!bytes_contain_cjk("é ü ß €".as_bytes()));
    }

    #[test]
    fn byte_level_alphabet_is_gpt2() {
        let a = byte_level_alphabet();
        assert_eq!(a.len(), 256);
        assert_eq!(a[&'Ġ'], b' ');
        assert_eq!(a[&'Ċ'], b'\n');
        assert_eq!(a[&'A'], b'A');
        assert_eq!(a[&'å'], 0xE5);
    }

    /// Real tokenizers (only `tokenizer.json` needed): set `EMBER_TEST_TOKENIZERS` to a
    /// colon-separated list of directories, e.g. Qwen3.5 (byte-level) and GigaChat 3.1.
    #[test]
    #[ignore = "needs EMBER_TEST_TOKENIZERS (downloaded tokenizer.json directories)"]
    fn real_tokenizers_ban_cjk_and_keep_russian() {
        let dirs = std::env::var("EMBER_TEST_TOKENIZERS").expect("EMBER_TEST_TOKENIZERS");
        for dir in dirs.split(':').filter(|d| !d.is_empty()) {
            let tok = tokenizers::Tokenizer::from_file(std::path::Path::new(dir).join("tokenizer.json")).unwrap();
            let t0 = std::time::Instant::now();
            let banned: std::collections::HashSet<u32> = cjk_token_ids(&tok).into_iter().collect();
            eprintln!("{dir}: {} of {} ids banned in {:?}", banned.len(), tok.get_vocab_size(true), t0.elapsed());
            assert!(banned.len() > 1000, "{dir}: suspiciously few CJK tokens");
            let ids = |s: &str| tok.encode(s, false).unwrap().get_ids().to_vec();
            // Every token of a Chinese phrase is banned, incl. the lead-byte piece of a rare
            // ideograph; only continuation-byte pieces (decode to U+FFFD alone, unreachable
            // once their lead is banned) stay allowed.
            for s in ["可能存在", "我们需要讨论一下这个问题。", "龘", "，"] {
                let enc = ids(s);
                assert!(banned.contains(&enc[0]), "{dir}: {s} → {enc:?}");
                let ok = |i: &u32| banned.contains(i) || tok.decode(&[*i], false).unwrap() == "\u{FFFD}";
                assert!(enc.iter().all(ok), "{dir}: {s} → {enc:?}");
            }
            // Russian / English / punctuation / markdown survive untouched.
            for s in [
                "Встреча была посвящена планированию спринта — решили перенести задачи на Мишу.",
                "## Дальнейшие шаги\n- **Собеседник** — проверит дубли…",
                "The meeting agreed on the Q1 plan: «ok», 50 %, €10, naïve café.",
            ] {
                let enc = ids(s);
                let hit: Vec<_> = enc.iter().filter(|i| banned.contains(i)).collect();
                assert!(hit.is_empty(), "{dir}: {s} has banned ids {hit:?}");
            }
            // Vocabulary-wide: a banned token either decodes to CJK text or is a lone byte
            // piece (U+FFFD); none is plain Cyrillic/Latin.
            let mut partial = 0;
            for &id in &banned {
                let text = tok.decode(&[id], false).unwrap();
                if text.chars().any(|c| is_cjk(c as u32)) {
                    continue;
                }
                assert!(text.contains('\u{FFFD}'), "{dir}: id {id} {text:?} banned without CJK");
                assert!(!text.chars().any(|c| c.is_alphabetic()), "{dir}: id {id} {text:?} mixes letters");
                partial += 1;
            }
            eprintln!("{dir}: {partial} of the banned ids are CJK byte pieces");
            // Special tokens are never banned.
            for (id, t) in tok.get_added_tokens_decoder() {
                if t.special {
                    assert!(!banned.contains(&id));
                }
            }
        }
    }
}
