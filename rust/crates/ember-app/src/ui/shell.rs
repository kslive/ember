//! `AppShell` (`App/Sources/AppShell.swift`): sidebar + resizable divider + routed content,
//! dialogs, What's New, toasts, ⌘R / ⌘, hidden-button shortcuts and the ⌘⌫ / ↑ / ↓ key monitor.

use std::cell::RefCell;
use std::rc::Rc;

use ember_core::{LocaleManager, RecordingStatus, SettingsStore};
use ember_design::prelude::*;
use ember_store::TemplateStore;
use ember_ui::prelude::*;
use ember_updater::UpdaterPhase;

use super::home::home_idle_view;
use super::recording::{RecordingProps, live_recording_view};
use super::settings::SettingsDeps;
use super::sidebar::{SidebarProps, sidebar};
use crate::model::{AppModel, AppRoute, UpdaterModel};

/// `@AppStorage("ember.sidebarWidth")`.
pub const SIDEBAR_WIDTH_KEY: &str = "ember.sidebarWidth";
pub const DEFAULT_SIDEBAR: f64 = 266.0;
pub const MIN_SIDEBAR: f64 = 220.0;
pub const MAX_SIDEBAR: f64 = 460.0;

const KEY_DELETE: u16 = 51;
const KEY_UP: u16 = 126;
const KEY_DOWN: u16 = 125;

/// Environment objects + model the shell (and the screens it routes to) need.
#[derive(Clone)]
pub struct ShellCtx {
    pub model: Rc<AppModel>,
    pub locale: State<LocaleManager>,
    pub updater: Rc<UpdaterModel>,
    pub settings: State<SettingsStore>,
    pub templates: Rc<TemplateStore>,
    pub settings_deps: SettingsDeps,
}

/// Clamp of a dragged sidebar width.
pub fn clamp_sidebar(w: f64) -> f64 {
    w.clamp(MIN_SIDEBAR, MAX_SIDEBAR)
}

/// `updateBannerText` — Home update pill text for an updater phase.
pub fn update_banner_text(locale: &LocaleManager, phase: &UpdaterPhase) -> Option<String> {
    match phase {
        UpdaterPhase::Available(r) => Some(locale.t_args("update.available", &[("v", &r.version)])),
        UpdaterPhase::Downloading(p) => {
            Some(locale.t_args("update.downloading", &[("p", &((p * 100.0) as i64).to_string())]))
        }
        UpdaterPhase::Installing => Some(locale.t_args("update.downloading", &[("p", "100")])),
        UpdaterPhase::ReadyToInstall(r) => Some(locale.t_args("update.readyToInstall", &[("v", &r.version)])),
        _ => None,
    }
}

/// `handleKey` — returns `true` to swallow the event.
fn handle_key(model: &AppModel, ev: &KeyEvent) -> bool {
    if model.deleting.get().is_some() || model.renaming.get().is_some() {
        return false;
    }
    let editing = ember_ui::events::first_responder_is_text();
    if ev.modifiers.contains(Modifiers::COMMAND)
        && ev.key_code == KEY_DELETE
        && model.route.get() == AppRoute::Meetings
        && model.selected_meeting_id.get().is_some()
    {
        model.request_delete_selected();
        return true;
    }
    if !editing {
        if ev.key_code == KEY_UP {
            model.select_adjacent_meeting(-1);
            return true;
        }
        if ev.key_code == KEY_DOWN {
            model.select_adjacent_meeting(1);
            return true;
        }
    }
    false
}

pub fn app_shell(ctx: &ShellCtx) -> View {
    let ctx = ctx.clone();
    stateful(move |scope| {
        let width = scope.state(|| ember_platform::prefs::f64(SIDEBAR_WIDTH_KEY).unwrap_or(DEFAULT_SIDEBAR));
        let drag_start = scope.state(|| None::<f64>);
        let monitor = scope.retained(|| RefCell::new(None::<KeyMonitor>));
        let model = ctx.model.clone();
        let lang = ctx.locale.with(|l| l.language);

        let sidebar_props = SidebarProps {
            route: model.route.binding(),
            selected_meeting_id: model.selected_meeting_id.binding(),
            meetings: model.meetings(),
            width: width.get(),
            is_recording: model.is_recording_active(),
            recording_elapsed: model.elapsed(),
            on_tap_recording: {
                let m = model.clone();
                Rc::new(move || m.route.set(AppRoute::Home))
            },
            on_rename: {
                let m = model.clone();
                Rc::new(move |mt| m.renaming.set(Some(mt)))
            },
            on_delete: {
                let m = model.clone();
                Rc::new(move |mt| m.deleting.set(Some(mt)))
            },
            initial_query: String::new(),
        };

        let toast = model.toast.get();
        let toast_view = toast.as_ref().map(|t| {
            ember_toast(t)
                .padding_edges(Edges::BOTTOM, 28.0)
                .transition(Transition::move_edge(Edge::Bottom).combined(Transition::opacity()))
        });
        let whats_new = if ctx.updater.showcase_shown() {
            let up = ctx.updater.clone();
            let close = move || with_animation(Animation::ease_in_out(0.25), || up.dismiss_whats_new());
            Some(
                super::whats_new_showcase::whats_new_showcase(lang, !ember_platform::workspace::reduce_motion(), close)
                    .transition(Transition::opacity()),
            )
        } else {
            ctx.updater.whats_new_text(lang).map(|(version, md)| {
                let up = ctx.updater.clone();
                super::whats_new::whats_new_overlay(&version, &md, move || up.dismiss_whats_new())
                    .transition(Transition::opacity().combined(Transition::scale(0.97)))
            })
        };

        let (m_on, m_off) = (monitor.clone(), monitor.clone());
        let km = model.clone();
        HStack::new(views![
            sidebar(&ctx.locale, &sidebar_props),
            sidebar_divider(&width, &drag_start),
            main_content(&ctx).frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY)),
        ])
        .spacing(0.0)
        .frame(FrameSpec::new().min_width(920.0).min_height(600.0))
        .content_transition_opacity()
        .animation(Animation::ease_in_out(0.3), lang)
        .background(EmberColor::BG)
        .background(shortcuts(&ctx))
        .ignores_safe_area()
        .overlay(
            dialogs(&ctx)
                .animation(Animation::ease_in_out(0.18), model.renaming.get().map(|m| m.id))
                .animation(Animation::ease_in_out(0.18), model.deleting.get().map(|m| m.id)),
        )
        .overlay(Group::new(views![whats_new]))
        .overlay_aligned(Group::new(views![toast_view]), Alignment::BOTTOM)
        .animation(Animation::spring(TOAST_SPRING.0, TOAST_SPRING.1), toast.map(|t| t.id))
        .on_appear(move || {
            let mut slot = m_on.borrow_mut();
            if slot.is_none() {
                let m = km.clone();
                *slot = Some(KeyMonitor::local_key_down(move |ev| handle_key(&m, ev)));
            }
        })
        .on_disappear(move || {
            m_off.borrow_mut().take();
        })
    })
}

/// Full-height draggable divider between the sidebar and the main content.
pub fn sidebar_divider(width: &State<f64>, drag_start: &State<Option<f64>>) -> View {
    let (w, ds, w_end) = (width.clone(), drag_start.clone(), drag_start.clone());
    Rectangle::new().fill(EmberColor::BORDER).width(1.0).overlay(
        Color::CLEAR
            .width(11.0)
            .content_shape(Rectangle::new())
            .on_hover(|inside| if inside { Cursor::ResizeLeftRight.push() } else { Cursor::pop() })
            .gesture(
                DragGesture::new()
                    .coordinate_space(CoordinateSpace::Global)
                    .on_changed(move |v| {
                        let start = ds.get().unwrap_or_else(|| w.get());
                        if ds.get().is_none() {
                            ds.set(Some(w.get()));
                        }
                        let nw = clamp_sidebar(start + v.translation.width);
                        w.set(nw);
                        ember_platform::prefs::set_f64(SIDEBAR_WIDTH_KEY, nw);
                    })
                    .on_ended(move |_| w_end.set(None)),
            ),
    )
}

/// Hidden buttons hosting global shortcuts: ⌘R record toggle, ⌘, settings.
fn shortcuts(ctx: &ShellCtx) -> View {
    let (m1, m2, locale) = (ctx.model.clone(), ctx.model.clone(), ctx.locale.clone());
    ZStack::new(views![
        Button::new(
            move || {
                if m1.is_recording_active() {
                    m1.stop_recording(locale.with(|l| l.language), false)
                } else {
                    m1.start_recording(false)
                }
            },
            Text::new(""),
        )
        .keyboard_shortcut(KeyEquivalent::Char('r'), Modifiers::COMMAND),
        Button::new(move || m2.route.set(AppRoute::Settings), Text::new(""))
            .keyboard_shortcut(KeyEquivalent::Char(','), Modifiers::COMMAND),
    ])
    .opacity(0.0)
    .frame(FrameSpec::fixed(0.0, 0.0))
    .accessibility_hidden(true)
}

fn dialogs(ctx: &ShellCtx) -> View {
    let model = &ctx.model;
    let t = |k: &str| ctx.locale.with(|l| l.t(k));
    if let Some(m) = model.renaming.get() {
        let (mc, mx, id) = (model.clone(), model.clone(), m.id.clone());
        rename_dialog(
            &m.title,
            &t("dialog.rename.title"),
            &t("common.save"),
            &t("common.cancel"),
            move |title| mc.rename(&id, &title),
            move || mx.renaming.set(None),
        )
        .transition(Transition::opacity().combined(Transition::scale(0.97)))
    } else if let Some(m) = model.deleting.get() {
        let (mc, mx, id) = (model.clone(), model.clone(), m.id.clone());
        ember_dialog(
            DialogTone::Danger,
            &t("dialog.delete.title"),
            &t("dialog.delete.msg"),
            &t("common.delete"),
            &t("common.cancel"),
            move || mc.confirm_delete(&id),
            move || mx.deleting.set(None),
        )
        .transition(Transition::opacity().combined(Transition::scale(0.97)))
    } else {
        EmptyView::new().into_view()
    }
}

/// `switch model.route` + `if isRecordingActive` (AppShell.swift:150-170): every case is its own
/// branch identity (SwiftUI `_ConditionalContent`), so a route change swaps screens instead of
/// morphing one screen's layers into the other's.
fn main_content(ctx: &ShellCtx) -> View {
    let model = &ctx.model;
    let route = model.route.get();
    let branch = match route {
        AppRoute::Home if model.is_recording_active() => 0u8,
        AppRoute::Home => 1,
        AppRoute::Meetings if model.selected_meeting_id.get().and_then(|id| model.meeting(&id)).is_some() => 2,
        AppRoute::Meetings => 3,
        AppRoute::Settings => 4,
    };
    route_content(ctx, route).branch(branch)
}

fn route_content(ctx: &ShellCtx, route: AppRoute) -> View {
    let model = &ctx.model;
    match route {
        AppRoute::Home => {
            if model.is_recording_active() {
                let props = RecordingProps {
                    elapsed: model.elapsed(),
                    paused: model.engine_status() == RecordingStatus::Paused,
                    levels: model.levels().to_vec(),
                    segments: model.live_segments.clone(),
                    preview_reveal_all: false,
                };
                let mp = model.clone();
                let ms = model.clone();
                let locale = ctx.locale.clone();
                live_recording_view(
                    &ctx.locale,
                    &props,
                    Rc::new(move || {
                        if mp.engine_status() == RecordingStatus::Paused { mp.resume_recording() } else { mp.pause_recording() }
                    }),
                    Rc::new(move || ms.stop_recording(locale.with(|l| l.language), false)),
                )
            } else {
                let phase = ctx.updater.phase();
                let banner = ctx.locale.with(|l| update_banner_text(l, &phase));
                let up = ctx.updater.clone();
                let ms = model.clone();
                home_idle_view(
                    &ctx.locale,
                    model.meetings().is_empty(),
                    banner,
                    Some(Rc::new(move || match up.phase() {
                        UpdaterPhase::Available(_) => up.update(),
                        UpdaterPhase::ReadyToInstall(_) => up.restart(),
                        _ => {}
                    })),
                    Rc::new(move || ms.start_recording(false)),
                )
            }
        }
        AppRoute::Meetings => match model.selected_meeting_id.get().and_then(|id| model.meeting(&id)) {
            Some(meeting) => {
                let id = meeting.id.clone();
                super::meeting::meeting_detail_container(ctx, meeting).id(id)
            }
            None => empty_pane(),
        },
        AppRoute::Settings => super::settings::settings_view(&ctx.settings_deps),
    }
}

fn empty_pane() -> View {
    VStack::new(views![]).max_width_infinity().max_height_infinity().background(EmberColor::BG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_clamp() {
        assert_eq!(clamp_sidebar(100.0), 220.0);
        assert_eq!(clamp_sidebar(300.0), 300.0);
        assert_eq!(clamp_sidebar(999.0), 460.0);
    }
}
