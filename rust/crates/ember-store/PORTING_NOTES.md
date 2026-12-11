# ember-store — porting notes

## MeetingStore
- DDL strings are exactly what GRDB's `create(table:)`/`alter(table:)` emit; after the 5 migrations
  `sqlite_master.sql` is byte-identical to the real 1.7.1 DB (verified on a lab copy: `schema(copy) ==
  schema(fresh)`). specs/08 §2.2 shows `CREATE TABLE IF NOT EXISTS "…"` — that is the sqlite3 CLI's `.schema`
  rendering of quoted table names, not the stored text.
- GRDB emulation: `CREATE TABLE IF NOT EXISTS grdb_migrations (identifier TEXT NOT NULL PRIMARY KEY)`, then per
  missing id (registration order): `foreign_keys=OFF`, `BEGIN IMMEDIATE`, DDL, `INSERT INTO grdb_migrations`,
  `foreign_key_check`, `COMMIT`, `foreign_keys=ON`. Errors stop migration and are swallowed (`try? migrate()`).
- Connection = GRDB `DatabaseQueue` defaults: `foreign_keys=ON`, busy timeout 0 (rusqlite's default 5 s handler
  is reset; busy → immediate error → write silently dropped, as in Swift; test `locked_db_write_fails_fast`),
  journal mode untouched (DELETE, no -wal/-shm).
- `save` = GRDB update-else-insert (UPDATE by PK; INSERT if 0 rows changed) inside one write transaction,
  not `ON CONFLICT` — identical row result, same SQL shape as Swift.
- Read queries use GRDB's SQL text (`SELECT * FROM "meeting" ORDER BY "createdAt" DESC`, …) so SQLite picks the
  same plan/tie order. A row that fails to decode makes the whole fetch return `[]` (Swift `try?` on `fetchAll`).
- `segment.speaker` is never written (default 0), as in 1.7.1.
- JSON columns: written with a Swift-`JSONEncoder`-compatible writer (`/` → `\/`, compact, key order
  id/text/assignee, nil assignee omitted); decoded with serde_json, failure → `[]` (task without `id` → `[]`).
- Observers: `@Published meetings` → `set_on_change` callback after each reload.

## SecretStore
- Bit-exact CryptoKit format (nonce 12 ‖ ct ‖ tag 16, AES-256-GCM, no AAD), key = SHA-256(IOPlatformUUID + salt).
  Verified: a lab copy of the real `deepseek-api-key` (63 B) decrypts with the prod salt to a non-empty value.
- Atomic write = temp file in the same dir + rename, then chmod 0600 (Swift `Data.write(.atomic)` + setAttributes).
- Tombstone check in migration uses `as? Bool` semantics (`prefs::bool`), Swift uses `bool(forKey:)`; identical for
  every value Ember itself writes (CFBoolean).
- Keychain backend is a trait so tests can count calls; the app uses `SystemKeychain` (Security.framework).

## TemplateStore
- Thin wrapper; Swift `@Published templates` → `observe` callbacks. Watcher = `ember_platform::fswatch::DirWatcher::on_main`
  (kqueue NOTE_WRITE on the folder + 0.3 s re-armed debounce, handler on the main thread).
- `importTemplate`: Swift `copyItem` after `removeItem`; Rust `fs::copy` (copies contents + permissions, not xattrs).

## Dev import (new, dev-only tooling)
- Source never locked or written: DB snapshot = `clonefile` taken when no `-journal` exists and size/mtime are
  unchanged across the clone (retries), then SQLite backup API from the snapshot into the dev DB + integrity_check.
- Defaults copied from `persistentDomain(forName: "com.kslff.ember")` value by value (CF types preserved).
