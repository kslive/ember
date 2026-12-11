//! `MenuBarExtra` + `MenuBarContent` (EmberApp.swift:86-139): status item with a live SF Symbol
//! label and a plain menu rebuilt on every open (labels follow recording state and language).

use std::cell::RefCell;
use std::rc::Rc;

use ember_ui::appkit::StatusItem;
use ember_ui::prelude::*;

use crate::lifecycle::AppContext;
use crate::model::{AppRoute, MenuBarState};

pub struct MenuBar {
    item: Rc<StatusItem>,
    /// The `label:` view: re-evaluated on every state change like SwiftUI's label body.
    _label: Host,
}

impl MenuBar {
    /// `activate_app` = `openWindow(id: "main")` + `NSApp.activate(ignoringOtherApps: true)`.
    pub fn new(ctx: &Rc<AppContext>, activate_app: Rc<dyn Fn()>) -> MenuBar {
        let item = Rc::new(StatusItem::new());
        let shown: Rc<RefCell<&'static str>> = Rc::new(RefCell::new(""));
        let label = {
            let item = item.clone();
            let ctx = ctx.clone();
            Host::new(move || {
                // `Image(systemName: model.isRecordingActive ? "waveform.circle.fill" : "waveform")`
                let symbol = ctx.model.menu_bar_symbol();
                if *shown.borrow() != symbol {
                    *shown.borrow_mut() = symbol;
                    item.set_symbol(symbol, "Ember");
                }
                EmptyView::new().into_view()
            })
        };
        label.render_now();
        let c = ctx.clone();
        item.set_menu(move || menu_items(&c, &activate_app));
        MenuBar {
            item,
            _label: label,
        }
    }

    pub fn status_item(&self) -> &StatusItem {
        &self.item
    }
}

/// `MenuBarContent.body` (:95-130).
pub fn menu_items(ctx: &Rc<AppContext>, activate_app: &Rc<dyn Fn()>) -> Vec<MenuItem> {
    let t = |k: &str| ctx.locale.with(|l| l.t(k));
    let quit = MenuItem::action(&t("menubar.quit"), ember_ui::appkit::app::terminate);
    let state = ctx.model.menu_bar_state(ctx.onboarded.get());
    let mut items = Vec::new();
    match state {
        MenuBarState::NotOnboarded => return vec![quit],
        MenuBarState::Recording { paused } => {
            let m = ctx.model.clone();
            items.push(if paused {
                MenuItem::action(&t("menubar.resume"), move || m.resume_recording())
            } else {
                MenuItem::action(&t("menubar.pause"), move || m.pause_recording())
            });
            let (c, a) = (ctx.clone(), activate_app.clone());
            items.push(MenuItem::action(&t("menubar.stop"), move || {
                let lang = c.locale.with(|l| l.language);
                c.model.stop_recording(lang, false);
                a();
            }));
        }
        MenuBarState::Idle => {
            let (m, a) = (ctx.model.clone(), activate_app.clone());
            items.push(MenuItem::action(&t("menubar.start"), move || {
                a();
                m.start_recording(false);
            }));
        }
    }
    items.push(MenuItem::separator());
    let (m, a) = (ctx.model.clone(), activate_app.clone());
    items.push(MenuItem::action(&t("menubar.settings"), move || {
        m.route.set(AppRoute::Settings);
        a();
    }));
    let a = activate_app.clone();
    items.push(MenuItem::action(&t("menubar.show"), move || a()));
    items.push(MenuItem::separator());
    items.push(quit);
    items
}
