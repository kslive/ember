//! Ember design system: tokens, themes, accents, fonts, icons, components
//! (`native/Modules/Core/DesignSystem/**`). Screen agents: see `API.md` in this crate.

pub mod button;
pub mod controls;
pub mod dialog;
pub mod effects;
pub mod icon;
pub mod model_card;
pub mod onboarding;
pub mod tokens;

pub use ember_core::{AccentPreset, AppTheme, ThemeManager};

/// `use ember_design::prelude::*;` — every token, modifier and component.
pub mod prelude {
    pub use crate::button::{EmberButton, EmberButtonKind};
    pub use crate::controls::{
        EQUALIZER_BAR_COUNT, TOAST_SPRING, TOGGLE_SPRING, ember_toast, ember_toggle, equalizer, language_chip, recording_badge, toast_color,
    };
    pub use crate::dialog::{
        DIALOG_ANIMATION_DURATION, DialogTone, ember_dialog, ember_dialog_card, rename_card, rename_dialog,
        trim_whitespaces,
    };
    pub use crate::effects::{DesignExt, Interaction, press_body, press_style, shimmer_overlay};
    pub use crate::icon::{EmberIcon, Glyph};
    pub use crate::model_card::{EmberModelCard, ModelCardState};
    pub use crate::onboarding::{
        DOTS_SPRING, OnboardingFooter, SAGE_BRAND, onboarding_cta, onboarding_cta_forced, onboarding_dots,
        sage_glow_body, sage_glow_button,
    };
    pub use crate::tokens::{EmberColor, EmberFonts, EmberRadius, EmberType, MonoWeight};
}
