//! Sandboxed end-to-end OTA: local fake GitHub feed (HTTP on 127.0.0.1), dummy `.app` bundles
//! in the cargo tmp dir, in-memory defaults. Never touches /Applications or a real defaults domain.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use ember_updater::engine::{self, sha256_hex_of_file, spawn_swap_helper, swap_script};
use ember_updater::{UpdateEngine, UpdaterEvent, UpdaterHost, UpdaterPhase, UpdaterService, UpdaterTimings, WhatsNew, keys};

// ---------- fake feed ----------

type Routes = Arc<Mutex<HashMap<String, (u16, Vec<u8>)>>>;

fn serve() -> (String, Routes) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes: Routes = Arc::default();
    let r = routes.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let r = r.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let mut ua = String::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                    if h.to_ascii_lowercase().starts_with("user-agent:") {
                        ua = h[11..].trim().to_string();
                    }
                }
                let (status, body) = if ua != "Ember-Updater" {
                    (400, b"bad UA".to_vec())
                } else {
                    r.lock().unwrap().get(&path).cloned().unwrap_or((404, b"{}".to_vec()))
                };
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    (base, routes)
}

// ---------- sandbox ----------

/// Sandboxes live in the system temp dir, which Spotlight does not index: fake `Ember.app`
/// bundles under the cargo target dir were indexed and registered with LaunchServices,
/// flooding Spotlight with "Ember" apps. Sandboxes left behind by finished test processes
/// are swept on the next run.
fn sandbox(name: &str) -> PathBuf {
    let tmp = std::env::temp_dir();
    sweep_dead_sandboxes(&tmp);
    let d = tmp.join(format!("updater-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // canonical (no /private strip) so assertions compare equal to resolved paths
    PathBuf::from(ember_updater::resolving_symlinks_in_path(&d.to_string_lossy()))
}

fn sweep_dead_sandboxes(tmp: &Path) {
    let Ok(entries) = std::fs::read_dir(tmp) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("updater-e2e-") else { continue };
        let Some(pid) = rest.rsplit('-').next().and_then(|p| p.parse::<i32>().ok()) else { continue };
        // SAFETY: kill with signal 0 only probes whether the process exists.
        let alive = pid == std::process::id() as i32 || unsafe { libc::kill(pid, 0) } == 0;
        if !alive {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn make_app(dir: &Path, version: &str) -> PathBuf {
    let app = dir.join("Ember.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key><string>{version}</string><key>CFBundleIdentifier</key><string>{}</string></dict></plist>",
            ember_platform::flavor::identity().bundle_id
        ),
    )
    .unwrap();
    std::fs::write(app.join("Contents/MacOS/Ember"), format!("#!/bin/sh\necho {version}\n")).unwrap();
    app
}

fn version_of(app: &Path) -> String {
    // empty while the helper has the bundle moved aside (polled mid-swap)
    let Ok(s) = std::fs::read_to_string(app.join("Contents/Info.plist")) else { return String::new() };
    s.split("<string>").nth(1).and_then(|t| t.split('<').next()).unwrap_or_default().to_string()
}

/// `ditto -c -k --sequesterRsrc --keepParent Ember.app Ember-<v>.zip` like package.sh.
fn make_zip(dir: &Path, version: &str) -> PathBuf {
    let src = dir.join(format!("src-{version}"));
    let app = make_app(&src, version);
    let zip = dir.join(format!("Ember-{version}.zip"));
    let st = Command::new("/usr/bin/ditto").args(["-c", "-k", "--sequesterRsrc", "--keepParent"]).arg(&app).arg(&zip).status().unwrap();
    assert!(st.success());
    zip
}

fn wait_until(timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    f()
}

/// A stand-in for the running app process (the helper waits for it to exit).
fn fake_app_process() -> Child {
    Command::new("/bin/sleep").arg("600").spawn().unwrap()
}

/// Fake `/usr/bin/open` that records its argument instead of launching anything.
fn fake_opener(dir: &Path) -> (PathBuf, PathBuf) {
    let marker = dir.join("opened.txt");
    let bin = dir.join("fake-open.sh");
    std::fs::write(&bin, format!("#!/bin/sh\necho \"$1\" >> \"{}\"\n", marker.display())).unwrap();
    Command::new("/bin/chmod").arg("+x").arg(&bin).status().unwrap();
    (bin, marker)
}

// ---------- host ----------

#[derive(Default)]
struct Defaults {
    bools: HashMap<String, bool>,
    strings: HashMap<String, String>,
    dates: HashMap<String, SystemTime>,
}

struct TestHost {
    bundle: String,
    version: String,
    defaults: Mutex<Defaults>,
    notifications: Mutex<Vec<(String, String)>>,
    terminated: Mutex<bool>,
    fake_pid: u32,
    opener: String,
    armed: Mutex<Vec<(String, String, bool)>>,
}

impl TestHost {
    fn new(bundle: &Path, version: &str, fake_pid: u32, opener: &Path) -> Arc<Self> {
        Arc::new(Self {
            bundle: bundle.to_string_lossy().into_owned(),
            version: version.into(),
            defaults: Mutex::default(),
            notifications: Mutex::default(),
            terminated: Mutex::new(false),
            fake_pid,
            opener: opener.to_string_lossy().into_owned(),
            armed: Mutex::default(),
        })
    }
}

impl UpdaterHost for TestHost {
    fn bool(&self, key: &str) -> Option<bool> {
        self.defaults.lock().unwrap().bools.get(key).copied()
    }
    fn set_bool(&self, key: &str, v: bool) {
        self.defaults.lock().unwrap().bools.insert(key.into(), v);
    }
    fn string(&self, key: &str) -> Option<String> {
        self.defaults.lock().unwrap().strings.get(key).cloned()
    }
    fn set_string(&self, key: &str, v: &str) {
        self.defaults.lock().unwrap().strings.insert(key.into(), v.into());
    }
    fn date(&self, key: &str) -> Option<SystemTime> {
        self.defaults.lock().unwrap().dates.get(key).copied()
    }
    fn set_date(&self, key: &str, v: SystemTime) {
        self.defaults.lock().unwrap().dates.insert(key.into(), v);
    }
    fn remove(&self, key: &str) {
        let mut d = self.defaults.lock().unwrap();
        d.bools.remove(key);
        d.strings.remove(key);
        d.dates.remove(key);
    }
    fn resolved_bundle_path(&self) -> String {
        ember_updater::resolving_symlinks_in_path(&self.bundle)
    }
    fn current_version(&self) -> String {
        self.version.clone()
    }
    fn notify(&self, title: &str, body: &str) {
        self.notifications.lock().unwrap().push((title.into(), body.into()));
    }
    fn localized(&self, key: &str) -> String {
        if key == "update.notify" { "Version {v} is available".into() } else { key.into() }
    }
    fn terminate(&self) {
        *self.terminated.lock().unwrap() = true;
    }
    fn apply_on_quit(&self, staged_app: &str, dest: &str, relaunch: bool) {
        self.armed.lock().unwrap().push((staged_app.into(), dest.into(), relaunch));
        spawn_swap_helper(&swap_script(staged_app, dest, self.fake_pid, relaunch, &self.opener), &[]);
    }
}

fn feed_json(base: &str, version: &str, zip_size: u64, body: &str, with_sidecar: bool) -> Vec<u8> {
    let mut assets = vec![
        format!(r#"{{"name":"Ember_{version}_aarch64.dmg","browser_download_url":"{base}/dl/x.dmg","size":1}}"#),
        format!(r#"{{"name":"Ember-{version}.zip","browser_download_url":"{base}/dl/Ember-{version}.zip","size":{zip_size}}}"#),
    ];
    if with_sidecar {
        assets.push(format!(
            r#"{{"name":"Ember-{version}.zip.sha256","browser_download_url":"{base}/dl/Ember-{version}.zip.sha256","size":65}}"#
        ));
    }
    let body = serde_json::to_string(body).unwrap();
    format!(
        r#"[{{"tag_name":"v9.9.9-rc","body":"SHA256: {h}","prerelease":true,"published_at":null,"assets":[{{"name":"a.zip","browser_download_url":"{base}/nope","size":1}}]}},
           {{"tag_name":"v{version}","body":{body},"prerelease":false,"published_at":"2026-12-01T10:00:00Z","assets":[{a}]}},
           {{"tag_name":"v1.7.1","body":"SHA256: {h}","prerelease":false,"published_at":null,"assets":[{{"name":"Ember-1.7.1.zip","browser_download_url":"{base}/old","size":1}}]}}]"#,
        h = "f".repeat(64),
        a = assets.join(",")
    )
    .into_bytes()
}

struct Rig {
    dir: PathBuf,
    routes: Routes,
    base: String,
    bundle: PathBuf,
    staging: PathBuf,
    opened: PathBuf,
    fake: Child,
    host: Arc<TestHost>,
    events: Arc<Mutex<Vec<UpdaterEvent>>>,
}

fn rig(name: &str, version_new: &str, sha_override: Option<&str>) -> Rig {
    let dir = sandbox(name);
    let (base, routes) = serve();
    let bundle = make_app(&dir.join("Applications"), "1.7.1");
    let zip = make_zip(&dir, version_new);
    let sha = sha_override.map(str::to_string).unwrap_or_else(|| sha256_hex_of_file(&zip).unwrap());
    let zip_bytes = std::fs::read(&zip).unwrap();
    {
        let mut r = routes.lock().unwrap();
        r.insert(
            "/repos/kslive/ember/releases?per_page=20".into(),
            (200, feed_json(&base, version_new, zip_bytes.len() as u64, "## 🇬🇧 English\n- new\n---\nSHA256: none", true)),
        );
        r.insert(format!("/dl/Ember-{version_new}.zip"), (200, zip_bytes));
        r.insert(format!("/dl/Ember-{version_new}.zip.sha256"), (200, format!("{sha}\n").into_bytes()));
    }
    let (opener, opened) = fake_opener(&dir);
    let fake = fake_app_process();
    let host = TestHost::new(&bundle, "1.7.1", fake.id(), &opener);
    Rig { staging: dir.join("AS/PendingUpdate"), dir, routes, base, bundle, opened, fake, host, events: Arc::default() }
}

impl Rig {
    fn service(&self, cold: Duration) -> UpdaterService {
        let engine = UpdateEngine::with_feed(format!("{}/repos/kslive/ember/releases?per_page=20", self.base), &self.staging);
        let ev = self.events.clone();
        UpdaterService::new(
            self.host.clone(),
            engine,
            UpdaterTimings { background_interval: Duration::from_secs(1800), cold_launch_delay: cold },
            Arc::new(move |e| ev.lock().unwrap().push(e)),
        )
    }
}

#[test]
fn auto_update_check_download_verify_stage_quit_swap_relaunch() {
    let mut rig = rig("auto", "1.8.0", None);
    rig.host.set_bool(keys::ONBOARDED, true);
    rig.host.set_string(keys::LAST_ANNOUNCED, "1.7.1");
    // stale leftovers from an older interrupted swap → selfHeal removes them
    std::fs::create_dir_all(rig.dir.join("Applications/Ember.app.new")).unwrap();
    let svc = rig.service(Duration::from_millis(100));
    assert!(!rig.dir.join("Applications/Ember.app.new").exists(), "selfHeal drops .new");

    assert!(wait_until(Duration::from_secs(20), || matches!(svc.phase(), UpdaterPhase::ReadyToInstall(_))), "{:?}", svc.phase());
    let events = rig.events.lock().unwrap().clone();
    assert!(events.contains(&UpdaterEvent::Phase(UpdaterPhase::Downloading(0.0))));
    assert!(events.iter().any(|e| matches!(e, UpdaterEvent::Phase(UpdaterPhase::Downloading(p)) if *p == 1.0)));
    assert!(events.contains(&UpdaterEvent::Phase(UpdaterPhase::Installing)));
    assert!(!events.contains(&UpdaterEvent::Phase(UpdaterPhase::Checking)), "silent check");
    let UpdaterPhase::ReadyToInstall(r) = svc.phase() else { unreachable!() };
    assert_eq!(r.version, "1.8.0");
    let staged = rig.staging.join("Ember.app");
    assert_eq!(rig.host.string(keys::PENDING_VERSION).as_deref(), Some("1.8.0"));
    assert_eq!(rig.host.string(keys::PENDING_PATH).as_deref(), Some(staged.to_str().unwrap()));
    assert_eq!(version_of(&staged), "1.8.0");
    assert!(rig.host.date(keys::LAST_CHECK).is_some());
    assert!(rig.host.notifications.lock().unwrap().is_empty(), "auto mode never notifies");

    svc.restart();
    assert!(*rig.host.terminated.lock().unwrap());
    assert!(rig.host.string(keys::PENDING_PATH).is_none() && rig.host.string(keys::PENDING_VERSION).is_none());
    // helper waits for the "app" to exit
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(version_of(&rig.bundle), "1.7.1", "no swap while the app runs");
    rig.fake.kill().unwrap();
    rig.fake.wait().unwrap();
    assert!(wait_until(Duration::from_secs(15), || rig.opened.exists()), "relaunch observed");
    assert_eq!(std::fs::read_to_string(&rig.opened).unwrap().trim(), rig.bundle.to_str().unwrap());
    assert_eq!(version_of(&rig.bundle), "1.8.0");
    assert!(!rig.dir.join("Applications/Ember.app.bak").exists());
    assert!(!rig.dir.join("Applications/Ember.app.new").exists());
    assert!(wait_until(Duration::from_secs(5), || !rig.staging.exists()), "PendingUpdate removed");

    // Next launch = new version: pending cleared at init, no re-offer.
    drop(svc);
    let host2 = TestHost::new(&rig.bundle, "1.8.0", 0, Path::new("/usr/bin/false"));
    host2.set_string(keys::PENDING_VERSION, "1.8.0");
    host2.set_string(keys::PENDING_PATH, "/nonexistent");
    let engine = UpdateEngine::with_feed(format!("{}/repos/kslive/ember/releases?per_page=20", rig.base), &rig.staging);
    let svc2 = UpdaterService::new(host2.clone(), engine, UpdaterTimings::default(), Arc::new(|_| {}));
    assert!(host2.string(keys::PENDING_VERSION).is_none() && host2.string(keys::PENDING_PATH).is_none());
    svc2.check_now();
    assert!(wait_until(Duration::from_secs(10), || matches!(svc2.phase(), UpdaterPhase::UpToDate(_))), "{:?}", svc2.phase());
}

#[test]
fn manual_mode_available_notifies_once_then_download_and_quit_without_relaunch() {
    let mut rig = rig("manual", "2.0.0", None);
    rig.host.set_bool(keys::AUTO_UPDATE, false);
    let svc = rig.service(Duration::from_millis(50));
    assert!(!svc.auto_update());
    assert!(wait_until(Duration::from_secs(10), || matches!(svc.phase(), UpdaterPhase::Available(_))), "{:?}", svc.phase());
    // fresh install (not onboarded) → lastAnnounced set, nothing announced
    assert!(wait_until(Duration::from_secs(5), || rig.host.string(keys::LAST_ANNOUNCED).as_deref() == Some("1.7.1")));
    assert!(svc.whats_new().is_none());
    // a second silent check is throttled; a forced one does not re-notify
    svc.check_in_background();
    svc.check_now();
    assert!(wait_until(Duration::from_secs(10), || matches!(svc.phase(), UpdaterPhase::Available(_))));
    assert_eq!(rig.host.notifications.lock().unwrap().as_slice(), [("Ember".to_string(), "Version 2.0.0 is available".to_string())]);
    assert_eq!(rig.host.string(keys::NOTIFIED).as_deref(), Some("2.0.0"));

    svc.update();
    assert!(wait_until(Duration::from_secs(20), || matches!(svc.phase(), UpdaterPhase::ReadyToInstall(_))), "{:?}", svc.phase());
    // re-check reuses the staged app
    svc.check_now();
    assert!(wait_until(Duration::from_secs(10), || matches!(svc.phase(), UpdaterPhase::ReadyToInstall(_))));

    UpdaterService::apply_pending_on_quit(&*rig.host);
    assert!(!rig.host.armed.lock().unwrap().last().unwrap().2, "relaunch == false");
    assert!(rig.host.string(keys::PENDING_PATH).is_none());
    rig.fake.kill().unwrap();
    rig.fake.wait().unwrap();
    assert!(wait_until(Duration::from_secs(15), || version_of(&rig.bundle) == "2.0.0"));
    assert!(wait_until(Duration::from_secs(5), || !rig.staging.exists()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!rig.opened.exists(), "quit-time apply never relaunches");
}

#[test]
fn checksum_mismatch_and_missing_checksum_fail() {
    let mut rig = rig("badsha", "1.9.0", Some(&"0".repeat(64)));
    let svc = rig.service(Duration::from_millis(50));
    assert!(wait_until(Duration::from_secs(10), || matches!(svc.phase(), UpdaterPhase::Failed(_))), "{:?}", svc.phase());
    assert_eq!(svc.phase(), UpdaterPhase::Failed("update.err.checksum".into()));
    assert!(rig.host.string(keys::PENDING_PATH).is_none());
    assert_eq!(version_of(&rig.bundle), "1.7.1");

    // sidecar wins over notes: sidecar without a hash + notes hash → notes used; neither → missing
    let release = ember_updater::UpdateRelease {
        version: "1.9.0".into(),
        notes: String::new(),
        download_url: format!("{}/dl/Ember-1.9.0.zip", rig.base),
        sha256: None,
        sha256_asset_url: Some(format!("{}/dl/empty.sha256", rig.base)),
        size_bytes: 1,
        published_at: None,
        is_prerelease: false,
    };
    rig.routes.lock().unwrap().insert("/dl/empty.sha256".into(), (200, b"nothing".to_vec()));
    let engine = UpdateEngine::with_feed("unused", rig.dir.join("st"));
    let token = ember_platform::http::CancelToken::new();
    let err = engine.download_and_verify(&release, &|_| {}, &token).unwrap_err();
    assert_eq!(ember_updater::error_key(&err), "update.err.missingChecksum");
    rig.fake.kill().unwrap();
}

#[test]
fn manual_check_offline_fails_network_silent_keeps_phase() {
    let dir = sandbox("offline");
    let bundle = make_app(&dir, "1.7.1");
    let host = TestHost::new(&bundle, "1.7.1", 0, Path::new("/usr/bin/false"));
    let last = SystemTime::now() - Duration::from_secs(60);
    host.set_date(keys::LAST_CHECK, last);
    let engine = UpdateEngine::with_feed("http://127.0.0.1:9/releases?per_page=20", dir.join("st"));
    let svc = UpdaterService::new(host, engine, UpdaterTimings { cold_launch_delay: Duration::from_millis(10), ..Default::default() }, Arc::new(|_| {}));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(svc.phase(), UpdaterPhase::UpToDate(last), "silent failure leaves the phase");
    svc.check_now();
    assert!(wait_until(Duration::from_secs(10), || svc.phase() == UpdaterPhase::Failed("update.err.network".into())), "{:?}", svc.phase());
}

#[test]
fn whats_new_after_update_and_dismiss() {
    let dir = sandbox("whatsnew");
    let (base, routes) = serve();
    let notes = "{\"body\":\"## Notes\\n- x\"}".as_bytes().to_vec();
    routes.lock().unwrap().insert("/repos/kslive/ember/releases/tags/v1.8.0".into(), (200, notes));
    routes.lock().unwrap().insert("/repos/kslive/ember/releases?per_page=20".into(), (200, b"[]".to_vec()));
    let bundle = make_app(&dir, "1.8.0");
    let host = TestHost::new(&bundle, "1.8.0", 0, Path::new("/usr/bin/false"));
    host.set_bool(keys::ONBOARDED, true);
    host.set_string(keys::LAST_ANNOUNCED, "1.7.1");
    let engine = UpdateEngine::with_feed(format!("{base}/repos/kslive/ember/releases?per_page=20"), dir.join("st"));
    let svc = UpdaterService::new(host.clone(), engine.clone(), UpdaterTimings::default(), Arc::new(|_| {}));
    assert!(wait_until(Duration::from_secs(10), || svc.whats_new().is_some()));
    assert_eq!(svc.whats_new().unwrap().body, "## Notes\n- x");
    svc.dismiss_whats_new();
    assert!(svc.whats_new().is_none());
    assert_eq!(host.string(keys::LAST_ANNOUNCED).as_deref(), Some("1.8.0"));

    // 404 → marked announced, nothing shown
    host.set_string(keys::LAST_ANNOUNCED, "1.7.1");
    let host404 = TestHost::new(&bundle, "1.8.1", 0, Path::new("/usr/bin/false"));
    host404.set_bool(keys::ONBOARDED, true);
    let svc404 = UpdaterService::new(host404.clone(), engine, UpdaterTimings::default(), Arc::new(|_| {}));
    assert!(wait_until(Duration::from_secs(10), || host404.string(keys::LAST_ANNOUNCED).as_deref() == Some("1.8.1")));
    assert!(svc404.whats_new().is_none());
}

/// The 2.0 showcase: built in (no release body needed), shown once to 1.x users, never on a
/// fresh install, re-shown only if the app quit before it was dismissed.
#[test]
fn showcase_once_after_1x_to_2_0_never_on_fresh_install() {
    let dir = sandbox("showcase");
    let (base, routes) = serve();
    // no release body for v2.0.0 (404): the showcase must not depend on it
    routes.lock().unwrap().insert("/repos/kslive/ember/releases?per_page=20".into(), (200, b"[]".to_vec()));
    let bundle = make_app(&dir, "2.0.0");
    let engine = UpdateEngine::with_feed(format!("{base}/repos/kslive/ember/releases?per_page=20"), dir.join("st"));
    let launch = |host: &Arc<TestHost>| UpdaterService::new(host.clone(), engine.clone(), UpdaterTimings::default(), Arc::new(|_| {}));
    let settle = || std::thread::sleep(Duration::from_millis(400));

    // 1.7.1 → 2.0.0
    let updated = TestHost::new(&bundle, "2.0.0", 0, Path::new("/usr/bin/false"));
    updated.set_bool(keys::ONBOARDED, true);
    updated.set_string(keys::LAST_ANNOUNCED, "1.7.1");
    let svc = launch(&updated);
    assert!(wait_until(Duration::from_secs(10), || svc.whats_new().is_some()));
    assert_eq!(svc.whats_new().unwrap(), WhatsNew { version: "2.0.0".into(), body: String::new(), showcase: true });
    // quit without dismissing → shown again on the next launch
    drop(svc);
    let svc = launch(&updated);
    assert!(wait_until(Duration::from_secs(10), || svc.whats_new().is_some_and(|w| w.showcase)));
    svc.dismiss_whats_new();
    assert!(svc.whats_new().is_none());
    assert_eq!(updated.string(keys::LAST_ANNOUNCED).as_deref(), Some("2.0.0"));
    // second launch after dismissing: nothing
    let svc = launch(&updated);
    settle();
    assert!(svc.whats_new().is_none());
    assert_eq!(updated.string(keys::LAST_ANNOUNCED).as_deref(), Some("2.0.0"));

    // fresh install of 2.0.0: onboarding instead, the version is recorded as announced
    let fresh = TestHost::new(&bundle, "2.0.0", 0, Path::new("/usr/bin/false"));
    let svc = launch(&fresh);
    assert!(wait_until(Duration::from_secs(10), || fresh.string(keys::LAST_ANNOUNCED).as_deref() == Some("2.0.0")));
    assert!(svc.whats_new().is_none());
    // onboarding finished, next launch: still nothing
    fresh.set_bool(keys::ONBOARDED, true);
    let svc = launch(&fresh);
    settle();
    assert!(svc.whats_new().is_none());
}

// ---------- helper script: rollback + selfHeal ----------
#[test]
fn swap_killed_midway_self_heal_restores_old_bundle() {
    // helper is SIGKILLed right after DST was moved to .bak (no trap can run) → the next
    // launch's selfHeal moves .bak back.
    let dir = sandbox("rollback-kill");
    let bundle = make_app(&dir.join("Applications"), "1.7.1");
    let staged = make_app(&dir.join("PendingUpdate"), "1.8.0");
    let bin = fake_mv_dir(&dir, "kill -KILL $PPID; exit 1");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let script = swap_script(staged.to_str().unwrap(), bundle.to_str().unwrap(), 999_999, true, "/usr/bin/false");
    spawn_swap_helper(&script, &[("PATH", &path)]);
    let bak = dir.join("Applications/Ember.app.bak");
    assert!(wait_until(Duration::from_secs(15), || bak.exists() && !bundle.exists()));
    std::thread::sleep(Duration::from_millis(300));
    engine::self_heal_at(bundle.to_str().unwrap());
    assert_eq!(version_of(&bundle), "1.7.1");
    assert!(!bak.exists() && !dir.join("Applications/Ember.app.new").exists());
}

fn fake_mv_dir(dir: &Path, behavior: &str) -> PathBuf {
    let bin = dir.join("fakebin");
    std::fs::create_dir_all(&bin).unwrap();
    // misbehave only for the NEW → DST move; everything else is the real mv
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in *.app.new) {behavior} ;; esac\nexec /bin/mv \"$@\"\n"
    );
    std::fs::write(bin.join("mv"), script).unwrap();
    Command::new("/bin/chmod").arg("+x").arg(bin.join("mv")).status().unwrap();
    bin
}

fn run_helper_with_fake_mv(name: &str, behavior: &str) -> (PathBuf, PathBuf) {
    let dir = sandbox(name);
    let bundle = make_app(&dir.join("Applications"), "1.7.1");
    let staged = make_app(&dir.join("PendingUpdate"), "1.8.0");
    let (opener, opened) = fake_opener(&dir);
    let bin = fake_mv_dir(&dir, behavior);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut fake = fake_app_process();
    let script = swap_script(staged.to_str().unwrap(), bundle.to_str().unwrap(), fake.id(), true, opener.to_str().unwrap());
    spawn_swap_helper(&script, &[("PATH", &path)]);
    fake.kill().unwrap();
    fake.wait().unwrap();
    assert!(wait_until(Duration::from_secs(15), || !dir.join("PendingUpdate").exists()), "helper finished");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!opened.exists(), "no relaunch after a failed swap");
    (dir, bundle)
}

#[test]
fn swap_failure_rolls_back_old_bundle() {
    let (dir, bundle) = run_helper_with_fake_mv("rollback-fail", "exit 1");
    assert_eq!(version_of(&bundle), "1.7.1");
    assert!(!dir.join("Applications/Ember.app.bak").exists());
}

#[test]
fn broken_staged_app_keeps_old_bundle() {
    let dir = sandbox("nosrc");
    let bundle = make_app(&dir.join("Applications"), "1.7.1");
    std::fs::create_dir_all(dir.join("PendingUpdate")).unwrap();
    let script = swap_script(dir.join("PendingUpdate/Missing.app").to_str().unwrap(), bundle.to_str().unwrap(), 999_999, false, "/usr/bin/false");
    spawn_swap_helper(&script, &[]);
    assert!(wait_until(Duration::from_secs(10), || !dir.join("PendingUpdate").exists()));
    assert_eq!(version_of(&bundle), "1.7.1");
    assert!(!dir.join("Applications/Ember.app.new").exists());
}

#[test]
fn self_heal_restores_bak_and_refuses_translocation() {
    let dir = sandbox("heal");
    let bundle = make_app(&dir, "1.7.1");
    let bak = dir.join("Ember.app.bak");
    std::fs::rename(&bundle, &bak).unwrap();
    std::fs::create_dir_all(dir.join("Ember.app.new")).unwrap();
    engine::self_heal_at(bundle.to_str().unwrap());
    assert_eq!(version_of(&bundle), "1.7.1");
    assert!(!bak.exists() && !dir.join("Ember.app.new").exists());

    assert_eq!(engine::install_destination_for("/private/var/folders/ab/T/Ember.app"), None);
    assert_eq!(engine::install_destination_for("/var/folders/x/AppTranslocation/Y/d/Ember.app"), None);
    // the sandbox bundle carries this flavor's bundle id → accepted
    assert_eq!(engine::install_destination_for(bundle.to_str().unwrap()).as_deref(), bundle.to_str());
    // `cargo run` binary dir / non-.app → refused
    assert_eq!(engine::install_destination_for(env!("CARGO_TARGET_TMPDIR")), None);
    // .app of another bundle id (e.g. the installed Ember in a dev build) → refused
    let other = dir.join("Other.app/Contents");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join("Info.plist"),
        "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.example.other</string></dict></plist>",
    )
    .unwrap();
    assert_eq!(engine::install_destination_for(dir.join("Other.app").to_str().unwrap()), None);
    // no Info.plist → refused
    std::fs::create_dir_all(dir.join("Bare.app")).unwrap();
    assert_eq!(engine::install_destination_for(dir.join("Bare.app").to_str().unwrap()), None);
}

#[test]
fn non_2xx_zip_download_fails_as_checksum_mismatch() {
    let mut rig = rig("http404", "1.9.1", None);
    rig.routes.lock().unwrap().remove("/dl/Ember-1.9.1.zip");
    let svc = rig.service(Duration::from_millis(50));
    assert!(wait_until(Duration::from_secs(10), || matches!(svc.phase(), UpdaterPhase::Failed(_))), "{:?}", svc.phase());
    assert_eq!(svc.phase(), UpdaterPhase::Failed("update.err.checksum".into()));
    rig.fake.kill().unwrap();
}

#[test]
fn stage_rejects_zip_without_app_and_bad_zip() {
    let dir = sandbox("stage");
    let engine = UpdateEngine::with_feed("unused", dir.join("PendingUpdate"));
    let junk = dir.join("junk.zip");
    std::fs::write(&junk, b"not a zip").unwrap();
    assert_eq!(ember_updater::error_key(&engine.stage(&junk).unwrap_err()), "update.err.install");
    std::fs::create_dir_all(dir.join("payload")).unwrap();
    std::fs::write(dir.join("payload/readme.txt"), b"x").unwrap();
    let zip = dir.join("noapp.zip");
    Command::new("/usr/bin/ditto").args(["-c", "-k"]).arg(dir.join("payload")).arg(&zip).status().unwrap();
    assert_eq!(ember_updater::error_key(&engine.stage(&zip).unwrap_err()), "update.err.noApp");
    let mut f = std::fs::File::open(&zip).unwrap();
    let mut b = Vec::new();
    f.read_to_end(&mut b).unwrap();
    assert!(!b.is_empty());
}

// ---------- the real release artifact ----------

fn plist_value(app: &Path, key: &str) -> String {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn archs(bin: &Path) -> String {
    let out = Command::new("/usr/bin/lipo").arg("-archs").arg(bin).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Release gate (docs/rust-port/TESTING.md «Выпуск через OTA»): the REAL `Ember-<v>.zip` +
/// `.zip.sha256` from `scripts/build-app.sh --flavor prod --universal`, served by a local feed shaped
/// like the 1.7.1 release (asset order zip, sha256, tinyasr binary, dmg, tar.gz; trilingual body with a
/// `SHA256:` footer), updates a 1.7.1 bundle in a sandbox "Applications" dir: download → verify →
/// stage → quit-time swap → relaunch through a fake opener (nothing is launched). Skipped unless
/// `EMBER_OTA_ZIP=<path to Ember-<v>.zip>` is set.
#[test]
fn real_release_zip_updates_a_1_7_1_bundle() {
    let Some(zip) = std::env::var_os("EMBER_OTA_ZIP").map(PathBuf::from) else {
        eprintln!("skipped: set EMBER_OTA_ZIP=<dist>/Ember-<v>.zip");
        return;
    };
    let name = zip.file_name().unwrap().to_string_lossy().into_owned();
    let version = name.strip_prefix("Ember-").and_then(|n| n.strip_suffix(".zip")).expect("Ember-<v>.zip").to_string();
    let sidecar = std::fs::read(format!("{}.sha256", zip.display())).expect("<zip>.sha256 next to the zip");
    let sha = sha256_hex_of_file(&zip).unwrap();
    assert_eq!(sidecar, format!("{sha}\n").into_bytes(), "sidecar = 64 lowercase hex + \\n, like 1.7.1");
    assert!(ember_updater::UpdateLogic::is_newer(&version, "1.7.1"), "v{version} must be newer than 1.7.1");

    let dir = sandbox("realzip");
    let (base, routes) = serve();
    let bundle = make_app(&dir.join("Applications"), "1.7.1");
    let zip_bytes = std::fs::read(&zip).unwrap();
    let asset = |n: &str, size: usize| format!(r#"{{"name":"{n}","browser_download_url":"{base}/dl/{n}","size":{size}}}"#);
    let assets = [
        asset(&name, zip_bytes.len()),
        asset(&format!("{name}.sha256"), sidecar.len()),
        asset("ember-tinyasr-macos-arm64", 1_957_440),
        asset(&format!("Ember_{version}_aarch64.dmg"), 1),
        asset("tinyasr-cli-source.tar.gz", 1),
    ];
    let body = serde_json::to_string(&format!(
        "## 🇬🇧 English — Ember {version}\n\n- new\n\n## 🇷🇺 Русский — Ember {version}\n\n- новое\n\n---\nSHA256: {sha}"
    ))
    .unwrap();
    let feed = format!(
        r#"[{{"tag_name":"v{version}","body":{body},"prerelease":false,"published_at":"2026-12-12T10:00:00Z","assets":[{a}]}},
           {{"tag_name":"v1.7.1","body":"SHA256: {old}","prerelease":false,"published_at":"2026-12-06T17:59:16Z","assets":[{{"name":"Ember-1.7.1.zip","browser_download_url":"{base}/old","size":1}}]}}]"#,
        a = assets.join(","),
        old = "5c680852bf64836a0e0ff955d7bd8ca60f55d671694deea6b27127928ae4752b",
    );
    {
        let mut r = routes.lock().unwrap();
        r.insert("/repos/kslive/ember/releases?per_page=20".into(), (200, feed.into_bytes()));
        r.insert(format!("/dl/{name}"), (200, zip_bytes));
        r.insert(format!("/dl/{name}.sha256"), (200, sidecar));
    }
    let (opener, opened) = fake_opener(&dir);
    let mut fake = fake_app_process();
    let host = TestHost::new(&bundle, "1.7.1", fake.id(), &opener);
    host.set_bool(keys::ONBOARDED, true);
    host.set_string(keys::LAST_ANNOUNCED, "1.7.1");
    let staging = dir.join("AS/PendingUpdate");
    let feed_url = format!("{base}/repos/kslive/ember/releases?per_page=20");
    let svc = UpdaterService::new(
        host.clone(),
        UpdateEngine::with_feed(feed_url.clone(), &staging),
        UpdaterTimings { background_interval: Duration::from_secs(1800), cold_launch_delay: Duration::from_millis(50) },
        Arc::new(|_| {}),
    );

    // auto mode (default): silent download + sha256 verify + stage
    assert!(wait_until(Duration::from_secs(120), || matches!(svc.phase(), UpdaterPhase::ReadyToInstall(_))), "{:?}", svc.phase());
    let staged = staging.join("Ember.app");
    assert_eq!(host.string(keys::PENDING_PATH).as_deref(), Some(staged.to_str().unwrap()), "single top-level Ember.app");
    assert_eq!(host.string(keys::PENDING_VERSION).as_deref(), Some(version.as_str()));

    // quit-time swap + relaunch (fake opener records the path, launches nothing)
    svc.restart();
    fake.kill().unwrap();
    fake.wait().unwrap();
    assert!(wait_until(Duration::from_secs(120), || opened.exists()), "relaunch observed");
    assert_eq!(std::fs::read_to_string(&opened).unwrap().trim(), bundle.to_str().unwrap());
    assert!(!dir.join("Applications/Ember.app.bak").exists() && !dir.join("Applications/Ember.app.new").exists());
    assert!(wait_until(Duration::from_secs(10), || !staging.exists()), "PendingUpdate removed");

    // the swapped bundle is the release bundle, intact
    assert_eq!(plist_value(&bundle, "CFBundleIdentifier"), "com.kslff.ember");
    assert_eq!(plist_value(&bundle, "CFBundleExecutable"), "Ember");
    assert_eq!(plist_value(&bundle, "CFBundleShortVersionString"), version, "= tag (pending cleanup)");
    assert!(plist_value(&bundle, "CFBundleVersion").parse::<u32>().unwrap() > 18);
    assert_eq!(plist_value(&bundle, "LSMinimumSystemVersion"), "14.4");
    for bin in ["Contents/MacOS/Ember", "Contents/MacOS/ember-mcp"] {
        assert_eq!(archs(&bundle.join(bin)), "x86_64 arm64", "{bin} universal like 1.7.1");
    }
    let verify = Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&bundle).output().unwrap();
    assert!(verify.status.success(), "codesign: {}", String::from_utf8_lossy(&verify.stderr));
    let reference = dir.join("reference");
    assert!(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&reference).status().unwrap().success());
    let diff = Command::new("/usr/bin/diff").arg("-r").arg(reference.join("Ember.app")).arg(&bundle).output().unwrap();
    assert!(diff.status.success(), "swapped bundle != zip content: {}", String::from_utf8_lossy(&diff.stdout));

    // next launch = the new version: pending keys cleared, no re-offer of the same release
    drop(svc);
    let host2 = TestHost::new(&bundle, &version, 0, Path::new("/usr/bin/false"));
    host2.set_string(keys::PENDING_VERSION, &version);
    host2.set_string(keys::PENDING_PATH, staged.to_str().unwrap());
    let svc2 = UpdaterService::new(host2.clone(), UpdateEngine::with_feed(feed_url, &staging), UpdaterTimings::default(), Arc::new(|_| {}));
    assert!(host2.string(keys::PENDING_VERSION).is_none() && host2.string(keys::PENDING_PATH).is_none());
    svc2.check_now();
    assert!(wait_until(Duration::from_secs(10), || matches!(svc2.phase(), UpdaterPhase::UpToDate(_))), "{:?}", svc2.phase());
    drop(svc2);

    // a real prod bundle now sits in the sandbox: unregister it from LaunchServices, remove it
    let _ = Command::new("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister")
        .arg("-u")
        .arg(&bundle)
        .status();
    let _ = std::fs::remove_dir_all(&dir);
}
