//! The main window's root (`EmberApp.body` `Window("Ember", id: "main") { … }`, :63-84):
//! onboarding ⇄ AppShell, environment, accent rebuild, update check, template reload.

use std::rc::Rc;

use ember_ui::prelude::*;

use crate::lifecycle::AppContext;
use crate::ui::onboarding::onboarding_view;
use crate::ui::overlay::scheme_of;
use crate::ui::settings::SettingsDeps;
use crate::ui::shell::{ShellCtx, app_shell};

/// Everything the root body reads (the `@StateObject`s + derived screen contexts).
#[derive(Clone)]
pub struct RootCtx {
    pub app: Rc<AppContext>,
    pub shell: ShellCtx,
    pub settings: SettingsDeps,
}

impl RootCtx {
    pub fn new(app: &Rc<AppContext>) -> RootCtx {
        let settings = SettingsDeps::from_ctx(app);
        let shell = ShellCtx {
            model: app.model.clone(),
            locale: app.locale.clone(),
            updater: app.updater.clone(),
            settings: app.settings.clone(),
            templates: app.templates.clone(),
            settings_deps: settings.clone(),
        };
        RootCtx {
            app: app.clone(),
            shell,
            settings,
        }
    }

    /// `.preferredColorScheme(theme.theme.colorScheme)` — applied to the window by the caller.
    pub fn preferred_color_scheme(&self) -> Option<ColorScheme> {
        scheme_of(self.app.theme.with(|t| t.theme))
    }
}

/// The root body. Switching onboarding → shell is an instant swap (no transition).
pub fn root_view(r: &RootCtx) -> View {
    let app = r.app.clone();
    let content = if app.onboarded.get() {
        app_shell(&r.shell)
    } else {
        let a = app.clone();
        onboarding_view(&r.settings, Rc::new(move || a.complete_onboarding()))
    };
    // `.id(theme.accentId)`: an accent change rebuilds the whole tree (all @State resets).
    let accent = app.theme.with(|t| t.accent_id.clone());
    let language = app.locale.with(|l| l.language.raw_value());
    let (appeared, changed) = (app.clone(), app.clone());
    content
        .id(accent)
        .frame(FrameSpec::new().min_width(920.0).min_height(600.0))
        .task(0_u8, move || appeared.main_window_appeared())
        .on_change(language, move || changed.language_changed())
}
