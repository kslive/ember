//! `Logic/AppLogic.swift` + `Logic/Diarization.swift`: search, list navigation, live/final
//! transcript merging (echo dedup), summary title extraction and sanitizing, speaker labels.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::localization::AppLanguage;
use crate::models::{Meeting, TranscriptSegment, TranscriptSource};
use crate::swift_str::{self as ss, nfc};
use unicode_segmentation::UnicodeSegmentation;

// MARK: - MeetingSearch

pub struct MeetingSearch;

impl MeetingSearch {
    /// Filters meetings by a free-text query, matching the title OR the start time (`HH:mm`).
    /// An empty/whitespace query returns everything. AppLogic.swift:6-14.
    pub fn filter(meetings: &[Meeting], query: &str, language: AppLanguage) -> Vec<Meeting> {
        let q = ss::lowercased(ss::trim_ws(query));
        if q.is_empty() {
            return meetings.to_vec();
        }
        let qn = nfc(&q).into_owned();
        let looks_like_time = ss::first_index_of(&q, ":").is_some()
            || (ss::count(&q) >= 2 && q.graphemes(true).all(ss::character_is_number));
        meetings
            .iter()
            .filter(|m| {
                nfc(&ss::lowercased(&m.title)).contains(&qn)
                    || (looks_like_time
                        && nfc(&ember_platform::format::clock(m.created_at, language.bcp47())).contains(&qn))
            })
            .cloned()
            .collect()
    }
}

// MARK: - Nav

pub struct Nav;

impl Nav {
    /// Next selection index when pressing ↑/↓ in a list of `count` items. `None` current →
    /// first row; otherwise clamps to the bounds (no wrap).
    pub fn adjacent_index(count: i64, current: Option<i64>, delta: i64) -> Option<i64> {
        if count <= 0 {
            return None;
        }
        let Some(current) = current else { return Some(0) };
        Some(0.max((count - 1).min(current + delta)))
    }
}

// MARK: - LiveMerge

/// Result of [`LiveMerge::apply`].
#[derive(Clone, Debug, PartialEq)]
pub struct LiveMergeResult {
    pub confirmed: Vec<TranscriptSegment>,
    pub live: Vec<TranscriptSegment>,
    pub confirmed_samples: i64,
}

pub struct LiveMerge;

impl LiveMerge {
    /// Live-pass sample rate default (`sampleRate: Double = 16000`).
    pub const SAMPLE_RATE: f64 = 16000.0;

    /// Folds a freshly-transcribed tail into the running transcript: every segment except the
    /// last is confirmed (locked); the last stays a live hypothesis. `fresh` timecodes must
    /// already be offset onto the timeline. AppLogic.swift:33-52.
    pub fn apply(
        confirmed: &[TranscriptSegment],
        fresh: &[TranscriptSegment],
        confirmed_samples: i64,
        total_samples: i64,
    ) -> LiveMergeResult {
        Self::apply_with_rate(confirmed, fresh, confirmed_samples, total_samples, Self::SAMPLE_RATE)
    }

    pub fn apply_with_rate(
        confirmed: &[TranscriptSegment],
        fresh: &[TranscriptSegment],
        confirmed_samples: i64,
        total_samples: i64,
        sample_rate: f64,
    ) -> LiveMergeResult {
        let Some((last, to_confirm)) = fresh.split_last() else {
            return LiveMergeResult {
                confirmed: confirmed.to_vec(),
                live: confirmed.to_vec(),
                confirmed_samples,
            };
        };
        let mut conf = confirmed.to_vec();
        let mut cs = confirmed_samples;
        if fresh.len() > 1 {
            conf.extend_from_slice(to_confirm);
            if let Some(last_end) = to_confirm.last().map(|s| s.end_seconds) {
                cs = total_samples.min((last_end * sample_rate) as i64);
            }
        }
        let mut live = conf.clone();
        live.push(last.clone());
        LiveMergeResult { confirmed: conf, live, confirmed_samples: cs }
    }
}

// MARK: - TranscriptMerge

/// Tunables of [`TranscriptMerge::merge_with`]: the Swift default arguments plus the Rust-only
/// spanning-bleed and sentence-trim tiers (PLAN.md §10). A threshold above 1 disables its tier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergeParams {
    pub window: f64,
    pub threshold: f64,
    pub containment: f64,
    pub min_words: usize,
    pub bleed_threshold: f64,
    pub bleed_min_content: usize,
    pub nest_slack: f64,
    /// Spanning tier: share of the mic's ordered content words found in the system chain.
    pub span_threshold: f64,
    /// Spanning tier: longest silence between chained system segments (seconds).
    pub span_gap: f64,
    /// Sentence-trim tier: share of one mic sentence's ordered content words found in the
    /// overlapping system text (sentences need ≥ `bleed_min_content` content words).
    pub trim_threshold: f64,
}

impl Default for MergeParams {
    fn default() -> Self {
        MergeParams {
            window: 6.0,
            threshold: 0.6,
            containment: 0.85,
            min_words: 3,
            bleed_threshold: 0.65,
            bleed_min_content: 5,
            nest_slack: 1.5,
            span_threshold: 0.7,
            span_gap: 1.5,
            trim_threshold: 0.65,
        }
    }
}

/// Spanning tier echo guard: at most one surplus repeat of a system word per this many mic
/// content words. Bleed reproduces the system audio once; a mic segment that says the other
/// side's words MORE often than the system did ("давай хорошего дня … давай хорошего дня")
/// carries the user's own repetition. Real-meeting ASR variance stays below 1 in 15.
const SPAN_ECHO_WORDS_PER_REPEAT: usize = 15;

/// Spanning tier: below this many content words the chain must contain ALL of them in order.
/// One unmatched word is then ≥ 1/7 of the segment, and in the real-meeting review such words
/// sat in the silences between the chained system segments — a possible user interjection
/// («секунду», «ща подожди») rather than ASR variance.
const SPAN_FULL_MATCH_BELOW: usize = 8;

pub struct TranscriptMerge;

/// High-frequency filler that survives the 3-char floor. AppLogic.swift:184-187.
const BLEED_STOPLIST: [&str; 19] = [
    "уже", "тот", "как", "был", "это", "что", "все", "так", "вот", "там", "нет", "еще", "ещё", "the", "and", "was",
    "not", "you", "for",
];

fn by_start(v: &mut [TranscriptSegment]) {
    ss::sort_by_less(v, |a, b| a.start_seconds < b.start_seconds);
}

/// A kept system segment, pre-tokenized for [`TranscriptMerge::merge_with`].
struct SysInfo {
    start: f64,
    end: f64,
    tokens: HashSet<String>,
    content: Vec<String>,
}

/// `sys` (sorted by start) entries whose interval touches `lo..=hi`.
fn overlapping(sys: &[SysInfo], lo: f64, hi: f64) -> impl Iterator<Item = &SysInfo> {
    sys.iter().take_while(move |info| info.start <= hi).filter(move |info| info.end >= lo)
}

/// Outcome of the sentence-trim tier for one mic segment.
enum Trim {
    Keep,
    Drop,
    Trimmed(TranscriptSegment),
}

impl TranscriptMerge {
    /// Merges the separately-transcribed mic and system passes into one timeline, dropping
    /// near-duplicates caused by acoustic bleed. SYSTEM WINS; dedup is one-directional (a mic
    /// candidate against kept system segments). Strict tier (near in time, Jaccard/containment)
    /// and bleed tier (mic nested inside system, ordered content-word LCS). AppLogic.swift:82-129.
    ///
    /// Rust-only tiers for mic candidates that survive the Swift ones (PLAN.md §10). The two
    /// passes cut segments at different places, so bleed often straddles system segments:
    ///
    /// SPANNING: the system segments overlapping the mic interval (± `nest_slack`) form one
    /// chain (silences ≤ `span_gap`) of ≥ 2 segments that nests the mic interval (±
    /// `nest_slack`), ≥ `span_threshold` of the mic's ordered content words reappear in the
    /// chain's content words in order (LCS), and the mic does not repeat the chain's words
    /// more often than the chain says them (echo guard) → drop.
    ///
    /// SENTENCE TRIM: a multi-sentence mic segment that is bleed in part (the other side's
    /// sentence, then the user's reply) loses each sentence with ≥ `bleed_min_content` content
    /// words of which ≥ `trim_threshold` reappear in order in the overlapping system text. Each
    /// system word is consumed once, in order, so a user repeating the other side keeps the
    /// repeat. The bounds shrink by the removed leading/trailing share of characters; a segment
    /// whose sentences are all bleed drops.
    pub fn merge(mic: &[TranscriptSegment], system: &[TranscriptSegment]) -> Vec<TranscriptSegment> {
        Self::merge_with(mic, system, MergeParams::default())
    }

    pub fn merge_with(mic: &[TranscriptSegment], system: &[TranscriptSegment], p: MergeParams) -> Vec<TranscriptSegment> {
        let mut kept = system.to_vec();
        by_start(&mut kept);
        let sys_info: Vec<SysInfo> = kept
            .iter()
            .map(|seg| {
                let ordered = Self::tokenize_ordered(&seg.text);
                SysInfo {
                    start: seg.start_seconds,
                    end: seg.end_seconds.max(seg.start_seconds),
                    content: Self::content_tokens(&ordered),
                    tokens: ordered.into_iter().collect(),
                }
            })
            .collect();
        let mut mic_sorted = mic.to_vec();
        by_start(&mut mic_sorted);
        for seg in mic_sorted {
            let ordered = Self::tokenize_ordered(&seg.text);
            let content = Self::content_tokens(&ordered);
            let tokens: HashSet<String> = ordered.into_iter().collect();
            let end = seg.end_seconds.max(seg.start_seconds);
            let mut is_dup = false;
            for info in &sys_info {
                // Swift precedence: `a, b, c, (jaccard >= t || containment >= c)`.
                if tokens.len() >= p.min_words
                    && info.tokens.len() >= p.min_words
                    && seg.start_seconds.max(info.start) - end.min(info.end) <= p.window
                    && (Self::jaccard(&tokens, &info.tokens) >= p.threshold
                        || Self::containment_ratio(&tokens, &info.tokens) >= p.containment)
                {
                    is_dup = true;
                    break;
                }
                if content.len() >= p.bleed_min_content
                    && seg.start_seconds >= info.start - p.nest_slack
                    && end <= info.end + p.nest_slack
                    && Self::lcs_length(&content, &info.content) as f64 / content.len() as f64 >= p.bleed_threshold
                {
                    is_dup = true;
                    break;
                }
            }
            if is_dup || Self::spans_system_bleed(seg.start_seconds, end, &content, &sys_info, &p) {
                continue;
            }
            match Self::trim_bleed_sentences(&seg, end, &sys_info, &p) {
                Trim::Keep => kept.push(seg),
                Trim::Drop => {}
                Trim::Trimmed(trimmed) => kept.push(trimmed),
            }
        }
        by_start(&mut kept);
        kept
    }

    /// Spanning tier of [`Self::merge_with`]. Only chains of ≥ 2 system segments count — a
    /// single one is exactly the Swift bleed tier.
    fn spans_system_bleed(start: f64, end: f64, content: &[String], sys: &[SysInfo], p: &MergeParams) -> bool {
        if content.len() < p.bleed_min_content {
            return false;
        }
        let mut chain: Option<(f64, f64)> = None;
        let mut parts = 0usize;
        let mut joined: Vec<&str> = Vec::new();
        for info in overlapping(sys, start - p.nest_slack, end + p.nest_slack) {
            chain = Some(match chain {
                None => (info.start, info.end),
                // A hole in the other side's speech under the mic interval: the mic may have
                // heard the user there — not provably bleed.
                Some((_, chain_end)) if info.start > chain_end + p.span_gap => return false,
                Some((chain_start, chain_end)) => (chain_start, chain_end.max(info.end)),
            });
            parts += 1;
            joined.extend(info.content.iter().map(String::as_str));
        }
        let Some((chain_start, chain_end)) = chain else { return false };
        if parts < 2 || start < chain_start - p.nest_slack || end > chain_end + p.nest_slack {
            return false;
        }
        let mic: Vec<&str> = content.iter().map(String::as_str).collect();
        let matched = Self::lcs_length(&mic, &joined);
        if (matched as f64) < p.span_threshold * mic.len() as f64 || (mic.len() < SPAN_FULL_MATCH_BELOW && matched < mic.len()) {
            return false;
        }
        let mut budget: HashMap<&str, usize> = HashMap::new();
        for word in &joined {
            *budget.entry(word).or_default() += 1;
        }
        let echo = mic
            .iter()
            .filter(|word| match budget.get_mut(*word) {
                Some(0) => true,
                Some(left) => {
                    *left -= 1;
                    false
                }
                None => false,
            })
            .count();
        echo * SPAN_ECHO_WORDS_PER_REPEAT <= mic.len()
    }

    /// Sentence-trim tier of [`Self::merge_with`].
    fn trim_bleed_sentences(seg: &TranscriptSegment, end: f64, sys: &[SysInfo], p: &MergeParams) -> Trim {
        let sentences = sentence_ranges(&seg.text);
        if sentences.len() < 2 {
            return Trim::Keep;
        }
        let chain: Vec<&str> = overlapping(sys, seg.start_seconds - p.nest_slack, end + p.nest_slack)
            .flat_map(|info| info.content.iter().map(String::as_str))
            .collect();
        if chain.is_empty() {
            return Trim::Keep;
        }
        let mut consumed = 0usize;
        let mut bleed = vec![false; sentences.len()];
        for (i, range) in sentences.iter().enumerate() {
            let content = Self::content_tokens(&Self::tokenize_ordered(&seg.text[range.clone()]));
            if content.len() < p.bleed_min_content {
                continue;
            }
            let words: Vec<&str> = content.iter().map(String::as_str).collect();
            let row = lcs_last_row(&words, &chain[consumed..]);
            let best = row[row.len() - 1];
            if best as f64 >= p.trim_threshold * words.len() as f64 {
                bleed[i] = true;
                // Consume the system words up to the earliest point the match completes.
                consumed += row.iter().position(|&v| v == best).unwrap_or(0);
            }
        }
        let (Some(first), Some(last)) = (bleed.iter().position(|b| !b), bleed.iter().rposition(|b| !b)) else {
            return Trim::Drop;
        };
        if bleed.iter().all(|b| !b) {
            return Trim::Keep;
        }
        let text = sentences
            .iter()
            .zip(&bleed)
            .filter(|(_, b)| !**b)
            .map(|(r, _)| seg.text[r.clone()].trim())
            .collect::<Vec<_>>()
            .join(" ");
        let total = seg.text.chars().count().max(1) as f64;
        // Offsets of the kept text itself, without the whitespace around it.
        let kept_from = seg.text.len() - seg.text[sentences[first].start..].trim_start().len();
        let kept_to = seg.text[..sentences[last].end].trim_end().len();
        let lead = seg.text[..kept_from].chars().count() as f64 / total;
        let trail = seg.text[kept_to..].chars().count() as f64 / total;
        let span = end - seg.start_seconds;
        let mut trimmed = seg.clone();
        trimmed.text = text;
        trimmed.start_seconds = seg.start_seconds + span * lead;
        trimmed.end_seconds = end - span * trail;
        Trim::Trimmed(trimmed)
    }

    /// Lowercased alphanumeric word set.
    pub fn tokenize(s: &str) -> HashSet<String> {
        Self::tokenize_ordered(s).into_iter().collect()
    }

    /// Ordered lowercased alphanumeric words, duplicates preserved. Tokens are NFC (Swift string
    /// equality is canonical equivalence). AppLogic.swift:143-170, minus 1.7.1's CJK character
    /// bigrams: only Whisper produced Chinese transcripts, and the 2.0 engines (TinyASR en/ru/uk,
    /// GigaAM ru) never emit CJK.
    pub fn tokenize_ordered(s: &str) -> Vec<String> {
        let lowered = ss::lowercased(s);
        lowered.split(|c: char| !ss::is_alphanumeric(c)).filter(|w| !w.is_empty()).map(|w| nfc(w).into_owned()).collect()
    }

    /// Content words for the bleed tier: ≥ 3 characters, stoplist removed.
    pub fn content_tokens(ordered: &[String]) -> Vec<String> {
        ordered.iter().filter(|token| !BLEED_STOPLIST.contains(&token.as_str()) && ss::count(token) >= 3).cloned().collect()
    }

    /// Longest common subsequence length over word arrays (two-row DP).
    pub fn lcs_length<T: PartialEq>(a: &[T], b: &[T]) -> usize {
        if a.is_empty() || b.is_empty() {
            return 0;
        }
        lcs_last_row(a, b)[b.len()]
    }

    /// Share of the SMALLER set's words present in the larger one (1.0 = full subset).
    pub fn containment_ratio(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
        let smaller = a.len().min(b.len());
        if smaller == 0 {
            return 0.0;
        }
        a.intersection(b).count() as f64 / smaller as f64
    }

    pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
        if a.is_empty() || b.is_empty() {
            return 0.0;
        }
        let inter = a.intersection(b).count();
        let uni = a.union(b).count();
        if uni == 0 { 0.0 } else { inter as f64 / uni as f64 }
    }
}

/// Final DP row of the LCS of `a` against `b`: entry `j` = LCS of `a` with `b[..j]`.
fn lcs_last_row<T: PartialEq>(a: &[T], b: &[T]) -> Vec<usize> {
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = prev.clone();
    for x in a {
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = if x == y { prev[j] + 1 } else { prev[j + 1].max(cur[j]) };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev
}

/// Byte ranges of `text`'s sentences, together covering all of it. A sentence ends after a
/// run of `.`/`!`/`?`/`…` (plus closing quotes/brackets) followed by whitespace or the end, so
/// "2.28" and "iDroid.run" stay whole.
fn sentence_ranges(text: &str) -> Vec<Range<usize>> {
    fn terminator(c: char) -> bool {
        matches!(c, '.' | '!' | '?' | '…')
    }
    let mut out = Vec::new();
    let mut begin = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !terminator(c) {
            continue;
        }
        let mut stop = i + c.len_utf8();
        while let Some(&(j, d)) = chars.peek() {
            if !(terminator(d) || matches!(d, '»' | '"' | '”' | '’' | '\'' | ')')) {
                break;
            }
            stop = j + d.len_utf8();
            chars.next();
        }
        if chars.peek().is_none_or(|&(_, d)| d.is_whitespace()) {
            out.push(begin..stop);
            begin = stop;
        }
    }
    if !text[begin..].trim().is_empty() {
        out.push(begin..text.len());
    } else if let Some(last) = out.last_mut() {
        last.end = text.len();
    }
    out
}

// MARK: - SummaryMarkdown

pub struct SummaryMarkdown;

/// Generic titles the model falls back to when it can't find a real topic. AppLogic.swift:243-251
/// (1.7.1's zh entries dropped with the language).
const GENERIC_TITLES: [&str; 33] = [
    "анализ встречи", "встреча", "совещание", "созвон", "обсуждение", "планёрка", "планерка",
    "новая запись", "запись", "заметка", "встреча прошла успешно", "успешная встреча", "успешно",
    "текущее состояние", "итог встречи", "итоги встречи",
    "meeting", "discussion", "sync", "standup", "stand-up", "catch-up", "catch up", "weekly",
    "call", "notes", "new recording", "recording", "successful meeting", "meeting went well",
    "the meeting went well", "current status", "meeting summary",
];

/// Filler stems: a title containing any of these is boilerplate. AppLogic.swift:254-255.
const FILLER_STEMS: [&str; 7] =
    ["прошла успешно", "прошло успешно", "успешн", "went well", "successful", "текущее состояни", "current status"];

impl SummaryMarkdown {
    /// The AI-generated meeting name = first `# ` heading of the summary markdown.
    pub fn extract_title(md: &str) -> Option<String> {
        for raw in md.split('\n') {
            let line = ss::trim_ws(raw);
            if ss::has_prefix(line, "# ") {
                let t = ss::trim_chars(ss::drop_first(line, 2), " #*_\"");
                return if t.is_empty() { None } else { Some(ss::prefix(t, 80).to_string()) };
            }
        }
        None
    }

    fn is_generic(title: &str) -> bool {
        let lowered = ss::lowercased(title);
        let norm = nfc(ss::trim_chars(&lowered, " .!:·-—\"")).into_owned();
        if GENERIC_TITLES.iter().any(|g| nfc(g) == norm.as_str()) {
            return true;
        }
        FILLER_STEMS.iter().any(|stem| norm.contains(&*nfc(stem)))
    }

    /// First sentence/clause of the `> [!tip]` TL;DR callout, trimmed to a title-sized phrase.
    pub fn tldr_title(md: &str) -> Option<String> {
        for raw in md.split('\n') {
            let line = ss::trim_ws(raw);
            if !ss::has_prefix(&ss::lowercased(line), "> [!tip]") {
                continue;
            }
            let mut body = ss::drop_first(line, ss::count("> [!tip]"));
            if let Some(r) = ss::find_case_insensitive(body, "tl;dr") {
                body = &body[r.end..];
            }
            let body = ss::trim_chars(body, " :—-");
            let first_sentence = ss::split_graphemes(body, |g| matches!(g, "." | "!" | "?"))
                .first()
                .copied()
                .unwrap_or(body);
            let words = ss::split_graphemes(first_sentence, |g| g == " ").into_iter().take(8).collect::<Vec<_>>().join(" ");
            let t = ss::trim_ws(&words);
            return if t.is_empty() { None } else { Some(ss::prefix(t, 64).to_string()) };
        }
        None
    }

    /// Best meeting title: the `# ` heading unless it's generic/missing, in which case fall
    /// back to a phrase from the TL;DR.
    pub fn title(md: &str) -> Option<String> {
        if let Some(h1) = Self::extract_title(md)
            && !Self::is_generic(&h1)
        {
            return Some(h1);
        }
        if let Some(tldr) = Self::tldr_title(md)
            && !Self::is_generic(&tldr)
        {
            return Some(tldr);
        }
        Self::extract_title(md)
    }
}

// MARK: - SummarySanitize

pub struct SummarySanitize;

impl SummarySanitize {
    /// Drops bullets that duplicate an earlier bullet anywhere in the document, then removes
    /// section headings left with no content. AppLogic.swift:292-307.
    pub fn dedupe_sections(md: &str) -> String {
        let mut seen = HashSet::new();
        let mut kept = Vec::new();
        for raw in md.split('\n') {
            let t = ss::trim_ws(raw);
            if Self::is_bullet(t) {
                let key = Self::normalize_bullet(t);
                if !key.is_empty() {
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.insert(key);
                }
            }
            kept.push(raw);
        }
        ss::trim_wsnl(&Self::drop_empty_sections(&kept).join("\n")).to_string()
    }

    /// Like `dedupe_sections`, but ALSO drops bullets that merely echo a transcript line
    /// (Jaccard ≥ 0.8, ≥ 3 words). AppLogic.swift:313-336.
    pub fn clean(md: &str, transcript: &str) -> String {
        let tx_lines: Vec<HashSet<String>> = transcript
            .split('\n')
            .filter_map(|l| {
                let toks = TranscriptMerge::tokenize(Self::strip_speaker(l));
                (toks.len() >= 3).then_some(toks)
            })
            .collect();
        let mut seen = HashSet::new();
        let mut kept = Vec::new();
        for raw in md.split('\n') {
            let t = ss::trim_ws(raw);
            if Self::is_bullet(t) {
                let key = Self::normalize_bullet(t);
                if !key.is_empty() {
                    if seen.contains(&key) {
                        continue;
                    }
                    let toks: HashSet<String> = ss::split_graphemes(&key, |g| g == " ").into_iter().map(str::to_string).collect();
                    if toks.len() >= 3 && tx_lines.iter().any(|l| TranscriptMerge::jaccard(l, &toks) >= 0.8) {
                        continue;
                    }
                    seen.insert(key);
                }
            }
            kept.push(raw);
        }
        ss::trim_wsnl(&Self::drop_empty_sections(&kept).join("\n")).to_string()
    }

    /// Strips a leading short "Speaker: " prefix (≤ 15 Characters before it).
    pub fn strip_speaker(line: &str) -> &str {
        let t = ss::trim_ws(line);
        if let Some(i) = t.find(": ")
            && ss::count(&t[..i]) <= 15
        {
            return &t[i + 2..];
        }
        t
    }

    pub fn is_bullet(t: &str) -> bool {
        ss::has_prefix(t, "- ")
    }

    /// A section heading that REQUIRES body content (`## X` or a non-tip callout label).
    pub fn is_section_heading(t: &str) -> bool {
        if ss::has_prefix(t, "## ") {
            return true;
        }
        ss::has_prefix(t, "> [!") && !ss::has_prefix(&ss::lowercased(t), "> [!tip")
    }

    /// Bullet → comparison key: checkbox/dash prefix dropped, lowercased, non-alphanumerics
    /// → spaces, whitespace runs collapsed. NFC (Swift `Set<String>` equality).
    pub fn normalize_bullet(s: &str) -> String {
        let mut t = s;
        for p in ["- [ ] ", "- [x] ", "- [X] ", "- "] {
            if ss::has_prefix(t, p) {
                t = ss::drop_first(t, ss::count(p));
                break;
            }
        }
        let mapped: String =
            ss::lowercased(t).chars().map(|c| if ss::is_alphanumeric(c) || c == ' ' { c } else { ' ' }).collect();
        nfc(&ss::split_graphemes(&mapped, |g| g == " ").join(" ")).into_owned()
    }

    /// Removes a section heading whose body (until the next heading / H1 / tip) has no
    /// non-empty content line.
    pub fn drop_empty_sections<'a>(lines: &[&'a str]) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let t = ss::trim_ws(lines[i]);
            if Self::is_section_heading(t) {
                let mut j = i + 1;
                let mut has_content = false;
                while j < lines.len() {
                    let tj = ss::trim_ws(lines[j]);
                    if Self::is_section_heading(tj) || ss::has_prefix(tj, "# ") || ss::has_prefix(tj, "> [!tip") {
                        break;
                    }
                    if !tj.is_empty() {
                        has_content = true;
                    }
                    j += 1;
                }
                if has_content {
                    out.push(lines[i]);
                } else {
                    i = j;
                    continue;
                }
            } else {
                out.push(lines[i]);
            }
            i += 1;
        }
        out
    }
}

// MARK: - SpeakerLabel (Diarization.swift)

/// Human-facing speaker label derived purely from the CHANNEL (mic vs system).
pub struct SpeakerLabel;

impl SpeakerLabel {
    /// Full word for the summary text fed to the AI ("Я" / "Собеседник").
    pub fn text(source: TranscriptSource, me: &str, them: &str) -> Option<String> {
        match source {
            TranscriptSource::Mic => Some(me.to_string()),
            TranscriptSource::System => Some(them.to_string()),
            TranscriptSource::Unknown => None,
        }
    }

    /// Compact bracketed tag for the transcript UI ("[Я]" / "[С]").
    pub fn tag(source: TranscriptSource, me_short: &str, them_short: &str) -> Option<String> {
        match source {
            TranscriptSource::Mic => Some(format!("[{me_short}]")),
            TranscriptSource::System => Some(format!("[{them_short}]")),
            TranscriptSource::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests;
