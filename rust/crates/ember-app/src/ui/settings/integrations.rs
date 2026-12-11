//! Integrations tab (Ember 2.0): MCP for agents, Markdown export folder, calendar titles.

use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::components::*;
use super::CalendarAccess;

pub(crate) fn integrations_tab(cx: &Ctx) -> Vec<View> {
    let export_path = cx.deps.settings.with(|s| s.export_folder_path().to_string());
    let choose = {
        let cx = cx.clone();
        move || choose_export_folder(&cx)
    };
    views![
        super::mcp::agents_section(cx),
        section(
            &cx.t("settings2.group.export"),
            views![block_row(
                &cx.t("settings2.export"),
                Some(&cx.t("settings2.export.desc")),
                path_field(&export_path, &cx.t("common.choose"), choose),
            )],
        ),
        section(&cx.t("settings.group.calendar"), views![calendar_row(cx)]),
    ]
}

fn choose_export_folder(cx: &Ctx) {
    if let Some(p) = cx.deps.backend.choose_path(true, Some(cx.t("common.choose"))) {
        let path = p.to_string_lossy().into_owned();
        cx.deps.settings.update(|s| s.set_export_folder_path(path));
    }
}

/// Apple Calendar titles: the toggle requests EventKit access on first enable; the access state
/// shows under the row.
fn calendar_row(cx: &Ctx) -> View {
    let s = &cx.deps.settings;
    let enabled = s.with(|s| s.calendar_titles_enabled());
    let toggle = store_bool(cx, |s| s.calendar_titles_enabled(), |s, v| s.set_calendar_titles_enabled(v));
    let status = if enabled {
        match cx.vs.calendar_access.get() {
            CalendarAccess::Granted => Some(
                HStack::new(views![
                    Circle::new().fill(EmberColor::GOOD).frame(FrameSpec::fixed(6.0, 6.0)),
                    Text::new(cx.t("settings2.calendar.granted")).font(EmberType::regular(12.5)).foreground(EmberColor::GOOD),
                ])
                .spacing(6.0)
                .into_view(),
            ),
            CalendarAccess::Denied => {
                let b = cx.deps.backend.clone();
                Some(
                    HStack::new(views![
                        Text::new(cx.t("settings2.calendar.denied")).font(EmberType::regular(12.5)).foreground(EmberColor::WARN),
                        link_button(&cx.t("settings2.calendar.open"), move || b.open_calendar_privacy()),
                    ])
                    .spacing(10.0)
                    .into_view(),
                )
            }
            CalendarAccess::NotDetermined => None,
        }
    } else {
        None
    };
    let (access, b) = (cx.vs.calendar_access.clone(), cx.deps.backend.clone());
    let (access2, b2, st) = (cx.vs.calendar_access.clone(), cx.deps.backend.clone(), s.clone());
    VStack::new(views![
        row(&cx.t("settings.calendar"), Some(&cx.t("settings2.calendar.desc")), ember_toggle(toggle)),
        status.map(|v| v.padding_edges(Edges::BOTTOM, 12.0)),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .on_appear(move || {
        let access = access.clone();
        b.load_calendar_access(Box::new(move |a| access.set(a)));
    })
    .on_change(enabled, move || {
        if !st.with(|s| s.calendar_titles_enabled()) {
            return;
        }
        let access = access2.clone();
        b2.request_calendar_access(Box::new(move |a| access.set(a)));
    })
}
