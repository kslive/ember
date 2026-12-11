//! Port of `Core/Summary/TemplateStore.swift`: app-wide template list for the pickers,
//! wrapping `ember_core::SummaryTemplates` (the pure loader + seeding, specs/07) and watching the
//! Templates folder so a `.md` dropped in or edited in place appears automatically
//! (`O_EVTONLY` dir source, `.write`, 0.3 s debounce, main queue).

use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::Duration;

use ember_core::SummaryTemplates;
use ember_core::summary_templates::SummaryTemplate;
use ember_platform::fswatch::DirWatcher;
use objc2::MainThreadMarker;

/// Debounce of the folder watcher (`scheduleReload`, TemplateStore.swift:62-67).
pub const RELOAD_DEBOUNCE: Duration = Duration::from_millis(300);

/// Main-thread object (`@MainActor final class TemplateStore`). Create with [`TemplateStore::new`].
pub struct TemplateStore {
    templates: RefCell<Vec<SummaryTemplate>>,
    watcher: RefCell<Option<DirWatcher>>,
    observers: RefCell<Vec<Box<dyn Fn()>>>,
}

impl TemplateStore {
    /// `init()`: reload, then start watching the folder.
    pub fn new(mtm: MainThreadMarker) -> Rc<TemplateStore> {
        let s = Rc::new(TemplateStore {
            templates: RefCell::new(Vec::new()),
            watcher: RefCell::new(None),
            observers: RefCell::new(Vec::new()),
        });
        s.reload();
        Self::start_watching(&s, mtm);
        s
    }

    /// The published list (Standard first, then by name).
    pub fn templates(&self) -> Vec<SummaryTemplate> {
        self.templates.borrow().clone()
    }

    /// Called after every reload (the `@Published` sink).
    pub fn observe(&self, f: impl Fn() + 'static) {
        self.observers.borrow_mut().push(Box::new(f));
    }

    /// `templates = SummaryTemplates.all()` (seeds built-ins as needed).
    pub fn reload(&self) {
        *self.templates.borrow_mut() = SummaryTemplates::all();
        for f in self.observers.borrow().iter() {
            f();
        }
    }

    /// Reveals the Templates folder in Finder.
    pub fn reveal_folder(&self) {
        ember_platform::workspace::reveal(&[SummaryTemplates::folder()]);
    }

    /// Copies a picked `.md` into the folder (overwriting a same-name file) and returns the new
    /// template's id; `None` on failure or a non-`.md` file.
    pub fn import_template(&self, from: &Path) -> Option<String> {
        let ext = from.extension()?.to_string_lossy().to_lowercase();
        if ext != "md" {
            return None;
        }
        let dest = SummaryTemplates::folder().join(from.file_name()?);
        let _ = std::fs::remove_file(&dest);
        // FileManager.copyItem fails when the destination exists; we just removed it.
        std::fs::copy(from, &dest).ok()?;
        self.reload();
        let stem = dest.file_stem()?.to_string_lossy().into_owned();
        Some(SummaryTemplates::slug(&stem))
    }

    /// Rewrites `Standard.md` from the canonical body.
    pub fn restore_standard(&self) {
        SummaryTemplates::restore_standard();
        self.reload();
    }

    pub fn template(&self, id: &str) -> Option<SummaryTemplate> {
        self.templates.borrow().iter().find(|t| t.id == id).cloned()
    }

    fn start_watching(this: &Rc<TemplateStore>, mtm: MainThreadMarker) {
        this.watcher.borrow_mut().take();
        let weak: Weak<TemplateStore> = Rc::downgrade(this);
        let w = DirWatcher::on_main(
            &SummaryTemplates::folder(),
            RELOAD_DEBOUNCE,
            move || {
                if let Some(s) = weak.upgrade() {
                    s.reload();
                }
            },
            mtm,
        );
        *this.watcher.borrow_mut() = w;
    }
}
