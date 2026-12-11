//! `Components/EmberDialog.swift` — `EmberDialog` (3 tones) and `RenameDialog`.

use std::rc::Rc;

use ember_ui::prelude::*;

use crate::effects::{DesignExt, press_style};
use crate::icon::{EmberIcon, Glyph};
use crate::tokens::{EmberColor, EmberType};

/// Host appear/disappear animation for dialogs (AppShell: `easeInOut(0.18)`).
pub const DIALOG_ANIMATION_DURATION: f64 = 0.18;

/// `DialogTone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DialogTone {
    Danger,
    Warning,
    Info,
}

impl DialogTone {
    fn icon(self) -> Glyph {
        match self {
            DialogTone::Danger => Glyph::Trash,
            DialogTone::Warning | DialogTone::Info => Glyph::Sparkle,
        }
    }
    fn color(self) -> Color {
        match self {
            DialogTone::Danger => EmberColor::REC,
            DialogTone::Warning => EmberColor::WARN,
            DialogTone::Info => EmberColor::accent(),
        }
    }
    fn bg(self) -> Color {
        match self {
            DialogTone::Danger => Color::hex("EF4444").opacity(0.13),
            DialogTone::Warning => Color::hex("F59E0B").opacity(0.14),
            DialogTone::Info => EmberColor::accent_weak(),
        }
    }
}

fn backdrop(on_cancel: Rc<dyn Fn()>) -> View {
    Color::BLACK.opacity(0.5).ignores_safe_area().on_tap(move || on_cancel())
}

fn footer(cancel_label: &str, confirm_label: &str, confirm_bg: Color, on_cancel: Rc<dyn Fn()>, on_confirm: Rc<dyn Fn()>) -> View {
    let cancel = Button::new(
        move || on_cancel(),
        Text::new(cancel_label)
            .font(EmberType::medium(13.5))
            .foreground(EmberColor::TEXT)
            .padding_edges(Edges::HORIZONTAL, 16.0)
            .height(38.0)
            .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::BORDER_STRONG, 1.0)),
    )
    .button_style(press_style(None))
    .keyboard_shortcut_cancel()
    .hover_cursor();
    let confirm = Button::new(
        move || on_confirm(),
        Text::new(confirm_label)
            .font(EmberType::semibold(13.5))
            .foreground(Color::WHITE)
            .padding_edges(Edges::HORIZONTAL, 18.0)
            .height(38.0)
            .background(confirm_bg)
            .clip_shape(RoundedRectangle::new(11.0)),
    )
    .button_style(press_style(None))
    .keyboard_shortcut_default()
    .hover_cursor();
    HStack::new(views![Spacer::new(), cancel, confirm])
        .spacing(9.0)
        .padding_edges(Edges::HORIZONTAL, 24.0)
        .padding_edges(Edges::VERTICAL, 14.0)
        .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).height(1.0), Alignment::TOP)
}

fn card_shell(content: View) -> View {
    content
        .width(420.0)
        .background(EmberColor::SURFACE2)
        .overlay(RoundedRectangle::new(14.0).stroke_border(EmberColor::BORDER, 1.0))
        .clip_shape(RoundedRectangle::new(14.0))
        .shadow(Color::BLACK.opacity(0.5), 35.0, 0.0, 24.0)
}

/// `EmberDialog(tone:title:message:confirmLabel:cancelLabel:onConfirm:onCancel:)` — full-window
/// backdrop + centered 420 pt card.
pub fn ember_dialog(
    tone: DialogTone,
    title: &str,
    message: &str,
    confirm_label: &str,
    cancel_label: &str,
    on_confirm: impl Fn() + 'static,
    on_cancel: impl Fn() + 'static,
) -> View {
    let on_cancel: Rc<dyn Fn()> = Rc::new(on_cancel);
    let card = ember_dialog_card(tone, title, message, confirm_label, cancel_label, Rc::new(on_confirm), on_cancel.clone());
    ZStack::new(views![backdrop(on_cancel), card]).into_view()
}

/// The dialog card alone (no backdrop) — used by [`ember_dialog`] and the visual-diff catalog.
pub fn ember_dialog_card(
    tone: DialogTone,
    title: &str,
    message: &str,
    confirm_label: &str,
    cancel_label: &str,
    on_confirm: Rc<dyn Fn()>,
    on_cancel: Rc<dyn Fn()>,
) -> View {
    let close_cancel = on_cancel.clone();
    let header = HStack::new(views![
        EmberIcon::with(tone.icon(), 19.0, 1.8, tone.color())
            .into_view()
            .frame(FrameSpec::fixed(40.0, 40.0))
            .background(tone.bg())
            .clip_shape(RoundedRectangle::new(11.0)),
        VStack::new(views![
            Text::new(title).font(EmberType::semibold(16.5)).tracking(-0.16).foreground(EmberColor::TEXT),
            Text::new(message).font(EmberType::regular(13.5)).line_spacing(2.0).foreground(EmberColor::TEXT2),
        ])
        .alignment(HAlign::Leading)
        .spacing(6.0),
        Spacer::min_length(0.0),
        Button::new(move || close_cancel(), EmberIcon::with(Glyph::Close, 16.0, 2.0, EmberColor::TEXT3))
            .button_style(press_style(None))
            .hover_cursor(),
    ])
    .alignment(VAlign::Top)
    .spacing(14.0)
    .padding_edges(Edges::HORIZONTAL, 24.0)
    .padding_edges(Edges::TOP, 24.0)
    .padding_edges(Edges::BOTTOM, 20.0);
    card_shell(
        VStack::new(views![header, footer(cancel_label, confirm_label, tone.color(), on_cancel, on_confirm)])
            .spacing(0.0)
            .into_view(),
    )
}

/// `RenameDialog(initial:title:confirmLabel:cancelLabel:onConfirm:onCancel:)`; confirm passes the
/// text trimmed of spaces/tabs (`.whitespaces`, not newlines).
pub fn rename_dialog(
    initial: &str,
    title: &str,
    confirm_label: &str,
    cancel_label: &str,
    on_confirm: impl Fn(String) + 'static,
    on_cancel: impl Fn() + 'static,
) -> View {
    let initial = initial.to_string();
    let title = title.to_string();
    let confirm_label = confirm_label.to_string();
    let cancel_label = cancel_label.to_string();
    let on_confirm = Rc::new(on_confirm);
    let on_cancel: Rc<dyn Fn()> = Rc::new(on_cancel);
    stateful(move |scope| {
        let init = initial.clone();
        let text = scope.state(move || init);
        let t = text.clone();
        let oc = on_confirm.clone();
        let confirm: Rc<dyn Fn()> = Rc::new(move || oc(trim_whitespaces(&t.get())));
        ZStack::new(views![backdrop(on_cancel.clone()), rename_card(&title, text.binding(), &confirm_label, &cancel_label, confirm, on_cancel.clone())])
    })
}

/// The rename card alone (no backdrop).
pub fn rename_card(
    title: &str,
    text: Binding<String>,
    confirm_label: &str,
    cancel_label: &str,
    on_confirm: Rc<dyn Fn()>,
    on_cancel: Rc<dyn Fn()>,
) -> View {
    let body = VStack::new(views![
        Text::new(title).font(EmberType::semibold(16.5)).foreground(EmberColor::TEXT),
        TextField::new("", text)
            .font(EmberType::regular(14.0))
            .foreground(EmberColor::TEXT)
            .padding_edges(Edges::HORIZONTAL, 14.0)
            .height(42.0)
            .background(EmberColor::SURFACE)
            .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::accent(), 1.5))
            .clip_shape(RoundedRectangle::new(11.0)),
    ])
    .alignment(HAlign::Leading)
    .spacing(14.0)
    .padding_edges(Edges::HORIZONTAL, 24.0)
    .padding_edges(Edges::TOP, 24.0)
    .padding_edges(Edges::BOTTOM, 20.0);
    card_shell(
        VStack::new(views![body, footer(cancel_label, confirm_label, EmberColor::accent(), on_cancel, on_confirm)])
            .alignment(HAlign::Leading)
            .spacing(0.0)
            .into_view(),
    )
}

/// `trimmingCharacters(in: .whitespaces)` — Unicode horizontal whitespace (Zs + tab), not newlines.
pub fn trim_whitespaces(s: &str) -> String {
    let ws = |c: char| c == '\t' || (c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'));
    s.trim_matches(ws).to_string()
}

#[cfg(test)]
mod tests {
    use super::trim_whitespaces;

    #[test]
    fn trims_spaces_not_newlines() {
        assert_eq!(trim_whitespaces("  Sprint\t "), "Sprint");
        assert_eq!(trim_whitespaces("\nA\n"), "\nA\n");
    }
}
