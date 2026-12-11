//! `OnboardingView` (native/Modules/Features/Onboarding/Sources/OnboardingView.swift):
//! language → welcome → summary model → speech model.

use std::rc::Rc;

use ember_core::models::{ModelDownloadState, OnboardingLogic, SummaryCatalog, TranscriptionCatalog};
use ember_core::AppLanguage;
use ember_design::prelude::*;
use ember_ui::prelude::*;

use crate::ui::settings::SettingsDeps;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OnboardingStep {
    Language,
    Welcome,
    Summary,
    Speech,
}

#[derive(Clone)]
struct CardVM {
    id: &'static str,
    name: &'static str,
    desc: String,
    meta: String,
    badge: Option<String>,
    size_mb: i64,
    /// «Apple Silicon only»: dimmed card without an action (TinyASR on Intel Macs).
    unavailable: Option<String>,
}

struct CardGroup {
    title: String,
    cards: Vec<CardVM>,
}

#[derive(Clone)]
struct Cx {
    deps: SettingsDeps,
    step: State<OnboardingStep>,
    /// The step whose page is on screen; trails `step` by one render on a step change.
    displayed: State<OnboardingStep>,
    going_back: State<bool>,
    on_complete: Rc<dyn Fn()>,
}

impl Cx {
    fn t(&self, key: &str) -> String {
        self.deps.locale.with(|l| l.t(key))
    }
    fn lang(&self) -> AppLanguage {
        self.deps.locale.with(|l| l.language)
    }
    fn size_unit(&self) -> &'static str {
        if self.lang() == AppLanguage::Ru {
            "МБ"
        } else {
            "MB"
        }
    }
    fn badge_text(&self, b: Option<ember_core::models::ModelBadge>) -> Option<String> {
        let b = b?;
        Some(self.t(if b == ember_core::models::ModelBadge::Recommended { "model.badge.recommended" } else { "model.badge.balanced" }))
    }
    /// SwiftUI drops the old page instantly and only animates the new one in (measured: the frame
    /// 17 ms after Continue is already empty), so the change is not animated here; [`body`] then
    /// inserts the new page in its own easeInOut(0.32) transaction.
    fn advance(&self, s: OnboardingStep) {
        without_animation(|| {
            self.going_back.set(false);
            self.step.set(s);
        });
    }
    fn go_back(&self, s: OnboardingStep, cancel: impl FnOnce()) {
        cancel();
        without_animation(|| {
            self.going_back.set(true);
            self.step.set(s);
        });
    }
}

/// `OnboardingView(transcription:summary:onComplete:)`.
pub fn onboarding_view(deps: &SettingsDeps, on_complete: Rc<dyn Fn()>) -> View {
    onboarding_view_at(deps, on_complete, OnboardingStep::Language)
}

/// [`onboarding_view`] starting at `initial` (previews / visual diff).
pub fn onboarding_view_at(deps: &SettingsDeps, on_complete: Rc<dyn Fn()>, initial: OnboardingStep) -> View {
    let deps = deps.clone();
    stateful(move |scope| {
        let cx = Cx {
            deps: deps.clone(),
            step: scope.state(|| initial),
            displayed: scope.state(|| initial),
            going_back: scope.state(|| false),
            on_complete: on_complete.clone(),
        };
        body(&cx)
    })
}

fn body(cx: &Cx) -> View {
    let step = cx.step.get();
    let displayed = cx.displayed.get();
    let dx = 30.0;
    let back = cx.going_back.get();
    let transition = Transition::asymmetric(
        Transition::opacity().combined(Transition::offset(if back { -dx } else { dx }, 0.0)),
        Transition::opacity().combined(Transition::offset(if back { dx } else { -dx }, 0.0)),
    );
    let page = if displayed == step {
        let page = match step {
            OnboardingStep::Language => centered(440.0, language_step(cx)),
            OnboardingStep::Welcome => centered(440.0, welcome_step(cx)),
            OnboardingStep::Summary => summary_step(cx),
            OnboardingStep::Speech => speech_step(cx),
        };
        page.id(step).transition(transition)
    } else {
        // The old page is gone (removed without animation); insert the new one with
        // `.animation(.easeInOut(duration: 0.32), value: step)`.
        let shown = cx.displayed.clone();
        Color::CLEAR
            .into_view()
            .frame(FrameSpec::fixed(0.0, 0.0))
            .id(("entering", step))
            .on_appear(move || with_animation(Animation::ease_in_out(0.32), || shown.set(step)))
    };
    let active = match displayed {
        OnboardingStep::Language | OnboardingStep::Welcome => 0,
        OnboardingStep::Summary => 1,
        OnboardingStep::Speech => 2,
    };
    ZStack::new(views![
        EmberColor::BG.into_view().ignores_safe_area(),
        page,
        (displayed != OnboardingStep::Language).then(|| onboarding_dots(active, 3, None)
            .padding_edges(Edges::BOTTOM, 36.0)
            .allows_hit_testing(false)
            .transition(Transition::opacity())),
    ])
    .alignment(Alignment::BOTTOM)
    .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
}

fn centered(max_width: f64, content: View) -> View {
    VStack::new(views![content])
        .frame(FrameSpec::new().max_width(max_width))
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
        .padding_edges(Edges::HORIZONTAL, 60.0)
}

fn icon_box(glyph: Glyph) -> View {
    EmberIcon::with(glyph, 26.0, 1.7, EmberColor::accent_text())
        .into_view()
        .frame(FrameSpec::fixed(54.0, 54.0))
        .background(EmberColor::SURFACE)
        .clip_shape(RoundedRectangle::new(16.0))
        .padding_edges(Edges::BOTTOM, 6.0)
}

fn language_step(cx: &Cx) -> View {
    let cards: Vec<View> = OnboardingLogic::LANG_ORDER.iter().map(|&l| language_card(cx, l)).collect();
    let cont = cx.clone();
    VStack::new(views![
        icon_box(Glyph::Globe),
        Text::new(cx.t("onb.lang.title")).font(EmberType::semibold(30.0)).tracking(-0.75).foreground(EmberColor::TEXT),
        Text::new(cx.t("onb.lang.subtitle"))
            .font(EmberType::regular(15.0))
            .line_spacing(3.0)
            .foreground(EmberColor::TEXT2)
            .multiline_text_alignment(TextAlignment::Center)
            .padding_edges(Edges::BOTTOM, 2.0),
        VStack::new(cards).spacing(10.0).padding_edges(Edges::BOTTOM, 8.0),
        onboarding_cta(&cx.t("common.continue"), move || {
            let lang = cont.lang();
            with_animation(Animation::ease_in_out(0.3), || cont.deps.locale.update(|l| l.set_language(lang)));
            cont.advance(OnboardingStep::Welcome);
        }),
    ])
    .spacing(14.0)
    .into_view()
}

fn language_card(cx: &Cx, lang: AppLanguage) -> View {
    let sel = cx.lang() == lang;
    let locale = cx.deps.locale.clone();
    let mark = if sel {
        Circle::new()
            .fill(EmberColor::accent())
            .frame(FrameSpec::fixed(24.0, 24.0))
            .overlay(EmberIcon::with(Glyph::Check, 13.0, 2.6, Color::WHITE))
    } else {
        Circle::new().stroke_border(EmberColor::BORDER_STRONG, 1.5).frame(FrameSpec::fixed(24.0, 24.0))
    };
    Button::new(
        move || with_animation(Animation::ease_in_out(0.3), || locale.update(|l| l.set_language(lang))),
        HStack::new(views![
            Text::new(OnboardingLogic::flag(lang)).font(Font::system(22.0, FontWeight::Regular)).width(30.0),
            VStack::new(views![
                Text::new(OnboardingLogic::title(lang)).font(EmberType::semibold(15.0)).foreground(EmberColor::TEXT),
                Text::new(OnboardingLogic::subtitle(cx.lang(), lang)).font(EmberType::regular(12.5)).foreground(EmberColor::TEXT2),
            ])
            .alignment(HAlign::Leading)
            .spacing(1.0),
            Spacer::new(),
            mark,
        ])
        .spacing(14.0)
        .padding_edges(Edges::HORIZONTAL, 18.0)
        .padding_edges(Edges::VERTICAL, 15.0)
        .background(if sel { EmberColor::accent_weak() } else { EmberColor::SURFACE2 })
        .overlay(RoundedRectangle::new(14.0).stroke_border(if sel { EmberColor::accent() } else { EmberColor::BORDER }, 1.0))
        .clip_shape(RoundedRectangle::new(14.0)),
    )
    .button_style(ButtonStyle::Plain)
    .ember_hover(14.0, 0.06)
    .animation(Animation::ease_in_out(0.2), sel)
}

fn welcome_step(cx: &Cx) -> View {
    let next = cx.clone();
    VStack::new(views![
        RoundedRectangle::new(18.0)
            .fill(RadialGradient::new(
                Gradient::colors(vec![Color::hex("#FDBA74"), Color::hex("#F97316"), Color::hex("#EA580C")]),
                UnitPoint::new(0.36, 0.30),
                1.0,
                64.0,
            ))
            .frame(FrameSpec::fixed(60.0, 60.0))
            .shadow(EmberColor::accent().opacity(0.4), 18.0, 0.0, 12.0)
            .overlay(EmberIcon::with(Glyph::Mic, 30.0, 2.0, Color::WHITE)),
        Text::new(cx.t("onb.welcome.title")).font(EmberType::semibold(32.0)).tracking(-0.8).foreground(EmberColor::TEXT),
        Text::new(cx.t("onb.welcome.subtitle"))
            .font(EmberType::regular(15.0))
            .line_spacing(3.0)
            .foreground(EmberColor::TEXT2)
            .multiline_text_alignment(TextAlignment::Center),
        VStack::new(views![
            feature_row(Glyph::Lock, &cx.t("onb.welcome.f1"), &cx.t("onb.welcome.f1sub")),
            feature_row(Glyph::Bolt, &cx.t("onb.welcome.f2"), &cx.t("onb.welcome.f2sub")),
            feature_row(Glyph::File, &cx.t("onb.welcome.f3"), &cx.t("onb.welcome.f3sub")),
        ])
        .spacing(14.0)
        .padding_edges(Edges::VERTICAL, 8.0),
        onboarding_cta(&cx.t("onb.welcome.cta"), move || next.advance(OnboardingStep::Summary)),
    ])
    .spacing(16.0)
    .padding_edges(Edges::BOTTOM, 24.0)
}

fn feature_row(glyph: Glyph, title: &str, sub: &str) -> View {
    HStack::new(views![
        EmberIcon::with(glyph, 17.0, 1.8, EmberColor::accent_text())
            .into_view()
            .frame(FrameSpec::fixed(38.0, 38.0))
            .background(EmberColor::SURFACE)
            .clip_shape(RoundedRectangle::new(11.0)),
        VStack::new(views![
            Text::new(title).font(EmberType::medium(14.0)).foreground(EmberColor::TEXT),
            Text::new(sub).font(EmberType::regular(12.5)).foreground(EmberColor::TEXT3),
        ])
        .alignment(HAlign::Leading)
        .spacing(1.0),
        Spacer::new(),
    ])
    .spacing(13.0)
    .into_view()
}

fn step_label(cx: &Cx, n: u32) -> String {
    cx.deps.locale.with(|l| l.t_args("onb.step", &[("n", &n.to_string()), ("t", "3")]))
}

fn failed(s: Option<&ModelDownloadState>) -> Option<String> {
    match s {
        Some(ModelDownloadState::Failed(m)) if !m.is_empty() => Some(m.clone()),
        _ => None,
    }
}

fn summary_step(cx: &Cx) -> View {
    let states = cx.deps.backend.summary_states();
    let selected = cx.deps.settings.with(|s| s.summary_model_id().to_string());
    let groups = crate::ui::settings::summary_groups()
        .into_iter()
        .map(|g| CardGroup {
            title: cx.t(g.title_key),
            cards: g
                .models
                .iter()
                .map(|m| CardVM {
                    id: m.id,
                    name: m.display_name,
                    desc: crate::ui::settings::summary_model_desc(cx.lang(), m),
                    meta: format!("{} {} · {} {}", m.size_mb, cx.size_unit(), m.context_tokens, cx.t("model.tokens")),
                    badge: cx.badge_text(m.badge),
                    size_mb: m.size_mb,
                    unavailable: None,
                })
                .collect(),
        })
        .collect();
    let (b, act, nxt) = (cx.clone(), cx.clone(), cx.clone());
    model_step(
        cx,
        &step_label(cx, 2),
        &cx.t("onb.summary.title"),
        &cx.t("onb.summary.subtitle"),
        groups,
        &|id| ModelCardState::from(states.get(id).unwrap_or(&ModelDownloadState::Absent), id == selected),
        &|id| failed(states.get(id)),
        Rc::new(move |c: &CardVM| summary_action(&act, c.id)),
        Rc::new(move || b.go_back(OnboardingStep::Welcome, || b.deps.backend.cancel_all_summary_downloads())),
        &cx.t("common.next"),
        false,
        states.get(&selected) == Some(&ModelDownloadState::Ready),
        Rc::new(move || nxt.advance(OnboardingStep::Speech)),
    )
}

fn speech_step(cx: &Cx) -> View {
    let states = cx.deps.backend.transcription_states();
    let selected = cx.deps.settings.with(|s| s.whisper_model_id().to_string());
    let groups = TranscriptionCatalog::groups()
        .into_iter()
        .map(|g| CardGroup {
            title: cx.t(crate::ui::settings::speech_group_key(g.title_key)),
            cards: g
                .models
                .iter()
                .map(|m| CardVM {
                    id: m.id,
                    name: m.display_name,
                    desc: crate::ui::settings::speech_model_desc(cx.lang(), m),
                    meta: format!("{} {}", m.size_mb, cx.size_unit()),
                    badge: cx.badge_text(TranscriptionCatalog::badge(m)),
                    size_mb: m.size_mb,
                    unavailable: (!TranscriptionCatalog::is_available(m.id)).then(|| cx.t("speech.appleSiliconOnly")),
                })
                .collect(),
        })
        .collect();
    let (b, act, fin) = (cx.clone(), cx.clone(), cx.clone());
    model_step(
        cx,
        &step_label(cx, 3),
        &cx.t("onb.whisper.title"),
        &cx.t("onb.whisper.subtitle"),
        groups,
        &|id| ModelCardState::from(states.get(id).unwrap_or(&ModelDownloadState::Absent), id == selected),
        &|id| failed(states.get(id)),
        Rc::new(move |c: &CardVM| whisper_action(&act, c.id)),
        Rc::new(move || b.go_back(OnboardingStep::Summary, || b.deps.backend.cancel_all_transcription_downloads())),
        &cx.t("common.done"),
        true,
        states.get(&selected) == Some(&ModelDownloadState::Ready),
        Rc::new(move || finish_onboarding(&fin)),
    )
}

#[allow(clippy::too_many_arguments)]
fn model_step(
    cx: &Cx,
    badge: &str,
    title: &str,
    subtitle: &str,
    groups: Vec<CardGroup>,
    state_for: &dyn Fn(&str) -> ModelCardState,
    error_for: &dyn Fn(&str) -> Option<String>,
    action: Rc<dyn Fn(&CardVM)>,
    back: Rc<dyn Fn()>,
    next_title: &str,
    finish: bool,
    next_enabled: bool,
    next: Rc<dyn Fn()>,
) -> View {
    let lang = cx.lang();
    let mut list: Vec<View> = Vec::new();
    for g in groups {
        list.push(
            Text::new(&g.title)
                .font(EmberType::mono(10.5))
                .tracking(1.2)
                .text_case(Some(TextCase::Uppercase))
                .foreground(EmberColor::TEXT3)
                .padding_edges(Edges::TOP, 4.0),
        );
        for c in g.cards {
            let a = action.clone();
            let vm = c.clone();
            let enabled = c.unavailable.is_none();
            list.push(
                EmberModelCard::new(c.name, &c.desc, &c.meta, state_for(c.id), lang, move || {
                    if enabled {
                        a(&vm)
                    }
                })
                .badge(c.badge.as_deref())
                .total_mb(c.size_mb)
                .error_text(error_for(c.id).as_deref())
                .unavailable(c.unavailable.as_deref())
                .into_view(),
            );
        }
    }
    let mut footer = OnboardingFooter::new(&cx.t("common.back"), move || back(), 0, next_title, move || next());
    footer.next_is_finish = finish;
    footer.next_enabled = next_enabled;
    footer.show_dots = false;
    VStack::new(views![
        VStack::new(views![
            Text::new(badge)
                .font(EmberType::mono(11.0))
                .tracking(1.1)
                .text_case(Some(TextCase::Uppercase))
                .foreground(EmberColor::accent_text()),
            Text::new(title)
                .font(EmberType::semibold(28.0))
                .tracking(-0.56)
                .foreground(EmberColor::TEXT)
                .padding_edges(Edges::TOP, 12.0),
            Text::new(subtitle)
                .font(EmberType::regular(14.5))
                .line_spacing(3.0)
                .foreground(EmberColor::TEXT2)
                .padding_edges(Edges::TOP, 8.0)
                .padding_edges(Edges::BOTTOM, 28.0),
            ScrollView::vertical(VStack::new(list).alignment(HAlign::Leading).spacing(12.0)).shows_indicators(false),
        ])
        .alignment(HAlign::Leading)
        .spacing(0.0)
        .frame(FrameSpec::new().max_width(660.0))
        .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP))
        .padding_edges(Edges::TOP, 54.0)
        .padding_edges(Edges::HORIZONTAL, 80.0),
        footer,
    ])
    .spacing(0.0)
    .into_view()
}

fn summary_action(cx: &Cx, id: &str) {
    let b = &cx.deps.backend;
    let repo = SummaryCatalog::spec(id).map(|s| s.repo_id);
    match b.summary_states().get(id).cloned().unwrap_or(ModelDownloadState::Absent) {
        ModelDownloadState::Ready => cx.deps.settings.update(|s| s.set_summary_model_id(id)),
        ModelDownloadState::Absent | ModelDownloadState::Failed(_) => {
            cx.deps.settings.update(|s| s.set_summary_model_id(id));
            if let Some(repo) = repo {
                b.start_summary_download(id, repo);
            }
        }
        ModelDownloadState::Downloading(_) => {
            if let Some(repo) = repo {
                b.cancel_summary_download(id, repo);
            }
        }
    }
}

fn whisper_action(cx: &Cx, id: &str) {
    let b = &cx.deps.backend;
    match b.transcription_states().get(id).cloned().unwrap_or(ModelDownloadState::Absent) {
        ModelDownloadState::Ready => cx.deps.settings.update(|s| s.set_whisper_model_id(id)),
        ModelDownloadState::Absent | ModelDownloadState::Failed(_) => {
            cx.deps.settings.update(|s| s.set_whisper_model_id(id));
            b.start_transcription_download(id);
        }
        ModelDownloadState::Downloading(_) => b.cancel_transcription_download(id),
    }
}

/// The transcription model is ready (footer gate); the summary model downloads in the background.
/// The (possibly implicit) summary choice is persisted: once `onboarded` is set, an unstored id
/// would resolve to Swift 1.7.1's default instead (`SettingsStore::default_summary_model_id`).
fn finish_onboarding(cx: &Cx) {
    let s = cx.deps.settings.with(|s| s.summary_model_id().to_string());
    cx.deps.settings.update(|st| st.set_summary_model_id(s.as_str()));
    if cx.deps.backend.summary_states().get(&s) != Some(&ModelDownloadState::Ready)
        && let Some(spec) = SummaryCatalog::spec(&s) {
            cx.deps.backend.start_summary_download(&s, spec.repo_id);
        }
    (cx.on_complete)();
}
