//! General tab (Ember 2.0): appearance / system / data.

use ember_core::{AccentPreset, AppLanguage, AppTheme};
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;

pub(crate) fn general_tab(cx: &Ctx) -> Vec<View> {
    let notifications = store_bool(cx, |s| s.notifications_enabled(), |s, v| s.set_notifications_enabled(v));
    let open_data = {
        let b = cx.deps.backend.clone();
        move || b.open_data_folder()
    };
    views![
        section(
            &cx.t("settings.group.appearance"),
            views![
                row(&cx.t("settings.theme"), None, theme_segmented(cx)),
                row(&cx.t("settings.accent"), None, accent_swatches(cx)),
                row(&cx.t("settings.language"), Some(&cx.t("settings2.language.desc")), language_segmented(cx)),
            ],
        ),
        section(
            &cx.t("settings.group.system"),
            views![
                launch_at_login_row(cx),
                row(&cx.t("settings.notifications"), Some(&cx.t("settings2.notifications.desc")), ember_toggle(notifications)),
            ],
        ),
        section(
            &cx.t("settings2.group.data"),
            views![block_row(
                &cx.t("settings2.data"),
                Some(&cx.t("settings2.data.desc")),
                path_field(&cx.deps.backend.data_path(), &cx.t("common.open"), open_data),
            )],
        ),
    ]
}

fn theme_segmented(cx: &Ctx) -> View {
    let current = cx.deps.theme.with(|t| t.theme);
    let item = |key: &str, symbol: &'static str, theme: AppTheme| {
        let st = cx.deps.theme.clone();
        SegItem::new(cx.t(key), current == theme, move || st.update(|t| t.set_theme(theme))).symbol(symbol)
    };
    segmented(
        cx,
        vec![
            item("settings.theme.light", "sun.max", AppTheme::Light),
            item("settings.theme.dark", "moon", AppTheme::Dark),
            item("settings.theme.auto", "laptopcomputer", AppTheme::Auto),
        ],
        "seg-theme",
    )
}

fn language_segmented(cx: &Ctx) -> View {
    let current = cx.language();
    let items = AppLanguage::ALL_CASES
        .iter()
        .map(|&lang| {
            let l = cx.deps.locale.clone();
            SegItem::new(lang.native_name().into(), current == lang, move || {
                // `LocaleManager.setLanguage` animates with its own easeInOut(0.3), which wins over
                // the segment's spring (Localization.swift:67).
                with_animation(Animation::ease_in_out(0.3), || l.update(|l| l.set_language(lang)))
            })
                .flag(lang.flag())
        })
        .collect();
    segmented(cx, items, "seg-lang")
}

/// Accent swatch row: tap a circle to recolor the whole app.
fn accent_swatches(cx: &Ctx) -> View {
    let accent_id = cx.deps.theme.with(|t| t.accent_id.clone());
    let swatches: Vec<View> = AccentPreset::ALL
        .iter()
        .map(|&preset| {
            let th = cx.deps.theme.clone();
            let selected = accent_id == preset.id;
            Circle::new()
                .fill(Color::hex(&format!("#{}", preset.base)))
                .frame(FrameSpec::fixed(26.0, 26.0))
                .overlay(
                    Circle::new()
                        .stroke_border(EmberColor::TEXT, if selected { 2.0 } else { 0.0 })
                        .padding(-4.0),
                )
                .padding(4.0)
                .content_shape(Circle::new())
                .on_tap(move || th.update(|t| t.set_accent(preset)))
        })
        .collect();
    HStack::new(swatches).spacing(11.0).animation(Animation::ease_in_out(0.15), &accent_id)
}

/// Launch-at-login: the toggle writes through SMAppService and re-reads the ACTUAL state.
fn launch_at_login_row(cx: &Ctx) -> View {
    let vs = &cx.vs;
    let toggle = {
        let (get, set, approval, b) = (vs.launch_at_login.clone(), vs.launch_at_login.clone(), vs.launch_needs_approval.clone(), cx.deps.backend.clone());
        Binding::new(move || get.get(), move |on| {
            set.set(on);
            let (set, approval) = (set.clone(), approval.clone());
            b.set_launch_at_login(on, Box::new(move |enabled, needs| {
                set.set(enabled);
                approval.set(needs);
            }));
        })
    };
    let approve = vs.launch_needs_approval.get().then(|| {
        let b = cx.deps.backend.clone();
        HStack::new(views![
            Text::new(cx.t("settings2.launchAtLogin.approve")).font(EmberType::regular(12.5)).foreground(EmberColor::WARN),
            link_button(&cx.t("common.open"), move || b.open_login_items_settings()),
        ])
        .spacing(10.0)
        .padding_edges(Edges::BOTTOM, 12.0)
    });
    let (on, approval, b) = (vs.launch_at_login.clone(), vs.launch_needs_approval.clone(), cx.deps.backend.clone());
    VStack::new(views![
        row(&cx.t("settings2.launchAtLogin"), Some(&cx.t("settings2.launchAtLogin.desc")), ember_toggle(toggle)),
        approve,
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .on_appear(move || {
        let (on, approval) = (on.clone(), approval.clone());
        b.load_launch_at_login(Box::new(move |enabled, needs| {
            on.set(enabled);
            approval.set(needs);
        }));
    })
}
