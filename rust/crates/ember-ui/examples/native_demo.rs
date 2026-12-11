//! T10 acceptance demo: every native piece of ember-ui in a real AppKit run loop, with checks.
//!
//! Never steals focus: accessory activation policy, windows are ordered BACK, the overlay panel
//! only `orderFrontRegardless` and stays transparent (`NATIVE_DEMO_VISIBLE=1` shows it), the open
//! panel is configured but not run, the context menu is attached but never popped (it would draw on screen).
//! Writes PNGs to `$NATIVE_DEMO_OUT` (default `/Users/kslff/ember-rs-lab/UIEngine/demo`), prints a
//! checklist, quits itself within ~10 s; exit status 0 only when every check passed.
//!
//! `cargo run -p ember-ui --example native-demo`

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use ember_ui::appkit::app::{self, default_main_menu, scheme_of, set_main_menu, ActivationPolicy, AppCallbacks};
use ember_ui::appkit::open_panel::configured_panel;
use ember_ui::appkit::overlay::{default_pin, OverlayPanel};
use ember_ui::appkit::popover::present_popover;
use ember_ui::appkit::status_item::StatusItem;
use ember_ui::appkit::webview::js_string;
use ember_ui::appkit::window::{autosave_defaults_key, MainWindow, WindowConfig};
use ember_ui::appkit::OpenPanelOptions;
use ember_ui::events::first_responder_is_text;
use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, ClassType, MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSEvent, NSEventModifierFlags, NSEventType, NSFocusRingType, NSMenu,
    NSPopUpButton, NSPopUpButtonCell, NSProgressIndicator, NSScrollView,
    NSSecureTextField, NSStatusWindowLevel, NSTextField, NSView, NSWindowCollectionBehavior, NSWindowSharingType,
    NSWindowTitleVisibility,
};
use objc2_foundation::{
    ns_string, NSDictionary, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    NSTimer, NSUserDefaults,
};

const AUTOSAVE: &str = "ember-ui-native-demo";

thread_local! {
    static FAILURES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static KEEP: RefCell<Vec<Box<dyn std::any::Any>>> = RefCell::new(Vec::new());
}

fn check(ok: bool, what: &str) {
    println!("[{}] {what}", if ok { " ok " } else { "FAIL" });
    let _ = std::io::Write::flush(&mut std::io::stdout());
    if !ok {
        FAILURES.with(|f| f.borrow_mut().push(what.to_owned()));
    }
}

fn keep<T: 'static>(v: T) {
    KEEP.with(|k| k.borrow_mut().push(Box::new(v)));
}

fn after(secs: f64, f: impl FnOnce() + 'static) {
    let f = RefCell::new(Some(f));
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| {
        if let Some(f) = f.borrow_mut().take() {
            f();
        }
    });
    // SAFETY: one-shot timer on the main run loop.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(secs, false, &block) };
}

/// Polls `ready` every 0.1 s (at most `tries` times), then runs `then`.
fn wait_until(tries: u32, ready: impl Fn() -> bool + 'static, then: impl FnOnce() + 'static) {
    if ready() || tries == 0 {
        then();
    } else {
        after(0.1, move || wait_until(tries - 1, ready, then));
    }
}

fn walk(v: &NSView, out: &mut Vec<Retained<NSView>>) {
    out.push(v.retain());
    for s in v.subviews().iter() {
        walk(&s, out);
    }
}

fn find<T: ClassType + Message + objc2::DowncastTarget>(root: &NSView) -> Vec<Retained<T>> {
    let mut all = Vec::new();
    walk(root, &mut all);
    all.into_iter().filter_map(|v| v.downcast::<T>().ok()).collect()
}

fn superview_size(v: &NSView) -> NSSize {
    // SAFETY: plain view-hierarchy query.
    unsafe { v.superview() }.map(|s| s.frame().size).unwrap_or(NSSize::ZERO)
}

fn out_dir() -> PathBuf {
    let d = std::env::var("NATIVE_DEMO_OUT").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/Users/kslff/ember-rs-lab/UIEngine/demo"));
    std::fs::create_dir_all(&d).expect("output dir");
    d
}

/// PNG via `cacheDisplayInRect` (draws native AppKit controls; no screen-recording permission).
fn write_cached_png(view: &NSView, path: &Path) -> bool {
    let b = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(b) else { return false };
    view.cacheDisplayInRect_toBitmapImageRep(b, &rep);
    let props = NSDictionary::new();
    // SAFETY: valid bitmap rep.
    let Some(data) = (unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }) else { return false };
    data.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true)
}

/// PNG via the engine's offscreen CARenderer path (`snapshot`): the same root view laid out at
/// `size`; native controls are drawn into their placeholders.
fn write_layer_png(root: &Rc<dyn Fn() -> View>, size: NSSize, path: &Path) -> bool {
    let opts = SnapshotOptions { proposal: Some(Size::new(size.width, size.height)), ..Default::default() };
    match snapshot(root(), &opts).and_then(|img| img.write_png(path)) {
        Ok(()) => true,
        Err(e) => {
            println!("       snapshot: {e}");
            false
        }
    }
}

fn js_done() {
    JS_DONE.with(|d| d.set(d.get() + 1));
}

thread_local! {
    static JS_DONE: Cell<u32> = const { Cell::new(0) };
}

fn main() {
    app::set_activation_policy(ActivationPolicy::Accessory);
    app::run(launch, AppCallbacks { should_handle_reopen: Some(Box::new(|_| false)), ..Default::default() });
}

struct Demo {
    out: PathBuf,
    root: Rc<dyn Fn() -> View>,
    overlay_root: Rc<dyn Fn() -> View>,
    host: Host,
    window: MainWindow,
    overlay_host: Host,
    panel: OverlayPanel,
    status: StatusItem,
    web: Rc<WebViewController>,
    web_finished: Rc<Cell<bool>>,
    messages: Rc<RefCell<Vec<(String, serde_json::Value)>>>,
    text: State<String>,
    lang: State<u8>,
    model: State<String>,
    expanded: State<bool>,
    popover: State<bool>,
    scroll: ScrollProxy,
    keys: Rc<RefCell<Vec<KeyEvent>>>,
    visible: bool,
}

fn launch() {
    let mtm = MainThreadMarker::new().unwrap();
    let nsapp = NSApplication::sharedApplication(mtm);
    let out = out_dir();
    check(register_ember_fonts().is_ok(), "Geist fonts registered");

    // ---- app menu as SwiftUI generates it (⌘Q etc.)
    let shown = Rc::new(Cell::new(0));
    set_main_menu(default_main_menu("Ember", "Ember", {
        let shown = shown.clone();
        move || shown.set(shown.get() + 1)
    }));
    let main_menu = nsapp.mainMenu().unwrap();
    check(main_menu.numberOfItems() == 5, "main menu App/Edit/View/Window/Help");
    check(nsapp.windowsMenu().is_some() && nsapp.helpMenu().is_some() && nsapp.servicesMenu().is_some(), "Window/Help/Services menus registered");
    let app_menu = main_menu.itemAtIndex(0).unwrap().submenu().unwrap();
    let quit = app_menu.itemAtIndex(app_menu.numberOfItems() - 1).unwrap();
    check(
        quit.title().to_string() == "Quit Ember" && quit.keyEquivalent().to_string() == "q" && quit.keyEquivalentModifierMask() == NSEventModifierFlags::Command,
        "Quit Ember ⌘Q → terminate:",
    );
    let window_menu = nsapp.windowsMenu().unwrap();
    let wtitles: Vec<String> = window_menu.itemArray().iter().map(|i| i.title().to_string()).collect();
    check(wtitles == ["Minimize", "Zoom", "", "Ember", "", "Bring All to Front"], &format!("Window menu like SwiftUI {wtitles:?}"));
    let item = window_menu.itemAtIndex(3).unwrap();
    // SAFETY: fire the item's own target/action, as a click would.
    unsafe { nsapp.sendAction_to_from(item.action().unwrap(), item.target().as_deref(), Some(&item)) };
    check(shown.get() == 1, "Window ▸ Ember → show-main callback");

    // ---- appearance switch
    app::set_appearance(Some(ColorScheme::Light));
    check(scheme_of(&nsapp.effectiveAppearance()) == ColorScheme::Light, "appearance → light (aqua)");
    app::set_appearance(Some(ColorScheme::Dark));
    check(scheme_of(&nsapp.effectiveAppearance()) == ColorScheme::Dark, "appearance → dark (darkAqua)");

    // ---- main window content
    let text = State::new(String::from("Планёрка"));
    let secret = State::new(String::new());
    let lang = State::new(1u8);
    let model = State::new(String::from("deepseek-chat"));
    let focused = State::new(false);
    let popover = State::new(false);
    let scroll = ScrollProxy::new();
    let submitted = Rc::new(Cell::new(0));
    let messages: Rc<RefCell<Vec<(String, serde_json::Value)>>> = Rc::new(RefCell::new(Vec::new()));
    let web = {
        let messages = messages.clone();
        Rc::new(WebViewController::new(WebViewConfig::default(), move |name, body| messages.borrow_mut().push((name.to_owned(), body))))
    };
    let root: Rc<dyn Fn() -> View> = Rc::new({
        let (text, secret, lang, model, focused, popover, scroll, submitted, web) =
            (text.clone(), secret.clone(), lang.clone(), model.clone(), focused.clone(), popover.clone(), scroll.clone(), submitted.clone(), web.clone());
        move || {
            let submitted = submitted.clone();
            let model_items = model.clone();
            let rows = (0..60)
                .map(|i| Text::new(format!("Встреча №{i}")).font(Font::custom("Geist-Regular", 13.0)).frame(FrameSpec::new().height(24.0)).id(i))
                .collect::<Vec<_>>();
            VStack::new(views![
                TextField::new("Поиск встреч…", text.binding())
                    .font(Font::custom("Geist-Regular", 14.0))
                    .foreground(Color::hex("#F5F5F4"))
                    .focused(focused.binding())
                    .on_submit(move || submitted.set(submitted.get() + 1))
                    .padding_edges(Edges::HORIZONTAL, 14.0)
                    .frame(FrameSpec::new().height(42.0))
                    .background(Color::hex("#161618"))
                    .id("search"),
                SecureField::new("sk-…", secret.binding())
                    .font(Font::custom("GeistMono-Regular", 13.0))
                    .foreground(Color::hex("#F5F5F4"))
                    .padding_edges(Edges::HORIZONTAL, 12.0)
                    .frame(FrameSpec::new().height(36.0)),
                HStack::new(views![
                    Picker::menu(lang.binding(), vec![(1u8, "Auto".to_string()), (2u8, "Russian".to_string())]),
                    Menu::new(
                        MenuLabel::text(&model.get()).font(Font::custom("GeistMono-Regular", 12.5)).color(Color::hex("#F97316")),
                        move || {
                            let (a, b) = (model_items.clone(), model_items.clone());
                            vec![
                                MenuItem::action("deepseek-chat", move || a.set("deepseek-chat".into())),
                                MenuItem::action("deepseek-reasoner", move || b.set("deepseek-reasoner".into())),
                            ]
                        },
                    )
                    .menu_style(MenuStyle::BorderlessButton),
                    Menu::new(MenuLabel::text("Русский").font(Font::custom("Geist-Regular", 13.0)).color(Color::hex("#A1A1A0")), Vec::new)
                        .menu_style(MenuStyle::BorderlessButton)
                        .menu_indicator(false),
                    ProgressView::spinner().control_size(ControlSize::Small),
                    Text::new("Действия")
                        .foreground(Color::hex("#F5F5F4"))
                        .padding(6.0)
                        .help("Правый клик — меню")
                        .cursor(Cursor::PointingHand)
                        .context_menu(|| vec![MenuItem::action("Переименовать", || {}), MenuItem::destructive("Удалить", || {})])
                        .popover(popover.binding(), Edge::Bottom, || Text::new("Поповер").padding(12.0))
                        .id("actions"),
                ])
                .spacing(12.0),
                HStack::new(views![
                    ScrollView::vertical(LazyVStack::new(rows)).shows_indicators(false).reader(&scroll).frame(FrameSpec::new().width(220.0).height(180.0)),
                    WebViewHost::new(&web).frame(FrameSpec::new().height(180.0)),
                ])
                .spacing(12.0),
            ])
            .spacing(14.0)
            .padding(24.0)
            .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY))
            .background(Color::hex("#0E0E10"))
        }
    });
    let host = Host::new({
        let root = root.clone();
        move || root()
    });
    let cfg = WindowConfig { autosave_name: Some(AUTOSAVE.into()), ..WindowConfig::main_hidden_titlebar("Ember", NSSize::new(920.0, 600.0), NSSize::new(920.0, 600.0)) };
    let window = MainWindow::new(&cfg, &host.ns_view());
    window.set_appearance(Some(ColorScheme::Dark));
    window.order_back();
    let w = window.ns_window();
    check(w.styleMask().0 == 32783, "main window style mask == SwiftUI Window (32783)");
    check(w.titlebarAppearsTransparent() && w.titleVisibility() == NSWindowTitleVisibility::Hidden, "hidden titlebar, full-size content");
    let inset = window.titlebar_inset();
    check(w.contentMinSize().width == 920.0 && (w.contentMinSize().height - (600.0 + inset)).abs() < 0.5, &format!("contentMinSize 920×(600+{inset}) like SwiftUI"));
    check(!w.isReleasedWhenClosed() && w.frameAutosaveName().to_string() == AUTOSAVE, "kept on close + frame autosave");
    check(w.isExcludedFromWindowsMenu(), "excluded from AppKit's window list (no duplicate Window ▸ Ember)");

    // ---- web editor: the real Ember bundle
    let editor = resources_dir().join("editor");
    let web_finished = Rc::new(Cell::new(false));
    {
        let (finished, web2) = (web_finished.clone(), web.clone());
        web.on_did_finish(move || {
            finished.set(true);
            web2.evaluate_js("1 + 2", Some(Box::new(|r| {
                check(r == Ok(serde_json::json!(3)), "evaluate_js 1+2 → 3");
                js_done();
            })));
            web2.evaluate_js(&format!("window.sageSetDoc({}, 7)", js_string("# Привет из Rust\n\nТекст.")), Some(Box::new(|r| {
                check(r.is_ok(), "sageSetDoc(text, epoch) evaluated");
                js_done();
            })));
            web2.evaluate_js("window.sageGetDoc()", Some(Box::new(|r| {
                let ok = r.as_ref().is_ok_and(|v| v["text"] == "# Привет из Rust\n\nТекст." && v["epoch"] == 7);
                check(ok, &format!("sageGetDoc() round-trip → {r:?}"));
                js_done();
            })));
            web2.evaluate_js("window.sageFlushDoc()", Some(Box::new(|_| js_done())));
            web2.evaluate_js("throw new Error('boom')", Some(Box::new(|r| {
                check(r.is_err(), "evaluate_js exception → Err");
                js_done();
            })));
        });
    }
    web.load_file_url(&editor.join("index.html"), &editor);

    // ---- overlay panel following its host (pill → card bloom)
    let expanded = State::new(false);
    let overlay_root: Rc<dyn Fn() -> View> = Rc::new({
        let expanded = expanded.clone();
        move || {
            let (w, h) = if expanded.get() { (360.0, 300.0) } else { (120.0, 40.0) };
            ZStack::new(views![
                RoundedRectangle::new(20.0).fill(Color::hex("#161618")),
                Text::new("LIVE").font(Font::custom("GeistMono-Medium", 12.0)).foreground(Color::hex("#F5F5F4")),
            ])
            .frame(FrameSpec::fixed(w, h))
        }
    });
    let overlay_host = {
        let r = overlay_root.clone();
        Host::new(move || r())
    };
    overlay_host.set_color_scheme(Some(ColorScheme::Dark));
    let panel = OverlayPanel::new(&overlay_host.ns_view());
    let p = panel.ns_panel();
    check(!p.canBecomeKeyWindow() && !p.canBecomeMainWindow(), "overlay never key/main");
    check(p.level() == NSStatusWindowLevel, "overlay .statusBar level");
    check(
        p.collectionBehavior()
            == NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        "overlay all Spaces + fullScreenAuxiliary + stationary + ignoresCycle",
    );
    check(p.sharingType() == NSWindowSharingType::None, "overlay sharingType none");
    check(!p.hidesOnDeactivate() && !p.canHide() && p.isFloatingPanel() && p.becomesKeyOnlyIfNeeded() && !p.isOpaque(), "overlay panel flags (incl. canHide = false)");
    let visible = std::env::var("NATIVE_DEMO_VISIBLE").is_ok();
    panel.set_pin(default_pin());
    panel.follow_host(&overlay_host);
    if visible {
        panel.fade_in();
    } else {
        p.setAlphaValue(0.0);
        panel.order_front_regardless();
    }
    overlay_host.render_now();
    panel.repin();

    // ---- status item with a dynamic menu
    let status = StatusItem::new();
    status.set_symbol("waveform", "Ember");
    let recording = Rc::new(Cell::new(false));
    {
        let recording = recording.clone();
        status.set_menu(move || {
            let mut items = if recording.get() {
                vec![MenuItem::action("Пауза", || {}), MenuItem::action("Остановить", || {})]
            } else {
                vec![MenuItem::action("Начать запись", || {})]
            };
            items.extend([MenuItem::separator(), MenuItem::standard("Выйти", "terminate:").key(KeyEquivalent::Char('q'), Modifiers::COMMAND)]);
            items
        });
    }
    let titles = |m: &NSMenu| -> Vec<String> { m.itemArray().iter().map(|i| i.title().to_string()).collect() };
    check(titles(&status.rebuild_now()) == ["Начать запись", "", "Выйти"], "status menu (idle)");
    recording.set(true);
    status.set_symbol("waveform.circle.fill", "Ember");
    check(titles(&status.rebuild_now()) == ["Пауза", "Остановить", "", "Выйти"], "status menu rebuilt on open (recording)");
    check(status.ns_status_item().button(mtm).and_then(|b| b.image()).is_some(), "status SF Symbol waveform.circle.fill");

    // ---- open panel (configured only: running it would be modal UI)
    let op = configured_panel(&OpenPanelOptions::folder("Выбрать"));
    check(op.canChooseDirectories() && !op.canChooseFiles() && !op.allowsMultipleSelection() && op.prompt().to_string() == "Выбрать", "NSOpenPanel configured like SettingsView");

    // ---- key monitor (⌘⌫ swallowed) + cursor stack
    let keys: Rc<RefCell<Vec<KeyEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let monitor = {
        let keys = keys.clone();
        KeyMonitor::local_key_down(move |e| {
            keys.borrow_mut().push(e.clone());
            e.key_code == 51 && e.modifiers.contains(Modifiers::COMMAND)
        })
    };
    let ev = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::Command,
        0.0,
        w.windowNumber(),
        None,
        ns_string!("\u{8}"),
        ns_string!("\u{8}"),
        false,
        51,
    )
    .unwrap();
    nsapp.postEvent_atStart(&ev, false);
    Cursor::PointingHand.push();
    Cursor::pop();
    check(!first_responder_is_text(), "first_responder_is_text() false in a background app");
    keep(RefCell::new(Some(monitor)));


    let demo = Rc::new(Demo {
        out,
        root,
        overlay_root,
        host,
        window,
        overlay_host,
        panel,
        status,
        web,
        web_finished,
        messages,
        text,
        lang,
        model,
        expanded,
        popover,
        scroll,
        keys,
        visible,
    });
    after(0.5, move || controls_phase(demo));
}

fn controls_phase(d: Rc<Demo>) {
    let mtm = MainThreadMarker::new().unwrap();
    let nsapp = NSApplication::sharedApplication(mtm);
    check(d.keys.borrow().iter().any(|e| e.key == Some(Key::Delete) && e.modifiers == Modifiers::COMMAND), "KeyMonitor saw ⌘⌫");
    let content = d.window.ns_window().contentView().unwrap();

    // TextField / SecureField
    let fields = find::<NSTextField>(&content);
    let field = fields.iter().find(|f| f.placeholderString().is_some_and(|p| p.to_string() == "Поиск встреч…")).cloned();
    check(field.is_some(), "TextField → NSTextField");
    if let Some(field) = &field {
        check(field.stringValue().to_string() == "Планёрка", "binding → field text");
        check(!field.isBezeled() && !field.drawsBackground() && field.focusRingType() == NSFocusRingType::None, ".plain style: no bezel/background/focus ring");
        check(field.frame().size.height == 18.0, &format!("Geist 14 one-line height 18 like SwiftUI (got {})", field.frame().size.height));
        // SAFETY: plain view-hierarchy query.
        let host_frame = unsafe { field.superview() }.unwrap().frame();
        let band = d.host.frame_of_id("search").expect("search band");
        check(
            (host_frame.origin.y - (band.origin.y + 12.0)).abs() < 0.01 && (host_frame.origin.x - (band.origin.x + 14.0)).abs() < 0.01,
            "field centred in its 42 pt band (+14 padding) like SwiftUI",
        );
        check(field.frame().origin.x == -2.0 && field.frame().size.width == host_frame.size.width + 4.0, "NSTextField overhangs host by 2 pt like SwiftUI");
        d.text.set("внешнее".into());
        d.host.render_now();
        check(field.stringValue().to_string() == "внешнее", "external state → field");
        field.setStringValue(ns_string!("набрано"));
        // SAFETY: the notification the field editor posts while typing.
        unsafe { NSNotificationCenter::defaultCenter().postNotificationName_object(objc2_app_kit::NSControlTextDidChangeNotification, Some(field)) };
        check(d.text.get() == "набрано", "typing → binding");
    }
    let secure = fields.iter().find(|f| f.isKindOfClass(NSSecureTextField::class()));
    check(secure.is_some_and(|s| s.frame().size.height == 17.0), "SecureField → NSSecureTextField, GeistMono 13 height 17 like SwiftUI");

    // Picker(.menu) and borderless Menus
    let popups = find::<NSPopUpButton>(&content);
    if let Some(picker) = popups.iter().find(|b| !b.pullsDown()) {
        let ps = picker.frame().size;
        check(ps.width == 94.5 && ps.height == 24.0, &format!("Picker(.menu) Auto/Russian 94.5×24 like SwiftUI (got {}×{})", ps.width, ps.height));
        check(picker.indexOfSelectedItem() == 0 && picker.isBordered(), "Picker shows selection, bordered push popup");
        picker.selectItemAtIndex(1);
        // SAFETY: fire the control's own action like a user selection.
        unsafe { picker.sendAction_to(picker.action(), picker.target().as_deref()) };
        check(d.lang.get() == 2, "Picker selection → binding");
    } else {
        check(false, "Picker(.menu) → NSPopUpButton");
    }
    let pulldowns: Vec<_> = popups.iter().filter(|b| b.pullsDown()).collect();
    check(pulldowns.len() == 2 && pulldowns.iter().all(|b| !b.isBordered()), "borderless Menus → borderless pull-downs");
    if let [model_menu, chip] = pulldowns[..] {
        let face = model_menu.cell().and_then(|c| c.downcast::<NSPopUpButtonCell>().ok()).and_then(|c| c.menuItem());
        check(face.is_some_and(|i| i.title().to_string() == "deepseek-chat"), "Menu label on the button face");
        let ms = superview_size(model_menu);
        // SwiftUI probe, `.custom("GeistMono-Regular", fixedSize: 12.5)` as EmberType builds fonts.
        check(ms.width == 117.0 && ms.height == 17.0, &format!("Menu (GeistMono 12.5 fixed + indicator) 117×17 like SwiftUI (got {}×{})", ms.width, ms.height));
        let cs = superview_size(chip);
        check(cs.width == 57.0 && cs.height == 17.0, &format!("LanguageChip Menu (Geist 13, no indicator) 57×17 like SwiftUI (got {}×{})", cs.width, cs.height));
        let menu = model_menu.menu().unwrap();
        let delegate = menu.delegate().unwrap();
        // SAFETY: what AppKit sends right before opening the menu.
        let _: () = unsafe { msg_send![&*delegate, menuNeedsUpdate: &*menu] };
        check(menu.numberOfItems() == 3, "Menu items rebuilt on open (title item + 2)");
        let item = menu.itemAtIndex(2).unwrap();
        // SAFETY: fire the item's own target/action.
        unsafe { nsapp.sendAction_to_from(item.action().unwrap(), item.target().as_deref(), Some(&item)) };
        check(d.model.get() == "deepseek-reasoner", "Menu item action → state");
    }
    let spinners = find::<NSProgressIndicator>(&content);
    check(spinners.len() == 1, "ProgressView spinner → NSProgressIndicator");
    if let Some(s) = spinners.first() {
        // SAFETY: NSAccessibility getters.
        let (value, enabled): (Option<Retained<AnyObject>>, bool) = unsafe { (msg_send![&**s, accessibilityValue], msg_send![&**s, isAccessibilityEnabled]) };
        let zero = value.and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok()).is_some_and(|n| n.intValue() == 0);
        check(zero && enabled, "spinner AX value 0, enabled (SwiftUI parity)");
    }

    // .help tooltip (owner callback of the host view)
    let tip: Retained<NSString> = unsafe {
        // SAFETY: NSViewToolTipOwner method implemented by the host view; userData = tooltip index.
        msg_send![&*content, view: &*content, stringForToolTip: 0isize, point: NSPoint::new(0.0, 0.0), userData: std::ptr::null_mut::<std::ffi::c_void>()]
    };
    check(tip.to_string() == "Правый клик — меню", ".help tooltip registered");

    // .context_menu is attached but not popped: NSMenu.popUpContextMenu would draw a menu window
    // on screen (and run modal tracking), which this demo must never do.

    // .popover through the engine + the direct presenter
    d.popover.set(true);

    // ScrollView + LazyVStack + ScrollProxy
    d.scroll.scroll_to(40, Some(UnitPoint::TOP));

    let d2 = d.clone();
    after(0.4, move || after_controls(d2));
}

fn after_controls(d: Rc<Demo>) {
    let mtm = MainThreadMarker::new().unwrap();
    let nsapp = NSApplication::sharedApplication(mtm);
    let content = d.window.ns_window().contentView().unwrap();
    let popover_windows = nsapp.windows().iter().filter(|w| w.class().name().to_str().is_ok_and(|n| n.contains("Popover")) && w.isVisible()).count();
    check(popover_windows == 1, ".popover(isPresented:) shows an NSPopover");
    d.popover.set(false);
    let scrolls = find::<NSScrollView>(&content);
    let offset = scrolls.first().map(|s| s.contentView().bounds().origin.y).unwrap_or(0.0);
    check((offset - 40.0 * 24.0).abs() < 1.0, &format!("ScrollProxy.scroll_to(40, .top) → offset {offset} (row 24 pt)"));
    check(write_cached_png(&content, &d.out.join("main_window_cached.png")), "main window PNG (cacheDisplay, natives)");
    check(write_layer_png(&d.root, content.bounds().size, &d.out.join("main_window_layers.png")), "main window PNG (CARenderer, engine layers)");

    // direct present_popover API
    let closed = Rc::new(Cell::new(false));
    let popover_host = Host::new(|| Text::new("Popover").padding(12.0));
    let handle = {
        let closed = closed.clone();
        present_popover(&content, Rect::new(40.0, 40.0, 20.0, 20.0), Edge::Bottom, popover_host.ns_view(), Size::new(120.0, 44.0), Rc::new(move || closed.set(true)))
    };
    check(handle.is_shown(), "present_popover shown");
    handle.set_content_size(Size::new(140.0, 50.0));
    handle.close();
    keep((popover_host, handle));

    // overlay bloom with the LiveOverlay spring
    let before = d.panel.frame();
    check(before.size.width == 120.0 && before.size.height == 40.0, "overlay starts as the 120×40 pill");
    with_animation(Animation::spring(0.28, 0.7), || d.expanded.set(true));
    let samples: Rc<RefCell<Vec<NSRect>>> = Rc::new(RefCell::new(Vec::new()));
    for i in 1..=5 {
        let (d, samples) = (d.clone(), samples.clone());
        after(0.04 * i as f64, move || samples.borrow_mut().push(d.panel.frame()));
    }
    let d2 = d.clone();
    after(1.0, move || {
        let corner = |f: &NSRect| (f.origin.x + f.size.width, f.origin.y + f.size.height);
        let end = d2.panel.frame();
        let s = samples.borrow();
        check(s.iter().any(|f| f.size.width > 121.0 && f.size.width < 359.0), "overlay window animates through intermediate sizes");
        check(end.size.width == 360.0 && end.size.height == 300.0, &format!("overlay settles at 360×300 (got {:?}, ideal {:?})", end.size, d2.overlay_host.ideal_size()));
        let c = corner(&end);
        check(s.iter().all(|f| (corner(f).0 - c.0).abs() < 0.5 && (corner(f).1 - c.1).abs() < 0.5), "top-right corner pinned during the bloom");
        check(write_layer_png(&d2.overlay_root, end.size, &d2.out.join("overlay_card.png")), "overlay PNG (CARenderer)");
        check(write_cached_png(&d2.panel.ns_panel().contentView().unwrap(), &d2.out.join("overlay_card_cached.png")), "overlay PNG (cacheDisplay)");
        let fade_done = Rc::new(Cell::new(!d2.visible));
        if d2.visible {
            let f = fade_done.clone();
            d2.panel.fade_out(move || f.set(true));
        }
        let d3 = d2.clone();
        let ready = {
            let (closed, fade_done, d) = (closed.clone(), fade_done.clone(), d2.clone());
            move || closed.get() && fade_done.get() && d.web_finished.get() && JS_DONE.with(|j| j.get()) >= 5 && !d.messages.borrow().is_empty()
        };
        wait_until(60, ready, move || finish(&d3, &closed, &fade_done));
    });
}

fn finish(d: &Demo, popover_closed: &Cell<bool>, fade_done: &Cell<bool>) {
    check(popover_closed.get(), "present_popover on_close fired");
    check(fade_done.get(), "overlay hidden");
    check(d.web_finished.get(), "WKWebView didFinish (Ember editor bundle)");
    let msgs = d.messages.borrow();
    check(
        msgs.iter().any(|(n, b)| n == "sage" && b["type"] == "doc" && b["text"] == "# Привет из Rust\n\nТекст." && b["epoch"] == 7),
        &format!("sage bridge message JS → Rust ({} received)", msgs.len()),
    );
    let web_png = d.out.join("webview.png");
    check(write_cached_png(d.web.ns_view(), &web_png), "web view PNG written (WebKit draws remotely; may be blank)");
    let closed = Rc::new(Cell::new(false));
    {
        let closed = closed.clone();
        d.window.on_close(move || closed.set(true));
    }
    d.window.close();
    check(closed.get() && !d.window.is_visible(), "window close → on_close, hidden, reusable");
    d.panel.order_out();
    d.overlay_host.close();
    d.host.close();
    let _ = &d.status;
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(&autosave_defaults_key(AUTOSAVE)));
    let failures = FAILURES.with(|f| f.borrow().clone());
    println!("{} failure(s); PNGs in {}", failures.len(), d.out.display());
    let _ = AnyObject::class;
    std::process::exit(if failures.is_empty() { 0 } else { 1 });
}
