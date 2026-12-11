//! Streaming text: `NaiveStreamingDetokenizer` (`MLXLMCommon/Tokenizer.swift:71-114`),
//! `StopStringFilter` (`Evaluate.swift:2162-2246`), and the `.json` `ToolCallProcessor`
//! (`Tool/ToolCallProcessor.swift`, `Tool/Parsers/JSONToolCallParser.swift`) that
//! `TextToolTokenLoopHandler` runs every chunk through for qwen3 models.
//! Swift `String.count` / `Character` semantics = extended grapheme clusters.
use unicode_segmentation::UnicodeSegmentation;

fn grapheme_count(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Byte index where the last `n` graphemes of `s` start (`s.suffix(n)`).
fn suffix_start(s: &str, n: usize) -> usize {
    if n == 0 {
        return s.len();
    }
    s.grapheme_indices(true).rev().nth(n - 1).map(|(i, _)| i).unwrap_or(0)
}

/// Swift `String.hasSuffix` compares Characters: `"\r\n".hasSuffix("\n") == false`.
fn last_grapheme_is(s: &str, g: &str) -> bool {
    s.graphemes(true).next_back() == Some(g)
}

/// `NaiveStreamingDetokenizer`: decodes the whole segment each step and emits the new
/// Character suffix; holds back output ending in U+FFFD; starts a new segment after `\n`.
pub struct NaiveStreamingDetokenizer<D: Fn(&[u32]) -> String> {
    decode: D,
    segment_tokens: Vec<u32>,
    segment: String,
}

impl<D: Fn(&[u32]) -> String> NaiveStreamingDetokenizer<D> {
    /// `decode` = `tokenizer.decode(tokenIds:)` (special tokens kept).
    pub fn new(decode: D) -> Self {
        NaiveStreamingDetokenizer { decode, segment_tokens: Vec::new(), segment: String::new() }
    }

    pub fn append(&mut self, token: u32) {
        self.segment_tokens.push(token);
    }

    fn start_new_segment(&mut self) {
        let last = self.segment_tokens.last().copied();
        self.segment_tokens.clear();
        if let Some(t) = last {
            self.segment_tokens.push(t);
            self.segment = (self.decode)(&self.segment_tokens);
        } else {
            self.segment.clear();
        }
    }

    /// `next()`.
    pub fn next_chunk(&mut self) -> Option<String> {
        let new_segment = (self.decode)(&self.segment_tokens);
        // Swift: `newSegment.suffix(newSegment.count - segment.count)` (a negative count traps in
        // Swift; it cannot happen for a growing token list — saturate instead of crashing).
        let n = grapheme_count(&new_segment).saturating_sub(grapheme_count(&self.segment));
        let new = new_segment[suffix_start(&new_segment, n)..].to_owned();
        if last_grapheme_is(&new, "\u{fffd}") {
            return None;
        }
        if last_grapheme_is(&new, "\n") {
            self.start_new_segment();
        } else {
            self.segment = new_segment;
        }
        Some(new)
    }
}

/// `StopStringFilter` (generation_config `stop_strings`; inert when empty).
pub struct StopStringFilter {
    stop_strings: Vec<String>,
    buffer: String,
    stopped: bool,
}

impl StopStringFilter {
    pub fn new(stop_strings: impl IntoIterator<Item = String>) -> Self {
        let mut v: Vec<String> = stop_strings.into_iter().filter(|s| !s.is_empty()).collect();
        v.sort_by(|a, b| {
            let (ca, cb) = (grapheme_count(a), grapheme_count(b));
            if ca == cb { a.cmp(b) } else { cb.cmp(&ca) }
        });
        v.dedup();
        StopStringFilter { stop_strings: v, buffer: String::new(), stopped: false }
    }

    fn is_enabled(&self) -> bool {
        !self.stop_strings.is_empty()
    }

    /// → (text to emit, stopped).
    pub fn process(&mut self, chunk: &str) -> (Option<String>, bool) {
        if self.stopped {
            return (None, true);
        }
        if !self.is_enabled() {
            return ((!chunk.is_empty()).then(|| chunk.to_owned()), false);
        }
        self.buffer.push_str(chunk);
        if let Some(start) = self.earliest_stop(&self.buffer) {
            let text = self.buffer[..start].to_owned();
            self.buffer.clear();
            self.stopped = true;
            return ((!text.is_empty()).then_some(text), true);
        }
        let keep = self.longest_stop_prefix_suffix_length(&self.buffer);
        let emit_end = suffix_start(&self.buffer, keep);
        let text = self.buffer[..emit_end].to_owned();
        self.buffer = self.buffer[emit_end..].to_owned();
        ((!text.is_empty()).then_some(text), false)
    }

    pub fn finish(&mut self) -> Option<String> {
        if !self.is_enabled() || self.stopped || self.buffer.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.buffer))
    }

    fn earliest_stop(&self, text: &str) -> Option<usize> {
        self.stop_strings.iter().filter_map(|s| text.find(s.as_str())).min()
    }

    fn longest_stop_prefix_suffix_length(&self, text: &str) -> usize {
        let text_graphemes: Vec<&str> = text.graphemes(true).collect();
        let mut longest = 0;
        for stop in &self.stop_strings {
            let stop_g: Vec<&str> = stop.graphemes(true).collect();
            let max_len = text_graphemes.len().min(stop_g.len().saturating_sub(1));
            if max_len <= longest {
                continue;
            }
            for len in (longest + 1..=max_len).rev() {
                if text_graphemes[text_graphemes.len() - len..] == stop_g[..len] {
                    longest = len;
                    break;
                }
            }
        }
        longest
    }
}

/// A parsed tool call (`ToolCall`): only collected, never surfaced (Ember passes no tools).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Normal,
    PotentialToolCall,
    CollectingToolCall,
    CollectingJsonToolCall,
}

#[derive(PartialEq, Eq)]
enum StartMode {
    None,
    Tagged,
    BareJson,
}

enum PrefixState {
    NeedsMore,
    ValidObject,
    InvalidObject,
}

const START_TAG: &str = "<tool_call>";
const END_TAG: &str = "</tool_call>";
const START_CHAR: char = '<';
const JSON_START: char = '{';
const MAX_JSON_FALLBACK_BUFFER: usize = 32_768;

/// `ToolCallProcessor(format: .json)` — text inside `<tool_call>…</tool_call>` (or a bare
/// leading JSON object that parses as a tool call) is diverted from the chunk stream.
pub struct ToolCallProcessor {
    state: State,
    buffer: String,
    pub tool_calls: Vec<ToolCall>,
}

impl Default for ToolCallProcessor {
    fn default() -> Self {
        Self::new()
    }
}

fn combine(a: Option<String>, b: Option<String>) -> Option<String> {
    let merged = a.unwrap_or_default() + &b.unwrap_or_default();
    (!merged.is_empty()).then_some(merged)
}

/// Swift `Character.isWhitespace` (Unicode White_Space; a CRLF grapheme counts too).
fn is_ws_grapheme(g: &str) -> bool {
    g.chars().next().is_some_and(char::is_whitespace)
}

impl ToolCallProcessor {
    pub fn new() -> Self {
        ToolCallProcessor { state: State::Normal, buffer: String::new(), tool_calls: Vec::new() }
    }

    /// `processChunk(_:)` → text to display (None while buffering).
    pub fn process_chunk(&mut self, chunk: &str) -> Option<String> {
        let start_mode = if self.state == State::Normal { Self::tagged_start_mode(chunk) } else { StartMode::None };
        if start_mode == StartMode::None && self.state == State::Normal {
            return Some(chunk.to_owned());
        }
        self.buffer.push_str(chunk);
        let mut leading: Option<String> = None;
        if self.state == State::Normal {
            if start_mode == StartMode::BareJson {
                self.state = State::CollectingJsonToolCall;
                leading = separate_leading(&mut self.buffer, &JSON_START.to_string());
                return self.process_collecting_json(leading);
            }
            self.state = State::PotentialToolCall;
            leading = separate_leading(&mut self.buffer, &START_CHAR.to_string());
        }
        if self.state == State::PotentialToolCall {
            if partial_match(&self.buffer, START_TAG) {
                if self.buffer.starts_with(START_TAG) {
                    self.state = State::CollectingToolCall;
                } else {
                    return None;
                }
            } else {
                self.state = State::Normal;
                let buffer = std::mem::take(&mut self.buffer);
                return Some(leading.unwrap_or_default() + &buffer);
            }
        }
        match self.state {
            State::CollectingToolCall => {
                if let Some(pos) = self.buffer.find(END_TAG) {
                    let cut = pos + END_TAG.len();
                    let trailing = self.buffer[cut..].to_owned();
                    self.buffer.truncate(cut);
                    let buffered = std::mem::take(&mut self.buffer);
                    self.state = State::Normal;
                    if let Some(tc) = parse_tool_call(&buffered) {
                        self.tool_calls.push(tc);
                        if could_contain_tool_start(&trailing) {
                            let rest = self.process_chunk(&trailing);
                            return combine(leading, rest);
                        }
                        let trailing = (!trailing.is_empty()).then_some(trailing);
                        return combine(leading, trailing);
                    }
                    if could_contain_tool_start(&trailing) {
                        let rest = self.process_chunk(&trailing);
                        return combine(leading, combine(Some(buffered), rest));
                    }
                    return combine(leading, combine(Some(buffered), Some(trailing)));
                }
                None
            }
            State::CollectingJsonToolCall => self.process_collecting_json(leading),
            _ => None,
        }
    }

    fn process_collecting_json(&mut self, leading: Option<String>) -> Option<String> {
        if grapheme_count(&self.buffer) > MAX_JSON_FALLBACK_BUFFER {
            self.state = State::Normal;
            let buffered = std::mem::take(&mut self.buffer);
            return combine(leading, Some(buffered));
        }
        if let PrefixState::InvalidObject = evaluate_prefix(&self.buffer) {
            self.state = State::Normal;
            let buffered = std::mem::take(&mut self.buffer);
            if buffered.contains(START_TAG) {
                let rest = self.process_chunk(&buffered);
                return combine(leading, rest);
            }
            return combine(leading, Some(buffered));
        }
        let Some((object, trailing)) = split_leading_object(&self.buffer) else {
            return leading.filter(|l| !l.is_empty());
        };
        if let Some(tc) = parse_tool_call(&object) {
            self.tool_calls.push(tc);
            self.state = State::Normal;
            self.buffer.clear();
            if trailing.is_empty() {
                return leading.filter(|l| !l.is_empty());
            }
            if could_contain_tool_start(&trailing) {
                let rest = self.process_chunk(&trailing);
                return combine(leading, rest);
            }
            return combine(leading, Some(trailing));
        }
        self.state = State::Normal;
        self.buffer.clear();
        if could_contain_tool_start(&trailing) {
            let rest = self.process_chunk(&trailing);
            return combine(leading, combine(Some(object), rest));
        }
        combine(leading, combine(Some(object), Some(trailing)))
    }

    /// `processEOS(returnBufferedText: true)`.
    pub fn process_eos(&mut self) -> Option<String> {
        if self.state == State::Normal {
            return None;
        }
        if self.buffer.is_empty() {
            self.state = State::Normal;
            return None;
        }
        let buffered = std::mem::take(&mut self.buffer);
        let parsed: Vec<ToolCall> = buffered.split(START_TAG).filter(|s| !s.is_empty()).filter_map(parse_tool_call).collect();
        let none_parsed = parsed.is_empty();
        self.tool_calls.extend(parsed);
        self.state = State::Normal;
        none_parsed.then_some(buffered)
    }

    fn tagged_start_mode(chunk: &str) -> StartMode {
        // Character positions (graphemes), as Swift `firstIndex(of:)`.
        let mut tagged = None;
        let mut json = None;
        for (i, g) in chunk.grapheme_indices(true) {
            if tagged.is_none() && g == "<" {
                tagged = Some(i);
            }
            if json.is_none() && g == "{" {
                json = Some(i);
            }
        }
        match (tagged, json) {
            (None, None) => StartMode::None,
            (Some(_), None) => StartMode::Tagged,
            (None, Some(_)) => StartMode::BareJson,
            (Some(t), Some(j)) => {
                if j >= t {
                    return StartMode::Tagged;
                }
                if let PrefixState::InvalidObject = evaluate_prefix_from(chunk, j) {
                    return StartMode::Tagged;
                }
                StartMode::BareJson
            }
        }
    }
}

fn could_contain_tool_start(token: &str) -> bool {
    token.contains(START_CHAR) || token.contains(JSON_START)
}

/// `separateToken(from:separator:returnLeading: true)`.
fn separate_leading(buffer: &mut String, sep: &str) -> Option<String> {
    let pos = buffer.find(sep)?;
    let token = buffer[..pos].to_owned();
    *buffer = buffer[pos..].to_owned();
    Some(token)
}

/// `partialMatch(buffer:tag:)`: the common prefix (by Character) agrees.
fn partial_match(buffer: &str, tag: &str) -> bool {
    buffer.graphemes(true).zip(tag.graphemes(true)).all(|(b, t)| b == t)
}

fn evaluate_prefix(buffer: &str) -> PrefixState {
    match buffer.grapheme_indices(true).find(|(_, g)| !is_ws_grapheme(g)) {
        Some((i, _)) => evaluate_prefix_from(buffer, i),
        None => PrefixState::InvalidObject,
    }
}

fn evaluate_prefix_from(buffer: &str, start: usize) -> PrefixState {
    let mut it = buffer[start..].graphemes(true).skip_while(|g| is_ws_grapheme(g));
    match it.next() {
        Some("{") => {}
        _ => return PrefixState::InvalidObject,
    }
    let mut it = it.skip_while(|g| is_ws_grapheme(g));
    match it.next() {
        None => PrefixState::NeedsMore,
        Some("\"") | Some("}") => PrefixState::ValidObject,
        Some(_) => PrefixState::InvalidObject,
    }
}

/// `splitLeadingObject(from:)` → (first complete top-level object, trailing).
fn split_leading_object(buffer: &str) -> Option<(String, String)> {
    let (start, first) = buffer.grapheme_indices(true).find(|(_, g)| !is_ws_grapheme(g))?;
    if first != "{" {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (i, g) in buffer[start..].grapheme_indices(true) {
        if in_string {
            if escaped {
                escaped = false;
            } else if g == "\\" {
                escaped = true;
            } else if g == "\"" {
                in_string = false;
            }
        } else {
            match g {
                "\"" => in_string = true,
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        let end = start + i + g.len();
                        return Some((buffer[start..end].to_owned(), buffer[end..].to_owned()));
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// `JSONToolCallParser.parse(content:tools: nil)`.
fn parse_tool_call(content: &str) -> Option<ToolCall> {
    let mut text = content;
    if let Some(p) = text.find(START_TAG) {
        text = &text[p + START_TAG.len()..];
    }
    if let Some(p) = text.find(END_TAG) {
        text = &text[..p];
    }
    let json: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut obj = json.as_object()?.clone();
    if let Some(serde_json::Value::Object(f)) = obj.get("function") {
        obj = f.clone();
    }
    if let Some(serde_json::Value::String(s)) = obj.get("arguments") {
        let args: serde_json::Value = serde_json::from_str(s).ok()?;
        if !args.is_object() {
            return None;
        }
        obj.insert("arguments".into(), args);
    }
    let name = obj.get("name")?.as_str()?.to_owned();
    let arguments = obj.get("arguments")?.as_object()?.clone();
    Some(ToolCall { name, arguments })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detokenizer_emits_suffix_and_holds_back_replacement_char() {
        let pieces: Vec<&str> = vec!["Hel", "lo", "\u{fffd}", "!\n", "Next"];
        let decode = |ids: &[u32]| ids.iter().map(|&i| pieces[i as usize]).collect::<String>();
        let mut d = NaiveStreamingDetokenizer::new(decode);
        d.append(0);
        assert_eq!(d.next_chunk().as_deref(), Some("Hel"));
        d.append(1);
        assert_eq!(d.next_chunk().as_deref(), Some("lo"));
        d.append(2);
        assert_eq!(d.next_chunk(), None);
        d.append(3);
        // segment is still "Hello" (held back), new text = "\u{fffd}!\n"; ends with \n → new segment
        assert_eq!(d.next_chunk().as_deref(), Some("\u{fffd}!\n"));
        d.append(4);
        assert_eq!(d.next_chunk().as_deref(), Some("Next"));
    }

    #[test]
    fn crlf_does_not_reset_segment() {
        assert!(!last_grapheme_is("a\r\n", "\n"));
        assert!(last_grapheme_is("a\n", "\n"));
    }

    #[test]
    fn plain_text_passes_through_tool_processor() {
        let mut p = ToolCallProcessor::new();
        assert_eq!(p.process_chunk("Hello world").as_deref(), Some("Hello world"));
        assert_eq!(p.process_chunk("a < b").as_deref(), Some("a < b"));
        assert_eq!(p.process_chunk("x {y} z").as_deref(), Some("x {y} z"));
    }

    #[test]
    fn tagged_tool_call_is_diverted() {
        let mut p = ToolCallProcessor::new();
        // Swift quirk kept: a chunk that ends in a partial start tag returns nil and drops the
        // text before `<` ("Hi ") — `leadingToken` is a local that the `return nil` discards.
        assert_eq!(p.process_chunk("Hi <tool").as_deref(), None);
        assert_eq!(p.process_chunk("_call>{\"name\": \"f\", \"arguments\": {}}").as_deref(), None);
        assert_eq!(p.process_chunk("</tool_call> after").as_deref(), Some(" after"));
        assert_eq!(p.tool_calls.len(), 1);
        assert_eq!(p.tool_calls[0].name, "f");
    }

    #[test]
    fn bare_json_object_that_is_not_a_tool_call_is_flushed() {
        let mut p = ToolCallProcessor::new();
        assert_eq!(p.process_chunk("{\"a\"").as_deref(), None);
        assert_eq!(p.process_chunk(": 1} tail").as_deref(), Some("{\"a\": 1} tail"));
    }

    #[test]
    fn unfinished_buffer_is_returned_at_eos() {
        let mut p = ToolCallProcessor::new();
        assert_eq!(p.process_chunk("<tool_call>{\"na").as_deref(), None);
        assert_eq!(p.process_eos().as_deref(), Some("<tool_call>{\"na"));
    }

    #[test]
    fn stop_string_filter_holds_partial_match() {
        let mut f = StopStringFilter::new(vec!["STOP".to_owned()]);
        assert_eq!(f.process("abc ST"), (Some("abc ".to_owned()), false));
        assert_eq!(f.process("OP more"), (None, true));
        let mut g = StopStringFilter::new(Vec::<String>::new());
        assert_eq!(g.process("x"), (Some("x".to_owned()), false));
        assert_eq!(g.finish(), None);
    }
}
