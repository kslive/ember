//! Updates tab: status + version, the update action, auto-update, «Что нового».

use ember_design::prelude::*;
use ember_ui::prelude::*;

use super::UpdaterPhase;
use super::components::*;

pub(crate) fn updates_tab(cx: &Ctx) -> Vec<View> {
    let phase = cx.deps.backend.updater_phase();
    let (g, s) = (cx.deps.backend.clone(), cx.deps.backend.clone());
    let auto = Binding::new(move || g.auto_update(), move |v| s.set_auto_update(v));
    let version = format!("{} {}", cx.t("settings.version"), cx.deps.backend.app_version());
    let whats_new = {
        let b = cx.deps.backend.clone();
        EmberButton::new(cx.t("common.open"), move || b.show_whats_new())
            .kind(EmberButtonKind::Secondary)
            .height(30.0)
    };
    views![group(views![
        HStack::new(views![
            VStack::new(views![
                Text::new(update_title(cx, &phase)).font(EmberType::medium(14.0)).foreground(EmberColor::TEXT),
                Text::new(version).font(EmberType::mono(12.0)).foreground(EmberColor::TEXT3),
            ])
            .alignment(HAlign::Leading)
            .spacing(3.0),
            Spacer::min_length(16.0),
            update_action(cx, &phase),
        ])
        .alignment(VAlign::Center)
        .padding_edges(Edges::VERTICAL, 13.0),
        row(&cx.t("settings.autoUpdate"), None, ember_toggle(auto)),
        row(&cx.t_args("whatsnew.title", &[("v", crate::model::UpdaterModel::NOTES_VERSION)]), None, whats_new.into_view()),
    ])]
}

fn update_title(cx: &Ctx, phase: &UpdaterPhase) -> String {
    match phase {
        UpdaterPhase::Checking => cx.t("update.checking"),
        UpdaterPhase::Available(r) => cx.t_args("update.available", &[("v", &r.version)]),
        UpdaterPhase::Downloading(p) => cx.t_args("update.downloading", &[("p", &((p * 100.0) as i64).to_string())]),
        UpdaterPhase::Installing => cx.t_args("update.downloading", &[("p", "100")]),
        UpdaterPhase::ReadyToInstall(r) => cx.t_args("update.readyToInstall", &[("v", &r.version)]),
        UpdaterPhase::Failed(m) => m.clone(),
        UpdaterPhase::Idle | UpdaterPhase::UpToDate(_) => cx.t("settings.upToDate"),
    }
}

fn update_action(cx: &Ctx, phase: &UpdaterPhase) -> View {
    let b = cx.deps.backend.clone();
    match phase {
        UpdaterPhase::Available(_) => {
            EmberButton::new(cx.t("update.download"), move || b.update()).kind(EmberButtonKind::Primary).height(30.0).into_view()
        }
        UpdaterPhase::ReadyToInstall(_) => {
            EmberButton::new(cx.t("update.restart"), move || b.restart()).kind(EmberButtonKind::Primary).height(30.0).into_view()
        }
        UpdaterPhase::Checking | UpdaterPhase::Downloading(_) | UpdaterPhase::Installing => {
            ProgressView::spinner().control_size(ControlSize::Small)
        }
        UpdaterPhase::Idle | UpdaterPhase::UpToDate(_) | UpdaterPhase::Failed(_) => {
            EmberButton::new(cx.t("settings.checkUpdates"), move || b.check_now())
                .kind(EmberButtonKind::Secondary)
                .height(30.0)
                .into_view()
        }
    }
}
