//! The MCP tools: definitions (`tools/list`) and their read-only implementations.
//!
//! Output is compact JSON (metadata, search hits, stats) or plain text (transcripts — one
//! `[mm:ss] [Я] text` line per segment is ~3× cheaper in tokens than JSON objects).

use ember_core::{Meeting, TranscriptSource};
use ember_store::MeetingStore;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::db::{Db, DbError};
use crate::time::{fmt_clock, fmt_local, fmt_month, fmt_span, fmt_utc_offset, now, parse_period, parse_span, weekday};

/// Result of one tool call: text for the model plus optional structured JSON.
pub struct ToolOutput {
    pub text: String,
    pub structured: Option<Value>,
}

impl ToolOutput {
    fn json(v: Value) -> ToolOutput {
        ToolOutput { text: v.to_string(), structured: Some(v) }
    }
}

/// A tool-execution error (reported to the model with `isError: true`).
pub struct ToolError(pub String);

impl From<DbError> for ToolError {
    fn from(e: DbError) -> Self {
        ToolError(e.to_string())
    }
}

type ToolResult = Result<ToolOutput, ToolError>;

const ME_TAG: &str = "Я";
const THEM_TAG: &str = "С";
const SPEAKER_LEGEND: &str = "[Я] = the user (microphone), [С] = other participants (system audio)";

const DEFAULT_TRANSCRIPT_LIMIT: usize = 500;
const MAX_TRANSCRIPT_LIMIT: usize = 5000;
/// Keeps one transcript page well below common client output caps (~25k tokens).
const TRANSCRIPT_PAGE_CHARS: usize = 40_000;

// MARK: - Definitions

fn range_props() -> Value {
    json!({
        "from": {"type": "string", "description": "Start (inclusive), local time: YYYY-MM-DD, YYYY-MM, YYYY-MM-DD HH:MM, today, yesterday"},
        "to": {"type": "string", "description": "End (inclusive for a day/month), same formats as `from`"},
        "days": {"type": "integer", "minimum": 1, "description": "Only the last N days"}
    })
}

fn object_schema(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

fn merge(a: Value, b: Value) -> Value {
    let (Value::Object(mut a), Value::Object(b)) = (a, b) else { unreachable!() };
    a.extend(b);
    Value::Object(a)
}

const READ_ONLY: fn() -> Value =
    || json!({"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false});

/// `tools/list` entries, in a fixed order (deterministic for client-side caching).
pub fn definitions() -> Vec<Value> {
    let page = json!({
        "limit": {"type": "integer", "minimum": 1},
        "offset": {"type": "integer", "minimum": 0, "description": "Skip this many results (from `next_offset`)"}
    });
    vec![
        json!({
            "name": "list_meetings",
            "title": "List meetings",
            "description": "Recorded meetings, newest first: id, title, local start time, duration, whether a summary exists and its one-paragraph gist. Filter by date range and title. Default limit 20 (max 200).",
            "inputSchema": object_schema(merge(merge(range_props(), json!({
                "title": {"type": "string", "description": "Case-insensitive substring of the title"}
            })), page.clone()), &[]),
            "annotations": READ_ONLY(),
        }),
        json!({
            "name": "search_meetings",
            "title": "Search meetings",
            "description": "Full-text search over transcripts, summaries and titles (case-insensitive, ё=е, substring: search word stems, e.g. `бюджет` finds `бюджета`). Every word must occur in the same transcript segment / summary line; quote a phrase to match it exactly. Hits carry meeting id, local time, offset from meeting start, speaker ([Я] user / [С] others) and a snippet; open context with get_transcript(from=offset). Newest meetings first. Default limit 20 (max 100).",
            "inputSchema": object_schema(merge(merge(range_props(), json!({
                "query": {"type": "string", "description": "Words and/or \"quoted phrases\""},
                "match": {"type": "string", "enum": ["all", "any"], "description": "all (default): every word in the segment; any: at least one"},
                "in": {"type": "string", "enum": ["all", "transcript", "summary", "title"], "description": "Where to search (default all)"},
                "speaker": {"type": "string", "enum": ["me", "them"], "description": "Transcript hits of one side only"},
                "meeting_id": {"type": "string", "description": "Search inside one meeting"}
            })), page.clone()), &["query"]),
            "annotations": READ_ONLY(),
        }),
        json!({
            "name": "get_meeting",
            "title": "Get meeting",
            "description": "One meeting: title, local start/end, duration, talk time per side, transcript size, and the full summary (Markdown) if one was generated.",
            "inputSchema": object_schema(json!({
                "id": {"type": "string", "description": "Meeting id (a unique prefix of 6+ characters also works)"}
            }), &["id"]),
            "annotations": READ_ONLY(),
        }),
        json!({
            "name": "get_transcript",
            "title": "Get transcript",
            "description": "Transcript text, one line per segment: `[mm:ss] [Я|С] text` — offset from meeting start, [Я] = the user (microphone), [С] = other participants (system audio). Optional time window and speaker filter. Paged: default 500 segments and ≤40k characters per call; continue with `offset` from the trailing `next_offset` line.",
            "inputSchema": object_schema(merge(json!({
                "id": {"type": "string", "description": "Meeting id (or a unique prefix of 6+ characters)"},
                "from": {"type": "string", "description": "Offset from meeting start: seconds, mm:ss or h:mm:ss"},
                "to": {"type": "string", "description": "End offset (exclusive), same formats"},
                "speaker": {"type": "string", "enum": ["me", "them"], "description": "Only the user (me) or only the other side (them)"}
            }), page), &["id"]),
            "annotations": READ_ONLY(),
        }),
        json!({
            "name": "meeting_stats",
            "title": "Meeting statistics",
            "description": "Totals for a period (default: everything): number of meetings, recorded hours, average length, share of speaking time user vs others, meetings per month and per weekday.",
            "inputSchema": object_schema(range_props(), &[]),
            "annotations": READ_ONLY(),
        }),
    ]
}

// MARK: - Arguments

struct Args<'a>(&'a Map<String, Value>);

impl<'a> Args<'a> {
    fn check(&self, allowed: &[&str]) -> Result<(), ToolError> {
        for k in self.0.keys() {
            if !allowed.contains(&k.as_str()) {
                return Err(ToolError(format!("unknown argument `{k}`; allowed: {}", allowed.join(", "))));
            }
        }
        Ok(())
    }

    fn str(&self, k: &str) -> Result<Option<&'a str>, ToolError> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.trim())),
            Some(_) => Err(ToolError(format!("`{k}` must be a string"))),
        }
    }

    /// Non-negative integer; numeric strings are accepted (models often quote numbers).
    fn uint(&self, k: &str) -> Result<Option<u64>, ToolError> {
        let bad = || ToolError(format!("`{k}` must be a non-negative integer"));
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64)).map(Some).ok_or_else(bad),
            Some(Value::String(s)) => s.trim().parse().map(Some).map_err(|_| bad()),
            Some(_) => Err(bad()),
        }
    }

    fn limit(&self, default: usize, max: usize) -> Result<usize, ToolError> {
        Ok(self.uint("limit")?.map(|v| (v as usize).clamp(1, max)).unwrap_or(default))
    }

    fn offset(&self) -> Result<usize, ToolError> {
        Ok(self.uint("offset")?.unwrap_or(0) as usize)
    }

    /// `from` / `to` / `days` → `[start, end)` in unix seconds.
    fn range(&self) -> Result<(f64, f64), ToolError> {
        let mut start = f64::NEG_INFINITY;
        let mut end = f64::INFINITY;
        if let Some(f) = self.str("from")? {
            start = parse_period(f).map_err(ToolError)?.0;
        }
        if let Some(t) = self.str("to")? {
            let (a, b) = parse_period(t).map_err(ToolError)?;
            end = if a == b { a } else { b };
        }
        if let Some(d) = self.uint("days")? {
            start = start.max(now() - d as f64 * 86_400.0);
        }
        Ok((start, end))
    }

    fn speaker(&self) -> Result<Option<TranscriptSource>, ToolError> {
        Ok(match self.str("speaker")?.map(|s| s.to_lowercase()) {
            None => None,
            Some(s) if ["me", "я", "mic", "user"].contains(&s.as_str()) => Some(TranscriptSource::Mic),
            Some(s) if ["them", "с", "system", "others", "other"].contains(&s.as_str()) => Some(TranscriptSource::System),
            Some(s) => return Err(ToolError(format!("`speaker` must be \"me\" or \"them\", got {s:?}"))),
        })
    }
}

// MARK: - Shared reads

fn tag(source: TranscriptSource) -> &'static str {
    match source {
        TranscriptSource::Mic => ME_TAG,
        TranscriptSource::System => THEM_TAG,
        TranscriptSource::Unknown => "?",
    }
}

fn unix(t: std::time::SystemTime) -> f64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// The `> [!tip]` callout of an Ember summary (its one-paragraph gist), whitespace-collapsed.
fn gist(markdown: &str) -> Option<String> {
    let mut lines = markdown.lines().skip_while(|l| !l.trim_start().starts_with("> [!tip]"));
    let first = lines.next()?.trim_start().trim_start_matches("> [!tip]").trim();
    let mut out = first.to_string();
    for l in lines {
        let Some(rest) = l.trim_start().strip_prefix('>') else { break };
        out.push(' ');
        out.push_str(rest.trim());
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!out.is_empty()).then(|| truncate_chars(&out, 400))
}

fn truncate_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_string(),
    }
}

struct MeetingInfo {
    meeting: Meeting,
    segments: i64,
    summary: Option<String>,
}

impl MeetingInfo {
    fn start(&self) -> f64 {
        unix(self.meeting.created_at)
    }

    fn brief(&self) -> Value {
        let start = self.start();
        let mut o = json!({
            "id": self.meeting.id,
            "title": self.meeting.title,
            "start": fmt_local(start),
            "duration": fmt_span(self.meeting.duration_seconds.unwrap_or(0.0)),
            "segments": self.segments,
            "summary": self.summary.is_some(),
        });
        if let Some(g) = self.summary.as_deref().and_then(gist) {
            o["gist"] = Value::String(g);
        }
        o
    }
}

/// Every meeting (newest first) with its segment count and summary-markdown head.
fn meetings(conn: &Connection) -> rusqlite::Result<Vec<MeetingInfo>> {
    let mut st = conn.prepare(
        r#"SELECT m.*, (SELECT COUNT(*) FROM "segment" s WHERE s."meetingId" = m."id") AS nseg,
                  (SELECT substr(su."markdown", 1, 4000) FROM "summary" su WHERE su."meetingId" = m."id") AS md
           FROM "meeting" m ORDER BY m."createdAt" DESC"#,
    )?;
    st.query_map([], |r| {
        Ok(MeetingInfo {
            meeting: MeetingStore::meeting_row(r)?,
            segments: r.get("nseg")?,
            summary: r.get::<_, Option<String>>("md")?.filter(|m| !m.trim().is_empty()),
        })
    })?
    .collect()
}

/// Exact id, else a unique case-insensitive prefix (≥ 6 characters).
fn resolve_id(conn: &Connection, id: &str) -> Result<Meeting, ReadError> {
    let exact = conn.query_row(r#"SELECT * FROM "meeting" WHERE "id" = ?"#, [id], MeetingStore::meeting_row).optional()?;
    if let Some(m) = exact {
        return Ok(m);
    }
    let not_found = || -> ReadError { ToolError(format!("no meeting with id {id:?}; use list_meetings or search_meetings to find ids")).into() };
    if id.chars().count() < 6 {
        return Err(not_found());
    }
    let mut st = conn.prepare(r#"SELECT * FROM "meeting" WHERE upper("id") LIKE upper(?) || '%' ESCAPE '\' LIMIT 2"#)?;
    let escaped = id.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let found: Vec<Meeting> = st.query_map([escaped], MeetingStore::meeting_row)?.collect::<rusqlite::Result<_>>()?;
    match found.len() {
        1 => Ok(found.into_iter().next().unwrap()),
        0 => Err(not_found()),
        _ => Err(ToolError(format!("id prefix {id:?} is ambiguous; pass the full id")).into()),
    }
}

/// Failure inside a snapshot read: SQL errors go back to [`Db::read`] (which retries torn
/// reads / falls back), tool errors (unknown id, …) go to the model.
enum ReadError {
    Sql(rusqlite::Error),
    Tool(ToolError),
}

impl From<rusqlite::Error> for ReadError {
    fn from(e: rusqlite::Error) -> Self {
        ReadError::Sql(e)
    }
}

impl From<ToolError> for ReadError {
    fn from(e: ToolError) -> Self {
        ReadError::Tool(e)
    }
}

/// Runs `f` on a consistent snapshot (it may run more than once).
fn read<T>(db: &Db, f: impl Fn(&Connection) -> Result<T, ReadError>) -> Result<T, ToolError> {
    db.read(|c| match f(c) {
        Ok(v) => Ok(Ok(v)),
        Err(ReadError::Sql(e)) => Err(e),
        Err(ReadError::Tool(t)) => Ok(Err(t)),
    })?
}

fn sql<T>(r: rusqlite::Result<T>) -> Result<T, ReadError> {
    r.map_err(ReadError::Sql)
}

// MARK: - Tools

pub fn call(db: &Db, name: &str, args: &Map<String, Value>) -> Option<ToolResult> {
    let a = Args(args);
    Some(match name {
        "list_meetings" => list_meetings(db, &a),
        "search_meetings" => search_meetings(db, &a),
        "get_meeting" => get_meeting(db, &a),
        "get_transcript" => get_transcript(db, &a),
        "meeting_stats" => meeting_stats(db, &a),
        _ => return None,
    })
}

fn list_meetings(db: &Db, a: &Args) -> ToolResult {
    a.check(&["from", "to", "days", "title", "limit", "offset"])?;
    let (start, end) = a.range()?;
    let title = a.str("title")?.map(normalize);
    let (limit, offset) = (a.limit(20, 200)?, a.offset()?);
    let all = read(db, |c| sql(meetings(c)))?;
    let matched: Vec<&MeetingInfo> = all
        .iter()
        .filter(|m| (start..end).contains(&m.start()))
        .filter(|m| title.as_ref().is_none_or(|t| normalize(&m.meeting.title).contains(t.as_str())))
        .collect();
    let page: Vec<Value> = matched.iter().skip(offset).take(limit).map(|m| m.brief()).collect();
    let mut out = json!({
        "total": matched.len(),
        "offset": offset,
        "timezone": fmt_utc_offset(now()),
        "meetings": page,
    });
    if offset + limit < matched.len() {
        out["next_offset"] = json!(offset + limit);
    }
    Ok(ToolOutput::json(out))
}

fn get_meeting(db: &Db, a: &Args) -> ToolResult {
    a.check(&["id"])?;
    let id = a.str("id")?.ok_or_else(|| ToolError("`id` is required".into()))?;
    let (m, talk, chars, summary) = read(db, |c| {
        let m = resolve_id(c, id)?;
        let mut st = sql(c.prepare(
            r#"SELECT "source", COUNT(*), SUM(MAX("endSeconds" - "startSeconds", 0)), SUM(length("text"))
               FROM "segment" WHERE "meetingId" = ? GROUP BY "source""#,
        ))?;
        let talk: Vec<(String, i64, f64, i64)> =
            sql(st.query_map([&m.id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<f64>>(2)?.unwrap_or(0.0), r.get::<_, Option<i64>>(3)?.unwrap_or(0)))).and_then(|it| it.collect()))?;
        let summary = sql(c
            .query_row(r#"SELECT * FROM "summary" WHERE "meetingId" = ?"#, [&m.id], MeetingStore::summary_row)
            .optional())?;
        let chars = talk.iter().map(|t| t.3).sum::<i64>();
        Ok((m, talk, chars, summary))
    })?;
    let start = unix(m.created_at);
    let dur = m.duration_seconds.unwrap_or(0.0);
    let mut speakers = Map::new();
    for (src, n, secs, _) in &talk {
        let s = TranscriptSource::from_raw(src).unwrap_or(TranscriptSource::Unknown);
        speakers.insert(tag(s).into(), json!({"segments": n, "talk_time": fmt_span(*secs)}));
    }
    let mut out = json!({
        "id": m.id,
        "title": m.title,
        "start": fmt_local(start),
        "end": fmt_local(start + dur),
        "duration": fmt_span(dur),
        "segments": talk.iter().map(|t| t.1).sum::<i64>(),
        "transcript_chars": chars,
        "speakers": speakers,
        "speaker_legend": SPEAKER_LEGEND,
    });
    if !m.template_id.is_empty() {
        out["template"] = json!(m.template_id);
    }
    out["summary"] = match summary.filter(|s| !s.markdown.trim().is_empty()) {
        Some(s) => {
            let mut o = json!({"markdown": s.markdown, "edited_by_user": s.edited_at.is_some()});
            if !s.tldr.is_empty() {
                o["tldr"] = json!(s.tldr);
            }
            if !s.decisions.is_empty() {
                o["decisions"] = json!(s.decisions);
            }
            o
        }
        None => Value::Null,
    };
    Ok(ToolOutput::json(out))
}

fn get_transcript(db: &Db, a: &Args) -> ToolResult {
    a.check(&["id", "from", "to", "speaker", "limit", "offset"])?;
    let id = a.str("id")?.ok_or_else(|| ToolError("`id` is required".into()))?;
    let span = |k: &str| -> Result<Option<f64>, ToolError> {
        match a.0.get(k) {
            Some(Value::Number(n)) => Ok(n.as_f64()),
            _ => a.str(k)?.map(|s| parse_span(s).ok_or_else(|| ToolError(format!("`{k}` must be seconds, mm:ss or h:mm:ss")))).transpose(),
        }
    };
    let (from, to) = (span("from")?.unwrap_or(0.0), span("to")?.unwrap_or(f64::INFINITY));
    let speaker = a.speaker()?;
    let (limit, offset) = (a.limit(DEFAULT_TRANSCRIPT_LIMIT, MAX_TRANSCRIPT_LIMIT)?, a.offset()?);
    let (m, segs) = read(db, |c| {
        let m = resolve_id(c, id)?;
        let mut st = sql(c.prepare(r#"SELECT * FROM "segment" WHERE "meetingId" = ? ORDER BY "idx""#))?;
        let segs = sql(st.query_map([&m.id], MeetingStore::segment_row).and_then(|it| it.collect::<rusqlite::Result<Vec<_>>>()))?;
        Ok((m, segs))
    })?;
    let total_all = segs.len();
    let filtered: Vec<_> = segs
        .into_iter()
        .filter(|s| s.end_seconds > from && s.start_seconds < to)
        .filter(|s| speaker.is_none_or(|sp| s.source == sp))
        .collect();
    let start = unix(m.created_at);
    let dur = m.duration_seconds.unwrap_or(0.0);
    let mut body = String::new();
    let (mut shown, mut chars) = (0, 0);
    for s in filtered.iter().skip(offset).take(limit) {
        let line = format!("[{}] [{}] {}\n", fmt_span(s.start_seconds.floor()), tag(s.source), s.text.trim());
        let n = line.chars().count();
        if shown > 0 && chars + n > TRANSCRIPT_PAGE_CHARS {
            break;
        }
        body.push_str(&line);
        chars += n;
        shown += 1;
    }
    let end_clock = fmt_clock(start + dur);
    let mut text = format!("# {}\nid {} · {} → {} ({})\n", m.title, m.id, fmt_local(start), &end_clock[..5], fmt_span(dur));
    let window = match (from > 0.0, to.is_finite()) {
        (false, false) => String::new(),
        _ => format!(" · window {}–{}", fmt_span(from), if to.is_finite() { fmt_span(to) } else { "end".into() }),
    };
    let side = match speaker {
        Some(TranscriptSource::Mic) => " · only [Я]",
        Some(_) => " · only [С]",
        None => "",
    };
    if filtered.is_empty() {
        text.push_str(&format!("no segments match ({total_all} in the meeting){window}{side}\n"));
        return Ok(ToolOutput { text, structured: None });
    }
    let first = offset.min(filtered.len());
    text.push_str(&format!(
        "segments {}–{} of {}{window}{side} · {SPEAKER_LEGEND}\n\n",
        first + usize::from(shown > 0),
        first + shown,
        filtered.len()
    ));
    text.push_str(&body);
    if first + shown < filtered.len() {
        text.push_str(&format!("\nnext_offset: {}\n", first + shown));
    }
    Ok(ToolOutput { text, structured: None })
}

fn meeting_stats(db: &Db, a: &Args) -> ToolResult {
    a.check(&["from", "to", "days"])?;
    let (start, end) = a.range()?;
    let (all, talk) = read(db, |c| {
        let all = sql(meetings(c))?;
        let mut st = sql(c.prepare(
            r#"SELECT s."meetingId", s."source", SUM(MAX(s."endSeconds" - s."startSeconds", 0)) FROM "segment" s GROUP BY 1, 2"#,
        ))?;
        let talk: Vec<(String, String, f64)> =
            sql(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<f64>>(2)?.unwrap_or(0.0)))).and_then(|it| it.collect()))?;
        Ok((all, talk))
    })?;
    let sel: Vec<&MeetingInfo> = all.iter().filter(|m| (start..end).contains(&m.start())).collect();
    let ids: std::collections::HashSet<&str> = sel.iter().map(|m| m.meeting.id.as_str()).collect();
    let (mut me, mut them) = (0.0, 0.0);
    for (id, src, secs) in &talk {
        if ids.contains(id.as_str()) {
            match src.as_str() {
                "mic" => me += secs,
                "system" => them += secs,
                _ => {}
            }
        }
    }
    let total: f64 = sel.iter().map(|m| m.meeting.duration_seconds.unwrap_or(0.0)).sum();
    let mut months: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
    let mut weekdays: [usize; 7] = [0; 7];
    for m in &sel {
        let e = months.entry(fmt_month(m.start())).or_default();
        e.0 += 1;
        e.1 += m.meeting.duration_seconds.unwrap_or(0.0);
        let wd = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].iter().position(|d| *d == weekday(m.start())).unwrap_or(0);
        weekdays[wd] += 1;
    }
    let share = |x: f64| if me + them > 0.0 { (x / (me + them) * 100.0).round() } else { 0.0 };
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let by_weekday: Vec<Value> = DAYS.iter().zip(weekdays).map(|(d, n)| json!({"day": d, "meetings": n})).collect();
    let by_month: Vec<Value> =
        months.iter().rev().map(|(k, (n, s))| json!({"month": k, "meetings": n, "hours": (s / 360.0).round() / 10.0})).collect();
    let out = json!({
        "meetings": sel.len(),
        "with_summary": sel.iter().filter(|m| m.summary.is_some()).count(),
        "recorded": fmt_span(total),
        "recorded_hours": (total / 360.0).round() / 10.0,
        "average": fmt_span(if sel.is_empty() { 0.0 } else { total / sel.len() as f64 }),
        "first": sel.last().map(|m| fmt_local(m.start())),
        "last": sel.first().map(|m| fmt_local(m.start())),
        "talk_share_percent": {"Я": share(me), "С": share(them)},
        "by_month": by_month,
        "by_weekday": by_weekday,
    });
    Ok(ToolOutput::json(out))
}

// MARK: - Search

/// Lowercase + `ё`→`е`, keeping for every normalized byte the byte offset of its source char.
fn normalize_mapped(s: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        for l in c.to_lowercase() {
            let l = if l == 'ё' { 'е' } else { l };
            let before = out.len();
            out.push(l);
            map.extend(std::iter::repeat_n(i, out.len() - before));
        }
    }
    (out, map)
}

fn normalize(s: &str) -> String {
    normalize_mapped(s).0
}

/// Words and `"quoted phrases"`, normalized; edge punctuation trimmed from bare words.
fn parse_query(q: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for (i, part) in q.split('"').enumerate() {
        if i % 2 == 1 {
            let p = normalize(part.trim());
            if !p.is_empty() {
                terms.push(p);
            }
        } else {
            for w in part.split_whitespace() {
                let w = normalize(w.trim_matches(|c: char| !c.is_alphanumeric()));
                if !w.is_empty() {
                    terms.push(w);
                }
            }
        }
    }
    terms.dedup();
    terms
}

/// First match position (original byte offset) when the text matches the terms.
fn matches(text: &str, terms: &[String], all: bool) -> Option<usize> {
    let (n, map) = normalize_mapped(text);
    let mut first: Option<usize> = None;
    for t in terms {
        match n.find(t.as_str()) {
            Some(p) => first = Some(first.map_or(map[p], |f: usize| f.min(map[p]))),
            None if all => return None,
            None => {}
        }
    }
    first
}

/// The text around `at` (byte offset), ~240 characters, with ellipses where cut.
fn snippet(text: &str, at: usize) -> String {
    let lead = text.len() - text.trim_start().len();
    let at = at.saturating_sub(lead);
    let text = text.trim();
    if text.chars().count() <= 240 {
        return text.to_string();
    }
    let at = at.min(text.len());
    let mut start = text[..at].char_indices().rev().nth(90).map_or(0, |(i, _)| i);
    if start > 0
        && let Some(sp) = text[start..at].find(char::is_whitespace)
    {
        start += sp + 1;
    }
    let end = text[at..].char_indices().nth(150).map_or(text.len(), |(i, _)| at + i);
    let end = if end < text.len() { text[..end].rfind(char::is_whitespace).filter(|e| *e > at).unwrap_or(end) } else { end };
    format!("{}{}{}", if start > 0 { "…" } else { "" }, text[start..end].trim(), if end < text.len() { "…" } else { "" })
}

fn search_meetings(db: &Db, a: &Args) -> ToolResult {
    a.check(&["query", "match", "in", "speaker", "meeting_id", "from", "to", "days", "limit", "offset"])?;
    let query = a.str("query")?.ok_or_else(|| ToolError("`query` is required".into()))?;
    let terms = parse_query(query);
    if terms.is_empty() {
        return Err(ToolError("`query` has no searchable words".into()));
    }
    let all = match a.str("match")? {
        None | Some("all") => true,
        Some("any") => false,
        Some(o) => return Err(ToolError(format!("`match` must be \"all\" or \"any\", got {o:?}"))),
    };
    let scope = a.str("in")?.unwrap_or("all");
    if !["all", "transcript", "summary", "title"].contains(&scope) {
        return Err(ToolError(format!("`in` must be all, transcript, summary or title, got {scope:?}")));
    }
    let speaker = a.speaker()?;
    // A speaker filter only makes sense for transcript lines.
    let scope = if speaker.is_some() && scope == "all" { "transcript" } else { scope };
    let (start, end) = a.range()?;
    let (limit, offset) = (a.limit(20, 100)?, a.offset()?);
    let only = a.str("meeting_id")?;

    let (infos, segs, summaries) = read(db, |c| {
        let only_id = only.map(|id| resolve_id(c, id)).transpose()?.map(|m| m.id);
        let infos: Vec<(String, String, f64)> = sql(meetings(c))?
            .into_iter()
            .map(|m| (m.meeting.id.clone(), m.meeting.title.clone(), m.start()))
            .filter(|(id, _, s)| (start..end).contains(s) && only_id.as_ref().is_none_or(|o| o == id))
            .collect();
        let want: std::collections::HashSet<&str> = infos.iter().map(|i| i.0.as_str()).collect();
        let mut segs: Vec<(String, String, f64, String)> = Vec::new();
        if scope == "all" || scope == "transcript" {
            // Date range and meeting filter in SQL: a narrow search never decodes the whole corpus.
            let mut st = sql(c.prepare(
                r#"SELECT s."meetingId", s."text", s."startSeconds", s."source" FROM "segment" s
                   JOIN "meeting" m ON m."id" = s."meetingId"
                   WHERE m."createdAt" >= ?1 AND m."createdAt" < ?2 AND (?3 IS NULL OR s."meetingId" = ?3)
                   ORDER BY s."meetingId", s."idx""#,
            ))?;
            let bounds = (start.max(-1e15), end.min(1e15), only_id.as_deref());
            let rows = sql(st
                .query_map(rusqlite::params![bounds.0, bounds.1, bounds.2], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .and_then(|it| it.collect::<rusqlite::Result<Vec<_>>>()))?;
            segs = rows.into_iter().filter(|r: &(String, String, f64, String)| want.contains(r.0.as_str())).collect();
        }
        let mut summaries: Vec<(String, String)> = Vec::new();
        if scope == "all" || scope == "summary" {
            let mut st = sql(c.prepare(r#"SELECT "meetingId", "markdown" FROM "summary""#))?;
            let rows = sql(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(|it| it.collect::<rusqlite::Result<Vec<_>>>()))?;
            summaries = rows.into_iter().filter(|r: &(String, String)| want.contains(r.0.as_str())).collect();
        }
        Ok((infos, segs, summaries))
    })?;

    let mut by_meeting: std::collections::HashMap<&str, Vec<Value>> = Default::default();
    if scope == "all" || scope == "title" {
        for (id, title, _) in &infos {
            if matches(title, &terms, all).is_some() {
                by_meeting.entry(id).or_default().push(json!({"where": "title"}));
            }
        }
    }
    for (id, md) in &summaries {
        let mut section = String::new();
        for line in md.lines() {
            if let Some(h) = line.strip_prefix("## ") {
                section = h.trim().to_string();
            }
            let body = line.trim_start_matches(['>', '#', ' ', '-', '*']);
            if let Some(at) = matches(body, &terms, all) {
                let mut hit = json!({"where": "summary", "text": snippet(body, at)});
                if !section.is_empty() {
                    hit["section"] = json!(section);
                }
                by_meeting.entry(id.as_str()).or_default().push(hit);
            }
        }
    }
    let starts: std::collections::HashMap<&str, f64> = infos.iter().map(|i| (i.0.as_str(), i.2)).collect();
    for (id, text, at_s, src) in &segs {
        let source = TranscriptSource::from_raw(src).unwrap_or(TranscriptSource::Unknown);
        if speaker.is_some_and(|sp| sp != source) {
            continue;
        }
        if let Some(at) = matches(text, &terms, all) {
            let t0 = starts.get(id.as_str()).copied().unwrap_or(0.0);
            by_meeting.entry(id.as_str()).or_default().push(json!({
                "where": "transcript",
                "at": fmt_span(at_s.floor()),
                "time": fmt_clock(t0 + at_s)[..5].to_string(),
                "speaker": tag(source),
                "text": snippet(text, at),
            }));
        }
    }
    // Newest meeting first; inside a meeting: title, summary, transcript in time order.
    let mut hits: Vec<Value> = Vec::new();
    let mut per_meeting: Vec<Value> = Vec::new();
    for (id, title, s) in &infos {
        let Some(list) = by_meeting.remove(id.as_str()) else { continue };
        per_meeting.push(json!({"id": id, "title": title, "start": fmt_local(*s), "hits": list.len()}));
        for mut h in list {
            h["meeting_id"] = json!(id);
            h["title"] = json!(title);
            h["meeting_start"] = json!(fmt_local(*s));
            hits.push(h);
        }
    }
    let total = hits.len();
    let page: Vec<Value> = hits.into_iter().skip(offset).take(limit).collect();
    let mut out = json!({
        "query": query,
        "total_hits": total,
        "meetings_matched": per_meeting.len(),
        "offset": offset,
        "hits": page,
    });
    if offset + limit < total {
        out["next_offset"] = json!(offset + limit);
        out["meetings"] = json!(per_meeting.into_iter().take(30).collect::<Vec<_>>());
    }
    if total == 0 {
        out["hint"] = json!("no hits: try word stems, fewer words, match=any, or another language (transcripts are verbatim speech)");
    }
    Ok(ToolOutput::json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parsing_and_matching() {
        assert_eq!(parse_query("Бюджёт, \"два миллиона\" MCP"), vec!["бюджет", "два миллиона", "mcp"]);
        let t = "Мы урезаем БЮДЖЕТ маркетинга на два миллиона";
        assert_eq!(matches(t, &parse_query("бюджет миллиона"), true), Some(t.find("БЮДЖЕТ").unwrap()));
        assert_eq!(matches(t, &parse_query("бюджет космос"), true), None);
        assert!(matches(t, &parse_query("бюджет космос"), false).is_some());
    }

    #[test]
    fn snippets_cut_on_char_boundaries() {
        let long = "слово ".repeat(100) + "ЦЕЛЬ " + &"хвост ".repeat(100);
        let at = long.find("ЦЕЛЬ").unwrap();
        let s = snippet(&long, at);
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("ЦЕЛЬ"));
        assert!(s.chars().count() < 260);
        assert_eq!(snippet("короткий текст", 3), "короткий текст");
    }

    #[test]
    fn gist_reads_tip_callout() {
        let md = "# T\n\n> [!tip]\n> Первая строка.\n> Вторая.\n\n## Раздел\nтекст";
        assert_eq!(gist(md).as_deref(), Some("Первая строка. Вторая."));
        assert_eq!(gist("# T\n\n> [!tip] Inline gist.\n\n## X").as_deref(), Some("Inline gist."));
        assert_eq!(gist("# T\nnone"), None);
    }
}
