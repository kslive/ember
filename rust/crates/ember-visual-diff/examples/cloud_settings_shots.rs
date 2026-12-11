//! Offscreen renders of the 2.0 cloud section («Где делать саммари», owner: CloudLLM): the
//! Summary tab of Settings with fixture backends, ru/en × light/dark × every state.
//!
//! EMBER_DEFAULTS_SUITE=<isolated suite> \
//! cargo run -p ember-visual-diff --features screens --example cloud_settings_shots -- <outdir>

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use ember_app::ui::settings::preview::{preview_deps, PreviewBackend};
use ember_app::ui::settings::{settings_view_with, CloudKeyError, CloudPreview, SettingsPreview, SettingsTab};
use ember_core::{AppLanguage, CloudProvider, CloudRegion, LocaleManager, SettingsStore, SummaryEngine};
use ember_design::tokens::EmberFonts;
use ember_ui::prelude::*;
use ember_ui::snapshot::{snapshot, SnapshotOptions};

const W: f64 = 900.0;
const H: f64 = 560.0;

struct State {
    name: &'static str,
    engine: Option<SummaryEngine>,
    keys: Vec<CloudProvider>,
    models: Vec<(CloudProvider, Vec<&'static str>)>,
    region: CloudRegion,
    form: Option<(CloudProvider, &'static str, Option<CloudKeyError>)>,
}

fn states() -> Vec<State> {
    use CloudProvider::{DeepSeek, Glm};
    let glm_models = vec!["glm-5.3-flash", "glm-5.3-flashx", "glm-5.4", "glm-5.3"];
    vec![
        State { name: "local", engine: Some(SummaryEngine::Local), keys: vec![], models: vec![], region: CloudRegion::Global, form: None },
        State { name: "glm_empty", engine: Some(SummaryEngine::Cloud(Glm)), keys: vec![], models: vec![], region: CloudRegion::Global, form: None },
        State {
            name: "glm_invalid",
            engine: Some(SummaryEngine::Cloud(Glm)),
            keys: vec![],
            models: vec![],
            region: CloudRegion::Global,
            form: Some((Glm, "1f2e3d4c.bad", Some(CloudKeyError::Invalid))),
        },
        State {
            name: "glm_unreachable",
            engine: Some(SummaryEngine::Cloud(Glm)),
            keys: vec![],
            models: vec![],
            region: CloudRegion::Global,
            form: Some((Glm, "1f2e3d4c.key", Some(CloudKeyError::Unreachable))),
        },
        State {
            name: "glm_active",
            engine: Some(SummaryEngine::Cloud(Glm)),
            keys: vec![Glm],
            models: vec![(Glm, glm_models.clone())],
            region: CloudRegion::Global,
            form: None,
        },
        State {
            name: "glm_active_china",
            engine: Some(SummaryEngine::Cloud(Glm)),
            keys: vec![Glm],
            models: vec![(Glm, glm_models)],
            region: CloudRegion::China,
            form: None,
        },
        State { name: "glm_offline", engine: Some(SummaryEngine::Cloud(Glm)), keys: vec![Glm], models: vec![], region: CloudRegion::Global, form: None },
        // 1.x user: nothing stored, a DeepSeek key → DeepSeek shown as active with zero action.
        State {
            name: "deepseek_legacy",
            engine: None,
            keys: vec![DeepSeek],
            models: vec![(DeepSeek, vec!["deepseek-chat", "deepseek-reasoner"])],
            region: CloudRegion::Global,
            form: None,
        },
    ]
}

fn view(lang: AppLanguage, scheme: ColorScheme, st: &State) -> View {
    let fx = PreviewBackend {
        keys: RefCell::new(st.keys.iter().map(|p| (*p, "fixture-key".to_string())).collect()),
        models: st.models.iter().map(|(p, m)| (*p, m.iter().map(|s| s.to_string()).collect())).collect::<HashMap<_, _>>(),
        region: st.region,
        ..Default::default()
    };
    let (engine, region) = (st.engine, st.region);
    let deps = preview_deps(lang, scheme, fx, move |s: &mut SettingsStore| {
        if let Some(e) = engine {
            s.set_summary_engine(e);
        }
        s.set_cloud_region(CloudProvider::Glm, region);
    });
    let preview = SettingsPreview {
        tab: Some(SettingsTab::Summary),
        cloud: st.form.map(|(provider, draft, error)| CloudPreview { provider, draft: draft.into(), error }),
        ..Default::default()
    };
    let bg = if scheme == ColorScheme::Dark { Color::hex("#0E0E10") } else { Color::hex("#FAF9F7") };
    settings_view_with(&deps, preview).frame(FrameSpec::fixed(W, H).alignment(Alignment::TOP_LEADING)).background(bg)
}

fn main() {
    assert!(std::env::var_os("EMBER_DEFAULTS_SUITE").is_some(), "run with EMBER_DEFAULTS_SUITE=<isolated suite>");
    let out = PathBuf::from(std::env::args().nth(1).expect("usage: cloud_settings_shots <outdir>"));
    std::fs::create_dir_all(&out).unwrap();
    EmberFonts::register().expect("fonts");
    for lang in [AppLanguage::Ru, AppLanguage::En] {
        ember_core::prefs::standard().set_string(LocaleManager::STORAGE_KEY, lang.raw_value());
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for st in states() {
                let opts = SnapshotOptions { proposal: Some(Size::new(W, H)), scale: 2.0, color_scheme: scheme, time: None };
                let img = snapshot(view(lang, scheme, &st), &opts).expect("snapshot");
                let s = img.unpremultiplied();
                let path = out.join(format!(
                    "cloud_{}_{}_{}.png",
                    st.name,
                    lang.raw_value(),
                    if scheme == ColorScheme::Dark { "dark" } else { "light" }
                ));
                let file = std::fs::File::create(&path).unwrap();
                let mut enc = png::Encoder::new(std::io::BufWriter::new(file), s.width, s.height);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&s.data).unwrap();
                println!("{}", path.display());
            }
        }
    }
}
