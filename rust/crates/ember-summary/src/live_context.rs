//! Port of `Core/Sources/Summary/LiveContext.swift` — the live overlay's snapshot type
//! plus prompts, parsing and pacing (pure logic). Prompts come from `prompts_gen.rs`.

use std::collections::HashSet;
use std::sync::LazyLock;

use ember_core::AppLanguage;
use ember_platform::hw::ThermalState;
use regex::Regex;

use crate::prompts_gen as g;
use crate::text::{alnum_words, gcount, gprefix, trim_ws, trim_wsnl};

/// `LiveContext` (LC:7-19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveContext {
    pub topic: String,
    pub points: Vec<String>,
    pub question: Option<String>,
    pub answer: Option<String>,
}

impl LiveContext {
    pub fn new(topic: impl Into<String>, points: Vec<String>) -> Self {
        Self { topic: topic.into(), points, question: None, answer: None }
    }
}

/// `LiveContextLogic.localModelId` / `allowedLocalIds` live in ember-core (SettingsStore
/// needs them) — re-exported here so callers keep the Swift spelling.
pub use ember_core::live_context_ids::{ALLOWED_LOCAL_IDS, LOCAL_MODEL_ID};

/// Sampling triple returned by [`live_sampling`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveSampling {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
}

/// `liveSampling(repoId:)` (LC:39-41).
pub fn live_sampling(repo_id: &str) -> LiveSampling {
    if repo_id.contains("1.7B") {
        LiveSampling { temperature: 0.4, top_p: 0.95, top_k: 0 }
    } else {
        LiveSampling { temperature: 0.7, top_p: 0.8, top_k: 20 }
    }
}

/// `pickLocalModel(selected:downloadedIds:)` (LC:47-50).
pub fn pick_local_model(selected: &str, downloaded_ids: &[String]) -> Option<String> {
    let has = |id: &str| downloaded_ids.iter().any(|d| d == id);
    if ALLOWED_LOCAL_IDS.contains(&selected) && has(selected) {
        return Some(selected.to_string());
    }
    ALLOWED_LOCAL_IDS.iter().find(|id| has(id)).map(|s| s.to_string())
}

/// Cloud system prompt `system(for:)` (LC:55-85).
pub fn system(lang: AppLanguage) -> &'static str {
    match lang {
        AppLanguage::Ru => g::LIVE_SYSTEM_RU,
        AppLanguage::En => g::LIVE_SYSTEM_EN,
        AppLanguage::Zh => g::LIVE_SYSTEM_ZH,
    }
}

/// Local few-shot system prompt `systemLocal(for:)` (LC:94-172).
pub fn system_local(lang: AppLanguage) -> &'static str {
    match lang {
        AppLanguage::Ru => g::LIVE_SYSTEM_LOCAL_RU,
        AppLanguage::En => g::LIVE_SYSTEM_LOCAL_EN,
        AppLanguage::Zh => g::LIVE_SYSTEM_LOCAL_ZH,
    }
}

/// `visibleText(_:)` (LC:177-182).
pub fn visible_text(raw: &str) -> Option<String> {
    let trimmed = trim_wsnl(raw);
    if !trimmed.starts_with("<think>") {
        return Some(raw.to_string());
    }
    let close = trimmed.find("</think>")?;
    Some(trimmed[close + "</think>".len()..].to_string())
}

const QUESTION_MARKERS: [&str; 4] = ["Вопрос:", "Q:", "问题：", "问题:"];
const ANSWER_MARKERS: [&str; 6] = ["Ответ:", "Reply:", "Answer:", "A:", "回答：", "回答:"];

/// `parse(_:)` (LC:188-227).
pub fn parse(raw: &str) -> Option<LiveContext> {
    let mut topic: Option<String> = None;
    let mut points: Vec<String> = Vec::new();
    let mut question = None;
    let mut answer = None;
    for line in raw.split('\n') {
        let mut t = trim_ws(line);
        if t.is_empty() || t.starts_with("```") {
            continue;
        }
        if let Some(m) = ANSWER_MARKERS.iter().find(|m| t.starts_with(**m)) {
            let a = trim_ws(&t[m.len()..]);
            if !a.is_empty() {
                answer = Some(a.to_string());
            }
            continue;
        }
        if let Some(m) = QUESTION_MARKERS.iter().find(|m| t.starts_with(**m)) {
            let q = trim_ws(&t[m.len()..]);
            if !q.is_empty() {
                question = Some(q.to_string());
            }
            continue;
        }
        if t.starts_with("- ") || t.starts_with("• ") {
            if points.len() < 3 {
                let body = t.strip_prefix("- ").or_else(|| t.strip_prefix("• ")).unwrap_or(t);
                let p = strip_speaker_label(trim_ws(body));
                if !p.is_empty() && !has_placeholder(&p) && !points.iter().any(|x| near_duplicate_points(x, &p)) {
                    points.push(p);
                }
            }
            continue;
        }
        if topic.is_none() {
            while let Some(rest) = t.strip_prefix('#') {
                t = rest;
            }
            let cleaned = strip_leading_label(trim_ws(t));
            if !cleaned.is_empty() && !is_bare_marker(&cleaned) {
                topic = Some(cleaned);
            }
        }
    }
    Some(LiveContext { topic: topic?, points, question, answer })
}

const BARE_MARKERS: [&str; 19] = [
    "вопрос", "ответ", "тема", "суть", "q", "a", "topic", "question", "answer", "reply", "问题", "回答", "主题",
    "тема сейчас", "текущая тема", "тема урока", "topic now", "current topic", "lesson topic",
];
const BARE_MARKERS_EXTRA: [&str; 2] = ["当前主题", "课题"];

/// `isBareMarker` (LC:238-244).
pub fn is_bare_marker(line: &str) -> bool {
    let lower = line.to_lowercase();
    let t = lower.trim_end_matches([':', '：', ' ']);
    BARE_MARKERS.contains(&t) || BARE_MARKERS_EXTRA.contains(&t)
}

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]0-9]+\]").unwrap());

/// `hasPlaceholder` (LC:249-251). ICU `[^\]0-9]` — ASCII digits only, like the Swift pattern.
pub fn has_placeholder(s: &str) -> bool {
    PLACEHOLDER.is_match(s)
}

fn first_colon(s: &str) -> Option<usize> {
    s.find([':', '：'])
}

/// `stripLeadingLabel` (LC:255-259).
fn strip_leading_label(s: &str) -> String {
    match first_colon(s) {
        Some(i) if is_bare_marker(&s[..i]) => {
            let c = s[i..].chars().next().unwrap();
            trim_ws(&s[i + c.len_utf8()..]).to_string()
        }
        _ => s.to_string(),
    }
}

const SPEAKER_LABELS: [&str; 6] = ["я", "собеседник", "me", "speaker", "我", "对方"];

/// `stripSpeakerLabel` (LC:264-269).
fn strip_speaker_label(s: &str) -> String {
    match first_colon(s) {
        Some(i) if SPEAKER_LABELS.contains(&trim_ws(&s[..i]).to_lowercase().as_str()) => {
            let c = s[i..].chars().next().unwrap();
            trim_ws(&s[i + c.len_utf8()..]).to_string()
        }
        _ => s.to_string(),
    }
}

/// `nearDuplicatePoints` (LC:275-281).
pub fn near_duplicate_points(a: &str, b: &str) -> bool {
    let ta = topic_tokens(a);
    let tb = topic_tokens(b);
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let inter = ta.intersection(&tb).count() as f64;
    if inter / ta.union(&tb).count() as f64 >= 0.6 {
        return true;
    }
    inter / ta.len().min(tb.len()) as f64 >= 0.7
}

/// `Format.timecode` (Core/Utilities/Format.swift:30-33): `%02d:%02d` of rounded seconds.
fn timecode(seconds: f64) -> String {
    let s = seconds.round().max(0.0) as i64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// `exportText(_:lang:)` (LC:286-300). Items: (recording-clock seconds, context).
pub fn export_text(items: &[(f64, LiveContext)], lang: AppLanguage) -> String {
    let (q, a) = match lang {
        AppLanguage::Ru => ("Вопрос", "Ответ"),
        AppLanguage::En => ("Q", "Reply"),
        AppLanguage::Zh => ("问题", "回答"),
    };
    items
        .iter()
        .map(|(at, c)| {
            let mut lines = vec![format!("[{}] {}", timecode(*at), c.topic)];
            lines.extend(c.points.iter().map(|p| format!("- {p}")));
            if let Some(x) = &c.question {
                lines.push(format!("{q}: {x}"));
            }
            if let Some(x) = &c.answer {
                lines.push(format!("{a}: {x}"));
            }
            lines.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `sameTopic` (LC:305-309).
pub fn same_topic(a: &str, b: &str) -> bool {
    let ta = topic_tokens(a);
    let tb = topic_tokens(b);
    if ta.is_empty() || tb.is_empty() {
        return ta == tb;
    }
    ta.intersection(&tb).count() as f64 / ta.union(&tb).count() as f64 >= 0.5
}

/// `enriched(_:with:)` (LC:315-333).
pub fn enriched(base: &LiveContext, parsed: &LiveContext) -> LiveContext {
    let mut points = base.points.clone();
    for p in &parsed.points {
        if let Some(i) = points.iter().position(|x| near_duplicate_points(x, p)) {
            if gcount(p) > gcount(&points[i]) {
                points[i] = p.clone();
            }
        } else {
            points.push(p.clone());
        }
    }
    points.truncate(12);
    LiveContext { topic: base.topic.clone(), points, question: parsed.question.clone(), answer: parsed.answer.clone() }
}

/// `isEcho(topic:tail:)` (LC:339-343).
pub fn is_echo(topic: &str, tail: &str) -> bool {
    let t = normalize_for_echo(topic);
    if gcount(&t) < 25 {
        return false;
    }
    normalize_for_echo(tail).contains(&t)
}

fn normalize_for_echo(s: &str) -> String {
    alnum_words(&s.to_lowercase()).collect::<Vec<_>>().join(" ")
}

/// `shouldGenerate(inFlight:newChars:sinceLast:thermal:cloud:)` (LC:359-367).
pub fn should_generate(in_flight: bool, new_chars: i64, since_last: f64, thermal: ThermalState, cloud: bool) -> bool {
    if in_flight || new_chars < 24 {
        return false;
    }
    if cloud {
        return since_last >= 1.0;
    }
    if matches!(thermal, ThermalState::Serious | ThermalState::Critical) {
        return since_last >= 6.0;
    }
    since_last >= 2.0
}

/// `topicTokens` (LC:372-377): 4-grapheme prefixes of ≥3-grapheme alnum tokens.
fn topic_tokens(s: &str) -> HashSet<String> {
    alnum_words(&s.to_lowercase()).filter(|w| gcount(w) >= 3).map(|w| gprefix(w, 4).to_string()).collect()
}

/// `rejectForeignScript(_:lang:)` (LC:383-390).
pub fn reject_foreign_script(ctx: LiveContext, lang: AppLanguage) -> Option<LiveContext> {
    if lang == AppLanguage::Zh {
        return Some(ctx);
    }
    if contains_cjk(&ctx.topic) {
        return None;
    }
    let points = ctx.points.into_iter().filter(|p| !contains_cjk(p)).collect();
    let question = ctx.question.filter(|q| !contains_cjk(q));
    let answer = if question.is_none() { None } else { ctx.answer.filter(|a| !contains_cjk(a)) };
    Some(LiveContext { topic: ctx.topic, points, question, answer })
}

/// `containsCJK` (LC:392-400).
pub fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        let v = c as u32;
        (0x3400..=0x4DBF).contains(&v)
            || (0x4E00..=0x9FFF).contains(&v)
            || (0x3040..=0x30FF).contains(&v)
            || (0xF900..=0xFAFF).contains(&v)
            || (0x0590..=0x05FF).contains(&v)
            || (0x0600..=0x06FF).contains(&v)
            || (0xAC00..=0xD7AF).contains(&v)
    })
}

#[cfg(test)]
mod tests {
    //! Port of native/Tests/LiveContextTests.swift.
    use super::*;
    use ember_core::SummaryCatalog;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn prompts_are_native_per_language() {
        let (ru, en, zh) = (system(AppLanguage::Ru), system(AppLanguage::En), system(AppLanguage::Zh));
        assert!(ru.contains("по-русски"));
        assert!(en.contains("in English"));
        assert!(zh.contains("用中文"));
        for p in [ru, en, zh] {
            assert!(!p.contains("{{LANGUAGE}}"));
            assert!(p.contains("80"));
        }
    }

    #[test]
    fn parse_full_shape() {
        let c = parse("Перенос релиза на октябрь\n- Обсуждают сроки тестирования\n- Решают, кто ведёт регресс\nВопрос: успеет ли команда к 15-му?").unwrap();
        assert_eq!(c.topic, "Перенос релиза на октябрь");
        assert_eq!(c.points.len(), 2);
        assert_eq!(c.points[0], "Обсуждают сроки тестирования");
        assert_eq!(c.question.as_deref(), Some("успеет ли команда к 15-му?"));
    }

    #[test]
    fn parse_topic_only_and_heading_cleanup() {
        let c = parse("## Бюджет на квартал\n").unwrap();
        assert_eq!(c.topic, "Бюджет на квартал");
        assert!(c.points.is_empty());
        assert!(c.question.is_none());
    }

    #[test]
    fn parse_english_question_marker() {
        assert_eq!(parse("Budget review\nQ: who owns the forecast?").unwrap().question.as_deref(), Some("who owns the forecast?"));
    }

    #[test]
    fn parse_answer_suggestion() {
        let c = parse("Сроки релиза\n- Обсуждают перенос на октябрь\nВопрос: успеем ли к 15-му?\nОтвет: можно подтвердить 15-е, если регресс начнётся на этой неделе.").unwrap();
        assert_eq!(c.question.as_deref(), Some("успеем ли к 15-му?"));
        assert_eq!(c.answer.as_deref(), Some("можно подтвердить 15-е, если регресс начнётся на этой неделе."));
        assert_eq!(parse("Release plan\nQ: when?\nReply: by Friday.").unwrap().answer.as_deref(), Some("by Friday."));
        assert!(parse("Release plan\n- point").unwrap().answer.is_none());
    }

    #[test]
    fn parse_garbage_returns_nil() {
        assert!(parse("").is_none());
        assert!(parse("```\n```").is_none());
        assert!(parse("\n\n  \n").is_none());
    }

    #[test]
    fn should_generate_cases() {
        use ThermalState::*;
        assert!(should_generate(false, 24, 2.0, Nominal, false));
        assert!(should_generate(false, 500, 60.0, Fair, false));
        assert!(!should_generate(false, 500, 1.0, Nominal, false));
        assert!(!should_generate(true, 500, 60.0, Nominal, false));
        assert!(!should_generate(false, 0, 60.0, Nominal, false));
        assert!(!should_generate(false, 23, 60.0, Nominal, false));
        assert!(!should_generate(false, 100, 3.0, Serious, false));
        assert!(should_generate(false, 100, 7.0, Serious, false));
        assert!(!should_generate(false, 100, 5.0, Critical, false));
        assert!(should_generate(false, 24, 1.0, Nominal, true));
        assert!(!should_generate(false, 24, 0.5, Nominal, true));
        assert!(should_generate(false, 100, 1.2, Serious, true));
        assert!(should_generate(false, 100, 1.2, Critical, true));
        assert!(!should_generate(true, 500, 60.0, Nominal, true));
    }

    #[test]
    fn local_model_id_exists_in_catalog() {
        assert!(SummaryCatalog::spec(LOCAL_MODEL_ID).is_some());
        assert!(SummaryCatalog::spec("qwen3:0.6b").is_none());
    }

    #[test]
    fn pick_local_model_cases() {
        assert_eq!(pick_local_model("qwen3:1.7b", &s(&["qwen3:1.7b", "qwen3:1.7b-dwq"])).as_deref(), Some("qwen3:1.7b"));
        assert_eq!(pick_local_model("qwen3:1.7b", &s(&["qwen3:1.7b-dwq", "qwen3:4b"])).as_deref(), Some("qwen3:1.7b-dwq"));
        assert_eq!(pick_local_model("qwen3:4b-2507", &s(&["qwen3:4b-2507", "qwen3:1.7b-dwq"])).as_deref(), Some("qwen3:4b-2507"));
        assert_eq!(pick_local_model("qwen3:8b-dwq", &s(&["qwen3:8b-dwq", "qwen3:1.7b-dwq"])).as_deref(), Some("qwen3:1.7b-dwq"));
        assert_eq!(pick_local_model("qwen3:1.7b-dwq", &s(&["qwen3:8b", "qwen3:8b-dwq"])), None);
        assert_eq!(pick_local_model("qwen3:1.7b-dwq", &[]), None);
    }

    #[test]
    fn live_sampling_cases() {
        let a = live_sampling("mlx-community/Qwen3-1.7B-4bit-DWQ");
        assert_eq!((a.temperature, a.top_k), (0.4, 0));
        let b = live_sampling("mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510");
        assert_eq!((b.temperature, b.top_p, b.top_k), (0.7, 0.8, 20));
    }

    #[test]
    fn allowed_local_ids_are_catalog_models() {
        for id in ALLOWED_LOCAL_IDS {
            assert!(SummaryCatalog::spec(id).is_some(), "{id}");
        }
        assert_eq!(ALLOWED_LOCAL_IDS[0], LOCAL_MODEL_ID);
    }

    #[test]
    fn local_prompts_are_native_with_few_shot() {
        let ru = system_local(AppLanguage::Ru);
        let en = system_local(AppLanguage::En);
        let zh = system_local(AppLanguage::Zh);
        assert!(ru.contains("по-русски"));
        assert!(en.contains("in English"));
        assert!(zh.contains("用中文"));
        for (p, m) in [(ru, "Вопрос:"), (en, "Q:"), (zh, "问题：")] {
            assert!(!p.contains("{{LANGUAGE}}"));
            assert!(p.contains("- "));
            assert!(p.contains(m));
            assert!(p.contains("60"));
        }
    }

    #[test]
    fn parse_rejects_bare_marker_as_topic() {
        assert!(parse("Вопрос").is_none());
        assert!(parse("Вопрос:\nОтвет:").is_none());
        assert_eq!(parse("Вопрос\nСроки релиза\n- тесты три дня").unwrap().topic, "Сроки релиза");
        assert_eq!(parse("Тема:\nБюджет квартала").unwrap().topic, "Бюджет квартала");
    }

    #[test]
    fn is_echo_cases() {
        let tail = "вот у меня в башке отложилось так словно я его брал ну месяца может быть три четыре назад";
        assert!(is_echo("Вот у меня в башке отложилось так словно я его", tail));
        assert!(!is_echo("Впечатления от консоли", tail));
        assert!(!is_echo("месяца может быть", tail));
        assert!(is_echo("У МЕНЯ В БАШКЕ, ОТЛОЖИЛОСЬ — так словно я его брал", tail));
    }

    #[test]
    fn visible_text_strips_thinking() {
        assert_eq!(visible_text("<think>hm, the user is"), None);
        assert_eq!(visible_text("<think>hm</think>\nТема дня").as_deref(), Some("\nТема дня"));
        assert_eq!(visible_text("Тема дня\n- пункт").as_deref(), Some("Тема дня\n- пункт"));
        assert_eq!(visible_text("  <think>"), None);
    }

    #[test]
    fn parse_allows_three_points() {
        assert_eq!(parse("Сроки релиза\n- a\n- b\n- c\n- d").unwrap().points, s(&["a", "b", "c"]));
    }

    #[test]
    fn parse_dedupes_near_duplicate_points() {
        let c = parse("Сроки релиза\n- Тестирование займёт три дня, начнут в понедельник\n- Тестирование займёт три дня, старт в понедельник\n- Бэкенд уже готов").unwrap();
        assert_eq!(c.points.len(), 2);
        assert_eq!(c.points.last().unwrap(), "Бэкенд уже готов");
    }

    #[test]
    fn reject_foreign_script_cases() {
        let leaky = LiveContext::new("Появление физики", s(&["Изучает自然界 и законы", "В седьмом классе — экскурсия"]));
        assert_eq!(reject_foreign_script(leaky, AppLanguage::Ru).unwrap().points, s(&["В седьмом классе — экскурсия"]));
        assert!(reject_foreign_script(LiveContext::new("更深入 изучение", vec![]), AppLanguage::Ru).is_none());
        let zh = LiveContext::new("预算讨论", s(&["市场预算削减 10%"]));
        assert_eq!(reject_foreign_script(zh, AppLanguage::Zh).unwrap().topic, "预算讨论");
    }

    #[test]
    fn same_topic_cases() {
        assert!(same_topic("Экскурсия по физике", "Экскурса физики"));
        assert!(same_topic("Что такое физика", "Что такое физика?"));
        assert!(!same_topic("Экскурсия по физике", "Перераспределение бюджета"));
        assert!(same_topic("", ""));
        assert!(!same_topic("Бюджет", ""));
    }

    #[test]
    fn enriched_cases() {
        let base = LiveContext::new("Что такое физика", s(&["Физика — наука о природе", "Слово из греческого «фюзис»"]));
        let update = LiveContext {
            topic: "Тема: Что такое физика?".into(),
            points: s(&["Физика — это наука о природе и её законах", "Аристотель ввёл это слово в науку"]),
            question: Some("кто придумал слово?".into()),
            answer: Some("Аристотель.".into()),
        };
        let m = enriched(&base, &update);
        assert_eq!(m.topic, "Что такое физика");
        assert_eq!(
            m.points,
            s(&["Физика — это наука о природе и её законах", "Слово из греческого «фюзис»", "Аристотель ввёл это слово в науку"])
        );
        assert_eq!(m.question.as_deref(), Some("кто придумал слово?"));
        let many = LiveContext::new("t", (1..=12).map(|i| format!("совершенно разный пункт номер {i} про уникальное")).collect());
        assert_eq!(enriched(&many, &many).points.len(), 12);
    }

    #[test]
    fn parse_strips_labels() {
        let c = parse("Тема: обучение физики\n- Собеседник: мы будем изучать физику от начала до конца\n- Я: да, именно так.").unwrap();
        assert_eq!(c.topic, "обучение физики");
        assert_eq!(c.points[0], "мы будем изучать физику от начала до конца");
        assert_eq!(c.points.last().unwrap(), "да, именно так.");
        assert_eq!(parse("Сроки: перенос релиза").unwrap().topic, "Сроки: перенос релиза");
    }

    #[test]
    fn parse_drops_placeholder_points() {
        assert!(has_placeholder("Учебник Бажинова (сайт: [название])"));
        assert!(!has_placeholder("Задачи номер 1, 3, 4, 5 и 12"));
        let c = parse("Учебники по физике\n- Учебник Бажинова (сайт: [название])\n- Задачник Лукашика, номера 1, 3, 4").unwrap();
        assert_eq!(c.points, s(&["Задачник Лукашика, номера 1, 3, 4"]));
    }

    #[test]
    fn export_text_cases() {
        let items = vec![
            (9.0, LiveContext::new("Шоу на ютубе", s(&["Шоу вытеснили простое общение"]))),
            (
                95.0,
                LiveContext {
                    topic: "Интервью на вписке".into(),
                    points: s(&["Пять миллионов просмотров"]),
                    question: Some("как это возможно при блокировке?".into()),
                    answer: Some("смотрят через VPN.".into()),
                },
            ),
        ];
        assert_eq!(
            export_text(&items, AppLanguage::Ru),
            "[00:09] Шоу на ютубе\n- Шоу вытеснили простое общение\n\n[01:35] Интервью на вписке\n- Пять миллионов просмотров\nВопрос: как это возможно при блокировке?\nОтвет: смотрят через VPN."
        );
        assert!(export_text(&items, AppLanguage::En).contains("Q: как это возможно"));
        assert_eq!(export_text(&[], AppLanguage::Ru), "");
    }
}
