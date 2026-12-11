//! First launch of Ember 2.0 over Ember 1.7.1 data (specs/08 §1, §3, §8.13-18), on a sandbox
//! copy. `CFFIXED_USER_HOME` redirects `~`, so the flavor's own path derivation runs unchanged:
//! under `--features prod` the data root is `<home>/Library/Application Support/Ember` and MLX
//! weights live in `<home>/Library/Caches/models` (the Swift locations); without it "Ember RS".
//! Defaults go to the `com.kslff.ember.rs.MigrationReview-tests` suite, never `com.kslff.ember`.
//!
//! Each "launch" runs the one-time steps in `lifecycle::launch` order: `Services::system`'s
//! `MeetingStore::new` + `TranscriptionService::new` (Whisper cleanup), the Chinese removal,
//! `LocaleManager`, `SettingsStore`, `UpdaterService` (What's New; sandboxed host, unreachable
//! feed, checks pushed out of the test's lifetime), `TemplateStore` (seeding) and `AppModel`
//! boot (demo purge, launch-at-login default) with service doubles. Scenarios: fresh install
//! (+ relaunch after onboarding), then a 1.7.1 user (+ relaunch).
//!
//! `EMBER_LEGACY_TEMPLATES=<dir>` (zh/en/ru folders of the 1.7.1 starter files written by Swift,
//! see `ember_core::chinese_removal` tests) makes the 1.7.1 user's zh templates the real ones.
//!
//! Run: `cargo test -p ember-app --test first_launch_ota [--features prod]`.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ember_app::model::AppModel;
use ember_app::services::Services;
use ember_asr::TranscriptionService;
use ember_asr::migration::WHISPER_REMOVED_KEY;
use ember_core::{
    AppLanguage, CloudProvider, GigaAMFiles, LocaleManager, Meeting, MeetingSummary, ModelDownloadState, SettingsStore,
    SummaryCatalog, SummaryEngine, SummaryTemplates, TranscriptSegment, TranscriptSource, TranscriptionCatalog, chinese_removal,
    keys,
};
use ember_platform::flavor::{Flavor, identity};
use ember_platform::{paths, prefs};
use ember_store::secret_store::{Keychain, SecretStore};
use ember_store::{MeetingStore, TemplateStore};
use ember_updater::{UpdateEngine, UpdaterHost, UpdaterService, UpdaterTimings, WhatsNew};
use objc2::MainThreadMarker;
use support::*;

const SUITE: &str = "com.kslff.ember.rs.MigrationReview-tests";
const VERSION: &str = "2.0.0";
const MLX_REPO: &str = "mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510";
const T: Duration = Duration::from_secs(10);

fn d() -> &'static prefs::Defaults {
    prefs::standard()
}

// ----- sandbox -----------------------------------------------------------------------------

fn isolate() -> PathBuf {
    let home = std::env::temp_dir().join(format!("ember-first-launch-ota-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    // SAFETY: first statement of `main`, single-threaded, before any Foundation call.
    unsafe {
        std::env::set_var("CFFIXED_USER_HOME", &home);
        std::env::set_var("EMBER_DEFAULTS_SUITE", SUITE);
    }
    let id = identity();
    // Non-creating check first: nothing may be created outside the sandbox.
    assert!(paths::app_support_of(id).starts_with(&home), "home isolation failed");
    assert_eq!(d().domain(), SUITE);
    let support = paths::app_support();
    assert!(support.starts_with(&home), "{}", support.display());
    assert!(support.ends_with(Path::new("Library/Application Support").join(id.dir_name)), "{}", support.display());
    let mlx = paths::mlx_models_root();
    assert!(mlx.starts_with(&home));
    match id.flavor {
        Flavor::Prod => {
            assert_eq!((id.bundle_id, id.dir_name), ("com.kslff.ember", "Ember"));
            assert!(mlx.ends_with("Library/Caches/models"), "{}", mlx.display());
            assert!(id.updater_enabled && id.register_login_item_on_first_launch);
        }
        Flavor::Dev => {
            assert_eq!((id.bundle_id, id.dir_name), ("com.kslff.ember.rs", "Ember RS"));
            assert!(mlx.ends_with("Library/Caches/Ember RS/models"), "{}", mlx.display());
        }
    }
    assert_eq!(paths::db_path(), support.join("ember.sqlite"));
    assert_eq!(paths::templates_dir(), support.join("Templates"));
    assert_eq!(SummaryTemplates::folder(), support.join("Templates"));
    clear_defaults();
    home
}

fn clear_defaults() {
    for k in prefs::persistent_domain_keys(SUITE) {
        d().remove(&k);
    }
    d().synchronize();
    assert!(prefs::persistent_domain_keys(SUITE).is_empty());
}

fn wipe(home: &Path) {
    let _ = fs::remove_dir_all(paths::app_support());
    let _ = fs::remove_dir_all(home.join("Library/Caches"));
    clear_defaults();
}

/// Every file / symlink under `root` → (size, content hash for files up to 1 MB). Skips the
/// defaults plists (flushed by cfprefsd at its own pace) and the fake recorder's folder.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u64, u64)> {
    fn walk(root: &Path, p: &Path, out: &mut BTreeMap<PathBuf, (u64, u64)>) {
        let Ok(rd) = fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let rel = e.path().strip_prefix(root).unwrap().to_owned();
            if rel.starts_with("Library/Preferences") || rel.starts_with("rec") {
                continue;
            }
            let m = fs::symlink_metadata(e.path()).unwrap();
            if m.is_dir() {
                walk(root, &e.path(), out);
                continue;
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            if m.is_file() && m.len() <= 1 << 20 {
                fs::read(e.path()).unwrap().hash(&mut h);
            }
            out.insert(rel, (m.len(), h.finish()));
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn sparse(path: &Path, len: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create(path).unwrap().set_len(len).unwrap();
}

// ----- doubles -----------------------------------------------------------------------------

/// Updater host over the test defaults suite; bundle path in the sandbox; version 2.0.0.
struct Host {
    bundle: String,
}

impl UpdaterHost for Host {
    fn bool(&self, key: &str) -> Option<bool> {
        d().bool(key)
    }
    fn set_bool(&self, key: &str, v: bool) {
        d().set_bool(key, v)
    }
    fn string(&self, key: &str) -> Option<String> {
        d().string(key)
    }
    fn set_string(&self, key: &str, v: &str) {
        d().set_string(key, v)
    }
    fn date(&self, key: &str) -> Option<SystemTime> {
        d().date(key)
    }
    fn set_date(&self, key: &str, v: SystemTime) {
        d().set_date(key, v)
    }
    fn remove(&self, key: &str) {
        d().remove(key)
    }
    fn resolved_bundle_path(&self) -> String {
        self.bundle.clone()
    }
    fn current_version(&self) -> String {
        VERSION.into()
    }
    fn notify(&self, title: &str, _body: &str) {
        panic!("unexpected update notification {title}");
    }
    fn localized(&self, key: &str) -> String {
        key.into()
    }
    fn terminate(&self) {
        panic!("terminate during first launch");
    }
    fn apply_on_quit(&self, _: &str, _: &str, _: bool) {
        panic!("apply_on_quit during first launch");
    }
}

struct NoKeychain;
impl Keychain for NoKeychain {
    fn read(&self, _: &str, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn delete(&self, _: &str, _: &str) {}
}

/// The app's secret store configuration (flavor dir / salt / service) minus the login keychain.
fn secrets() -> SecretStore {
    let id = identity();
    SecretStore::new(paths::secrets_dir(), id.secret_salt, id.keychain_service, d(), Box::new(NoKeychain))
}

// ----- one launch --------------------------------------------------------------------------

struct Launched {
    asr: Arc<TranscriptionService>,
    language: AppLanguage,
    updater: UpdaterService,
    _templates: Rc<TemplateStore>,
    model: Rc<AppModel>,
    journal: Journal,
}

fn launch(mtm: MainThreadMarker, home: &Path) -> Launched {
    // `Services::system()` (evaluated before `launch_with`'s body).
    let store = MeetingStore::new();
    let asr = Arc::new(TranscriptionService::new());
    // `launch_with`.
    chinese_removal::run();
    let language = LocaleManager::new(None).language;
    let _settings = SettingsStore::new();
    let engine = UpdateEngine::with_feed("http://127.0.0.1:9/releases", home.join("update-staging"));
    let timings = UpdaterTimings { background_interval: Duration::from_secs(3600), cold_launch_delay: Duration::from_secs(3600) };
    let host = Arc::new(Host { bundle: home.join("Applications/Ember.app").to_string_lossy().into_owned() });
    let updater = UpdaterService::new(host, engine, timings, Arc::new(|_| {}));
    let templates = TemplateStore::new(mtm);
    let journal = Journal::default();
    let services = Services {
        store,
        recorder: SyntheticRecorder::new(journal.clone(), home.join("rec"), tone(0.1), tone(0.1), 1.0),
        asr: FakeAsr::new(journal.clone()),
        summary: FakeSummary::new(journal.clone()),
        call_detect: FakeCallDetect::new(journal.clone()),
        live_context: Arc::new(FakeLiveContext { journal: journal.clone() }),
        platform: FakePlatform::new(journal.clone()),
    };
    let model = AppModel::new(services);
    Launched { asr, language, updater, _templates: templates, model, journal }
}

/// What's New after the launch-time decision settled.
fn settled_whats_new(l: &Launched, expect_some: bool) -> Option<WhatsNew> {
    if expect_some {
        assert!(pump_until(T, || l.updater.whats_new().is_some()), "What's New never appeared");
    } else {
        pump_for(Duration::from_millis(400));
    }
    l.updater.whats_new()
}

fn has_key(s: &SecretStore) -> impl Fn(CloudProvider) -> bool + '_ {
    move |p| s.get(p.account()).is_some()
}

fn migration_ids() -> Vec<String> {
    ember_store::meeting_store::MIGRATIONS.iter().map(|(id, _)| id.to_string()).collect()
}

// ----- scenarios ---------------------------------------------------------------------------

fn fresh_install(mtm: MainThreadMarker, home: &Path) {
    let support = paths::app_support();
    let l = launch(mtm, home);

    // 1. Whisper: nothing to migrate; flag set, selection left to onboarding (resolves TinyASR).
    assert_eq!(d().bool(WHISPER_REMOVED_KEY), Some(true));
    assert_eq!(d().string(SettingsStore::WHISPER_KEY), None);
    assert_eq!(SettingsStore::current_whisper_model_id(), TranscriptionCatalog::TINY_ASR_ID);
    assert!(!l.asr.is_downloading(), "no download before onboarding");
    // 2. Chinese: guard only; language from the system (never zh).
    assert_eq!(d().bool(chinese_removal::GUARD_KEY), Some(true));
    assert!(matches!(l.language, AppLanguage::En | AppLanguage::Ru));
    assert_eq!(d().string(keys::LANGUAGE).as_deref(), Some(l.language.raw_value()));
    assert_eq!(d().string(keys::TINY_ASR_LANGUAGE), None);
    // 3. What's New: never on a fresh install; the version is recorded as announced.
    assert!(pump_until(T, || d().string(keys::UPDATE_LAST_ANNOUNCED).as_deref() == Some(VERSION)));
    assert!(settled_whats_new(&l, false).is_none());
    // 4. Cloud: no key → local; GLM / engine keys absent; new-install summary default.
    let s = secrets();
    assert_eq!(SettingsStore::active_cloud_provider(has_key(&s)), None);
    assert_eq!(SettingsStore::new().summary_engine(has_key(&s)), SummaryEngine::Local);
    for k in [keys::SUMMARY_ENGINE, keys::GLM_MODEL, keys::GLM_REGION, keys::DEEPSEEK_MODEL] {
        assert_eq!(d().string(k), None, "{k}");
    }
    assert_eq!(SettingsStore::current_summary_model_id(), SummaryCatalog::DEFAULT_ID);
    // 5. One-shots: templates seeded in the UI language, demo purge + login item default once.
    for b in SummaryTemplates::builtins() {
        let v = b.variant(l.language);
        let got = fs::read_to_string(support.join("Templates").join(b.file)).unwrap();
        assert_eq!(got, SummaryTemplates::file_content(v.name, v.description, v.body), "{}", b.file);
    }
    assert_eq!(d().bool(SummaryTemplates::EVER_SEEDED_KEY), Some(true));
    assert_eq!(d().string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some(l.language.raw_value()));
    assert_eq!(d().i64(SummaryTemplates::TEMPLATES_VERSION_KEY), Some(5));
    assert_eq!(d().bool(keys::PURGED_DEMO), Some(true));
    assert_eq!(d().bool(keys::LAUNCH_AT_LOGIN_DEFAULTED), Some(true));
    assert_eq!(l.journal.contains("login_item true"), identity().register_login_item_on_first_launch);
    let db = MeetingStore::open_at(&paths::db_path());
    assert!(!db.persistence_degraded());
    assert_eq!(db.applied_migrations(), migration_ids());
    drop(db);
    drop(l);

    // Onboarding finished; relaunch: no showcase, no one-shot repeats.
    d().set_bool(keys::ONBOARDED, true);
    d().set_string(SettingsStore::WHISPER_KEY, TranscriptionCatalog::GIGAAM_ID);
    let before = snapshot(home);
    let l = launch(mtm, home);
    assert!(settled_whats_new(&l, false).is_none());
    assert_eq!(d().string(keys::UPDATE_LAST_ANNOUNCED).as_deref(), Some(VERSION));
    assert!(!l.journal.contains("login_item"));
    assert_eq!(d().string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::GIGAAM_ID));
    assert_eq!(snapshot(home), before, "second launch changes nothing on disk");
    drop(l);
}

/// `~/Library/Application Support/Ember` + defaults of a 1.7.1 user with the zh UI on
/// Whisper Large V3 Turbo, a DeepSeek key and MLX weights in `~/Library/Caches/models`.
/// Returns the meeting id and whether the zh templates are Swift's real files.
fn seed_1_7_1(home: &Path) -> (String, bool) {
    let support = paths::app_support();
    // Defaults with the types observed on the real machine (specs/08 §3).
    let p = d();
    p.set_string("NSWindow Frame main", "100 100 1100 720 0 0 1512 944 ");
    p.set_string("ember.accent", "ember");
    p.set_bool("ember.calendarTitles", false);
    p.set_string("ember.deepseekModel", "deepseek-chat");
    p.set_bool("ember.deferredProcessing", false);
    p.set_string("ember.exportFolder", &home.join("Documents/Meetings").to_string_lossy());
    p.set_string("ember.language", "zh");
    p.set_bool("ember.launchAtLoginDefaulted", true);
    p.set_bool("ember.liveOverlay", true);
    p.set_bool("ember.notifyOnStart", true);
    p.set_bool("ember.onboarded", true);
    p.set_bool("ember.purgedDemo", true);
    p.set_bool("ember.seededStarterTemplates.v1", true);
    p.set_f64("ember.sidebarWidth", 266.0);
    p.set_string("ember.summaryModel", "qwen3:4b-2507");
    p.set_string("ember.templatesLanguage", "zh");
    p.set_i64("ember.templatesVersion", 5);
    p.set_string("ember.tinyASRLanguage", "interface");
    p.set_string("ember.update.lastAnnounced", "1.7.1");
    p.set_date("ember.update.lastCheck", SystemTime::now() - Duration::from_secs(600));
    p.set_string("ember.whisperModel", "openai_whisper-large-v3_turbo");

    // ember.sqlite: the store's own (= GRDB 1.7.1) schema with data; a demo- row survives
    // because the purge already ran under 1.7.1.
    let mut db = MeetingStore::open_at(&paths::db_path());
    let m = Meeting::new("Weekly sync");
    db.upsert(&m);
    db.save_transcript(&m.id, &[
        TranscriptSegment::new(&m.id, "привет", 0.0, 1.5, TranscriptSource::Mic),
        TranscriptSegment::new(&m.id, "hello", 1.5, 3.0, TranscriptSource::System),
    ]);
    db.save_summary(&m.id, &MeetingSummary {
        tldr: String::new(),
        decisions: vec![],
        tasks: vec![],
        markdown: "# 周会\n- 决定".into(),
        edited_at: None,
    });
    let mut demo = Meeting::new("Demo");
    demo.id = "demo-1".into();
    db.upsert(&demo);
    assert_eq!(db.applied_migrations(), migration_ids());
    drop(db);

    assert!(secrets().set("sk-1234567890abcdef1234567890abcdef", CloudProvider::DeepSeek.account()));

    // Templates seeded in zh by 1.7.1 + a custom one.
    let legacy = std::env::var_os("EMBER_LEGACY_TEMPLATES").map(PathBuf::from);
    for b in SummaryTemplates::builtins() {
        let dst = support.join("Templates").join(b.file);
        match &legacy {
            Some(src) => {
                fs::create_dir_all(dst.parent().unwrap()).unwrap();
                fs::copy(src.join("zh").join(b.file), &dst).unwrap();
            }
            None => write(&dst, SummaryTemplates::file_content(&format!("我的 {}", b.file), "自定义", "# 标题")),
        }
    }
    write(&support.join("Templates/My notes.md"), "---\nname: Мои заметки\ndescription: x\n---\n\nbody");

    // Models (specs/08 §1): GigaAM, TinyASR at the 1.7.1 byte sizes, WhisperKit + tokenizer.
    for n in GigaAMFiles::NAMES {
        write(&support.join("models/gigaam/gigaam-v3-rnnt").join(n), b"onnx");
    }
    let tiny = support.join("models/tinyasr/tinyasr-en-ru-uk");
    for a in ember_asr::tinyasr::assets() {
        sparse(&tiny.join(&a.name), a.installed_bytes.unwrap());
        if a.executable {
            fs::set_permissions(tiny.join(&a.name), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let wk = support.join("models/argmaxinc/whisperkit-coreml");
    sparse(&wk.join("openai_whisper-large-v3_turbo/AudioEncoder.mlmodelc/weights/weight.bin"), 1_200_000_000);
    write(&wk.join("openai_whisper-large-v3_turbo/config.json"), b"{}");
    sparse(&wk.join(".cache/huggingface/download/openai_whisper-large-v3_turbo/TextDecoder.mlmodelc/x.incomplete"), 4096);
    write(&support.join("models/openai/whisper-large-v3/tokenizer.json"), b"{}");
    // MLX summary weights, shared `~/Library/Caches/models` in prod.
    let mlx = paths::mlx_model_dir(MLX_REPO);
    sparse(&mlx.join("model.safetensors"), 2_200_000_000);
    write(&mlx.join("config.json"), b"{}");
    write(&support.join("live.log"), b"12:00:00.000 x\n");
    (m.id, legacy.is_some())
}

fn upgrade_from_1_7_1(mtm: MainThreadMarker, home: &Path) {
    let support = paths::app_support();
    let (meeting_id, real_zh) = seed_1_7_1(home);
    let db_before = fs::read(paths::db_path()).unwrap();
    let before = snapshot(home);
    let tiny_dir = support.join("models/tinyasr/tinyasr-en-ru-uk");
    assert!(ember_asr::tinyasr::installed(&tiny_dir), "1.7.1 TinyASR files count as installed");

    let l = launch(mtm, home);

    // 1. Whisper → TinyASR (installed → no download); only Whisper files are gone.
    assert_eq!(d().string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::TINY_ASR_ID));
    assert_eq!(d().bool(WHISPER_REMOVED_KEY), Some(true));
    assert!(!support.join("models/argmaxinc").exists() && !support.join("models/openai").exists());
    let states = l.asr.states();
    for id in [TranscriptionCatalog::TINY_ASR_ID, TranscriptionCatalog::GIGAAM_ID] {
        assert_eq!(states.get(id), Some(&ModelDownloadState::Ready), "{id}");
    }
    assert!(!l.asr.is_downloading());
    // 2. zh → en; TinyASR keeps auto-detect; templates.
    assert_eq!(l.language, AppLanguage::En);
    assert_eq!(d().string(keys::LANGUAGE).as_deref(), Some("en"));
    assert_eq!(d().string(keys::TINY_ASR_LANGUAGE).as_deref(), Some("auto"));
    assert_eq!(d().string(SummaryTemplates::SEEDED_LANGUAGE_KEY).as_deref(), Some("en"));
    assert_eq!(d().i64(SummaryTemplates::TEMPLATES_VERSION_KEY), Some(5));
    for b in SummaryTemplates::builtins() {
        let got = fs::read_to_string(support.join("Templates").join(b.file)).unwrap();
        if real_zh {
            let v = b.variant(AppLanguage::En);
            assert_eq!(got, SummaryTemplates::file_content(v.name, v.description, v.body), "{} re-seeded", b.file);
        } else {
            assert!(got.contains("我的"), "{}: user-edited zh starter kept", b.file);
        }
    }
    // 3. What's New: the built-in 2.0 showcase, recorded only on dismiss.
    let wn = settled_whats_new(&l, true).unwrap();
    assert!(wn.showcase && wn.body.is_empty() && wn.version == VERSION, "{wn:?}");
    assert_eq!(d().string(keys::UPDATE_LAST_ANNOUNCED).as_deref(), Some("1.7.1"));
    l.updater.dismiss_whats_new();
    assert_eq!(d().string(keys::UPDATE_LAST_ANNOUNCED).as_deref(), Some(VERSION));
    // 4. Cloud: the DeepSeek key (prod salt / Secrets dir) keeps DeepSeek with the 1.x model.
    let s = secrets();
    assert_eq!(SettingsStore::active_cloud_provider(has_key(&s)), Some(CloudProvider::DeepSeek));
    assert_eq!(SettingsStore::new().summary_engine(has_key(&s)), SummaryEngine::Cloud(CloudProvider::DeepSeek));
    assert_eq!(SettingsStore::cloud_model_id(CloudProvider::DeepSeek).as_deref(), Some("deepseek-chat"));
    for k in [keys::SUMMARY_ENGINE, keys::GLM_MODEL, keys::GLM_REGION] {
        assert_eq!(d().string(k), None, "{k} not written");
    }
    assert_eq!(SettingsStore::current_summary_model_id(), "qwen3:4b-2507");
    let spec = SummaryCatalog::spec("qwen3:4b-2507").unwrap();
    assert_eq!(spec.repo_id, MLX_REPO);
    if identity().flavor == Flavor::Prod {
        assert_eq!(paths::mlx_model_dir(spec.repo_id), home.join("Library/Caches/models").join(MLX_REPO));
    }
    // 5. DB untouched (5 GRDB rows, no new migration, demo row kept), one-shots not repeated.
    assert_eq!(fs::read(paths::db_path()).unwrap(), db_before, "opening must not modify ember.sqlite");
    assert_eq!(l.model.meetings().len(), 2);
    let db = MeetingStore::open_at(&paths::db_path());
    assert_eq!(db.applied_migrations(), migration_ids());
    assert_eq!(db.transcript(&meeting_id).len(), 2);
    assert_eq!(db.summary(&meeting_id).unwrap().markdown, "# 周会\n- 决定");
    drop(db);
    assert!(!l.journal.contains("login_item"), "launch-at-login was defaulted by 1.7.1");
    // Disk: exactly the Whisper files went away (and the re-seeded starters changed).
    let after = snapshot(home);
    let whisper = |p: &Path| p.starts_with(support.strip_prefix(home).unwrap().join("models/argmaxinc"))
        || p.starts_with(support.strip_prefix(home).unwrap().join("models/openai"));
    let reseeded = |p: &Path| {
        real_zh && SummaryTemplates::builtins().iter().any(|b| p == support.strip_prefix(home).unwrap().join("Templates").join(b.file))
    };
    let kept: BTreeMap<_, _> = before.iter().filter(|(p, _)| !whisper(p) && !reseeded(p)).map(|(p, v)| (p.clone(), *v)).collect();
    let after_kept: BTreeMap<_, _> = after.iter().filter(|(p, _)| !reseeded(p)).map(|(p, v)| (p.clone(), *v)).collect();
    assert_eq!(after_kept, kept);
    assert!(before.keys().any(|p| whisper(p)));
    drop(l);

    // Second launch: every migration is a no-op, no showcase.
    let before = snapshot(home);
    let defaults_before: Vec<_> = prefs::persistent_domain_keys(SUITE);
    let l = launch(mtm, home);
    assert!(settled_whats_new(&l, false).is_none());
    assert_eq!(l.language, AppLanguage::En);
    assert_eq!(snapshot(home), before, "second launch changes nothing on disk");
    assert_eq!(prefs::persistent_domain_keys(SUITE), defaults_before);
    assert_eq!(d().string(keys::UPDATE_LAST_ANNOUNCED).as_deref(), Some(VERSION));
    drop(l);
}

/// Intel Mac (`hw.optional.arm64` absent; TinyASR's helper is arm64-only): a fresh install resolves
/// to GigaAM, and a 1.7.1 Whisper user is switched to GigaAM with its download started right away
/// (TinyASR is never downloaded or auto-started, even with its 1.7.1 files on disk).
fn intel_mac(mtm: MainThreadMarker, home: &Path) {
    ember_platform::hw::with_apple_silicon(false, || {
        let l = launch(mtm, home);
        assert_eq!(d().string(SettingsStore::WHISPER_KEY), None);
        assert_eq!(SettingsStore::current_whisper_model_id(), TranscriptionCatalog::GIGAAM_ID);
        assert!(!l.asr.is_downloading(), "no download before onboarding");
        drop(l);
        wipe(home);

        let support = paths::app_support();
        seed_1_7_1(home);
        let _ = fs::remove_dir_all(support.join("models/gigaam"));
        let l = launch(mtm, home);
        assert_eq!(d().string(SettingsStore::WHISPER_KEY).as_deref(), Some(TranscriptionCatalog::GIGAAM_ID));
        assert_eq!(d().bool(WHISPER_REMOVED_KEY), Some(true));
        assert!(!support.join("models/argmaxinc").exists() && !support.join("models/openai").exists());
        let states = l.asr.states();
        assert!(
            matches!(states.get(TranscriptionCatalog::GIGAAM_ID), Some(ModelDownloadState::Downloading(_) | ModelDownloadState::Failed(_))),
            "GigaAM download started: {states:?}"
        );
        assert_eq!(states.get(TranscriptionCatalog::TINY_ASR_ID), Some(&ModelDownloadState::Ready), "1.7.1 files left as they are");
        l.asr.cancel_all_downloads();
        assert!(pump_until(T, || !l.asr.is_downloading()));
        assert!(matches!(l.asr.states().get(TranscriptionCatalog::TINY_ASR_ID), Some(ModelDownloadState::Ready)));
        drop(l);
    });
}

fn main() {
    let home = isolate();
    let mtm = MainThreadMarker::new().expect("main thread");
    // The Apple Silicon paths are pinned so the scenarios do not depend on the build machine.
    ember_platform::hw::with_apple_silicon(true, || {
        fresh_install(mtm, &home);
        println!("first_launch_ota: fresh install ok");
        wipe(&home);
        upgrade_from_1_7_1(mtm, &home);
        println!("first_launch_ota: 1.7.1 upgrade ok");
    });
    wipe(&home);
    intel_mac(mtm, &home);
    println!("first_launch_ota: Intel Mac (GigaAM instead of TinyASR) ok");
    clear_defaults();
    let _ = fs::remove_dir_all(&home);
    println!("first_launch_ota: ok ({:?}, {})", identity().flavor, identity().dir_name);
}
