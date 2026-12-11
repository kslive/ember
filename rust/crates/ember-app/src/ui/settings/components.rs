//! Shared building blocks of `SettingsView` (card, settingRow, segmented, select fields, …).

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

/// Mono 10.5 uppercase caption (`sectionTitle`, field captions).
pub(crate) fn caption(title: &str, tracking: f64) -> View {
    Text::new(title)
        .font(EmberType::mono(10.5))
        .tracking(tracking)
        .text_case(Some(TextCase::Uppercase))
        .foreground(EmberColor::TEXT3)
}

pub(crate) fn section_title(title: &str) -> View {
    caption(title, 0.63)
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

pub(crate) fn title_text(s: &str) -> View {
    Text::new(s).font(EmberType::semibold(15.0)).foreground(EmberColor::TEXT).into_view()
}

pub(crate) fn desc_text(s: &str) -> View {
    Text::new(s).font(EmberType::regular(13.0)).foreground(EmberColor::TEXT2).into_view()
}

pub(crate) fn note(text: &str) -> View {
    Text::new(text)
        .font(EmberType::regular(12.5))
        .foreground(EmberColor::TEXT2)
        .fixed_size_axes(false, true)
}

/// `settingRow(_:_:glyph:trailing:)` (glyph is never passed in 1.7.1).
pub(crate) fn setting_row(title: &str, desc: Option<&str>, trailing: View) -> View {
    card(views![HStack::new(views![
        VStack::new(views![title_text(title), desc.map(desc_text)]).alignment(HAlign::Leading).spacing(4.0),
        Spacer::min_length(12.0),
        trailing,
    ])
    .alignment(VAlign::Center)
    .spacing(16.0)])
}

/// `segmentCard(_:_:control:)`.
pub(crate) fn segment_card(title: &str, desc: &str, control: View) -> View {
    card(views![VStack::new(views![
        title_text(title),
        desc_text(desc).padding_edges(Edges::TOP, 4.0).padding_edges(Edges::BOTTOM, 16.0),
        control,
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)])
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

/// Inset segmented control: dark track, elevated neutral pill for the active item.
pub(crate) fn segmented(cx: &Ctx, items: Vec<SegItem>, group: &'static str) -> View {
    let views: Vec<View> = items
        .into_iter()
        .map(|it| {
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
            caption(&caption_text, 0.63),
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
