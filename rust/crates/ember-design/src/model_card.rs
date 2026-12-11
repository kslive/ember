//! `Components/EmberModelCard.swift`.

use std::rc::Rc;

use ember_core::{AppLanguage, LocalizedStrings, ModelDownloadState};
use ember_ui::prelude::*;

use crate::effects::{DesignExt, press_style};
use crate::icon::{EmberIcon, Glyph};
use crate::tokens::{EmberColor, EmberType};

/// `ModelCardState`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModelCardState {
    Download,
    Downloading(f64),
    Ready,
    Selected,
    Failed,
}

impl ModelCardState {
    /// `ModelCardState.from(_:selected:)`.
    pub fn from(state: &ModelDownloadState, selected: bool) -> ModelCardState {
        match state {
            ModelDownloadState::Downloading(p) => ModelCardState::Downloading(*p),
            ModelDownloadState::Ready if selected => ModelCardState::Selected,
            ModelDownloadState::Ready => ModelCardState::Ready,
            ModelDownloadState::Failed(_) => ModelCardState::Failed,
            ModelDownloadState::Absent => ModelCardState::Download,
        }
    }

    /// Hash key for `.animation(value:)` (Equatable in Swift).
    fn key(self) -> (u8, u64) {
        match self {
            ModelCardState::Download => (0, 0),
            ModelCardState::Downloading(p) => (1, p.to_bits()),
            ModelCardState::Ready => (2, 0),
            ModelCardState::Selected => (3, 0),
            ModelCardState::Failed => (4, 0),
        }
    }
}

/// `EmberModelCard(name:desc:meta:badge:state:totalMB:errorText:onAction:)`.
#[derive(Clone)]
pub struct EmberModelCard {
    pub name: String,
    pub desc: String,
    pub meta: String,
    pub badge: Option<String>,
    pub state: ModelCardState,
    pub total_mb: i64,
    pub error_text: Option<String>,
    pub language: AppLanguage,
    pub on_action: Rc<dyn Fn()>,
    /// Pins the right-control hover (previews / visual diff); `None` = live.
    pub hover: Option<bool>,
    /// The model cannot run on this Mac: the card is dimmed, shows this note instead of its
    /// control and has no action (Ember 2.0: TinyASR on Intel Macs).
    pub unavailable: Option<String>,
}

impl EmberModelCard {
    pub fn new(
        name: &str,
        desc: &str,
        meta: &str,
        state: ModelCardState,
        language: AppLanguage,
        on_action: impl Fn() + 'static,
    ) -> EmberModelCard {
        EmberModelCard {
            name: name.into(),
            desc: desc.into(),
            meta: meta.into(),
            badge: None,
            state,
            total_mb: 0,
            error_text: None,
            language,
            on_action: Rc::new(on_action),
            hover: None,
            unavailable: None,
        }
    }
    pub fn badge(mut self, b: Option<&str>) -> Self {
        self.badge = b.map(Into::into);
        self
    }
    pub fn total_mb(mut self, mb: i64) -> Self {
        self.total_mb = mb;
        self
    }
    pub fn error_text(mut self, e: Option<&str>) -> Self {
        self.error_text = e.map(Into::into);
        self
    }
    pub fn hover(mut self, h: Option<bool>) -> Self {
        self.hover = h;
        self
    }
    pub fn unavailable(mut self, note: Option<&str>) -> Self {
        self.unavailable = note.map(Into::into);
        self
    }

    fn t(&self, key: &str) -> String {
        LocalizedStrings::lookup(self.language, key)
    }

    /// `downloadingText(_:)`: `"{done} / {total} MB · {pct}%"` (МБ in Russian) or `model.downloading`.
    pub fn downloading_text(&self, p: f64) -> String {
        let pct = (p * 100.0) as i64;
        if self.total_mb > 0 {
            let done = (p * self.total_mb as f64).round() as i64;
            let unit = if self.language == AppLanguage::Ru { "МБ" } else { "MB" };
            return format!("{done} / {} {unit} · {pct}%", self.total_mb);
        }
        ember_core::localization::interpolate(self.t("model.downloading"), &[("p", &format!("{pct}%"))])
    }

    fn status_label(&self) -> Option<View> {
        let (color, key) = match self.state {
            ModelCardState::Ready => (EmberColor::GOOD, "model.ready"),
            ModelCardState::Selected => (EmberColor::GOOD, "model.selected"),
            ModelCardState::Failed => (EmberColor::REC, "model.failed"),
            _ => return None,
        };
        Some(
            HStack::new(views![
                Circle::new().fill(color).frame(FrameSpec::fixed(6.0, 6.0)),
                Text::new(self.t(key)).font(EmberType::regular(11.0)).foreground(color),
            ])
            .spacing(5.0)
            .into_view(),
        )
    }

    /// `switch state` (EmberModelCard.swift:112-190): each case is its own branch identity, so a
    /// state change swaps the control (with its `.transition`) instead of morphing it.
    fn right_control(&self) -> View {
        if let Some(note) = &self.unavailable {
            return Text::new(note.as_str())
                .font(EmberType::medium(12.0))
                .foreground(EmberColor::TEXT3)
                .padding_edges(Edges::TOP, 8.0)
                .branch(u8::MAX);
        }
        let branch = self.state.key().0;
        self.right_control_case().branch(branch)
    }

    fn right_control_case(&self) -> View {
        let action = self.on_action.clone();
        let act = move || action();
        match self.state {
            ModelCardState::Download => Button::new(
                act,
                HStack::new(views![
                    EmberIcon::with(Glyph::Download, 14.0, 1.8, EmberColor::TEXT),
                    Text::new(self.t("model.download")).font(EmberType::medium(13.0)).foreground(EmberColor::TEXT),
                ])
                .spacing(7.0)
                .padding_edges(Edges::HORIZONTAL, 14.0)
                .height(34.0)
                .background(EmberColor::SURFACE)
                .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::BORDER, 1.0))
                .clip_shape(RoundedRectangle::new(11.0)),
            )
            .button_style(press_style(None))
            .ember_hover_forced(11.0, 0.06, self.hover),
            ModelCardState::Downloading(p) => VStack::new(views![
                Text::new(self.downloading_text(p)).font(EmberType::mono(12.0)).foreground(EmberColor::accent_text()),
                ZStack::new(views![
                    Capsule::new().fill(EmberColor::SURFACE).height(5.0),
                    Capsule::new().fill(EmberColor::accent()).frame(FrameSpec::fixed((128.0 * p).max(4.0), 5.0)),
                ])
                .alignment(Alignment::LEADING)
                .width(128.0),
            ])
            .alignment(HAlign::Trailing)
            .spacing(7.0)
            .into_view(),
            ModelCardState::Failed => Button::new(
                act,
                HStack::new(views![
                    Image::system("arrow.clockwise")
                        .font(Font::system(12.0, FontWeight::Semibold))
                        .foreground(EmberColor::REC),
                    Text::new(self.t("model.retry")).font(EmberType::medium(13.0)).foreground(EmberColor::REC),
                ])
                .spacing(7.0)
                .padding_edges(Edges::HORIZONTAL, 14.0)
                .height(34.0)
                .background(EmberColor::REC.opacity(0.10))
                .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::REC.opacity(0.45), 1.0))
                .clip_shape(RoundedRectangle::new(11.0)),
            )
            .button_style(press_style(None))
            .ember_hover_forced(11.0, 0.06, self.hover)
            .transition(Transition::opacity().combined(Transition::scale(0.94))),
            ModelCardState::Ready => Button::new(
                act,
                Text::new(self.t("model.select"))
                    .font(EmberType::medium(13.0))
                    .foreground(EmberColor::TEXT)
                    .padding_edges(Edges::HORIZONTAL, 16.0)
                    .height(34.0)
                    .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::BORDER_STRONG, 1.0)),
            )
            .button_style(press_style(None))
            .ember_hover_forced(11.0, 0.06, self.hover),
            ModelCardState::Selected => Circle::new()
                .fill(EmberColor::accent())
                .frame(FrameSpec::fixed(26.0, 26.0))
                .overlay(EmberIcon::with(Glyph::Check, 14.0, 2.6, Color::WHITE)),
        }
    }
}

impl IntoView for EmberModelCard {
    fn into_view(self) -> View {
        let unavailable = self.unavailable.is_some();
        let selected = self.state == ModelCardState::Selected && !unavailable;
        let failed = self.state == ModelCardState::Failed && !unavailable;
        let mut title_row: Vec<View> =
            vec![Text::new(self.name.as_str()).font(EmberType::semibold(15.0)).tracking(-0.15).foreground(EmberColor::TEXT).into_view()];
        if let Some(badge) = &self.badge {
            title_row.push(
                // Ember 2.0: sentence case like the rest of the 2.0 copy (1.7.1: mono 9.5 caps).
                Text::new(badge.as_str())
                    .font(EmberType::medium(11.0))
                    .foreground(EmberColor::accent_text())
                    .padding_edges(Edges::HORIZONTAL, 8.0)
                    .padding_edges(Edges::VERTICAL, 3.0)
                    .background(EmberColor::accent_weak())
                    .clip_shape(RoundedRectangle::new(6.0)),
            );
        }
        title_row.push(if unavailable { EmptyView::new().into_view() } else { self.status_label().into_view() });
        title_row.push(Spacer::min_length(0.0));
        let body_text = match (&self.error_text, failed) {
            (Some(e), true) if !e.is_empty() => Text::new(e.as_str())
                .font(EmberType::regular(12.5))
                .line_spacing(2.0)
                .foreground(EmberColor::REC)
                .line_limit(Some(2))
                .fixed_size_axes(false, true),
            _ => Text::new(self.desc.as_str())
                .font(EmberType::regular(13.0))
                .line_spacing(2.0)
                .foreground(EmberColor::TEXT2)
                .fixed_size_axes(false, true),
        };
        let left = VStack::new(views![
            HStack::new(title_row).spacing(9.0),
            body_text,
            Text::new(self.meta.as_str()).font(EmberType::mono(11.5)).foreground(EmberColor::TEXT3).padding_edges(Edges::TOP, 2.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(7.0);
        let left = if unavailable { left.opacity(0.5).into_view() } else { left.into_view() };
        let border = if failed {
            EmberColor::REC.opacity(0.4)
        } else if selected {
            EmberColor::accent()
        } else {
            EmberColor::BORDER
        };
        HStack::new(views![left, self.right_control()])
            .alignment(VAlign::Top)
            .spacing(18.0)
            .padding_edges(Edges::HORIZONTAL, 20.0)
            .padding_edges(Edges::VERTICAL, 18.0)
            .background(if selected { EmberColor::accent_weak() } else { EmberColor::SURFACE2 })
            .overlay(RoundedRectangle::new(14.0).stroke_border(border, 1.0))
            .clip_shape(RoundedRectangle::new(14.0))
            .animation(Animation::ease_in_out(0.28), self.state.key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_mapping() {
        assert_eq!(ModelCardState::from(&ModelDownloadState::Ready, true), ModelCardState::Selected);
        assert_eq!(ModelCardState::from(&ModelDownloadState::Ready, false), ModelCardState::Ready);
        assert_eq!(ModelCardState::from(&ModelDownloadState::Absent, true), ModelCardState::Download);
        assert_eq!(ModelCardState::from(&ModelDownloadState::Failed(String::new()), false), ModelCardState::Failed);
        assert_eq!(ModelCardState::from(&ModelDownloadState::Downloading(0.5), false), ModelCardState::Downloading(0.5));
    }

    #[test]
    fn downloading_text() {
        let card = |lang| EmberModelCard::new("n", "d", "m", ModelCardState::Downloading(0.416), lang, || {}).total_mb(1500);
        assert_eq!(card(AppLanguage::En).downloading_text(0.416), "624 / 1500 MB · 41%");
        assert_eq!(card(AppLanguage::Ru).downloading_text(0.416), "624 / 1500 МБ · 41%");
    }
}
