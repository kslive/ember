//! T11 design-system cases (owner: DesignSystem). GENERATED from the same table as
//! `rust/tools/swiftui-ref/Sources/CasesDesign.swift` — names, sizes and schemes match 1:1.
//! Each `build` sets the accent preset (in-memory prefs) before building, like the Swift `init()`.

use std::sync::Arc;

use ember_core::{AccentPreset, AppLanguage, MemoryPrefs, ThemeManager, ToastInfo, ToastTone};
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::Case;

fn noop() {}

fn accent(id: &str) {
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset(id));
}

/// 14 EmberColor tokens as 40x40 swatches (row 1 bg..accent, row 2 accentText..warn)
fn ds_tokens() -> View {
    accent("ember");
        VStack::new(views![
            HStack::new(views![
                Rectangle::new().fill(EmberColor::BG).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::SURFACE).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::SURFACE2).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::TEXT).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::TEXT2).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::TEXT3).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(40.0, 40.0)),
            ]).spacing(8.0),
            HStack::new(views![
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::BORDER).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::BORDER_STRONG).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::REC).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::GOOD).frame(FrameSpec::fixed(40.0, 40.0)),
                Rectangle::new().fill(EmberColor::WARN).frame(FrameSpec::fixed(40.0, 40.0)),
            ]).spacing(8.0),
        ])
        .spacing(8.0)
        .padding(12.0)
    .into_view()
}

/// EmberType faces at fractional sizes, default line height
fn ds_type() -> View {
    accent("ember");
        VStack::new(views![
            Text::new("Ember").font(EmberType::display_default()).foreground(EmberColor::TEXT),
            Text::new("Regular 14 · Встреча").font(EmberType::regular(14.0)).foreground(EmberColor::TEXT),
            Text::new("Medium 13.5 · Sprint review").font(EmberType::medium(13.5)).foreground(EmberColor::TEXT),
            Text::new("SemiBold 16.5").font(EmberType::semibold(16.5)).foreground(EmberColor::TEXT),
            Text::new("Bold 15 · 简体中文").font(EmberType::bold(15.0)).foreground(EmberColor::TEXT),
            Text::new("MONO 11.5 · 12:34 · 1.2 GB").font(EmberType::mono(11.5)).foreground(EmberColor::TEXT),
            Text::new("MONO MEDIUM 12 · 00:42").font(EmberType::mono_weight(12.0, MonoWeight::Medium)).foreground(EmberColor::TEXT),
        ])
        .alignment(HAlign::Leading)
        .spacing(6.0)
        .padding(16.0)
    .into_view()
}

/// All 20 EmberIcon glyphs at 14/16/19 (lw 1.8) and 24 (lw 2.6), color text
fn ds_icons() -> View {
    accent("ember");
        VStack::new(views![
            HStack::new(Glyph::ALL.iter().map(|g| EmberIcon::new(*g).size(14.0).line_width(1.8).into_view()).collect()).spacing(8.0),
            HStack::new(Glyph::ALL.iter().map(|g| EmberIcon::new(*g).size(16.0).line_width(1.8).into_view()).collect()).spacing(8.0),
            HStack::new(Glyph::ALL.iter().map(|g| EmberIcon::new(*g).size(19.0).line_width(1.8).into_view()).collect()).spacing(8.0),
            HStack::new(Glyph::ALL.iter().map(|g| EmberIcon::new(*g).size(24.0).line_width(2.6).into_view()).collect()).spacing(8.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(10.0)
        .padding(16.0)
    .into_view()
}

/// EmberButton primary/secondary/ghost x normal/hover/pressed/disabled, fullWidth, height 38 (hover/pressed = forced-state replica)
fn ds_button() -> View {
    accent("ember");
        VStack::new(views![
            HStack::new(views![
                EmberButton::new("Normal", noop).kind(EmberButtonKind::Primary),
                EmberButton::new("Hover", noop).kind(EmberButtonKind::Primary).interaction(Interaction::HOVER),
                EmberButton::new("Pressed", noop).kind(EmberButtonKind::Primary).interaction(Interaction::PRESSED),
                EmberButton::new("Disabled", noop).kind(EmberButtonKind::Primary).into_view().disabled(true),
            ])
            .spacing(18.0),
            HStack::new(views![
                EmberButton::new("Normal", noop).kind(EmberButtonKind::Secondary),
                EmberButton::new("Hover", noop).kind(EmberButtonKind::Secondary).interaction(Interaction::HOVER),
                EmberButton::new("Pressed", noop).kind(EmberButtonKind::Secondary).interaction(Interaction::PRESSED),
                EmberButton::new("Disabled", noop).kind(EmberButtonKind::Secondary).into_view().disabled(true),
            ])
            .spacing(18.0),
            HStack::new(views![
                EmberButton::new("Normal", noop).kind(EmberButtonKind::Ghost),
                EmberButton::new("Hover", noop).kind(EmberButtonKind::Ghost).interaction(Interaction::HOVER),
                EmberButton::new("Pressed", noop).kind(EmberButtonKind::Ghost).interaction(Interaction::PRESSED),
                EmberButton::new("Disabled", noop).kind(EmberButtonKind::Ghost).into_view().disabled(true),
            ])
            .spacing(18.0),
            EmberButton::new("Full width", noop).full_width(true),
            EmberButton::new("Height 38", noop).kind(EmberButtonKind::Secondary).height(38.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(18.0)
        .padding(24.0)
    .into_view()
}

/// EmberToggle off, on
fn ds_toggle() -> View {
    accent("ember");
        HStack::new(views![ember_toggle(Binding::constant(false)), ember_toggle(Binding::constant(true))])
            .spacing(16.0)
            .padding(16.0)
    .into_view()
}

/// EmberDialog tone danger: backdrop + 420pt card
fn ds_dialog_danger() -> View {
    accent("ember");
        ember_dialog(
            DialogTone::Danger,
            "Delete this meeting?",
            "The recording, transcript and summary will be removed from this Mac.",
            "Delete",
            "Cancel",
            noop,
            noop,
        )
        .frame(FrameSpec::fixed(560.0, 300.0))
    .into_view()
}

/// EmberDialog tone warning: backdrop + 420pt card
fn ds_dialog_warning() -> View {
    accent("ember");
        ember_dialog(
            DialogTone::Warning,
            "Delete this meeting?",
            "The recording, transcript and summary will be removed from this Mac.",
            "Delete",
            "Cancel",
            noop,
            noop,
        )
        .frame(FrameSpec::fixed(560.0, 300.0))
    .into_view()
}

/// EmberDialog tone info: backdrop + 420pt card
fn ds_dialog_info() -> View {
    accent("ember");
        ember_dialog(
            DialogTone::Info,
            "Delete this meeting?",
            "The recording, transcript and summary will be removed from this Mac.",
            "Delete",
            "Cancel",
            noop,
            noop,
        )
        .frame(FrameSpec::fixed(560.0, 300.0))
    .into_view()
}

/// RenameDialog, empty field (ref: TextField -> Color.clear replica, ImageRenderer cannot draw NSTextField)
fn ds_rename() -> View {
    accent("ember");
        rename_dialog("", "Rename meeting", "Save", "Cancel", |_| {}, noop).frame(FrameSpec::fixed(560.0, 240.0))
    .into_view()
}

/// EmberModelCard download/downloading(41.6%, 1500 MB)/ready/selected+badge/failed+error, en; downloading ru
fn ds_modelcard() -> View {
    accent("ember");
        VStack::new(views![
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Download, AppLanguage::En, noop).badge(None).total_mb(0).into_view().width(520.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.416), AppLanguage::En, noop).badge(None).total_mb(1500).into_view().width(520.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Ready, AppLanguage::En, noop).badge(None).total_mb(0).into_view().width(520.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("Recommended")).total_mb(0).into_view().width(520.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Failed, AppLanguage::En, noop).badge(None).total_mb(0).error_text(Some("Download failed: the network connection was lost. Check your connection and try again.")).into_view().width(520.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.416), AppLanguage::Ru, noop).badge(None).total_mb(1500).into_view().width(520.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(12.0)
        .padding(16.0)
    .into_view()
}

/// RecordingBadge (recPulse at its initial opacity 1)
fn ds_badge() -> View {
    accent("ember");
        recording_badge("Recording", "12:34").padding(16.0)
    .into_view()
}

/// EmberToast info/good/warn/error
fn ds_toast() -> View {
    accent("ember");
        VStack::new(views![
            ember_toast(&ToastInfo::new("Summary is ready", ToastTone::Info)),
            ember_toast(&ToastInfo::new("Model downloaded", ToastTone::Good)),
            ember_toast(&ToastInfo::new("Microphone is muted", ToastTone::Warn)),
            ember_toast(&ToastInfo::new("Could not save the recording", ToastTone::Error)),
        ])
        .alignment(HAlign::Leading)
        .spacing(18.0)
        .padding(28.0)
    .into_view()
}

/// Equalizer: 14 levels (incl. clamped -0.2/1.3, 15th missing = 0) and paused
fn ds_equalizer() -> View {
    accent("ember");
        VStack::new(views![equalizer(&[0.1, 0.35, 0.6, 0.9, 1.0, 0.75, 0.5, 0.2, 0.0, 0.4, 0.8, 1.3, -0.2, 0.55], false), equalizer(&[0.1, 0.35, 0.6, 0.9, 1.0, 0.75, 0.5, 0.2, 0.0, 0.4, 0.8, 1.3, -0.2, 0.55], true)])
            .spacing(8.0)
            .padding(8.0)
    .into_view()
}

/// OnboardingDots 0/1/2 + label, OnboardingCTA, OnboardingFooter enabled/disabled-finish/no-dots
fn ds_onboarding() -> View {
    accent("ember");
        VStack::new(views![
            HStack::new(views![onboarding_dots(0, 3, None), onboarding_dots(1, 3, None), onboarding_dots(2, 3, Some("STEP 3 OF 3"))])
                .spacing(24.0)
                .padding_edges(Edges::HORIZONTAL, 24.0),
            onboarding_cta("Get started", noop).width(360.0).padding_edges(Edges::HORIZONTAL, 24.0),
            OnboardingFooter::new("Back", noop, 1, "Next", noop),
            OnboardingFooter { next_is_finish: true, next_enabled: false, ..OnboardingFooter::new("Back", noop, 2, "Finish", noop) },
            OnboardingFooter { show_dots: false, ..OnboardingFooter::new("Back", noop, 0, "Next", noop) },
        ])
        .alignment(HAlign::Leading)
        .spacing(16.0)
        .padding_edges(Edges::VERTICAL, 16.0)
    .into_view()
}

/// SageGlowButton: live (rotation 0, idle), forced hover, forced rotation 120deg
fn ds_sage() -> View {
    accent("ember");
        env_reader(|env: &Env| {
            let s = env.color_scheme();
            HStack::new(views![
                sage_glow_button("Open in Sage", noop),
                sage_glow_body("Hover", s, 0.0, true),
                sage_glow_body("Rotated 120", s, 120.0, false),
            ])
            .spacing(20.0)
            .padding(20.0)
        })
    .into_view()
}

/// emberHover forced on (r9 and r11), model-card Select button hovered
fn ds_hover() -> View {
    accent("ember");
        HStack::new(views![
            Text::new("Row").font(EmberType::regular(13.0)).foreground(EmberColor::TEXT).padding_edges(Edges::HORIZONTAL, 14.0).height(34.0)
                .ember_hover_forced(9.0, 0.06, Some(true)),
            Text::new("Select").font(EmberType::medium(13.0)).foreground(EmberColor::TEXT)
                .padding_edges(Edges::HORIZONTAL, 16.0).height(34.0)
                .overlay(RoundedRectangle::new(11.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
                .ember_hover_forced(11.0, 0.06, Some(true)),
        ])
        .spacing(16.0)
        .padding(16.0)
    .into_view()
}

/// Animation end states: recPulse 0.35, softPulse on (1.14, 1), haloPulse mid (1.3, .175), shimmer phase .5 on a skeleton bar
fn ds_anim_frames() -> View {
    accent("ember");
        HStack::new(views![
            Circle::new().fill(EmberColor::REC).frame(FrameSpec::fixed(9.0, 9.0)).opacity(0.35),
            EmberIcon::new(Glyph::Sparkle).size(19.0).color(EmberColor::accent()).into_view().scale_effect(1.14).opacity(1.0),
            Circle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(26.0, 26.0))
                .background(Circle::new().fill(EmberColor::accent()).scale_effect(1.3).opacity(0.175)),
            shimmer_overlay(RoundedRectangle::new(6.0).fill(EmberColor::SURFACE).frame(FrameSpec::fixed(180.0, 14.0)), 0.5),
        ])
        .spacing(24.0)
        .padding(28.0)
    .into_view()
}

/// Accent preset ember: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_ember() -> View {
    accent("ember");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

/// Accent preset emerald: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_emerald() -> View {
    accent("emerald");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

/// Accent preset blue: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_blue() -> View {
    accent("blue");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

/// Accent preset violet: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_violet() -> View {
    accent("violet");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

/// Accent preset pink: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_pink() -> View {
    accent("pink");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

/// Accent preset teal: toggle on, dots, accent/accentText/accentWeak swatches, primary button, selected + downloading model cards
fn ds_accent_teal() -> View {
    accent("teal");
        VStack::new(views![
            HStack::new(views![
                ember_toggle(Binding::constant(true)),
                onboarding_dots(1, 3, None),
                Rectangle::new().fill(EmberColor::accent()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_text()).frame(FrameSpec::fixed(24.0, 24.0)),
                Rectangle::new().fill(EmberColor::accent_weak()).frame(FrameSpec::fixed(24.0, 24.0)),
            ])
            .spacing(14.0),
            EmberButton::new("Continue", noop),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Selected, AppLanguage::En, noop).badge(Some("New")).total_mb(0).into_view().width(440.0),
            EmberModelCard::new("GigaAM v3", "Best quality for Russian speech. Runs fully on device.", "1.5 GB · RU", ModelCardState::Downloading(0.7), AppLanguage::En, noop).badge(None).total_mb(800).into_view().width(440.0),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding(20.0)
    .into_view()
}

pub fn cases() -> Vec<Case> {
    vec![
        Case::new("ds_tokens_dark", 352.0, 112.0, ds_tokens),
        Case::new("ds_tokens_light", 352.0, 112.0, ds_tokens).light(),
        Case::new("ds_type_dark", 420.0, 250.0, ds_type),
        Case::new("ds_icons_dark", 664.0, 150.0, ds_icons),
        Case::new("ds_icons_light", 664.0, 150.0, ds_icons).light(),
        Case::new("ds_button_dark", 560.0, 330.0, ds_button),
        Case::new("ds_button_light", 560.0, 330.0, ds_button).light(),
        Case::new("ds_toggle_dark", 150.0, 56.0, ds_toggle),
        Case::new("ds_toggle_light", 150.0, 56.0, ds_toggle).light(),
        Case::new("ds_dialog_danger_dark", 560.0, 300.0, ds_dialog_danger),
        Case::new("ds_dialog_danger_light", 560.0, 300.0, ds_dialog_danger).light(),
        Case::new("ds_dialog_warning_dark", 560.0, 300.0, ds_dialog_warning),
        Case::new("ds_dialog_warning_light", 560.0, 300.0, ds_dialog_warning).light(),
        Case::new("ds_dialog_info_dark", 560.0, 300.0, ds_dialog_info),
        Case::new("ds_dialog_info_light", 560.0, 300.0, ds_dialog_info).light(),
        Case::new("ds_rename_dark", 560.0, 240.0, ds_rename),
        Case::new("ds_rename_light", 560.0, 240.0, ds_rename).light(),
        Case::new("ds_modelcard_dark", 552.0, 770.0, ds_modelcard),
        Case::new("ds_modelcard_light", 552.0, 770.0, ds_modelcard).light(),
        Case::new("ds_badge_dark", 220.0, 66.0, ds_badge),
        Case::new("ds_badge_light", 220.0, 66.0, ds_badge).light(),
        Case::new("ds_toast_dark", 340.0, 300.0, ds_toast),
        Case::new("ds_toast_light", 340.0, 300.0, ds_toast).light(),
        Case::new("ds_equalizer_dark", 130.0, 120.0, ds_equalizer),
        Case::new("ds_equalizer_light", 130.0, 120.0, ds_equalizer).light(),
        Case::new("ds_onboarding_dark", 760.0, 360.0, ds_onboarding),
        Case::new("ds_onboarding_light", 760.0, 360.0, ds_onboarding).light(),
        Case::new("ds_sage_dark", 460.0, 70.0, ds_sage),
        Case::new("ds_sage_light", 460.0, 70.0, ds_sage).light(),
        Case::new("ds_hover_dark", 300.0, 70.0, ds_hover),
        Case::new("ds_hover_light", 300.0, 70.0, ds_hover).light(),
        Case::new("ds_anim_frames_dark", 400.0, 90.0, ds_anim_frames),
        Case::new("ds_anim_frames_light", 400.0, 90.0, ds_anim_frames).light(),
        Case::new("ds_accent_ember_dark", 480.0, 400.0, ds_accent_ember),
        Case::new("ds_accent_ember_light", 480.0, 400.0, ds_accent_ember).light(),
        Case::new("ds_accent_emerald_dark", 480.0, 400.0, ds_accent_emerald),
        Case::new("ds_accent_emerald_light", 480.0, 400.0, ds_accent_emerald).light(),
        Case::new("ds_accent_blue_dark", 480.0, 400.0, ds_accent_blue),
        Case::new("ds_accent_blue_light", 480.0, 400.0, ds_accent_blue).light(),
        Case::new("ds_accent_violet_dark", 480.0, 400.0, ds_accent_violet),
        Case::new("ds_accent_violet_light", 480.0, 400.0, ds_accent_violet).light(),
        Case::new("ds_accent_pink_dark", 480.0, 400.0, ds_accent_pink),
        Case::new("ds_accent_pink_light", 480.0, 400.0, ds_accent_pink).light(),
        Case::new("ds_accent_teal_dark", 480.0, 400.0, ds_accent_teal),
        Case::new("ds_accent_teal_light", 480.0, 400.0, ds_accent_teal).light(),
    ]
}
