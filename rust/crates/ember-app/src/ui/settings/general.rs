//! General tab: appearance / system / notifications / calendar / data.

use ember_core::{AccentPreset, AppLanguage, AppTheme};
use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;
use super::CalendarAccess;

pub(crate) fn general_tab(cx: &Ctx) -> Vec<View> {
    let s = &cx.deps.settings;
    let notifications = {
        let (g, st) = (s.clone(), s.clone());
        Binding::new(move || g.with(|s| s.notifications_enabled()), move |v| st.update(|s| s.set_notifications_enabled(v)))
    };
    let export_path = s.with(|s| s.export_folder_path().to_string());
    let choose = {
        let cx = cx.clone();
        move || choose_export_folder(&cx)
    };
    let open_data = {
        let b = cx.deps.backend.clone();
        move || b.open_data_folder()
    };
    views![
        section_title(&cx.t("settings.group.appearance")),
        segment_card(&cx.t("settings.theme"), &cx.t("settings.theme.desc"), theme_segmented(cx)),
        segment_card(&cx.t("settings.accent"), &cx.t("settings.accent.desc"), accent_swatches(cx)),
        segment_card(&cx.t("settings.language"), &cx.t("settings.language.desc"), language_segmented(cx)),
        section_title(&cx.t("settings.group.system")).padding_edges(Edges::TOP, 14.0),
        launch_at_login_card(cx),
        section_title(&cx.t("settings.group.notifications")).padding_edges(Edges::TOP, 14.0),
        setting_row(&cx.t("settings.notifications"), Some(&cx.t("settings.notifications.desc")), ember_toggle(notifications)),
        section_title(&cx.t("settings.group.calendar")).padding_edges(Edges::TOP, 14.0),
        calendar_card(cx),
        section_title(&cx.t("settings.group.data")).padding_edges(Edges::TOP, 14.0),
        path_card(&cx.t("settings.exportFolder"), &cx.t("settings.exportFolder.desc"), &export_path, &cx.t("common.choose"), choose),
        card(views![VStack::new(views![
            title_text(&cx.t("settings.dataLocation")),
            path_field(&cx.t("settings.dataFolder"), &cx.deps.backend.data_path(), &cx.t("common.open"), open_data),
        ])
        .alignment(HAlign::Leading)
        .spacing(12.0)]),
    ]
}

fn choose_export_folder(cx: &Ctx) {
    if let Some(p) = cx.deps.backend.choose_path(true, Some(cx.t("common.choose"))) {
        let path = p.to_string_lossy().into_owned();
        cx.deps.settings.update(|s| s.set_export_folder_path(path));
    }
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
            SegItem::new(lang.native_name().into(), current == lang, move || l.update(|l| l.set_language(lang)))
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
fn launch_at_login_card(cx: &Ctx) -> View {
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
            Text::new(cx.t("settings.launchAtLogin.approve")).font(EmberType::regular(12.5)).foreground(EmberColor::WARN),
            link_button(&cx.t("common.open"), move || b.open_login_items_settings()),
        ])
        .spacing(10.0)
    });
    let mut v = card(views![VStack::new(views![
        HStack::new(views![
            VStack::new(views![
                title_text(&cx.t("settings.launchAtLogin")),
                desc_text(&cx.t("settings.launchAtLogin.desc")).line_spacing(3.0),
            ])
            .alignment(HAlign::Leading)
            .spacing(5.0),
            Spacer::min_length(12.0),
            ember_toggle(toggle),
        ])
        .alignment(VAlign::Top)
        .spacing(14.0),
        approve,
    ])
    .alignment(HAlign::Leading)
    .spacing(10.0)]);
    {
        let (on, approval, b) = (vs.launch_at_login.clone(), vs.launch_needs_approval.clone(), cx.deps.backend.clone());
        v = v.on_appear(move || {
            let (on, approval) = (on.clone(), approval.clone());
            b.load_launch_at_login(Box::new(move |enabled, needs| {
                on.set(enabled);
                approval.set(needs);
            }));
        });
    }
    v
}

/// Apple Calendar integration: toggle requests EventKit access on first enable.
fn calendar_card(cx: &Ctx) -> View {
    let s = &cx.deps.settings;
    let enabled = s.with(|s| s.calendar_titles_enabled());
    let toggle = {
        let (g, st) = (s.clone(), s.clone());
        Binding::new(move || g.with(|s| s.calendar_titles_enabled()), move |v| st.update(|s| s.set_calendar_titles_enabled(v)))
    };
    let status = if enabled {
        match cx.vs.calendar_access.get() {
            CalendarAccess::Granted => Some(
                HStack::new(views![
                    Circle::new().fill(EmberColor::GOOD).frame(FrameSpec::fixed(6.0, 6.0)),
                    Text::new(cx.t("settings.calendar.granted")).font(EmberType::regular(12.5)).foreground(EmberColor::GOOD),
                ])
                .spacing(6.0),
            ),
            CalendarAccess::Denied => {
                let b = cx.deps.backend.clone();
                Some(
                    HStack::new(views![
                        Text::new(cx.t("settings.calendar.denied")).font(EmberType::regular(12.5)).foreground(EmberColor::WARN),
                        link_button(&cx.t("settings.calendar.open"), move || b.open_calendar_privacy()),
                    ])
                    .spacing(10.0),
                )
            }
            CalendarAccess::NotDetermined => None,
        }
    } else {
        None
    };
    let mut v = card(views![VStack::new(views![
        HStack::new(views![
            VStack::new(views![
                title_text(&cx.t("settings.calendar")),
                desc_text(&cx.t("settings.calendar.desc")).line_spacing(3.0),
            ])
            .alignment(HAlign::Leading)
            .spacing(5.0),
            Spacer::min_length(12.0),
            ember_toggle(toggle),
        ])
        .alignment(VAlign::Top)
        .spacing(14.0),
        status,
    ])
    .alignment(HAlign::Leading)
    .spacing(10.0)]);
    {
        let (access, b) = (cx.vs.calendar_access.clone(), cx.deps.backend.clone());
        v = v.on_appear(move || {
            let access = access.clone();
            b.load_calendar_access(Box::new(move |a| access.set(a)));
        });
        let (access, b, st) = (cx.vs.calendar_access.clone(), cx.deps.backend.clone(), s.clone());
        v = v.on_change(enabled, move || {
            if !st.with(|s| s.calendar_titles_enabled()) {
                return;
            }
            let access = access.clone();
            b.request_calendar_access(Box::new(move |a| access.set(a)));
        });
    }
    v
}

fn path_card(title: &str, desc: &str, path: &str, action_title: &str, action: impl Fn() + 'static) -> View {
    card(views![VStack::new(views![
        VStack::new(views![title_text(title), desc_text(desc)]).alignment(HAlign::Leading).spacing(4.0),
        path_field("", path, action_title, action),
    ])
    .alignment(HAlign::Leading)
    .spacing(12.0)])
}

fn path_field(label: &str, path: &str, action_title: &str, action: impl Fn() + 'static) -> View {
    VStack::new(views![
        (!label.is_empty()).then(|| caption(label, 0.63)),
        HStack::new(views![
            Text::new(path)
                .font(EmberType::mono(12.0))
                .foreground(EmberColor::TEXT2)
                .line_limit(Some(1))
                .truncation_mode(TruncationMode::Middle)
                .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
                .padding_edges(Edges::HORIZONTAL, 14.0)
                .height(44.0)
                .background(EmberColor::SURFACE)
                .overlay(RoundedRectangle::new(10.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
                .clip_shape(RoundedRectangle::new(10.0)),
            EmberButton::new(action_title, action).kind(EmberButtonKind::Secondary).height(44.0),
        ])
        .spacing(10.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(8.0)
    .into_view()
}
