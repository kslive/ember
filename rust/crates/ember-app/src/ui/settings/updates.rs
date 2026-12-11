//! Updates tab: status line + version, action button, auto-update toggle.

use ember_design::prelude::*;
use ember_ui::appkit::ProgressView;
use ember_ui::prelude::*;

use super::components::*;
use super::UpdaterPhase;

pub(crate) fn updates_tab(cx: &Ctx) -> Vec<View> {
    let phase = cx.deps.backend.updater_phase();
    let (g, s) = (cx.deps.backend.clone(), cx.deps.backend.clone());
    let auto = Binding::new(move || g.auto_update(), move |v| s.set_auto_update(v));
    views![
        card(views![HStack::new(views![
            VStack::new(views![
                title_text(&update_title(cx, &phase)),
                Text::new(format!("{} {}", cx.t("settings.version"), cx.deps.backend.app_version()))
                    .font(EmberType::mono(12.0))
                    .foreground(EmberColor::TEXT3),
            ])
            .alignment(HAlign::Leading)
            .spacing(4.0),
            Spacer::new(),
            update_action(cx, &phase),
        ])
        .alignment(VAlign::Center)
        .spacing(12.0)]),
        card(views![HStack::new(views![
            Text::new(cx.t("settings.autoUpdate")).font(EmberType::regular(14.0)).foreground(EmberColor::TEXT),
            Spacer::new(),
            ember_toggle(auto),
        ])]),
    ]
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
            EmberButton::new(cx.t("update.download"), move || b.update()).kind(EmberButtonKind::Primary).height(34.0).into_view()
        }
        UpdaterPhase::ReadyToInstall(_) => {
            EmberButton::new(cx.t("update.restart"), move || b.restart()).kind(EmberButtonKind::Primary).height(34.0).into_view()
        }
        UpdaterPhase::Checking | UpdaterPhase::Downloading(_) | UpdaterPhase::Installing => {
            ProgressView::spinner().control_size(ControlSize::Small)
        }
        UpdaterPhase::Idle | UpdaterPhase::UpToDate(_) | UpdaterPhase::Failed(_) => {
            EmberButton::new(cx.t("settings.checkUpdates"), move || b.check_now())
                .kind(EmberButtonKind::Secondary)
                .height(34.0)
                .into_view()
        }
    }
}
