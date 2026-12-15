//! Reading order and layout shared by the recorder and the saved transcript.
//! Paragraphs refer to raw segments. Neither the database nor ASR output is rewritten.
use std::rc::Rc;

use ember_core::{AccentPreset, AppLanguage, LocalizedStrings, TranscriptSegment, TranscriptSource};
use ember_design::prelude::*;
use ember_ui::prelude::*;

/// Indices are normally consecutive. Audio on the other track can start while
/// a sentence is in progress, so a contiguous slice would mix two channels.
pub(super) struct Paragraph {
    indices: Vec<usize>,
    chars: usize,
}

impl Paragraph {
    pub fn first(&self) -> usize {
        self.indices[0]
    }

    pub fn last(&self) -> usize {
        self.indices[self.indices.len() - 1]
    }

    fn continues(&self, lines: &[TranscriptSegment], i: usize, n: usize) -> bool {
        let first = &lines[self.first()];
        let prev = &lines[self.last()];
        let next = &lines[i];
        let gap = next.start_seconds - prev.end_seconds;
        if !prev.start_seconds.is_finite()
            || !next.end_seconds.is_finite()
            || prev.end_seconds < prev.start_seconds
            || next.end_seconds < next.start_seconds
            || next.start_seconds < prev.start_seconds
            || !(-0.5..=2.4).contains(&gap)
        {
            return false;
        }
        let text = prev.text.trim_end().trim_end_matches(['»', '"', '”', '’', ')', ']']);
        let end = text.ends_with(['.', '?', '!', '…', '。', '？', '！']);
        // Older recordings may interleave word fragments with a simultaneous
        // microphone track. Bridge only real overlaps inside an unfinished
        // phrase. A reply occupying a pause always starts a separate turn.
        for other in &lines[self.last() + 1..i] {
            if other.text.trim().is_empty() {
                continue;
            }
            let overlap = other.start_seconds < prev.end_seconds && other.end_seconds > prev.start_seconds;
            if end || gap > 0.35 || !overlap {
                return false;
            }
        }
        let duration = prev.end_seconds - first.start_seconds;
        if end {
            return gap < 1.4
                && !(gap >= 0.35 && text.ends_with(['?', '？']))
                && self.chars < 215
                && self.chars + n <= 345
                && duration < 22.;
        }
        // Never break a phrase solely because the recognizer produced a lot
        // of short pieces. For unpunctuated monologues wait for a real pause.
        !(self.chars >= 420 && gap >= 1.0 && n > 16)
    }

    /// Byte offset of the last recognizer update lets the live view animate
    /// only the new suffix. Body text and copied text use identical spacing.
    pub fn text(&self, lines: &[TranscriptSegment]) -> (String, usize) {
        let mut text = String::new();
        let mut tail = 0;
        for &idx in &self.indices {
            let part = lines[idx].text.trim();
            if !text.is_empty()
                && !text.ends_with(['«', '“', '‘', '(', '[', '{', '-', '‑'])
                && !part.starts_with([
                    ',', '.', ':', ';', '!', '?', '…', '»', '”', '’', ')', ']', '}', '。', '，', '、', '？', '！',
                ])
            {
                text.push(' ');
            }
            tail = text.len();
            text.push_str(part);
        }
        (text, tail)
    }
}

pub(super) fn paragraphs(lines: &[TranscriptSegment]) -> Vec<Paragraph> {
    let mut groups: Vec<Paragraph> = Vec::new();
    let mut recent = [None::<usize>; 3];
    let mut previous: Option<&TranscriptSegment> = None;
    for (i, line) in lines.iter().enumerate() {
        let n = line.text.trim().chars().count();
        if n == 0 {
            continue;
        }
        let source = match line.source {
            TranscriptSource::Mic => 0,
            TranscriptSource::System => 1,
            TranscriptSource::Unknown => 2,
        };
        if let Some(prev) = previous {
            if line.meeting_id != prev.meeting_id
                || (line.source != prev.source
                    && (line.source == TranscriptSource::Unknown || prev.source == TranscriptSource::Unknown))
            {
                recent = [None; 3];
            }
        }
        previous = Some(line);
        if let Some(row) = recent[source] {
            let group = &mut groups[row];
            if group.continues(lines, i, n) {
                group.indices.push(i);
                group.chars += n + 1;
                continue;
            }
        }
        recent[source] = Some(groups.len());
        groups.push(Paragraph { indices: vec![i], chars: n });
    }
    groups
}

pub(super) fn copy_text(lines: &[TranscriptSegment], groups: &[Paragraph]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for group in groups {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(out, "[{}] {}", lines[group.first()].timecode(), group.text(lines).0);
    }
    out
}

/// Only construct attributed strings for visible paragraphs.
pub(super) fn rows(lines: Rc<[TranscriptSegment]>, groups: Rc<[Paragraph]>, language: AppLanguage) -> View {
    let data = lines.clone();
    ForEach::lazy(
        groups,
        |group| &lines[group.first()].id,
        move |group| row(&data[group.first()], language, Text::new(group.text(&data).0), None),
    )
}

pub(super) fn pane(title: String, rows: Vec<View>, scroll: Option<&ScrollProxy>) -> View {
    let heading = Text::new(title)
        .font(EmberType::mono(10.5))
        .tracking(1.26)
        .text_case(Some(TextCase::Uppercase))
        .foreground(EmberColor::TEXT3)
        .padding_edges(Edges::BOTTOM, 18.0);
    let list = ScrollView::vertical(
        LazyVStack::new(rows)
            .alignment(HAlign::Leading)
            .spacing(0.0)
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .padding_edges(Edges::HORIZONTAL, 30.0)
            .padding_edges(Edges::BOTTOM, 24.0),
    )
    .shows_indicators(false);
    let list = if let Some(proxy) = scroll { list.reader(proxy) } else { list };
    VStack::new(views![heading.padding_edges(Edges::HORIZONTAL, 30.0).padding_edges(Edges::TOP, 24.0), list,])
        .alignment(HAlign::Leading)
        .spacing(0.0)
        .into_view()
}

const MARKER_SIZE: f64 = 7.;
const MARKER_GAP: f64 = 7.;

fn speaker(language: AppLanguage, source: TranscriptSource) -> View {
    let (label, accent) = match source {
        TranscriptSource::Mic => (LocalizedStrings::lookup(language, "speaker.me"), Some(AccentPreset::VIOLET)),
        TranscriptSource::System => (LocalizedStrings::lookup(language, "speaker.them"), Some(AccentPreset::TEAL)),
        TranscriptSource::Unknown => {
            let name = if language == AppLanguage::Ru { "Аудио" } else { "Audio" };
            (name.to_owned(), None)
        }
    };
    let font = EmberType::semibold(13.);
    let cap_height = font.metrics().cap_height;
    let dot = match accent {
        Some(preset) => Circle::new().fill(EmberColor::accent_text_of(preset)),
        None => Circle::new().stroke_border(EmberColor::TEXT3, 1.3),
    }
    .frame(FrameSpec::fixed(MARKER_SIZE, MARKER_SIZE))
    .alignment_guide_v(VAlign::FirstTextBaseline, move |s| (s.height + cap_height) / 2.);
    let color = if accent.is_some() { EmberColor::TEXT } else { EmberColor::TEXT2 };
    HStack::new(views![dot, Text::new(label).font(font).foreground(color)])
        .alignment(VAlign::FirstTextBaseline)
        .spacing(MARKER_GAP)
        .padding_edges(Edges::VERTICAL, 2.)
}

pub(super) fn row(first: &TranscriptSegment, language: AppLanguage, text: Text, caret: Option<View>) -> View {
    turn(language, first.source, first.timecode(), text, caret)
}

pub(super) fn turn(language: AppLanguage, source: TranscriptSource, timecode: String, text: Text, caret: Option<View>) -> View {
    let name = speaker(language, source);
    let time = Text::new(timecode).font(EmberType::mono(11.5)).foreground(EmberColor::TEXT2).fixed_size();
    let text = text.font(EmberType::regular(14.5)).foreground(EmberColor::TEXT);
    let body = match caret {
        Some(cursor) => with_caret(text, cursor),
        None => text.into_view(),
    };
    VStack::new(views![
        HStack::new(views![name, Spacer::min_length(5.), time]).alignment(VAlign::FirstTextBaseline).spacing(6.),
        body.line_spacing(5.5).padding_edges(Edges::LEADING, MARKER_SIZE + MARKER_GAP),
    ])
    .alignment(HAlign::Leading)
    .spacing(2.)
    .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
    .padding_edges(Edges::BOTTOM, 17.)
}

/// Position a real caret after the last laid-out line. A second HStack column
/// would put it beside the first line and a glyph would leak into VoiceOver.
fn with_caret(text: Text, caret: View) -> View {
    use ember_ui::geometry::Proposal;
    use ember_ui::text::{TextStyle, layout_text};
    let label = text.clone().frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING));
    let cursor = env_reader(move |env| {
        let style = TextStyle::from_env(env);
        let text = text.clone();
        let caret = caret.clone();
        GeometryReader::new(move |geo: &GeometryProxy| {
            let width = geo.size().width;
            let layout = layout_text(&text.spans, &style, Proposal::new(Some(width), None));
            let (x, y) = layout.lines.last().map_or((0., 0.), |line| {
                let x = line.origin.x + line.width + 2.;
                (x.min((width - 2.).max(0.)), line.origin.y - line.ascent)
            });
            caret.clone().offset(x, y)
        })
    })
    .allows_hit_testing(false)
    .accessibility_hidden(true);
    label.overlay_aligned(cursor, Alignment::TOP_LEADING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TranscriptSource::{Mic, System, Unknown};

    fn speech(data: &[(TranscriptSource, &str, f64, f64)]) -> Vec<TranscriptSegment> {
        data.iter().map(|&(s, text, a, b)| TranscriptSegment::new("one", text, a, b, s)).collect()
    }

    #[test]
    fn word_fragments_stay_together_even_when_the_microphone_overlaps() {
        let lines = speech(&[
            (System, "Подготовка", 60.28, 60.6),
            (Mic, "Я пришлю ссылку.", 60.28, 62.6),
            (System, "отчёта", 60.6, 61.16),
            (System, "по итогам", 61.16, 61.64),
            (System, "этого", 61.64, 62.4),
            (System, "месяца.", 62.4, 62.72),
            (System, "Покажу экран.", 64.64, 69.),
        ]);
        let rows = paragraphs(&lines);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].indices, [0, 2, 3, 4, 5]);
        assert_eq!(rows[1].indices, [1]);
        assert_eq!(
            copy_text(&lines, &rows),
            "[01:00] Подготовка отчёта по итогам этого месяца.\n[01:00] Я пришлю ссылку.\n[01:05] Покажу экран."
        );
        let (body, split) = rows[0].text(&lines);
        assert_eq!(&body[split..], "месяца.");
    }

    #[test]
    fn replies_in_a_pause_and_actual_turn_changes_stay_separate() {
        let lines = speech(&[
            (System, "Успеем", 0., 1.),
            (Mic, "Да.", 1., 1.19),
            (System, "к утру?", 1.2, 1.8),
            (System, "Посмотрим.", 2.4, 3.),
            (Unknown, "В", 3.1, 3.2),
            (Unknown, "общем.", 3.2, 3.9),
            (System, "Уточню", 4., 4.5),
            (System, "позже.", 9., 9.5),
        ]);
        let rows = paragraphs(&lines);
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[1].text(&lines).0, "Да.");
        assert_eq!(rows[4].text(&lines).0, "В общем.");
        assert!(paragraphs(&[]).is_empty());
    }

    #[test]
    fn malformed_times_and_meeting_boundaries_do_not_join_turns() {
        let mut lines = speech(&[
            (Mic, "Один", 1., 2.),
            (Mic, "Два", 0., 2.),
            (Mic, "Три", 2., f64::NAN),
            (Mic, "Четыре", 2., 3.),
            (Mic, "Пять", 3., 4.),
        ]);
        lines[4].meeting_id = "two".into();
        let rows = paragraphs(&lines);
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn punctuation_and_unicode_suffix_survive_grouping() {
        let data = ["Что-", "то", "«", "важное", "»", ",", "правда", "?", " "];
        let lines = speech(&data.map(|s| (System, s, 0., 0.1)));
        let rows = paragraphs(&lines);
        assert_eq!(rows.len(), 1);
        let (body, split) = rows[0].text(&lines);
        assert_eq!(body, "Что-то «важное», правда?");
        assert_eq!(&body[split..], "?");
    }

    #[test]
    fn empty_recognizer_updates_do_not_split_a_sentence() {
        let lines = speech(&[
            (System, "В", 0., 0.25),
            (Unknown, "  ", 0.25, 0.26),
            (System, "общем,", 0.3, 0.9),
            (Mic, "", 0.9, 1.),
            (System, "договорились.", 1.5, 2.),
        ]);
        let rows = paragraphs(&lines);
        assert_eq!(copy_text(&lines, &rows), "[00:00] В общем, договорились.");
    }

    #[test]
    fn a_long_sentence_finishes_before_the_next_paragraph() {
        let mut lines = Vec::new();
        for i in 0..100 {
            let start = i as f64 * 0.5;
            lines.push(TranscriptSegment::new("m", "дальше", start, start + 0.4, Mic));
        }
        lines.push(TranscriptSegment::new("m", "конец.", 50., 50.5, Mic));
        lines.push(TranscriptSegment::new("m", "Новая мысль.", 51., 52., Mic));
        let rows = paragraphs(&lines);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].text(&lines).0.ends_with("конец."));
        assert_eq!(rows[1].first(), 101);
    }
}
