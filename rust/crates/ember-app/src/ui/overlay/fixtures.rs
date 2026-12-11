//! Fixed overlay feed used by the smoke snapshots and the visual-diff catalog (mirrors
//! `rust/tools/swiftui-ref/Sources/CasesOverlay.swift`).

use std::rc::Rc;

use ember_summary::Phase;
use ember_summary::live_context::LiveContext;
use ember_summary::live_engine::LiveContextEntry;

use super::OverlayFeed;

pub fn entries() -> Vec<LiveContextEntry> {
    vec![
        LiveContextEntry {
            id: 1,
            at: 9.0,
            context: LiveContext {
                topic: "Шоу на ютубе".into(),
                points: vec![
                    "Шоу вытеснили **простое** общение".into(),
                    "Зрители устали от монтажа".into(),
                ],
                question: None,
                answer: None,
            },
        },
        LiveContextEntry {
            id: 2,
            at: 95.0,
            context: LiveContext {
                topic: "Интервью на вписке".into(),
                points: vec!["Пять миллионов просмотров".into()],
                question: Some("как это возможно при блокировке?".into()),
                answer: Some("Сослаться на `VPN` и зеркала".into()),
            },
        },
    ]
}

pub fn feed(phase: Phase) -> OverlayFeed {
    let entries = if phase == Phase::Active {
        entries()
    } else {
        Vec::new()
    };
    OverlayFeed::new(phase, entries)
}

/// The four card/pill states rendered by the smoke run and the visual-diff catalog:
/// `(name, collapsed, feed)`.
pub fn states() -> Vec<(&'static str, bool, OverlayFeed)> {
    vec![
        ("pill", true, feed(Phase::Waiting)),
        ("waiting", false, feed(Phase::Waiting)),
        ("active", false, feed(Phase::Active)),
        ("degraded", false, feed(Phase::Degraded)),
    ]
}

/// The overlay view of a fixture state (no-op ✕).
pub fn state_view(name: &str) -> ember_ui::View {
    let (_, collapsed, feed) = states()
        .into_iter()
        .find(|(n, _, _)| *n == name)
        .expect("unknown overlay fixture state");
    let ui = super::OverlayUi::new();
    ember_ui::without_animation(|| ui.collapsed.set(collapsed));
    super::live_context_overlay_view(&ui, feed, Rc::new(|| {}))
}
