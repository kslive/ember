# ember-store — API (owner: PlatformStore, T09)

Depends on `ember-platform`, `ember-core`. Features `prod` / `dev` forward to ember-platform.

## MeetingStore (`Services/Persistence/MeetingStore.swift`)
Main-thread object (holds a `rusqlite::Connection`, not `Sync`). Every error is swallowed like Swift `try?`.
```rust
impl MeetingStore {
  pub fn new() -> MeetingStore;                    // <app support>/ember.sqlite → $TMPDIR/ember-<UUID>.sqlite (degraded) → in-memory (degraded); migrate; reload
  pub fn open_at(path: &Path) -> MeetingStore;     // same chain for an explicit path
  pub fn in_memory() -> MeetingStore;              // MeetingStore(inMemory: true), not degraded
  pub fn persistence_degraded(&self) -> bool;      // → toast.persistenceDegraded
  pub fn path(&self) -> Option<&Path>;
  pub fn meetings(&self) -> &[Meeting];            // @Published, ORDER BY createdAt DESC
  pub fn set_on_change(&mut self, f: impl Fn(&[Meeting]) + 'static); // called after every reload
  pub fn reload(&mut self);
  pub fn upsert(&mut self, m: &Meeting);           // GRDB save (update-else-insert) + reload
  pub fn rename(&mut self, id: &str, title: &str); // bumps updatedAt + reload
  pub fn set_meeting_template(&mut self, id: &str, template_id: &str); // no updatedAt bump + reload
  pub fn meeting(&self, id: &str) -> Option<Meeting>;
  pub fn delete(&mut self, id: &str);              // meeting + segments + summary, one tx + reload
  pub fn save_transcript(&mut self, meeting_id: &str, segments: &[TranscriptSegment]); // replace all, no reload
  pub fn transcript(&self, meeting_id: &str) -> Vec<TranscriptSegment>;                // ORDER BY idx
  pub fn save_summary(&mut self, meeting_id: &str, s: &MeetingSummary);                // upsert, no reload
  pub fn summary(&self, meeting_id: &str) -> Option<MeetingSummary>;
  pub fn purge_demo(&mut self);                    // app guards it with ember.purgedDemo
  pub fn applied_migrations(&self) -> Vec<String>;
  pub fn connection(&self) -> &rusqlite::Connection; // tools/tests only
}
pub const meeting_store::MIGRATIONS: &[(&str, &[&str])]; // v1…v5 DDL (GRDB text)
```

## secret_store (`Core/Settings/SecretStore.swift`) — thread-safe
```rust
pub fn get(account: &str) -> Option<String>;          // cache → decrypt file → one keychain migration per process
pub fn set(value: &str, account: &str) -> bool;
pub fn delete(account: &str) -> bool;
// Cloud API keys (account = ember_core::CloudProvider::account(): "deepseek-api-key" (1.x) / "glm-api-key")
pub fn cloud_key(p: CloudProvider) -> Option<String>;    // "" → None (SettingsStore.deepseekKey)
pub fn set_cloud_key(p: CloudProvider, key: &str) -> bool;
pub fn delete_cloud_key(p: CloudProvider);             // + removes the model key (and ember.glmRegion for GLM)
pub fn shared() -> &'static SecretStore;              // flavor salt/service, <app support>/Secrets, prefs::standard()
// building blocks
pub fn derive_key(platform_uuid: &str, salt: &str) -> [u8; 32];
pub fn seal(key: &[u8; 32], plain: &[u8]) -> Vec<u8>;  // CryptoKit SealedBox.combined
pub fn open(key: &[u8; 32], combined: &[u8]) -> Option<Vec<u8>>;
pub trait Keychain: Send + Sync { fn read(&self, service, account) -> Option<Vec<u8>>; fn delete(&self, service, account); }
pub struct SystemKeychain;
impl SecretStore { pub fn new(dir, salt, keychain_service, defaults: &'static Defaults, keychain: Box<dyn Keychain>) -> Self;
                   pub fn get/set/delete(..); pub fn file_path(&self, account) -> PathBuf; pub fn tombstone_key(account) -> String }
```

## TemplateStore (`Core/Summary/TemplateStore.swift`) — main thread
```rust
impl TemplateStore {
  pub fn new(mtm: MainThreadMarker) -> Rc<TemplateStore>;   // reload + watch Templates/ (0.3 s debounce, main thread)
  pub fn templates(&self) -> Vec<SummaryTemplate>;
  pub fn observe(&self, f: impl Fn() + 'static);            // called after every reload
  pub fn reload(&self);                                     // SummaryTemplates::all() (seeds built-ins)
  pub fn reveal_folder(&self);
  pub fn import_template(&self, from: &Path) -> Option<String>; // .md only, overwrite same name → slug id
  pub fn restore_standard(&self);
  pub fn template(&self, id: &str) -> Option<SummaryTemplate>;
}
```
Template parsing/seeding/slugs live in `ember_core::SummaryTemplates` (CoreLogic).

## dev_import + `ember-dev-import` bin (wrapped by `rust/scripts/dev-import.sh`)
`dev_import::run() -> Result<Report, String>` — dev flavor only; see the script header. `rust/scripts/dev-reset.sh`
wipes only Ember RS state.
