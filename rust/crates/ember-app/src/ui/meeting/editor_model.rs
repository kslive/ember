//! `SummaryEditorModel.swift`: state of the live summary editor for the CURRENTLY open meeting.
//! One instance app-wide (Swift `AppModel.summaryEditor`), not view state — the detail container
//! re-creates its views on every `revision` bump and would wipe in-progress typing.
//!
//! Save pipeline: every edit re-arms ONE 0.8 s debounce that persists to the DB and re-writes the
//! exported .md (via `on_save`). Inbound: a directory watcher on the meeting's date folder picks
//! up external edits (directory-level events survive atomic replace-by-rename); the file wins
//! ONLY when the local buffer has no unsaved typing. The DB is written before the file, so our
//! own write echoes back as body == text and is ignored.
//!
//! Self-contained (only external crates + `super::web_editor`) for `tests/editor_bridge.rs`.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::Duration;

use block2::RcBlock;
use ember_core::export::SummaryExport;
use ember_platform::fswatch::DirWatcher;
use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplicationWillTerminateNotification;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSOperationQueue};

use super::web_editor::SummaryEditorController;

type SaveFn = Box<dyn Fn(&str, &str)>;

pub struct SummaryEditorModel {
    text: RefCell<String>,
    controller: Rc<SummaryEditorController>,
    meeting_id: RefCell<Option<String>>,
    /// Which meeting has finished its post-open "settle" window (the skeleton covers ~0.5 s of
    /// repaint on every open). Lives here so container churn can't re-trigger the shimmer.
    settled_id: RefCell<Option<String>>,
    /// The user touched this meeting's summary at least once this session.
    ever_edited: Cell<bool>,
    /// Debounced write-through: (meeting id, markdown) → DB + export file.
    on_save: RefCell<Option<SaveFn>>,
    file_url: RefCell<Option<PathBuf>>,
    last_saved: RefCell<String>,
    suppress_did_set: Cell<bool>,
    save_task: RefCell<Option<Timer>>,
    watch_source: RefCell<Option<DirWatcher>>,
    quit_observer: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
    me: Weak<SummaryEditorModel>,
}

impl SummaryEditorModel {
    /// `init()`: also observes `NSApplicationWillTerminateNotification` (main queue) → flush.
    pub fn new() -> Rc<SummaryEditorModel> {
        let model = Rc::new_cyclic(|me| SummaryEditorModel {
            text: RefCell::new(String::new()),
            controller: Rc::new(SummaryEditorController::new()),
            meeting_id: RefCell::new(None),
            settled_id: RefCell::new(None),
            ever_edited: Cell::new(false),
            on_save: RefCell::new(None),
            file_url: RefCell::new(None),
            last_saved: RefCell::new(String::new()),
            suppress_did_set: Cell::new(false),
            save_task: RefCell::new(None),
            watch_source: RefCell::new(None),
            quit_observer: RefCell::new(None),
            me: me.clone(),
        });
        let weak = Rc::downgrade(&model);
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            if let Some(m) = weak.upgrade() {
                m.flush_now();
            }
        });
        // SAFETY: main-queue observer; the block only touches main-thread state.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSApplicationWillTerminateNotification),
                None::<&AnyObject>,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            )
        };
        *model.quit_observer.borrow_mut() = Some(observer);
        model
    }

    pub fn set_on_save(&self, f: impl Fn(&str, &str) + 'static) {
        *self.on_save.borrow_mut() = Some(Box::new(f));
    }

    pub fn controller(&self) -> &Rc<SummaryEditorController> {
        &self.controller
    }

    pub fn text(&self) -> String {
        self.text.borrow().clone()
    }

    /// `text = v` with the Swift `didSet`: unless suppressed or equal to the last save → schedule
    /// a save. Publishes (invalidates the UI).
    pub fn set_text(&self, v: String) {
        *self.text.borrow_mut() = v;
        invalidate();
        if self.suppress_did_set.get() || *self.text.borrow() == *self.last_saved.borrow() {
            return;
        }
        self.schedule_save();
    }

    pub fn meeting_id(&self) -> Option<String> {
        self.meeting_id.borrow().clone()
    }

    pub fn settled_id(&self) -> Option<String> {
        self.settled_id.borrow().clone()
    }

    pub fn set_settled_id(&self, id: Option<String>) {
        *self.settled_id.borrow_mut() = id;
        invalidate();
    }

    pub fn ever_edited(&self) -> bool {
        self.ever_edited.get()
    }

    pub fn dirty(&self) -> bool {
        *self.text.borrow() != *self.last_saved.borrow()
    }

    /// Binds the editor to a meeting's summary. Same meeting + unchanged DB text → keep the live
    /// buffer. Same meeting + CHANGED DB text → the DB wins (a pending draft is discarded
    /// deliberately). Different meeting → flush the old draft first, then adopt.
    pub fn open(&self, id: &str, markdown: &str, url: Option<PathBuf>) {
        let same = self.meeting_id.borrow().as_deref() == Some(id);
        if same && markdown == *self.last_saved.borrow() {
            *self.file_url.borrow_mut() = url;
            self.rebuild_watcher();
            return;
        }
        if same {
            self.save_task.borrow_mut().take();
        } else {
            self.flush_now();
            self.ever_edited.set(false);
            self.controller.begin_switch();
        }
        *self.meeting_id.borrow_mut() = Some(id.to_string());
        *self.file_url.borrow_mut() = url;
        self.set_settled_id(None);
        self.adopt(markdown);
        self.rebuild_watcher();
    }

    /// Writes any pending edit immediately (meeting switch, app quit, opening in Sage/Obsidian).
    pub fn flush_now(&self) {
        self.save_task.borrow_mut().take();
        let Some(id) = self.meeting_id() else { return };
        if !self.dirty() {
            return;
        }
        let text = self.text();
        *self.last_saved.borrow_mut() = text.clone();
        if let Some(f) = &*self.on_save.borrow() {
            f(&id, &text);
        }
    }

    pub fn close_current(&self) {
        self.flush_now();
        self.watch_source.borrow_mut().take();
        *self.meeting_id.borrow_mut() = None;
        *self.file_url.borrow_mut() = None;
    }

    fn adopt(&self, markdown: &str) {
        self.suppress_did_set.set(true);
        *self.last_saved.borrow_mut() = markdown.to_string();
        self.set_text(markdown.to_string());
        self.suppress_did_set.set(false);
    }

    fn schedule_save(&self) {
        self.ever_edited.set(true);
        let me = self.me.clone();
        let task = Timer::once(0.8, move || {
            if let Some(m) = me.upgrade() {
                m.flush_now();
            }
        });
        // Replacing drops (cancels) the previous debounce.
        *self.save_task.borrow_mut() = Some(task);
    }

    /// Watches the date FOLDER (not the file: Sage/Ember replace files by rename, which churns
    /// the file's inode and silently kills a file-level watcher). 0.3 s debounce → reload.
    fn rebuild_watcher(&self) {
        self.watch_source.borrow_mut().take();
        let Some(dir) = self.file_url.borrow().as_deref().and_then(Path::parent).map(Path::to_path_buf) else {
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else { return };
        let me = self.me.clone();
        let watcher = DirWatcher::on_main(
            &dir,
            Duration::from_millis(300),
            move || {
                if let Some(m) = me.upgrade() {
                    m.reload_from_file();
                }
            },
            mtm,
        );
        *self.watch_source.borrow_mut() = watcher;
    }

    /// Inbound external edit: adopt the file body only when it genuinely differs and the local
    /// buffer is clean. Adopting via `text` re-arms the save (DB + re-echo, a no-op next event).
    fn reload_from_file(&self) {
        let Some(url) = self.file_url.borrow().clone() else { return };
        if self.meeting_id.borrow().is_none() || self.dirty() {
            return;
        }
        let Ok(content) = std::fs::read_to_string(&url) else { return };
        let body = SummaryExport::strip_front_matter(&content);
        let trimmed = body.trim().to_string();
        if trimmed.is_empty() || trimmed == self.text.borrow().trim() {
            return;
        }
        self.set_text(trimmed);
    }
}

impl Drop for SummaryEditorModel {
    fn drop(&mut self) {
        if let Some(o) = self.quit_observer.borrow_mut().take() {
            // SAFETY: removing the observer we registered.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(o.as_ref()) };
        }
    }
}

#[cfg(test)]
mod tests {
    //! `SummaryEditorTests.swift` (front-matter part).
    use super::*;

    #[test]
    fn strip_front_matter_removes_yaml() {
        let content = "---\ndate: 2026-07-15\ntags: [meeting]\n---\n\n# Тема\n\nтело\n";
        assert_eq!(SummaryExport::strip_front_matter(content), "# Тема\n\nтело");
    }

    #[test]
    fn strip_front_matter_passthrough_without_yaml() {
        assert_eq!(SummaryExport::strip_front_matter("# Тема\nтело"), "# Тема\nтело");
        assert_eq!(SummaryExport::strip_front_matter("---\nunclosed"), "---\nunclosed");
    }

    #[test]
    fn export_round_trip_through_strip() {
        let md = "# Планёрка\n\n> [!tip] Итог\n\n## Обсуждение\nпункт";
        let full = SummaryExport::front_matter(md, "Планёрка", std::time::SystemTime::now(), "Встреча");
        assert_eq!(SummaryExport::strip_front_matter(&full), md);
    }
}
