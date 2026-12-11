//! Integration point for AppKit-backed views (`NativeSpec`), menus, SF Symbol / image rendering.
//! Concrete controls (text fields, pickers, web view, popovers, windows…) live in `crate::appkit`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{define_class, msg_send, sel, AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSColorSpace, NSGraphicsContext, NSImage, NSImageSymbolConfiguration, NSMenu, NSMenuItem, NSView};
use objc2_core_foundation::{CFRetained, CGRect};
use objc2_core_graphics::{CGBlendMode, CGColor, CGContext, CGImage};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::color::{Color, ColorScheme};
use crate::env::Env;
use crate::events::{Key, KeyEquivalent, KeyPressResult, Modifiers};
use crate::font::Font;
use crate::geometry::{Proposal, Size};
use crate::state::Binding;
use crate::view::{native, ImageSource, View};

pub mod scroll;

/// Context handed to a native view on mount/update: inherited environment + focus/submit/key
/// bindings collected from `.focused`, `.on_submit`, `.on_key_press`, `.disabled` above it.
#[derive(Clone, Default)]
pub struct NativeCx {
    pub env: Option<Env>,
    pub enabled: bool,
    pub focused: Option<Binding<bool>>,
    pub on_submit: Option<Rc<dyn Fn()>>,
    pub key_press: Vec<(Key, Rc<dyn Fn() -> KeyPressResult>)>,
}

impl NativeCx {
    pub fn scheme(&self) -> ColorScheme {
        self.env.as_ref().map(|e| e.color_scheme).unwrap_or_default()
    }
    pub fn font(&self) -> Font {
        self.env.as_ref().and_then(|e| e.font.clone()).unwrap_or_else(Font::body)
    }
    /// Foreground colour (`Color.primary` when unset / non-colour paint).
    pub fn foreground(&self) -> Color {
        self.env.as_ref().and_then(|e| e.foreground_paint().as_color()).unwrap_or(Color::PRIMARY)
    }
    /// Invokes the `.on_key_press` handler for `k`, if any.
    pub fn key_press(&self, k: Key) -> KeyPressResult {
        for (kk, f) in &self.key_press {
            if *kk == k {
                return f();
            }
        }
        KeyPressResult::Ignored
    }
}

/// An AppKit view hosted in the ember-ui tree (SwiftUI `NSViewRepresentable`).
///
/// Lifecycle: the host calls `make` once per identity (or when `kind` changes), then `update`
/// after every render with the latest context, sets the view frame from layout (host
/// coordinates, flipped) and z-orders it among ember-ui content. `size_that_fits` is the layout
/// contract (SwiftUI `sizeThatFits`).
pub trait NativeSpec {
    /// Reuse key: a mounted view is reused while the kind stays the same.
    fn kind(&self) -> &'static str;
    fn make(&self, cx: &NativeCx) -> Retained<NSView>;
    fn update(&self, view: &NSView, cx: &NativeCx);
    fn size_that_fits(&self, p: Proposal, env: &Env) -> Size;
    /// Called once when the view leaves the tree (before `removeFromSuperview`).
    fn unmount(&self, _view: &NSView) {}
}

/// Public constructor for native views (`NativeView::new(spec)`).
pub struct NativeView;

impl NativeView {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(spec: Rc<dyn NativeSpec>) -> View {
        native(spec)
    }
}

/// `ClosureNative` callbacks (`NSViewRepresentable` make / update / sizeThatFits).
pub type NativeMakeFn = Box<dyn Fn(&NativeCx) -> Retained<NSView>>;
pub type NativeUpdateFn = Box<dyn Fn(&NSView, &NativeCx)>;
pub type NativeSizeFn = Box<dyn Fn(Proposal, &Env) -> Size>;
/// (symbol name, point-size bits, weight bits).
type SymbolKey = (String, u64, u64);

/// Closure-based `NSViewRepresentable`.
pub struct ClosureNative {
    pub kind: &'static str,
    pub make: NativeMakeFn,
    pub update: NativeUpdateFn,
    pub size: NativeSizeFn,
}

impl NativeSpec for ClosureNative {
    fn kind(&self) -> &'static str {
        self.kind
    }
    fn make(&self, cx: &NativeCx) -> Retained<NSView> {
        (self.make)(cx)
    }
    fn update(&self, view: &NSView, cx: &NativeCx) {
        (self.update)(view, cx)
    }
    fn size_that_fits(&self, p: Proposal, env: &Env) -> Size {
        (self.size)(p, env)
    }
}

// ---------------------------------------------------------------- menus

/// A menu entry for context menus, status-item menus and the app menu.
#[derive(Clone)]
pub struct MenuItem {
    pub title: String,
    pub action: Option<Rc<dyn Fn()>>,
    pub key: Option<(KeyEquivalent, Modifiers)>,
    pub enabled: bool,
    pub checked: bool,
    pub destructive: bool,
    pub separator: bool,
    pub submenu: Option<Vec<MenuItem>>,
    /// Standard selector sent down the responder chain (e.g. `terminate:`, `copy:`).
    pub selector: Option<&'static str>,
}

impl MenuItem {
    pub fn action(title: &str, f: impl Fn() + 'static) -> MenuItem {
        MenuItem { title: title.into(), action: Some(Rc::new(f)), key: None, enabled: true, checked: false, destructive: false, separator: false, submenu: None, selector: None }
    }
    /// SwiftUI `Button(role: .destructive)` in a menu.
    pub fn destructive(title: &str, f: impl Fn() + 'static) -> MenuItem {
        let mut m = MenuItem::action(title, f);
        m.destructive = true;
        m
    }
    pub fn separator() -> MenuItem {
        MenuItem { title: String::new(), action: None, key: None, enabled: true, checked: false, destructive: false, separator: true, submenu: None, selector: None }
    }
    pub fn submenu(title: &str, items: Vec<MenuItem>) -> MenuItem {
        MenuItem { title: title.into(), action: None, key: None, enabled: true, checked: false, destructive: false, separator: false, submenu: Some(items), selector: None }
    }
    /// Item sending a standard AppKit action (`"terminate:"`, `"hide:"`, `"copy:"`, …) to the
    /// first responder / NSApp.
    pub fn standard(title: &str, selector: &'static str) -> MenuItem {
        MenuItem { title: title.into(), action: None, key: None, enabled: true, checked: false, destructive: false, separator: false, submenu: None, selector: Some(selector) }
    }
    pub fn key(mut self, k: KeyEquivalent, m: Modifiers) -> MenuItem {
        self.key = Some((k, m));
        self
    }
    pub fn enabled(mut self, e: bool) -> MenuItem {
        self.enabled = e;
        self
    }
    pub fn checked(mut self, c: bool) -> MenuItem {
        self.checked = c;
        self
    }
}

pub struct ActionIvars {
    f: RefCell<Option<Rc<dyn Fn()>>>,
}

define_class!(
    /// Target object forwarding `fire:` to a Rust closure (menu items, controls).
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EmberUIActionTarget"]
    #[ivars = ActionIvars]
    pub struct ActionTarget;

    impl ActionTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, _sender: Option<&AnyObject>) {
            crate::guard::contain("ActionTarget.fire", || {
                let f = self.ivars().f.try_borrow().ok().and_then(|f| f.clone());
                if let Some(f) = f {
                    f();
                }
            });
        }
    }
);

impl ActionTarget {
    pub fn new(mtm: MainThreadMarker, f: Rc<dyn Fn()>) -> Retained<ActionTarget> {
        let this = ActionTarget::alloc(mtm).set_ivars(ActionIvars { f: RefCell::new(Some(f)) });
        unsafe { msg_send![super(this), init] }
    }
    pub fn set(&self, f: Option<Rc<dyn Fn()>>) {
        drop(self.ivars().f.replace(f));
    }
    pub fn action() -> objc2::runtime::Sel {
        sel!(fire:)
    }
}

thread_local! {
    /// Targets must outlive their menus; menus are rebuilt per presentation so a bounded pool is kept.
    static TARGETS: RefCell<Vec<Retained<ActionTarget>>> = const { RefCell::new(Vec::new()) };
}

/// Builds an `NSMenu` from items (targets retained by ember-ui).
pub fn build_menu(items: &[MenuItem]) -> Retained<NSMenu> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for it in items {
        menu.addItem(&build_item(mtm, it));
    }
    menu
}

fn build_item(mtm: MainThreadMarker, it: &MenuItem) -> Retained<NSMenuItem> {
    if it.separator {
        return NSMenuItem::separatorItem(mtm);
    }
    let key = it.key.map(|(k, _)| k.ns_string()).unwrap_or_default();
    let sel = match (&it.action, it.selector) {
        (Some(_), _) => Some(ActionTarget::action()),
        (None, Some(s)) => Some(objc2::runtime::Sel::register(&std::ffi::CString::new(s).unwrap())),
        _ => None,
    };
    // SAFETY: standard initializer.
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(&it.title), sel, &NSString::from_str(&key)) };
    if let Some((_, m)) = it.key {
        item.setKeyEquivalentModifierMask(m.to_ns());
    }
    if let Some(f) = &it.action {
        let t = ActionTarget::new(mtm, f.clone());
        unsafe { item.setTarget(Some(&t)) };
        TARGETS.with(|ts| {
            let mut ts = ts.borrow_mut();
            if ts.len() > 4096 {
                ts.drain(..2048);
            }
            ts.push(t);
        });
    }
    item.setEnabled(it.enabled);
    if it.checked {
        item.setState(objc2_app_kit::NSControlStateValueOn);
    }
    if let Some(sub) = &it.submenu {
        let m = build_menu(sub);
        m.setTitle(&NSString::from_str(&it.title));
        item.setSubmenu(Some(&m));
    }
    item
}

// ---------------------------------------------------------------- colours / images

/// `c` resolved in sRGB under `scheme`'s appearance (`None` off the main thread).
fn appearance_color(c: &NSColor, scheme: ColorScheme) -> Option<[f64; 4]> {
    MainThreadMarker::new()?;
    let name = unsafe { if scheme == ColorScheme::Dark { objc2_app_kit::NSAppearanceNameDarkAqua } else { objc2_app_kit::NSAppearanceNameAqua } };
    let appearance = objc2_app_kit::NSAppearance::appearanceNamed(name)?;
    let out = std::cell::Cell::new(None);
    appearance.performAsCurrentDrawingAppearance(&block2::RcBlock::new(|| {
        if let Some(s) = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) {
            out.set(Some([s.redComponent(), s.greenComponent(), s.blueComponent(), s.alphaComponent()]));
        }
    }));
    out.get()
}

fn dynamic_system_color(c: &NSColor, light: [u8; 3], dark: [u8; 3]) -> Color {
    let pick = |scheme, f: [u8; 3]| {
        let [r, g, b, a] = appearance_color(c, scheme).unwrap_or([f[0] as f64 / 255.0, f[1] as f64 / 255.0, f[2] as f64 / 255.0, 1.0]);
        Color::srgb(r, g, b, a)
    };
    Color::dynamic(pick(ColorScheme::Light, light), pick(ColorScheme::Dark, dark))
}

/// Markdown link colour of SwiftUI `Text` hosted in a window without `.tint`: `NSColor.linkColor`
/// (probe: NSHostingView renders links #0068DA light / #419CFF dark, not the user's accent).
pub fn window_link_color() -> Color {
    dynamic_system_color(&NSColor::linkColor(), [0, 104, 218], [65, 156, 255])
}

/// Markdown link colour under `ImageRenderer` (no window): SwiftUI's default `Color.accentColor`
/// = `NSColor.systemBlue` (probe: #0088FF light / #0091FF dark).
pub fn renderer_link_color() -> Color {
    dynamic_system_color(&NSColor::systemBlueColor(), [0, 136, 255], [0, 145, 255])
}

fn symbol_image(name: &str, point_size: f64, weight: f64) -> Option<Retained<NSImage>> {
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(point_size, weight);
    img.imageWithSymbolConfiguration(&cfg)
}

/// CoreUI vector glyph behind an SF Symbol `NSImage` (`NSSymbolImageRep.vectorGlyph`, a
/// `CUINamedVectorGlyph`). SwiftUI lays symbols out and draws them from this glyph's geometry; the
/// `NSImage` only exposes whole-point sizes and draws on a pixel-snapped bitmap grid.
struct SymbolGlyph {
    glyph: Retained<AnyObject>,
    /// Frame of `Image(systemName:)`: content bounds, rounded to the glyph's pixel grid.
    content: Size,
    /// Ink box origin inside the frame (rounded alignment rect, measured from the top-left).
    inset: (f64, f64),
    /// Unrounded ink box height (glyph path units are points × `scale`).
    ink_height: f64,
    scale: f64,
    /// `preferredRenderingMode == hierarchical`: SwiftUI draws secondary/tertiary layers at reduced opacity.
    hierarchical: bool,
}

fn symbol_glyph(img: &NSImage) -> Option<SymbolGlyph> {
    let rep = img.representations().firstObject()?;
    if !rep.class().responds_to(sel!(vectorGlyph)) {
        return None;
    }
    // SAFETY: `vectorGlyph` exists on NSSymbolImageRep (checked above) and returns an object.
    let glyph: Option<Retained<AnyObject>> = unsafe { msg_send![&*rep, vectorGlyph] };
    let glyph = glyph?;
    let has = |s| glyph.class().responds_to(s);
    if ![sel!(contentBounds), sel!(alignmentRect), sel!(alignmentRectUnrounded), sel!(scale), sel!(preferredRenderingMode), sel!(drawInContext:), sel!(numberOfHierarchyLayers), sel!(drawHierarchyLayerAtIndex:inContext:withColorResolver:)]
        .into_iter()
        .all(has)
    {
        return None;
    }
    // SAFETY: selectors checked above; signatures from the CUINamedVectorGlyph method encodings.
    let (content, align, align_u, scale, mode): (CGRect, CGRect, CGRect, f64, isize) = unsafe {
        (msg_send![&*glyph, contentBounds], msg_send![&*glyph, alignmentRect], msg_send![&*glyph, alignmentRectUnrounded], msg_send![&*glyph, scale], msg_send![&*glyph, preferredRenderingMode])
    };
    Some(SymbolGlyph {
        glyph,
        content: Size::new(content.size.width, content.size.height),
        inset: (align.origin.x, align.origin.y),
        ink_height: align_u.size.height,
        scale: if scale > 0.0 { scale } else { 2.0 },
        hierarchical: mode == 3,
    })
}

impl SymbolGlyph {
    /// Draws the glyph (black; the caller tints with `SourceIn`) into `ctx` (y-up, points) for a frame
    /// of `slot` points, at SwiftUI's exact sub-pixel position: the ink box sits at the rounded
    /// alignment inset from the frame's top-left, the content centred in larger slots.
    fn draw(&self, ctx: &CGContext, slot: Size) {
        let ox = (slot.width - self.content.width) / 2.0 + self.inset.0;
        let oy = (slot.height - self.content.height) / 2.0 + self.content.height - self.inset.1 - self.ink_height;
        CGContext::save_g_state(Some(ctx));
        CGContext::translate_ctm(Some(ctx), ox, oy);
        CGContext::scale_ctm(Some(ctx), 1.0 / self.scale, 1.0 / self.scale);
        CGContext::set_rgb_fill_color(Some(ctx), 0.0, 0.0, 0.0, 1.0);
        if self.hierarchical {
            // SwiftUI's hierarchical opacities per level: primary 1, secondary 0.5, tertiary 0.25.
            let colors = [1.0, 0.5, 0.25].map(|a| CGColor::new_srgb(0.0, 0.0, 0.0, a));
            let resolver = block2::RcBlock::new(move |_layer: isize, level: isize| -> *const CGColor { &*colors[level.clamp(0, 2) as usize] });
            // SAFETY: selectors checked in `symbol_glyph`; the resolver keeps its colours alive.
            let n: usize = unsafe { msg_send![&*self.glyph, numberOfHierarchyLayers] };
            for i in 0..n {
                let _: () = unsafe { msg_send![&*self.glyph, drawHierarchyLayerAtIndex: i, inContext: ctx, withColorResolver: &*resolver] };
            }
        } else {
            let _: () = unsafe { msg_send![&*self.glyph, drawInContext: ctx] };
        }
        CGContext::restore_g_state(Some(ctx));
    }
}

thread_local! {
    static SYMBOL_METRICS: RefCell<HashMap<SymbolKey, (Size, f64)>> = RefCell::new(HashMap::new());
}

/// (size, baseline from top) of `Image(systemName:)` with `font`: the glyph's pixel-rounded content
/// bounds; the baseline sits `NSImage.alignmentRect.origin.y` above the bottom (probe-verified).
pub fn symbol_metrics(name: &str, font: &Font) -> (Size, f64) {
    let weight = font.weight.map(|w| w.ns_value()).unwrap_or(0.0);
    let k = (name.to_string(), font.size.to_bits(), weight.to_bits());
    if let Some(v) = SYMBOL_METRICS.with(|m| m.borrow().get(&k).copied()) {
        return v;
    }
    let v = match symbol_image(name, font.size, weight) {
        Some(img) => {
            let ar = img.alignmentRect();
            // Without CoreUI's glyph: width = alignment width (= content width), height = whole-point image height.
            let size = symbol_glyph(&img).map(|g| g.content).unwrap_or_else(|| Size::new(ar.size.width, img.size().height));
            (size, size.height - ar.origin.y)
        }
        None => (Size::ZERO, 0.0),
    };
    SYMBOL_METRICS.with(|m| m.borrow_mut().insert(k, v));
    v
}

pub fn file_image_size(path: &str) -> Size {
    let Some(_mtm) = MainThreadMarker::new() else { return Size::ZERO };
    match NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path)) {
        Some(i) => {
            let s = i.size();
            Size::new(s.width, s.height)
        }
        None => Size::ZERO,
    }
}

/// Rasterises an image source (SF Symbols tinted with `tint`) at `scale`.
pub(crate) fn render_image(source: &ImageSource, size: Size, point_size: f64, weight: f64, tint: Option<&Color>, scheme: ColorScheme, scale: f64) -> Option<CFRetained<CGImage>> {
    let img: Retained<NSImage> = match source {
        ImageSource::System(name) => symbol_image(name, point_size, weight)?,
        ImageSource::Ns(i) => i.clone(),
        ImageSource::File(p) => NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(p))?,
    };
    let (w, h) = ((size.width * scale).ceil() as usize, (size.height * scale).ceil() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let ctx = crate::gfx::bitmap_context(w, h);
    CGContext::scale_ctm(Some(&ctx), scale, scale);
    let glyph = if matches!(source, ImageSource::System(_)) { symbol_glyph(&img) } else { None };
    if let Some(g) = &glyph {
        g.draw(&ctx, size);
    } else {
        let gc = NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, false);
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&gc));
        let is = img.size();
        // Symbols without a CoreUI glyph: centred in the slot; other images fill it.
        let r = NSRect::new(NSPoint::new((size.width - is.width) / 2.0, (size.height - is.height) / 2.0), NSSize::new(is.width, is.height));
        let r = if matches!(source, ImageSource::System(_)) { r } else { NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width, size.height)) };
        img.drawInRect(r);
        NSGraphicsContext::restoreGraphicsState_class();
    }
    if let (Some(t), true) = (tint, matches!(source, ImageSource::System(_)) || img.isTemplate()) {
        let [cr, cg, cb, ca] = t.resolve(scheme);
        CGContext::set_blend_mode(Some(&ctx), CGBlendMode::SourceIn);
        CGContext::set_rgb_fill_color(Some(&ctx), cr, cg, cb, ca);
        CGContext::fill_rect(Some(&ctx), CGRect { origin: objc2_core_foundation::CGPoint { x: 0.0, y: 0.0 }, size: objc2_core_foundation::CGSize { width: size.width, height: size.height } });
    }
    Some(crate::gfx::context_image(&ctx))
}


/// `NSColor.selectedTextBackgroundColor` per scheme (text selection highlight).
pub(crate) fn selection_color(scheme: ColorScheme) -> [f64; 4] {
    appearance_color(&NSColor::selectedTextBackgroundColor(), scheme).unwrap_or([0.7, 0.84, 1.0, 1.0])
}

/// Puts `text` on the general pasteboard as a plain string.
pub(crate) fn copy_to_pasteboard(text: &str) {
    let pb = objc2_app_kit::NSPasteboard::generalPasteboard();
    pb.clearContents();
    // SAFETY: static pasteboard type constant.
    pb.setString_forType(&NSString::from_str(text), unsafe { objc2_app_kit::NSPasteboardTypeString });
}

/// Rasterises a native control offscreen (snapshot mode): the view is made/updated from its spec,
/// sized to `size` and drawn with `displayRectIgnoringOpacity:inContext:` under `scheme`'s
/// appearance.
pub(crate) fn render_native_image(spec: &Rc<dyn NativeSpec>, cx: &NativeCx, size: Size, scheme: ColorScheme, scale: f64) -> Option<CFRetained<CGImage>> {
    let (w, h) = ((size.width * scale).ceil() as usize, (size.height * scale).ceil() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let view = spec.make(cx);
    // SAFETY: static appearance names.
    let name = unsafe { if scheme == ColorScheme::Dark { objc2_app_kit::NSAppearanceNameDarkAqua } else { objc2_app_kit::NSAppearanceNameAqua } };
    let appearance = objc2_app_kit::NSAppearance::appearanceNamed(name)?;
    objc2_app_kit::NSAppearanceCustomization::setAppearance(&*view, Some(&appearance));
    view.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width, size.height)));
    spec.update(&view, cx);
    view.layoutSubtreeIfNeeded();
    let ctx = crate::gfx::bitmap_context(w, h);
    CGContext::scale_ctm(Some(&ctx), scale, scale);
    let gc = NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, false);
    let bounds = view.bounds();
    appearance.performAsCurrentDrawingAppearance(&block2::RcBlock::new(|| {
        view.displayRectIgnoringOpacity_inContext(bounds, &gc);
    }));
    spec.unmount(&view);
    Some(crate::gfx::context_image(&ctx))
}
