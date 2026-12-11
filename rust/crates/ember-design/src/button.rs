//! `Components/EmberButton.swift`.

use std::rc::Rc;

use ember_ui::prelude::*;

use crate::effects::{DesignExt, HOVER_DURATION, Interaction, press_style};
use crate::tokens::{EmberColor, EmberRadius, EmberType};

/// `EmberButtonStyleKind`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmberButtonKind {
    #[default]
    Primary,
    Secondary,
    Ghost,
}

/// `EmberButton(title, kind:, fullWidth:, height:, action:)`. Disabled state comes from the
/// environment (`.disabled(true)` on it or an ancestor), like `@Environment(\.isEnabled)`.
#[derive(Clone)]
pub struct EmberButton {
    title: String,
    kind: EmberButtonKind,
    full_width: bool,
    height: f64,
    action: Rc<dyn Fn()>,
    interaction: Interaction,
}

impl EmberButton {
    pub fn new(title: impl Into<String>, action: impl Fn() + 'static) -> EmberButton {
        EmberButton {
            title: title.into(),
            kind: EmberButtonKind::Primary,
            full_width: false,
            height: 44.0,
            action: Rc::new(action),
            interaction: Interaction::LIVE,
        }
    }
    pub fn kind(mut self, kind: EmberButtonKind) -> Self {
        self.kind = kind;
        self
    }
    pub fn full_width(mut self, full: bool) -> Self {
        self.full_width = full;
        self
    }
    pub fn height(mut self, h: f64) -> Self {
        self.height = h;
        self
    }
    /// Pins hover/press (previews, visual diff).
    pub fn interaction(mut self, i: Interaction) -> Self {
        self.interaction = i;
        self
    }
}

impl IntoView for EmberButton {
    fn into_view(self) -> View {
        let b = Rc::new(self);
        env_reader(move |env: &Env| {
            let b = b.clone();
            let enabled = env.is_enabled();
            stateful(move |scope| {
                let hovering_state = scope.state(|| false);
                let hovering = b.interaction.hover.unwrap_or_else(|| hovering_state.get());
                let kind = b.kind;
                let hover_overlay = if hovering && enabled {
                    if kind == EmberButtonKind::Primary { 0.10 } else { 0.05 }
                } else {
                    0.0
                };
                let foreground = if !enabled {
                    EmberColor::TEXT3
                } else if kind == EmberButtonKind::Primary {
                    Color::WHITE
                } else {
                    EmberColor::TEXT2
                };
                let background = if !enabled {
                    EmberColor::SURFACE
                } else {
                    match kind {
                        EmberButtonKind::Primary => EmberColor::accent(),
                        EmberButtonKind::Secondary => EmberColor::SURFACE2,
                        EmberButtonKind::Ghost => Color::CLEAR,
                    }
                };
                let border = match kind {
                    EmberButtonKind::Primary => Color::CLEAR,
                    _ if enabled => EmberColor::BORDER,
                    _ => Color::CLEAR,
                };
                let mut label: View =
                    Text::new(b.title.as_str()).font(EmberType::medium(14.0)).foreground(foreground).into_view();
                if b.full_width {
                    label = label.max_width_infinity();
                }
                let label = label
                    .height(b.height)
                    .padding_edges(Edges::HORIZONTAL, if b.full_width { 0.0 } else { 18.0 })
                    .background(background)
                    .overlay(Color::WHITE.opacity(hover_overlay))
                    .overlay(RoundedRectangle::new(EmberRadius::MD).stroke_border(border, 1.0))
                    .clip_shape(RoundedRectangle::new(EmberRadius::MD));
                let action = b.action.clone();
                let hs = hovering_state.clone();
                let v = Button::new(move || action(), label)
                    .button_style(press_style(b.interaction.pressed))
                    .on_hover(move |h| hs.set(h))
                    .hover_cursor()
                    .animation(Animation::ease_out(HOVER_DURATION), hovering);
                if kind == EmberButtonKind::Primary && enabled { v.ember_accent_glow_default() } else { v }
            })
        })
    }
}
