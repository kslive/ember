//! «Что нового в 2.0»: the Ember 2.0 showcase. Full window over the app, shown once to users
//! updating from 1.x (`ember_updater::UpdateLogic::whats_new_plan`), re-opened from Settings ›
//! Updates (`UpdaterModel::show_whats_new`). Patch releases keep the 1.7.1 release-notes card
//! (`whats_new.rs`).
//!
//! Entrance: staggered springs (mark → «2.0» → copy → numbers → tiles → button); the numbers' accent
//! bars shrink from the 1.7.1 value to the 2.0 one. `motion == false` (Reduce Motion) renders
//! the final state at once, without the mark's ripples.

use std::rc::Rc;

use ember_core::models::SummaryCatalog;
use ember_core::{AppLanguage, LocalizedStrings};
use ember_design::prelude::*;
use ember_ui::prelude::*;

/// The showcase: a hero column (mark, «2.0», what changed, 1.7.1 → 2.0 numbers, CTA) beside a
/// 2×3 feature grid. `motion`: animate the entrance (`false` under Reduce Motion).
pub fn whats_new_showcase(lang: AppLanguage, motion: bool, on_close: impl Fn() + 'static) -> View {
    let on_close: Rc<dyn Fn()> = Rc::new(on_close);
    stateful(move |scope| {
        let shown = scope.state(|| !motion);
        let s = shown.clone();
        let cx = Cx { lang, motion, shown: shown.get(), on_close: on_close.clone() };
        GeometryReader::new(move |geo: &GeometryProxy| layout(&cx, &Metrics::for_size(geo.size())))
            .background(EmberColor::BG)
            .ignores_safe_area()
            .on_appear(move || s.set(true))
    })
}

#[derive(Clone)]
struct Cx {
    lang: AppLanguage,
    motion: bool,
    shown: bool,
    on_close: Rc<dyn Fn()>,
}

impl Cx {
    fn t(&self, key: &str) -> String {
        LocalizedStrings::lookup(self.lang, key)
    }

    /// Entrance of one element: fade + rise on a spring, `delay` after the showcase appears.
    fn enter(&self, v: impl IntoView, delay: f64, rise: f64) -> View {
        let v = v.into_view();
        if !self.motion {
            return v;
        }
        v.opacity(if self.shown { 1.0 } else { 0.0 })
            .offset(0.0, if self.shown { 0.0 } else { rise })
            .animation(Animation::spring(0.6, 0.8).delay(delay), self.shown)
    }
}

/// Scale of every size: 1 at the minimum window (920×600), up to 1.5 on large windows, so a big
/// window shows the same composition, larger.
struct Metrics {
    k: f64,
    size: Size,
}

impl Metrics {
    fn for_size(size: Size) -> Metrics {
        let k = (size.width / 920.0).min(size.height / 600.0).clamp(1.0, 1.5);
        Metrics { k, size }
    }
    fn s(&self, v: f64) -> f64 {
        (v * self.k).round()
    }
}

// MARK: - Content

struct Tile {
    symbol: &'static str,
    title: String,
    desc: String,
}

fn tiles(cx: &Cx) -> Vec<Tile> {
    let tile = |symbol, key: &str, desc: String| Tile { symbol, title: cx.t(&format!("whatsnew2.t.{key}.title")), desc };
    let d = |key: &str| cx.t(&format!("whatsnew2.t.{key}.desc"));
    vec![
        tile("sparkles", "models", cx.t("whatsnew2.t.models.desc").replace("{models}", &join_list(cx.lang, &new_model_families()))),
        tile("cloud", "cloud", d("cloud")),
        tile("point.3.connected.trianglepath.dotted", "mcp", d("mcp")),
        tile("person.2.wave.2", "speakers", d("speakers")),
        tile("waveform", "speech", d("speech")),
        tile("bolt", "native", d("native")),
    ]
}

/// Families of the summary models new in 2.0 (the catalog's "next generation" group), in catalog
/// order: "Qwen3.5 2B" + "Qwen3.5 4B" → "Qwen3.5".
pub fn new_model_families() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let group = SummaryCatalog::groups().into_iter().find(|g| g.title_key == "models.group.next");
    for m in group.map(|g| g.models).unwrap_or_default() {
        let name = m.display_name;
        let family = match name.rsplit_once(' ') {
            Some((head, size)) if is_param_count(size) => head,
            _ => name,
        };
        if !out.iter().any(|f| f == family) {
            out.push(family.to_string());
        }
    }
    out
}

/// "2B", "1.7B", "10B".
fn is_param_count(s: &str) -> bool {
    s.strip_suffix('B').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// "A, B and C" in the UI language.
fn join_list(lang: AppLanguage, items: &[String]) -> String {
    let last = if lang == AppLanguage::Ru { " и " } else { " and " };
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., tail] => format!("{}{last}{tail}", init.join(", ")),
    }
}

struct Stat {
    value: String,
    unit_key: &'static str,
    label_key: &'static str,
    /// The 1.7.1 value and 2.0 / 1.7.1 ratio; `None` when 1.7.1 has no measured counterpart.
    was: Option<(String, f64)>,
}

/// Only claims that are true: the speech model is a catalog fact (1.7.1 recommended Whisper Large
/// V3 Turbo at 1600 MB, 2.0 recommends TinyASR at 37 MB); the meeting switch was measured on 2.0
/// (`meeting_open_bench`), 1.7.1 never was — so it has no comparison bar.
fn stats(cx: &Cx) -> Vec<Stat> {
    let dec = |s: &str| if cx.lang == AppLanguage::Ru { s.replace('.', ",") } else { s.to_string() };
    vec![
        Stat { value: "37".into(), unit_key: "whatsnew2.unit.mb", label_key: "whatsnew2.stat.speech", was: Some(("1600".into(), 37.0 / 1600.0)) },
        Stat { value: dec("≤12.5"), unit_key: "whatsnew2.unit.ms", label_key: "whatsnew2.stat.switch", was: None },
    ]
}

// MARK: - Pieces

/// The ember mark: an accent orb with a highlight, a slowly turning glow ring and two ripples.
fn mark(cx: &Cx, d: f64) -> View {
    let accent = EmberColor::accent();
    let orb = Circle::new()
        .fill(accent)
        .overlay(Circle::new().fill(RadialGradient::new(
            Gradient::colors(vec![Color::WHITE.opacity(0.65), Color::WHITE.opacity(0.0)]),
            UnitPoint::new(0.32, 0.26),
            0.0,
            d * 0.62,
        )))
        .frame(FrameSpec::fixed(d, d))
        .shadow(accent.opacity(0.6), d * 0.4, 0.0, d * 0.1);
    let ring = Circle::new()
        .stroke(
            AngularGradient::new(
                Gradient::colors(vec![accent.opacity(0.0), accent.opacity(0.9), accent.opacity(0.0)]),
                UnitPoint::CENTER,
                Angle::degrees(0.0),
            ),
            StrokeStyle::width(d * 0.045),
        )
        .frame(FrameSpec::fixed(d * 1.42, d * 1.42));
    let ring = if cx.motion { spin(ring, 7.0) } else { ring };
    let ripples: Vec<View> = if cx.motion { vec![ripple(accent, d, 0.0), ripple(accent, d, 1.3)] } else { vec![] };
    let mut layers = ripples;
    layers.push(ring);
    layers.push(orb);
    let v = ZStack::new(layers).frame(FrameSpec::fixed(d * 1.6, d * 1.6));
    if !cx.motion {
        return v.into_view();
    }
    v.scale_effect(if cx.shown { 1.0 } else { 0.4 })
        .opacity(if cx.shown { 1.0 } else { 0.0 })
        .animation(Animation::spring(0.7, 0.58), cx.shown)
}

/// Endless rotation (linear, `period` seconds per turn).
fn spin(v: View, period: f64) -> View {
    stateful(move |scope| {
        let on = scope.state(|| false);
        let o = on.clone();
        v.clone()
            .rotation_effect(Angle::degrees(if on.get() { 360.0 } else { 0.0 }))
            .animation(Animation::linear(period).repeat_forever(false), on.get())
            .on_appear(move || o.set(true))
    })
}

/// A ring that grows from the orb and fades (2.6 s, endless).
fn ripple(color: Color, d: f64, delay: f64) -> View {
    stateful(move |scope| {
        let on = scope.state(|| false);
        let o = on.clone();
        let v = on.get();
        Circle::new()
            .stroke_border(color, 1.5)
            .frame(FrameSpec::fixed(d, d))
            .scale_effect(if v { 1.6 } else { 1.0 })
            .opacity(if v { 0.0 } else { 0.55 })
            .animation(Animation::ease_out(2.6).repeat_forever(false).delay(delay), v)
            .on_appear(move || o.set(true))
    })
}

fn wordmark(m: &Metrics) -> View {
    Text::new("ember").font(EmberType::medium(m.s(19.0))).tracking(-0.2).foreground(EmberColor::TEXT).into_view()
}

/// «2.0» in an accent gradient.
fn version_text(size: f64) -> View {
    Text::new("2.0").font(EmberType::display(size)).tracking(-size * 0.04).into_view().foreground(LinearGradient::new(
        Gradient::stops(vec![(EmberColor::TEXT, 0.35), (EmberColor::accent_text(), 1.0)]),
        UnitPoint::TOP_LEADING,
        UnitPoint::BOTTOM_TRAILING,
    ))
}

fn close_button(cx: &Cx, m: &Metrics) -> View {
    let close = cx.on_close.clone();
    let d = m.s(30.0);
    Button::new(
        move || close(),
        EmberIcon::with(Glyph::Close, m.s(12.0), 2.0, EmberColor::TEXT2)
            .into_view()
            .frame(FrameSpec::fixed(d, d))
            .background(Circle::new().fill(EmberColor::SURFACE2))
            .overlay(Circle::new().stroke_border(EmberColor::BORDER, 1.0)),
    )
    .button_style(press_style(None))
    .keyboard_shortcut_cancel()
    .hover_cursor()
    .help(&cx.t("whatsnew2.close"))
    .accessibility_label(&cx.t("whatsnew2.close"))
}

fn cta(cx: &Cx, m: &Metrics) -> View {
    let close = cx.on_close.clone();
    let label = HStack::new(views![
        Text::new(cx.t("whatsnew2.cta")).font(EmberType::medium(m.s(15.0))),
        EmberIcon::with(Glyph::ArrowRight, m.s(16.0), 2.0, Color::WHITE),
    ])
    .spacing(9.0)
    .foreground(Color::WHITE)
    .max_width_infinity()
    .height(m.s(46.0))
    .background(EmberColor::accent())
    .clip_shape(RoundedRectangle::new(EmberRadius::MD))
    .ember_accent_glow(0.35, 24.0, 8.0);
    Button::new(move || close(), label).button_style(press_style(None)).keyboard_shortcut_default().hover_cursor()
}

/// Feature tile: icon + title on one line, description below.
fn tile_view(t: &Tile, m: &Metrics) -> View {
    let icon = Image::system(t.symbol)
        .font(Font::system(m.s(13.0), FontWeight::Medium))
        .foreground(EmberColor::accent_text())
        .frame(FrameSpec::fixed(m.s(28.0), m.s(28.0)))
        .background(EmberColor::accent_weak())
        .clip_shape(RoundedRectangle::new(m.s(8.0)));
    VStack::new(views![
        HStack::new(views![
            icon,
            Text::new(&t.title).font(EmberType::semibold(m.s(14.5))).tracking(-0.15).foreground(EmberColor::TEXT).line_limit(Some(2)),
        ])
        .spacing(m.s(10.0)),
        Text::new(&t.desc).font(EmberType::regular(m.s(12.5))).line_spacing(2.0).foreground(EmberColor::TEXT2).line_limit(Some(5)),
    ])
    .alignment(HAlign::Leading)
    .spacing(m.s(10.0))
    .padding(m.s(16.0))
    .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    .background(RoundedRectangle::new(m.s(14.0)).fill(EmberColor::SURFACE2))
    .overlay(RoundedRectangle::new(m.s(14.0)).stroke_border(EmberColor::BORDER, 1.0))
}

/// Value + unit, label, and — when 1.7.1 has a counterpart — a bar: track = 1.7.1, accent = 2.0
/// (shrinks into place).
fn stat_view(cx: &Cx, s: &Stat, m: &Metrics, delay: f64) -> View {
    let unit = cx.t(s.unit_key);
    let head = HStack::new(views![
        Text::new(&s.value).font(EmberType::semibold(m.s(22.0))).tracking(-0.5).foreground(EmberColor::TEXT),
        Text::new(&unit).font(EmberType::medium(m.s(13.0))).foreground(EmberColor::TEXT2),
        Spacer::min_length(m.s(8.0)),
        Text::new(cx.t(s.label_key)).font(EmberType::regular(m.s(12.5))).foreground(EmberColor::TEXT2).line_limit(Some(1)),
    ])
    .alignment(VAlign::FirstTextBaseline)
    .spacing(m.s(4.0));
    let Some((was, ratio)) = s.was.clone() else {
        return VStack::new(views![head]).alignment(HAlign::Leading).spacing(m.s(5.0)).into_view();
    };
    let bar = GeometryReader::new({
        let (shown, motion) = (cx.shown, cx.motion);
        move |geo: &GeometryProxy| {
            let w = geo.size().width;
            let fill = (w * ratio).max(4.0);
            let scale = if motion && !shown { w / fill } else { 1.0 };
            ZStack::new(views![
                Capsule::new().fill(EmberColor::BORDER_STRONG),
                Capsule::new()
                    .fill(EmberColor::accent())
                    .frame(FrameSpec::fixed(fill, geo.size().height))
                    .scale_effect_anchor(scale, 1.0, UnitPoint::LEADING)
                    // A timing curve, not a spring: the 2.0 bar shrinks up to ~40× and a spring
                    // of that amplitude would keep settling for seconds.
                    .animation(Animation::ease_in_out(0.8).delay(delay + 0.25), shown),
            ])
            .alignment(Alignment::LEADING)
            .into_view()
        }
    })
    .height(m.s(5.0));
    VStack::new(views![
        head,
        bar,
        Text::new(format!("1.7.1 · {was} {unit}")).font(EmberType::mono(m.s(10.5))).foreground(EmberColor::TEXT3),
    ])
    .alignment(HAlign::Leading)
    .spacing(m.s(5.0))
    .into_view()
}

/// Soft accent light from the top-left of the hero column.
fn glow(m: &Metrics) -> View {
    Rectangle::new()
        .fill(RadialGradient::new(
            Gradient::colors(vec![EmberColor::accent().opacity(0.20), EmberColor::accent().opacity(0.0)]),
            UnitPoint::new(0.15, 0.1),
            0.0,
            m.s(360.0),
        ))
        .allows_hit_testing(false)
}

// MARK: - Layout

fn layout(cx: &Cx, m: &Metrics) -> View {
    let left_w = (m.size.width * 0.39).max(m.s(360.0));
    let pad = m.s(36.0);
    let stats: Vec<View> =
        stats(cx).iter().enumerate().map(|(i, s)| cx.enter(stat_view(cx, s, m, 0.32 + 0.07 * i as f64), 0.32 + 0.07 * i as f64, 12.0)).collect();
    let left = VStack::new(views![
        cx.enter(
            HStack::new(views![mark(cx, m.s(26.0)), wordmark(m)]).spacing(m.s(4.0)),
            0.0,
            0.0
        ),
        cx.enter(version_text(m.s(84.0)), 0.1, 18.0),
        cx.enter(
            VStack::new(views![
                Text::new(cx.t("whatsnew2.title")).font(EmberType::semibold(m.s(21.0))).tracking(-0.5).foreground(EmberColor::TEXT),
                Text::new(cx.t("whatsnew2.subtitle")).font(EmberType::regular(m.s(13.5))).line_spacing(2.0).foreground(EmberColor::TEXT2),
            ])
            .alignment(HAlign::Leading)
            .spacing(m.s(6.0)),
            0.18,
            14.0
        ),
        Spacer::min_length(m.s(14.0)),
        VStack::new(stats).spacing(m.s(12.0)),
        Spacer::min_length(m.s(14.0)),
        cx.enter(cta(cx, m), 0.75, 10.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(m.s(6.0))
    .padding_edges(Edges::HORIZONTAL, pad)
    .padding_edges(Edges::TOP, m.s(34.0))
    .padding_edges(Edges::BOTTOM, m.s(30.0))
    .frame(FrameSpec::new().width(left_w).max_height(f64::INFINITY).alignment(Alignment::TOP_LEADING))
    .background(ZStack::new(views![EmberColor::SURFACE, glow(m)]))
    .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).width(1.0), Alignment::TRAILING);

    let items = tiles(cx);
    let rows: Vec<View> = items
        .chunks(2)
        .enumerate()
        .map(|(r, pair)| {
            let cells: Vec<View> = pair
                .iter()
                .enumerate()
                .map(|(c, t)| cx.enter(tile_view(t, m), 0.42 + 0.06 * (r * 2 + c) as f64, 16.0))
                .collect();
            HStack::new(cells).spacing(m.s(12.0)).into_view()
        })
        .collect();
    let right = VStack::new(views![
        HStack::new(views![
            Text::new(LocalizedStrings::lookup(cx.lang, "whatsnew.title").replace("{v}", "2.0"))
                .font(EmberType::medium(m.s(13.0)))
                .foreground(EmberColor::TEXT3),
            Spacer::new(),
            close_button(cx, m),
        ])
        .height(m.s(30.0)),
        VStack::new(rows).spacing(m.s(12.0)).frame(FrameSpec::new().max_height(f64::INFINITY)),
    ])
    .spacing(m.s(14.0))
    .padding_edges(Edges::HORIZONTAL, m.s(28.0))
    .padding_edges(Edges::TOP, m.s(18.0))
    .padding_edges(Edges::BOTTOM, m.s(28.0))
    .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY));

    HStack::new(views![left, right]).spacing(0.0).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_model_families_come_from_the_catalog() {
        let f = new_model_families();
        assert!(f.iter().any(|x| x == "Qwen3.5"), "{f:?}");
        assert!(f.iter().any(|x| x.starts_with("GigaChat")), "{f:?}");
        assert!(f.iter().all(|x| !x.starts_with("Qwen3 ")), "1.7.1 models are not new: {f:?}");
    }

    #[test]
    fn lists_join_per_language() {
        let l = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        assert_eq!(join_list(AppLanguage::Ru, &l), "A, B и C");
        assert_eq!(join_list(AppLanguage::En, &l[..2]), "A and B");
        assert_eq!(join_list(AppLanguage::Ru, &l[..1]), "A");
        assert!(is_param_count("2B") && is_param_count("1.7B") && !is_param_count("Lightning") && !is_param_count("B"));
    }
}
