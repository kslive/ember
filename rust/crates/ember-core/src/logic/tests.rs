//! MainFlowTests.swift (core parts), DiarizationLogicTests.swift, SummaryLogicTests.swift
//! (title + sanitize parts) — same cases, same expectations.

use super::*;
use crate::swift_str::localized_case_insensitive_contains;
use crate::test_support::local_date;

fn meeting(title: &str, hour: isize, minute: isize) -> Meeting {
    let mut m = Meeting::new(title);
    m.created_at = local_date(2026, 6, 1, hour, minute);
    m
}

fn seg(text: &str, start: f64, end: f64) -> TranscriptSegment {
    TranscriptSegment::new("m", text, start, end, TranscriptSource::Unknown)
}

fn sseg(text: &str, start: f64, end: f64, source: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment::new("m", text, start, end, source)
}

fn titles(ms: &[Meeting]) -> Vec<&str> {
    ms.iter().map(|m| m.title.as_str()).collect()
}

fn texts(v: &[TranscriptSegment]) -> Vec<&str> {
    v.iter().map(|s| s.text.as_str()).collect()
}

fn set(words: &[&str]) -> HashSet<String> {
    words.iter().map(|s| s.to_string()).collect()
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|s| s.to_string()).collect()
}

// MARK: MainFlowTests

#[test]
fn test_search_empty_returns_all() {
    let ms = [meeting("Планёрка", 10, 0), meeting("Ретро", 11, 0)];
    assert_eq!(MeetingSearch::filter(&ms, "  ", AppLanguage::Ru).len(), 2);
}

#[test]
fn test_search_by_title_case_insensitive() {
    let ms = [meeting("Планёрка по релизу", 10, 0), meeting("Ретро спринта", 11, 0)];
    assert_eq!(titles(&MeetingSearch::filter(&ms, "РЕЛИЗ", AppLanguage::Ru)), vec!["Планёрка по релизу"]);
}

#[test]
fn test_search_by_clock_time() {
    let ms = [meeting("Звонок", 21, 8), meeting("Синк", 9, 30)];
    assert_eq!(titles(&MeetingSearch::filter(&ms, "21:08", AppLanguage::Ru)), vec!["Звонок"]);
}

#[test]
fn test_search_no_match() {
    let ms = [meeting("Планёрка", 10, 0)];
    assert!(MeetingSearch::filter(&ms, "zzz", AppLanguage::Ru).is_empty());
}

#[test]
fn test_nav_empty_list() {
    assert_eq!(Nav::adjacent_index(0, Some(0), 1), None);
}

#[test]
fn test_nav_nil_current_goes_first() {
    assert_eq!(Nav::adjacent_index(5, None, 1), Some(0));
}

#[test]
fn test_nav_down_clamps_at_end() {
    assert_eq!(Nav::adjacent_index(3, Some(2), 1), Some(2));
}

#[test]
fn test_nav_up_clamps_at_start() {
    assert_eq!(Nav::adjacent_index(3, Some(0), -1), Some(0));
}

#[test]
fn test_nav_moves_down() {
    assert_eq!(Nav::adjacent_index(3, Some(0), 1), Some(1));
}

#[test]
fn test_live_merge_empty_fresh_keeps_state() {
    let confirmed = [seg("a", 0.0, 1.0)];
    let r = LiveMerge::apply(&confirmed, &[], 16000, 32000);
    assert_eq!(r.confirmed.len(), 1);
    assert_eq!(r.live.len(), 1);
    assert_eq!(r.confirmed_samples, 16000);
}

#[test]
fn test_live_merge_single_segment_is_hypothesis_only() {
    let r = LiveMerge::apply(&[], &[seg("hi", 0.0, 2.0)], 0, 48000);
    assert!(r.confirmed.is_empty());
    assert_eq!(texts(&r.live), vec!["hi"]);
    assert_eq!(r.confirmed_samples, 0);
}

#[test]
fn test_live_merge_confirms_all_but_last() {
    let fresh = [seg("one", 0.0, 2.0), seg("two", 2.0, 4.0), seg("three", 4.0, 6.0)];
    let r = LiveMerge::apply(&[], &fresh, 0, 1_000_000);
    assert_eq!(texts(&r.confirmed), vec!["one", "two"]);
    assert_eq!(texts(&r.live), vec!["one", "two", "three"]);
    assert_eq!(r.confirmed_samples, (4.0 * 16000.0) as i64);
}

#[test]
fn test_live_merge_confirmed_samples_capped_at_total() {
    let fresh = [seg("one", 0.0, 100.0), seg("two", 100.0, 200.0)];
    let r = LiveMerge::apply(&[], &fresh, 0, 10000);
    assert_eq!(r.confirmed_samples, 10000);
}

#[test]
fn test_extract_title_from_heading() {
    assert_eq!(SummaryMarkdown::extract_title("# Планёрка по релизу\n\ntext").as_deref(), Some("Планёрка по релизу"));
}

#[test]
fn test_extract_title_strips_junk() {
    assert_eq!(SummaryMarkdown::extract_title("#  *\"Тема\"*  \nbody").as_deref(), Some("Тема"));
}

#[test]
fn test_extract_title_no_heading_returns_nil() {
    assert_eq!(SummaryMarkdown::extract_title("no heading here\n## Section"), None);
}

#[test]
fn test_extract_title_truncates_to_80() {
    let long = "a".repeat(200);
    assert_eq!(SummaryMarkdown::extract_title(&format!("# {long}")).map(|t| ss::count(&t)), Some(80));
}

#[test]
fn test_merge_sorts_by_time() {
    let mic = [seg("mic late", 5.0, 6.0)];
    let sys = [seg("sys early", 0.0, 1.0)];
    assert_eq!(texts(&TranscriptMerge::merge(&mic, &sys)), vec!["sys early", "mic late"]);
}

#[test]
fn test_merge_drops_acoustic_bleed_keeping_system() {
    let mic = [sseg("Если взять Ninja Gaiden 4 который вышел в 2025 году", 0.0, 4.0, TranscriptSource::Mic)];
    let sys = [sseg("Если взять Ниндзи Гайден 4 который вышел в 2025 году", 1.0, 5.0, TranscriptSource::System)];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_keeps_distinct_simultaneous_speech() {
    let mic = [seg("я думаю это плохая идея честно говоря", 2.0, 5.0)];
    let sys = [seg("давайте обсудим бюджет на следующий квартал", 2.0, 5.0)];
    assert_eq!(TranscriptMerge::merge(&mic, &sys).len(), 2);
}

#[test]
fn test_merge_keeps_short_repeats() {
    let mic = [seg("раз два", 0.0, 1.0)];
    let sys = [seg("раз два", 0.0, 1.0)];
    assert_eq!(TranscriptMerge::merge(&mic, &sys).len(), 2);
}

#[test]
fn test_merge_keeps_same_phrase_far_apart() {
    let a = [seg("это все равно максимум где-то сорок кадров приходится привыкать", 0.0, 4.0)];
    let b = [seg("это все равно максимум где-то сорок кадров приходится привыкать", 30.0, 34.0)];
    assert_eq!(TranscriptMerge::merge(&a, &b).len(), 2);
}

#[test]
fn test_merge_empty_inputs() {
    assert!(TranscriptMerge::merge(&[], &[]).is_empty());
    assert_eq!(TranscriptMerge::merge(&[seg("only mic here now", 0.0, 2.0)], &[]).len(), 1);
}

#[test]
fn test_merge_preserves_source() {
    let mic = [sseg("my own unique words here", 0.0, 2.0, TranscriptSource::Mic)];
    let sys = [sseg("the other participant speaking", 1.0, 3.0, TranscriptSource::System)];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged.iter().find(|s| s.text.contains("unique")).map(|s| s.source), Some(TranscriptSource::Mic));
    assert_eq!(merged.iter().find(|s| s.text.contains("other")).map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_tokenize() {
    assert_eq!(TranscriptMerge::tokenize("Привет, мир!"), set(&["привет", "мир"]));
    assert_eq!(TranscriptMerge::tokenize("*звук сцены*"), set(&["звук", "сцены"]));
    assert_eq!(TranscriptMerge::tokenize("Hello HELLO"), set(&["hello"]));
    assert!(TranscriptMerge::tokenize("   ...  ").is_empty());
}

#[test]
fn test_jaccard() {
    assert!((TranscriptMerge::jaccard(&set(&["a", "b"]), &set(&["a", "b"])) - 1.0).abs() < 0.0001);
    assert!(TranscriptMerge::jaccard(&set(&["a"]), &set(&["b"])).abs() < 0.0001);
    assert!(TranscriptMerge::jaccard(&set(&[]), &set(&["a"])).abs() < 0.0001);
    assert!((TranscriptMerge::jaccard(&set(&["a", "b"]), &set(&["a"])) - 0.5).abs() < 0.0001);
}

#[test]
fn test_merge_partial_bleed_fragment_dropped() {
    let sys = [sseg("это мой бренд вижн во всех вещах есть замшевая встав", 32.0, 36.0, TranscriptSource::System)];
    let mic = [sseg("это мой бренд вижн", 32.0, 34.0, TranscriptSource::Mic)];
    let out = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(out.len(), 1);
    assert_eq!(out.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_bleed_inside_long_utterance_dropped() {
    let sys = [sseg(
        "вот эта штука и как будто бы это консоль от мира пк гейминга это же счастье \
но к сожалению кризис памяти много проблем и то что должно было стоить \
семьсот пятьдесят баксов сейчас стоит тысячу плюс на версию пятьсот двенадцать гигабайт",
        34.0,
        58.0,
        TranscriptSource::System,
    )];
    let mic = [sseg(
        "но к сожалению кризис памяти много проблем и то что должно было стоить \
семьсот пятьдесят баксов сейчас стоит тысячу плюс на версию пятьсот двенадцать гигабайт",
        42.0,
        56.0,
        TranscriptSource::Mic,
    )];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_bleed_asr_variant_inside_utterance_dropped() {
    let sys = [sseg(
        "кто угодно мог вложиться в создание продукта или устройства и лучшие идеи \
собирали на кикстартере миллионы долларов однако после пары лет очень \
амбициозных проектов все как то заглохло безусловно кикстартер работает по \
сей день но таких масштабных стартапов как раньше там уже нет сегодня \
вспомним три пожалуй главных проекта кикстартер и их амбициозных авторов \
пал мира лаке подарившего нам околоса фактически всю современную виар индустрию",
        4.0,
        28.0,
        TranscriptSource::System,
    )];
    let mic = [sseg(
        "пал мира лаке подарившего нам окулус и фактически всю современную верность",
        24.0,
        28.0,
        TranscriptSource::Mic,
    )];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_keeps_user_comment_with_same_topic_words() {
    let sys = [sseg(
        "кто угодно мог вложиться в создание продукта однако после пары лет очень \
амбициозных проектов все как то заглохло безусловно кикстартер работает по \
сей день но таких масштабных стартапов как раньше там уже нет",
        4.0,
        28.0,
        TranscriptSource::System,
    )];
    let mic = [sseg("ну кикстартер конечно уже не тот как раньше был", 10.0, 14.0, TranscriptSource::Mic)];
    assert_eq!(TranscriptMerge::merge(&mic, &sys).len(), 2);
}

#[test]
fn test_merge_divergent_bleed_dropped() {
    let sys = [sseg(
        "коллеги смотрите на графики продаж это было понятно что рынок уже прогрет \
и вот инвесторы стали уходить оттуда быстрее чем ожидалось при этом наши \
партнеры сохраняли позиции до конца квартала",
        30.0,
        50.0,
        TranscriptSource::System,
    )];
    let mic = [sseg(
        "это было понятно что рынок уже перегрет и вот инвесторы стали уходить оттуда быстро господа",
        40.0,
        46.0,
        TranscriptSource::Mic,
    )];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_same_source_repeats_survive() {
    let phrase = "давайте перенесем релиз на пятнадцатое октября";
    let sys = [seg(phrase, 10.0, 13.0), seg(phrase, 14.0, 17.0)];
    assert_eq!(TranscriptMerge::merge(&[], &sys).len(), 2);
    let mic = [sseg(phrase, 10.0, 13.0, TranscriptSource::Mic), sseg(phrase, 14.0, 17.0, TranscriptSource::Mic)];
    assert_eq!(TranscriptMerge::merge(&mic, &[]).len(), 2);
}

#[test]
fn test_merge_chinese_bleed_dropped() {
    let sys = [sseg(
        "微软今天发布了全新的人工智能产品这是一个重要的里程碑对整个行业影响深远未来还会有更多创新",
        4.0,
        28.0,
        TranscriptSource::System,
    )];
    let exact = [sseg("这是一个重要的里程碑对整个行业影响深远", 20.0, 26.0, TranscriptSource::Mic)];
    assert_eq!(TranscriptMerge::merge(&exact, &sys).len(), 1);
    let variant = [sseg("这是一个重要的里程碑对整个行业影响生远", 20.0, 26.0, TranscriptSource::Mic)];
    assert_eq!(TranscriptMerge::merge(&variant, &sys).len(), 1);
}

#[test]
fn test_merge_chinese_distinct_speech_kept() {
    let sys = [sseg("微软今天发布了全新的人工智能产品这是一个重要的里程碑", 4.0, 28.0, TranscriptSource::System)];
    let mic = [sseg("我觉得我们应该先讨论预算问题", 20.0, 26.0, TranscriptSource::Mic)];
    assert_eq!(TranscriptMerge::merge(&mic, &sys).len(), 2);
}

#[test]
fn test_tokenize_ordered_cjk_bigrams() {
    assert_eq!(TranscriptMerge::tokenize_ordered("微软发布"), strings(&["微软", "软发", "发布"]));
    assert_eq!(TranscriptMerge::tokenize_ordered("好"), strings(&["好"]));
    assert_eq!(TranscriptMerge::tokenize_ordered("买了iPhone很开心"), strings(&["买了", "iphone", "很开", "开心"]));
    assert_eq!(TranscriptMerge::tokenize_ordered("привет mir"), strings(&["привет", "mir"]));
}

#[test]
fn test_lcs_length() {
    assert_eq!(TranscriptMerge::lcs_length(&strings(&["a", "b", "c"]), &strings(&["a", "x", "b", "c"])), 3);
    assert_eq!(TranscriptMerge::lcs_length(&strings(&["a", "b"]), &strings(&["b", "a"])), 1);
    assert_eq!(TranscriptMerge::lcs_length(&strings(&["a", "a"]), &strings(&["a", "a", "a"])), 2);
    assert_eq!(TranscriptMerge::lcs_length(&[], &strings(&["a"])), 0);
}

#[test]
fn test_merge_bleed_same_timestamp_keeps_system() {
    let mic = [sseg("с нефтебазой выезжает бензовоз и привозит топливо", 10.0, 14.0, TranscriptSource::Mic)];
    let sys = [sseg("с нефтебазой выезжает бензовоз и привозит топливо", 10.0, 14.0, TranscriptSource::System)];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged.first().map(|s| s.source), Some(TranscriptSource::System));
}

#[test]
fn test_merge_mic_only_speech_survives_loud_system() {
    let mic = [sseg("так проверка микрофона говорю я в тишине", 2.0, 6.0, TranscriptSource::Mic)];
    let sys = [
        sseg("вот тогда бы мы почувствовали магию габена", 3.0, 7.0, TranscriptSource::System),
        sseg("ведеокарту амд обсуждаем сегодня подробно", 8.0, 11.0, TranscriptSource::System),
    ];
    let merged = TranscriptMerge::merge(&mic, &sys);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged.iter().filter(|s| s.source == TranscriptSource::Mic).count(), 1);
}

#[test]
fn test_nav_large_delta_clamps() {
    assert_eq!(Nav::adjacent_index(3, Some(0), 99), Some(2));
    assert_eq!(Nav::adjacent_index(3, Some(2), -99), Some(0));
}

// MARK: DiarizationLogicTests

#[test]
fn test_speaker_label_text() {
    assert_eq!(SpeakerLabel::text(TranscriptSource::Mic, "Я", "Собеседник").as_deref(), Some("Я"));
    assert_eq!(SpeakerLabel::text(TranscriptSource::System, "Я", "Собеседник").as_deref(), Some("Собеседник"));
    assert_eq!(SpeakerLabel::text(TranscriptSource::Unknown, "Я", "Собеседник"), None);
}

#[test]
fn test_speaker_tag() {
    assert_eq!(SpeakerLabel::tag(TranscriptSource::Mic, "Я", "С").as_deref(), Some("[Я]"));
    assert_eq!(SpeakerLabel::tag(TranscriptSource::System, "Я", "С").as_deref(), Some("[С]"));
    assert_eq!(SpeakerLabel::tag(TranscriptSource::Unknown, "Я", "С"), None);
}

// MARK: SummaryLogicTests (SummaryMarkdown / SummarySanitize)

#[test]
fn test_title_uses_specific_h1() {
    let md = "# Релиз 1.3: перенос на 15 октября\n\n> [!tip] Обсудили сроки.\n";
    assert_eq!(SummaryMarkdown::title(md).as_deref(), Some("Релиз 1.3: перенос на 15 октября"));
}

#[test]
fn test_generic_h1_falls_back_to_tldr() {
    let md = "# Анализ встречи\n\n> [!tip] Договорились перенести релиз на октябрь.\n";
    let t = SummaryMarkdown::title(md);
    assert!(t.is_some());
    assert_ne!(t.as_deref(), Some("Анализ встречи"));
    assert!(localized_case_insensitive_contains(&t.unwrap(), "релиз"));
}

#[test]
fn test_missing_h1_uses_tldr() {
    let md = "> [!tip] Запустили новый сайт и обсудили метрики.\n## Решения\n- x\n";
    assert_eq!(SummaryMarkdown::title(md).as_deref(), Some("Запустили новый сайт и обсудили метрики"));
}

#[test]
fn test_empty_markdown_no_title() {
    assert_eq!(SummaryMarkdown::title("\n\n## Решения\n- x\n"), None);
}

#[test]
fn test_filler_h1_falls_back_to_tldr() {
    let md = "# Встреча прошла успешно\n\n> [!tip] Договорились перенести релиз на октябрь.\n";
    let t = SummaryMarkdown::title(md);
    assert_ne!(t.as_deref(), Some("Встреча прошла успешно"));
    assert!(localized_case_insensitive_contains(&t.unwrap(), "релиз"));
}

#[test]
fn test_sanitize_drops_duplicate_bullets_across_sections() {
    let md = "# Тема\n## Решения\n- Проверить связь и работу устройств.\n## Задачи\n- Проверить связь и работу устройств.\n- Реальная отдельная задача.";
    let out = SummarySanitize::dedupe_sections(md);
    assert_eq!(out.split("Проверить связь и работу устройств").count() - 1, 1);
    assert!(out.contains("Реальная отдельная задача"));
}

#[test]
fn test_clean_drops_transcript_echo_bullets() {
    let transcript = "Я: раз два три четыре пять шесть\nСобеседник: добро пожаловать на наше шоу сегодня";
    let md = "# Тема\n## Главное\n- Раз два три четыре пять шесть.\n- Участники обсудили формат будущих выпусков канала.";
    let out = SummarySanitize::clean(md, transcript);
    assert!(!out.contains("Раз два три четыре пять шесть"));
    assert!(out.contains("формат будущих выпусков"));
}

#[test]
fn test_clean_removes_section_emptied_by_echoes() {
    let transcript = "Я: проверка связи раз два три\nСобеседник: меня хорошо слышно отлично";
    let md = "# Тема\n## Главное\n- Проверка связи раз два три.\n- Меня хорошо слышно отлично.";
    let out = SummarySanitize::clean(md, transcript);
    assert!(!out.contains("## Главное"));
}

#[test]
fn test_sanitize_removes_emptied_section_heading() {
    let md = "# Тема\n## Решения\n- Одно решение.\n## Задачи\n- Одно решение.";
    let out = SummarySanitize::dedupe_sections(md);
    assert!(!out.contains("## Задачи"));
    assert!(out.contains("## Решения"));
}

#[test]
fn test_tldr_title_first_sentence_only() {
    let md = "# X\n\n> [!tip] Договорились перенести релиз на октябрь. Второе предложение тут.\n";
    let title = SummaryMarkdown::tldr_title(md);
    assert!(title.is_some());
    let title = title.unwrap();
    assert!(localized_case_insensitive_contains(&title, "договорились"));
    assert!(!title.contains("Второе"));
}

#[test]
fn test_tldr_title_nil_without_tip() {
    assert_eq!(SummaryMarkdown::tldr_title("# X\n## Решения\n- a\n"), None);
}

#[test]
fn test_generic_h1_falls_back_to_tldr_ru_en() {
    let md = "# Совещание\n\n> [!tip] Запустили оплату по подписке.\n";
    assert_ne!(SummaryMarkdown::title(md).as_deref(), Some("Совещание"));
    let md2 = "# Meeting\n\n> [!tip] Shipped the new billing flow.\n";
    assert_ne!(SummaryMarkdown::title(md2).as_deref(), Some("Meeting"));
}
