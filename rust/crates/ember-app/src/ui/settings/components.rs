//! Shared building blocks of `SettingsView` (card, settingRow, segmented, select fields, …).

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use ember_core::models::{ModelBadge, ModelDownloadState};
use ember_core::AppLanguage;
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::{SettingsDeps, ViewState};

/// Render context of one `SettingsView` body pass.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub deps: SettingsDeps,
    pub vs: ViewState,
}

impl Ctx {
    pub fn t(&self, key: &str) -> String {
        self.deps.locale.with(|l| l.t(key))
    }
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.deps.locale.with(|l| l.t_args(key, args))
    }
    pub fn language(&self) -> AppLanguage {
        self.deps.locale.with(|l| l.language)
    }
    pub fn size_unit(&self) -> &'static str {
        size_unit(self.language())
    }
    pub fn badge_text(&self, b: Option<ModelBadge>) -> Option<String> {
        badge_text(&self.deps, b)
    }
}

pub(crate) fn size_unit(lang: AppLanguage) -> &'static str {
    if lang == AppLanguage::Ru {
        "МБ"
    } else {
        "MB"
    }
}

pub(crate) fn badge_text(deps: &SettingsDeps, b: Option<ModelBadge>) -> Option<String> {
    let b = b?;
    let key = if b == ModelBadge::Recommended { "model.badge.recommended" } else { "model.badge.balanced" };
    Some(deps.locale.with(|l| l.t(key)))
}

/// `failed(m)` → `m` unless empty.
pub(crate) fn failed_text(s: Option<&ModelDownloadState>) -> Option<String> {
    match s {
        Some(ModelDownloadState::Failed(m)) if !m.is_empty() => Some(m.clone()),
        _ => None,
    }
}

/// Field caption (Ember 2.0: plain sentence case, no mono caps). `_tracking` is ignored.
pub(crate) fn caption(title: &str, _tracking: f64) -> View {
    Text::new(title).font(EmberType::medium(12.0)).foreground(EmberColor::TEXT3).into_view()
}

/// Section heading above a group of cards (Ember 2.0: sentence case).
pub(crate) fn section_title(title: &str) -> View {
    Text::new(title).font(EmberType::semibold(13.0)).foreground(EmberColor::TEXT2).padding_edges(Edges::LEADING, 2.0)
}

pub(crate) fn card(children: Vec<View>) -> View {
    VStack::new(children)
        .alignment(HAlign::Leading)
        .spacing(12.0)
        .padding(20.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
        .background(EmberColor::SURFACE2)
        .overlay(RoundedRectangle::new(14.0).stroke_border(EmberColor::BORDER, 1.0))
        .clip_shape(RoundedRectangle::new(14.0))
}

pub(crate) fn note(text: &str) -> View {
    Text::new(text)
        .font(EmberType::regular(12.5))
        .foreground(EmberColor::TEXT2)
        .fixed_size_axes(false, true)
}

/// Ember 2.0 settings row: title (+ optional one-line description) on the left, control on the right.
pub(crate) fn row(title: &str, desc: Option<&str>, trailing: View) -> View {
    HStack::new(views![
        row_text(title, desc),
        Spacer::min_length(16.0),
        trailing,
    ])
    .alignment(VAlign::Center)
    .padding_edges(Edges::VERTICAL, 13.0)
}

/// Ember 2.0 row whose control sits under the text (paths, pickers, wide segmented controls).
pub(crate) fn block_row(title: &str, desc: Option<&str>, content: View) -> View {
    VStack::new(views![row_text(title, desc), content])
        .alignment(HAlign::Leading)
        .spacing(10.0)
        .padding_edges(Edges::VERTICAL, 13.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
}

fn row_text(title: &str, desc: Option<&str>) -> View {
    VStack::new(views![
        Text::new(title).font(EmberType::medium(14.0)).foreground(EmberColor::TEXT),
        desc.map(|d| Text::new(d).font(EmberType::regular(12.5)).foreground(EmberColor::TEXT2).fixed_size_axes(false, true)),
    ])
    .alignment(HAlign::Leading)
    .spacing(3.0)
    .into_view()
}

/// Ember 2.0 grouped card: rows separated by hairlines (one card per section).
pub(crate) fn group(rows: Vec<View>) -> View {
    let mut items = Vec::with_capacity(rows.len() * 2);
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            items.push(Rectangle::new().fill(EmberColor::BORDER).height(1.0));
        }
        items.push(r);
    }
    VStack::new(items)
        .alignment(HAlign::Leading)
        .spacing(0.0)
        .padding_edges(Edges::HORIZONTAL, 18.0)
        .padding_edges(Edges::VERTICAL, 2.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
        .background(EmberColor::SURFACE2)
        .overlay(RoundedRectangle::new(14.0).stroke_border(EmberColor::BORDER, 1.0))
        .clip_shape(RoundedRectangle::new(14.0))
}

/// Ember 2.0 section: heading + one grouped card.
pub(crate) fn section(title: &str, rows: Vec<View>) -> View {
    VStack::new(views![section_title(title), group(rows)])
        .alignment(HAlign::Leading)
        .spacing(8.0)
        .padding_edges(Edges::TOP, 8.0)
        .into_view()
}

/// The Ember 2.0 short text for a 1.7.1 key (`settings2.<key>`), else the 1.7.1 text.
pub(crate) fn short_text(lang: AppLanguage, key: &str) -> String {
    match ember_core::LocalizedStrings::get(lang, &format!("settings2.{key}")) {
        Some(s) => s.to_string(),
        None => ember_core::LocalizedStrings::lookup(lang, key),
    }
}

/// Model card description of a speech model (Settings › Речь and onboarding).
pub(crate) fn speech_model_desc(lang: AppLanguage, m: &ember_core::models::TranscriptionModelSpec) -> String {
    use ember_core::models::TranscriptionEngine;
    match m.engine {
        TranscriptionEngine::TinyASR => short_text(lang, "model.tinyasr.desc"),
        TranscriptionEngine::GigaAM => short_text(lang, "model.gigaam.desc") + " · " + &ram_hint(lang, m.ram_hint_gb),
    }
}

/// Model card description of a local summary model (Settings › Саммари and onboarding): a short
/// note of its own per model (`settings2.summaryModel.<id>`) + the RAM hint.
pub(crate) fn summary_model_desc(lang: AppLanguage, m: &ember_core::models::SummaryModelSpec) -> String {
    let note = ember_core::LocalizedStrings::lookup(lang, &format!("settings2.summaryModel.{}", m.id));
    note + " · " + &ram_hint(lang, m.ram_hint_gb)
}

/// Summary model groups of both pickers (onboarding and Settings › Саммари): the new generation
/// (Qwen3.5, GigaChat) first, then every Qwen3 as the previous generation; each by download size.
pub(crate) fn summary_groups() -> Vec<ember_core::models::CatalogGroup<ember_core::models::SummaryModelSpec>> {
    use ember_core::models::{CatalogGroup, SummaryCatalog};
    let by_size = |legacy: bool| {
        let mut models: Vec<_> = SummaryCatalog::ALL.iter().filter(|m| m.id.starts_with("qwen3:") == legacy).collect();
        models.sort_by_key(|m| m.size_mb);
        models
    };
    vec![
        CatalogGroup { title_key: "settings2.group.newGen", models: by_size(false) },
        CatalogGroup { title_key: "settings2.group.qwen3", models: by_size(true) },
    ]
}

/// Short 2.0 title key of a speech catalog group.
pub(crate) fn speech_group_key(title_key: &str) -> &str {
    match title_key {
        "models.group.compact" => "settings2.group.compact",
        "models.group.russian" => "settings2.group.russian",
        other => other,
    }
}

fn ram_hint(lang: AppLanguage, gb: i64) -> String {
    ember_core::localization::interpolate(ember_core::LocalizedStrings::lookup(lang, "model.ramHint"), &[("g", &gb.to_string())])
}

/// Bool binding onto a [`ember_core::SettingsStore`] property.
pub(crate) fn store_bool(
    cx: &Ctx,
    get: fn(&ember_core::SettingsStore) -> bool,
    set: fn(&mut ember_core::SettingsStore, bool),
) -> Binding<bool> {
    let (g, s) = (cx.deps.settings.clone(), cx.deps.settings.clone());
    Binding::new(move || g.with(get), move |v| s.update(|st| set(st, v)))
}

/// A read-only path (middle-truncated mono) with an action button beside it.
pub(crate) fn path_field(path: &str, action_title: &str, action: impl Fn() + 'static) -> View {
    HStack::new(views![
        Text::new(path)
            .font(EmberType::mono(12.0))
            .foreground(EmberColor::TEXT2)
            .line_limit(Some(1))
            .truncation_mode(TruncationMode::Middle)
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .padding_edges(Edges::HORIZONTAL, 12.0)
            .height(34.0)
            .background(EmberColor::SURFACE)
            .overlay(RoundedRectangle::new(9.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
            .clip_shape(RoundedRectangle::new(9.0)),
        EmberButton::new(action_title, action).kind(EmberButtonKind::Secondary).height(34.0),
    ])
    .spacing(10.0)
    .into_view()
}

/// Small accent/warn link button (`Button(...){ Text }.buttonStyle(.plain).hoverCursor()`).
pub(crate) fn link_button(title: &str, action: impl Fn() + 'static) -> View {
    Button::new(
        action,
        Text::new(title)
            .font(EmberType::medium(12.5))
            .foreground(EmberColor::accent_text())
            .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .hover_cursor()
}

pub(crate) struct SegItem {
    pub label: String,
    pub symbol: Option<&'static str>,
    pub flag: Option<&'static str>,
    pub active: bool,
    pub action: Rc<dyn Fn()>,
}

impl SegItem {
    pub fn new(label: String, active: bool, action: impl Fn() + 'static) -> SegItem {
        SegItem { label, symbol: None, flag: None, active, action: Rc::new(action) }
    }
    pub fn symbol(mut self, s: &'static str) -> SegItem {
        self.symbol = Some(s);
        self
    }
    pub fn flag(mut self, f: &'static str) -> SegItem {
        self.flag = Some(f);
        self
    }
}

thread_local! {
    /// Per segmented group: (hash of the last rendered inputs, identity generation). Stands in for
    /// Swift's `SegItem.id = UUID()`.
    static SEG_GENERATIONS: RefCell<HashMap<&'static str, (u64, u64)>> = RefCell::new(HashMap::new());
}

/// Inset segmented control: dark track, elevated neutral pill for the active item.
///
/// Swift's `SegItem` gets a fresh `UUID()` whenever SettingsView's body is re-evaluated for a
/// change, so under an animation every item is removed + inserted (default `.opacity` transition, a
/// cross-fade) while the matched pill slides. The items here get a new identity generation when the
/// group's inputs (labels, glyphs, active item) change; idle re-renders and resizes keep it, as
/// SwiftUI keeps an unchanged body.
pub(crate) fn segmented(cx: &Ctx, items: Vec<SegItem>, group: &'static str) -> View {
    let inputs = {
        let mut h = DefaultHasher::new();
        for it in &items {
            (&it.label, it.symbol, it.flag, it.active).hash(&mut h);
        }
        h.finish()
    };
    let generation = SEG_GENERATIONS.with(|m| {
        let mut m = m.borrow_mut();
        let entry = m.entry(group).or_insert((inputs, 0));
        if entry.0 != inputs {
            *entry = (inputs, entry.1.wrapping_add(1));
        }
        entry.1
    });
    let views: Vec<View> = items
        .into_iter()
        .enumerate()
        .map(|(index, it)| {
            let action = it.action.clone();
            let indicator = if it.active {
                RoundedRectangle::new(8.0)
                    .fill(EmberColor::SURFACE2)
                    .shadow(Color::BLACK.opacity(0.18), 2.0, 0.0, 1.0)
                    .matched_geometry_effect(group, cx.vs.seg_ns)
            } else {
                EmptyView::new()
            };
            Button::new(
                move || with_animation(Animation::spring(0.35, 0.8), || action()),
                HStack::new(views![
                    it.flag.map(|f| Text::new(f).font(Font::system(14.0, FontWeight::Regular))),
                    it.symbol.map(|s| Image::system(s).font(Font::system(12.5, FontWeight::Medium))),
                    Text::new(&it.label).font(EmberType::medium(13.5)),
                ])
                .spacing(7.0)
                .foreground(if it.active { EmberColor::TEXT } else { EmberColor::TEXT2 })
                .padding_edges(Edges::HORIZONTAL, 14.0)
                .height(34.0)
                .background(indicator)
                .content_shape(Rectangle::new()),
            )
            .button_style(ButtonStyle::Plain)
            .hover_cursor()
            .id((group, generation, index))
            .transition(Transition::opacity())
        })
        .collect();
    HStack::new(views)
        .spacing(3.0)
        .padding(4.0)
        .background(EmberColor::SURFACE)
        .clip_shape(RoundedRectangle::new(11.0))
}

/// The select-field button face shared by DeviceSelectField / LocalModelSelectField /
/// TemplatePickerField.
fn select_face(current: &str) -> View {
    HStack::new(views![
        Text::new(current).font(EmberType::regular(13.5)).foreground(EmberColor::TEXT).line_limit(Some(1)),
        Spacer::min_length(8.0),
        EmberIcon::with(Glyph::ChevronRight, 14.0, 2.0, EmberColor::TEXT3)
            .into_view()
            .rotation_effect(Angle::degrees(90.0)),
    ])
    .spacing(12.0)
    .padding_edges(Edges::HORIZONTAL, 14.0)
    .height(40.0)
    .max_width_infinity()
    .background(EmberColor::SURFACE)
    .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
    .clip_shape(RoundedRectangle::new(11.0))
    .content_shape(Rectangle::new())
}

fn check_mark() -> View {
    EmberIcon::with(Glyph::Check, 13.0, 2.0, EmberColor::accent()).into_view()
}

/// One row of the device / local-model popovers.
fn option_row(name: &str, selected: bool, on_tap: impl Fn() + 'static) -> View {
    Button::new(
        on_tap,
        HStack::new(views![
            Text::new(name).font(EmberType::regular(13.0)).foreground(EmberColor::TEXT).line_limit(Some(1)),
            Spacer::min_length(8.0),
            selected.then(check_mark),
        ])
        .spacing(8.0)
        .padding_edges(Edges::HORIZONTAL, 10.0)
        .height(32.0)
        .max_width_infinity()
        .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .hover_cursor()
}

/// A field whose button opens a popover (`@State open`).
fn select_field(
    caption_text: String,
    current: String,
    popover: impl Fn(State<bool>) -> View + 'static,
) -> View {
    let popover = Rc::new(popover);
    stateful(move |scope| {
        let open = scope.state(|| false);
        let toggle = open.clone();
        let pop_open = open.clone();
        let pop = popover.clone();
        VStack::new(views![
            (!caption_text.is_empty()).then(|| caption(&caption_text, 0.63)),
            Button::new(move || toggle.update(|o| *o = !*o), select_face(&current))
                .button_style(ButtonStyle::Plain)
                .hover_cursor()
                .popover(open.binding(), Edge::Bottom, move || pop(pop_open.clone())),
        ])
        .alignment(HAlign::Leading)
        .spacing(8.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
    })
}

/// `DeviceSelectField`.
pub(crate) fn device_select_field(
    caption_text: String,
    default_label: String,
    devices: Vec<super::DeviceOption>,
    selected_uid: String,
    on_select: impl Fn(String) + 'static,
) -> View {
    let current = devices.iter().find(|d| d.uid == selected_uid).map(|d| d.name.clone()).unwrap_or_else(|| default_label.clone());
    let on_select: Rc<dyn Fn(String)> = Rc::new(on_select);
    select_field(caption_text, current, move |open| {
        let row = |name: &str, uid: &str| {
            let (sel, open, uid_s) = (on_select.clone(), open.clone(), uid.to_string());
            option_row(name, uid == selected_uid, move || {
                sel(uid_s.clone());
                open.set(false);
            })
        };
        let mut rows = vec![row(&default_label, "")];
        if !devices.is_empty() {
            rows.push(Divider::new().overlay(EmberColor::BORDER));
        }
        rows.extend(devices.iter().map(|d| row(&d.name, &d.uid)));
        ScrollView::vertical(VStack::new(rows).alignment(HAlign::Leading).spacing(0.0).padding(6.0))
            .into_view()
            .width(280.0)
            .frame(FrameSpec::new().max_height(320.0))
    })
}

/// `LocalModelSelectField`.
pub(crate) fn local_model_select_field(
    caption_text: String,
    models: Vec<&'static ember_core::models::SummaryModelSpec>,
    selected_id: String,
    on_select: impl Fn(String) + 'static,
) -> View {
    let current = models
        .iter()
        .find(|m| m.id == selected_id)
        .or(models.first())
        .copied()
        .or_else(|| ember_core::models::SummaryCatalog::spec(&selected_id))
        .map(|m| m.display_name.to_string())
        .unwrap_or_else(|| selected_id.clone());
    let on_select: Rc<dyn Fn(String)> = Rc::new(on_select);
    select_field(caption_text, current, move |open| {
        let rows: Vec<View> = models
            .iter()
            .map(|m| {
                let (sel, open, id) = (on_select.clone(), open.clone(), m.id.to_string());
                option_row(m.display_name, m.id == selected_id, move || {
                    sel(id.clone());
                    open.set(false);
                })
            })
            .collect();
        VStack::new(rows).alignment(HAlign::Leading).spacing(0.0).padding(6.0).width(260.0)
    })
}

/// `TemplatePickerField`.
pub(crate) fn template_picker_field(
    caption_text: String,
    templates: Vec<ember_core::summary_templates::SummaryTemplate>,
    selected_id: String,
    on_select: impl Fn(String) + 'static,
) -> View {
    let current = templates
        .iter()
        .find(|t| t.id == selected_id)
        .or(templates.first())
        .map(|t| t.name.clone())
        .unwrap_or_else(|| "Standard".into());
    let on_select: Rc<dyn Fn(String)> = Rc::new(on_select);
    select_field(caption_text, current, move |open| {
        let rows: Vec<View> = templates
            .iter()
            .map(|t| {
                let (sel, open, id) = (on_select.clone(), open.clone(), t.id.clone());
                Button::new(
                    move || {
                        sel(id.clone());
                        open.set(false);
                    },
                    HStack::new(views![
                        VStack::new(views![
                            Text::new(&t.name).font(EmberType::medium(13.0)).foreground(EmberColor::TEXT).line_limit(Some(1)),
                            (!t.description.is_empty()).then(|| Text::new(&t.description)
                                .font(EmberType::regular(11.5))
                                .foreground(EmberColor::TEXT3)
                                .line_limit(Some(2))),
                        ])
                        .alignment(HAlign::Leading)
                        .spacing(2.0),
                        Spacer::min_length(8.0),
                        (t.id == selected_id).then(|| check_mark().padding_edges(Edges::TOP, 2.0)),
                    ])
                    .alignment(VAlign::Top)
                    .spacing(8.0)
                    .padding_edges(Edges::HORIZONTAL, 10.0)
                    .padding_edges(Edges::VERTICAL, 7.0)
                    .max_width_infinity()
                    .content_shape(Rectangle::new()),
                )
                .button_style(ButtonStyle::Plain)
                .hover_cursor()
            })
            .collect();
        ScrollView::vertical(VStack::new(rows).alignment(HAlign::Leading).spacing(0.0).padding(6.0))
            .into_view()
            .width(320.0)
            .frame(FrameSpec::new().max_height(360.0))
    })
}

/// Downloaded (ready or selected) models get a «Удалить с диска» link.
pub(crate) fn is_deletable(s: ModelCardState) -> bool {
    matches!(s, ModelCardState::Ready | ModelCardState::Selected)
}

/// Small trailing "Delete" link under a downloaded model card (opens the confirm dialog).
pub(crate) fn delete_link(cx: &Ctx, pd: super::PendingModelDelete) -> View {
    let pending = cx.vs.pending_delete.clone();
    Button::new(
        move || pending.set(Some(pd.clone())),
        Text::new(cx.t("settings.model.delete"))
            .font(EmberType::regular(12.0))
            .foreground(EmberColor::TEXT3)
            .content_shape(Rectangle::new()),
    )
    .button_style(press_style(None))
    .hover_cursor()
    .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::TRAILING))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_groups_new_generation_first_by_size_with_distinct_notes() {
        let ids: Vec<Vec<&str>> = summary_groups().iter().map(|g| g.models.iter().map(|m| m.id).collect()).collect();
        assert_eq!(ids[0], ["qwen3.5:2b", "qwen3.5:4b", "qwen3.5:9b", "gigachat3.1:10b-a1.8b"]);
        assert_eq!(ids[1], ["qwen3:1.7b-dwq", "qwen3:1.7b", "qwen3:4b-2507", "qwen3:4b", "qwen3:8b-dwq", "qwen3:8b"]);
        assert_eq!(ids.concat().len(), ember_core::models::SummaryCatalog::ALL.len());
        for lang in AppLanguage::ALL_CASES {
            let notes: Vec<String> = ember_core::models::SummaryCatalog::ALL
                .iter()
                .map(|m| {
                    let key = format!("settings2.summaryModel.{}", m.id);
                    ember_core::LocalizedStrings::get(lang, &key).unwrap_or_else(|| panic!("{key} missing")).to_string()
                })
                .collect();
            let unique: std::collections::HashSet<_> = notes.iter().collect();
            assert_eq!(unique.len(), notes.len(), "summary model notes must differ: {notes:?}");
        }
    }
}
