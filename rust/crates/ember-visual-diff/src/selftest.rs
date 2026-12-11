//! Snapshot fidelity self-test: a known CALayer scene (continuous corners + CA shadow, CIGaussianBlur,
//! conic gradient through a shape mask + blur, radial gradient, Core Text, gradient alpha mask) is
//! rendered with `ember_ui::snapshot_layer` (CARenderer) and with `CALayer.renderInContext`, and both
//! are compared with SwiftUI `ImageRenderer` output of the same scene (`selftest/scene.swift`,
//! compiled with `swiftc`). Also checks presentation-time rendering of a running animation.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::ptr::NonNull;

use ember_ui::prelude::*;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_foundation::{CFAttributedString, CFRetained, CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColor, CGColorSpace, CGContext, CGPath};
use objc2_core_image::CIFilter;
use objc2_core_text::{CTFont, CTLine};
use objc2_foundation::{NSArray, NSAttributedString, NSDictionary, NSNumber, NSObjectNSKeyValueCoding, NSString};
use objc2_quartz_core::{
    kCACornerCurveContinuous, kCAGradientLayerConic, kCAGradientLayerRadial, kCAMediaTimingFunctionLinear, CABasicAnimation, CAGradientLayer, CALayer,
    CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CATransaction,
};

use crate::diff::{compare, Image, Tolerance};
use crate::report::{self, CaseImages, CaseResult, Status};

const W: f64 = 320.0;
const H: f64 = 200.0;
const SCALE: f64 = 2.0;

unsafe extern "C" {
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, w: usize, h: usize, bpc: usize, bpr: usize, space: *const CGColorSpace, info: u32) -> *mut CGContext;
    fn CGBitmapContextGetData(ctx: *const CGContext) -> *mut u8;
}

fn obj<T: ?Sized>(r: &T) -> &AnyObject {
    // SAFETY: only used with CF types that are valid Objective-C objects (toll-free bridged).
    unsafe { &*(r as *const T as *const AnyObject) }
}

fn cg(hex: u32, a: f64) -> CFRetained<CGColor> {
    CGColor::new_srgb(((hex >> 16) & 0xff) as f64 / 255.0, ((hex >> 8) & 0xff) as f64 / 255.0, (hex & 0xff) as f64 / 255.0, a)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect { origin: CGPoint { x, y }, size: CGSize { width: w, height: h } }
}

// ---------------------------------------------------------------- Core Text layer
struct TextIvars {
    line: RefCell<Option<CFRetained<CTLine>>>,
    ascent: Cell<f64>,
}

define_class!(
    #[unsafe(super(CALayer))]
    #[name = "EmberVisualDiffTextLayer"]
    #[ivars = TextIvars]
    struct TextLayer;

    impl TextLayer {
        #[unsafe(method(drawInContext:))]
        fn draw_in_context(&self, ctx: &CGContext) {
            let h = self.bounds().size.height;
            CGContext::save_g_state(Some(ctx));
            if !self.contentsAreFlipped() {
                CGContext::translate_ctm(Some(ctx), 0.0, h);
                CGContext::scale_ctm(Some(ctx), 1.0, -1.0);
            }
            ember_ui::metrics::configure_text_context(ctx);
            CGContext::translate_ctm(Some(ctx), 0.0, self.ivars().ascent.get());
            CGContext::scale_ctm(Some(ctx), 1.0, -1.0);
            CGContext::set_text_position(Some(ctx), 0.0, 0.0);
            if let Some(l) = &*self.ivars().line.borrow() {
                // SAFETY: valid line and context.
                unsafe { l.draw(ctx) };
            }
            CGContext::restore_g_state(Some(ctx));
        }
    }
);

fn text_layer(s: &str, font: &str, size: f64, color: u32, x: f64, y: f64) -> Retained<CALayer> {
    // SAFETY: Core Text constructors with valid arguments; NSAttributedString ↔ CFAttributedString bridge.
    let f = unsafe { CTFont::with_name(&CFString::from_str(font), size, std::ptr::null()) };
    let col = cg(color, 1.0);
    let k1 = NSString::from_str("NSFont");
    let k2 = NSString::from_str("CTForegroundColor");
    let dict = NSDictionary::<NSString, AnyObject>::from_slices(&[&*k1, &*k2], &[obj(&*f), obj(&*col)]);
    let astr = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), &dict) };
    let cfa: &CFAttributedString = unsafe { &*(Retained::as_ptr(&astr) as *const CFAttributedString) };
    let line = unsafe { CTLine::with_attributed_string(cfa) };
    let (mut a, mut d, mut l) = (0.0, 0.0, 0.0);
    let w = unsafe { line.typographic_bounds(&mut a, &mut d, &mut l) };
    let this = TextLayer::alloc().set_ivars(TextIvars { line: RefCell::new(Some(line)), ascent: Cell::new(a) });
    let layer: Retained<TextLayer> = unsafe { msg_send![super(this), init] };
    layer.setFrame(rect(x, y, w.ceil(), (a + d + l).ceil()));
    layer.setNeedsDisplay();
    Retained::into_super(layer)
}

fn set_blur(l: &CALayer, r: f64) {
    // SAFETY: CIGaussianBlur exists on every macOS; KVC on its documented input key.
    let f = unsafe { CIFilter::filterWithName(&NSString::from_str("CIGaussianBlur")) }.expect("CIGaussianBlur");
    unsafe { f.setValue_forKey(Some(&NSNumber::new_f64(r)), &NSString::from_str("inputRadius")) };
    let arr = NSArray::from_retained_slice(&[Retained::into_super(Retained::into_super(f))]);
    unsafe { l.setFilters(Some(&arr)) };
}

fn set_colors(l: &CAGradientLayer, cols: &[CFRetained<CGColor>]) {
    let objs: Vec<&AnyObject> = cols.iter().map(|c| obj(&**c)).collect();
    // SAFETY: an array of CGColors, as CAGradientLayer.colors expects.
    unsafe { l.setColors(Some(&NSArray::from_slice(&objs))) };
}

fn set_scale(l: &CALayer, s: f64) {
    l.setContentsScale(s);
    if let Some(m) = l.mask() {
        set_scale(&m, s);
    }
    // SAFETY: main-thread read of the sublayer array.
    if let Some(subs) = unsafe { l.sublayers() } {
        for c in subs.iter() {
            set_scale(&c, s);
        }
    }
}

/// The validation scene; `scene.swift` is its SwiftUI twin (keep in sync).
fn scene() -> Retained<CALayer> {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let root = CALayer::new();
    root.setFrame(rect(0.0, 0.0, W, H));
    root.setGeometryFlipped(true);
    root.setBackgroundColor(Some(&cg(0x0E0E10, 1.0)));

    // 1. card: continuous r14 + accent glow (SwiftUI .shadow(accent .6, radius 22, y 8)) + 1 pt border
    let shadow = CALayer::new();
    shadow.setFrame(rect(20.0, 20.0, 150.0, 90.0));
    shadow.setBackgroundColor(Some(&cg(0x1C1C1F, 1.0)));
    shadow.setCornerRadius(14.0);
    shadow.setCornerCurve(unsafe { kCACornerCurveContinuous });
    shadow.setShadowColor(Some(&cg(0xF97316, 0.6)));
    shadow.setShadowOpacity(1.0);
    shadow.setShadowRadius(22.0);
    shadow.setShadowOffset(CGSize { width: 0.0, height: 8.0 });
    root.addSublayer(&shadow);
    let card = CALayer::new();
    card.setFrame(rect(20.0, 20.0, 150.0, 90.0));
    card.setBackgroundColor(Some(&cg(0x1C1C1F, 1.0)));
    card.setCornerRadius(14.0);
    card.setCornerCurve(unsafe { kCACornerCurveContinuous });
    card.setBorderWidth(1.0);
    card.setBorderColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 0.07)));
    root.addSublayer(&card);

    // 2. circle + CIGaussianBlur 6 (SwiftUI .blur(radius: 6))
    let blur = CAShapeLayer::new();
    blur.setFrame(rect(200.0, 24.0, 64.0, 64.0));
    blur.setPath(Some(&*unsafe { CGPath::with_ellipse_in_rect(rect(0.0, 0.0, 64.0, 64.0), std::ptr::null()) }));
    blur.setFillColor(Some(&cg(0xF97316, 1.0)));
    set_blur(&blur, 6.0);
    root.addSublayer(&blur);

    // 3. conic gradient through a stroked-ring mask, blur 2 on a wrapper
    let conic = CAGradientLayer::new();
    conic.setFrame(rect(20.0, 130.0, 50.0, 50.0));
    conic.setType(unsafe { kCAGradientLayerConic });
    conic.setStartPoint(CGPoint { x: 0.5, y: 0.5 });
    conic.setEndPoint(CGPoint { x: 1.0, y: 0.5 });
    set_colors(&conic, &[cg(0xF97316, 1.0), cg(0x34D399, 1.0), cg(0x60A5FA, 1.0), cg(0xF97316, 1.0)]);
    let ring = CAShapeLayer::new();
    ring.setFrame(rect(0.0, 0.0, 50.0, 50.0));
    ring.setPath(Some(&*unsafe { CGPath::with_ellipse_in_rect(rect(2.0, 2.0, 46.0, 46.0), std::ptr::null()) }));
    ring.setFillColor(None);
    ring.setStrokeColor(Some(&cg(0, 1.0)));
    ring.setLineWidth(4.0);
    unsafe { conic.setMask(Some(&ring)) };
    let wrap = CALayer::new();
    wrap.setFrame(rect(0.0, 0.0, W, H));
    wrap.addSublayer(&conic);
    set_blur(&wrap, 2.0);
    root.addSublayer(&wrap);

    // 4. radial gradient circle
    let radial = CAGradientLayer::new();
    radial.setFrame(rect(90.0, 130.0, 50.0, 50.0));
    radial.setType(unsafe { kCAGradientLayerRadial });
    radial.setStartPoint(CGPoint { x: 0.5, y: 0.5 });
    radial.setEndPoint(CGPoint { x: 1.0, y: 1.0 });
    set_colors(&radial, &[cg(0xFB923C, 1.0), cg(0xF97316, 0.0)]);
    radial.setCornerRadius(25.0);
    radial.setMasksToBounds(true);
    root.addSublayer(&radial);

    // 5. Core Text
    root.addSublayer(&text_layer("Планёрка · Sprint", "Geist-SemiBold", 17.0, 0xF5F5F4, 160.0, 124.0));

    // 6. linear gradient through a linear alpha mask
    let lin = CAGradientLayer::new();
    lin.setFrame(rect(160.0, 160.0, 140.0, 24.0));
    lin.setStartPoint(CGPoint { x: 0.0, y: 0.5 });
    lin.setEndPoint(CGPoint { x: 1.0, y: 0.5 });
    set_colors(&lin, &[cg(0xF97316, 1.0), cg(0x60A5FA, 1.0)]);
    let m = CAGradientLayer::new();
    m.setFrame(rect(0.0, 0.0, 140.0, 24.0));
    m.setStartPoint(CGPoint { x: 0.0, y: 0.5 });
    m.setEndPoint(CGPoint { x: 1.0, y: 0.5 });
    set_colors(&m, &[cg(0, 1.0), cg(0, 0.0)]);
    unsafe { lin.setMask(Some(&m)) };
    root.addSublayer(&lin);

    set_scale(&root, SCALE);
    CATransaction::commit();
    root
}

/// `CALayer.renderInContext` of the same scene (the technique the snapshot does NOT use).
fn render_in_context(root: &CALayer) -> Image {
    let (wp, hp) = ((W * SCALE) as usize, (H * SCALE) as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
    // SAFETY: CG-allocated RGBA8 premultiplied bitmap (kCGImageAlphaPremultipliedLast | ByteOrder32Big).
    let raw = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), wp, hp, 8, wp * 4, &*space, 1 | (4 << 12)) };
    let ctx = unsafe { CFRetained::from_raw(NonNull::new(raw).expect("bitmap context")) };
    fn display(l: &CALayer) {
        l.displayIfNeeded();
        if let Some(m) = l.mask() {
            display(&m);
        }
        if let Some(subs) = unsafe { l.sublayers() } {
            for c in subs.iter() {
                display(&c);
            }
        }
    }
    display(root);
    CGContext::translate_ctm(Some(&ctx), 0.0, hp as f64);
    CGContext::scale_ctm(Some(&ctx), SCALE, -SCALE);
    root.renderInContext(&ctx);
    let p = unsafe { CGBitmapContextGetData(&*ctx) };
    let data = unsafe { std::slice::from_raw_parts(p, wp * hp * 4) }.to_vec();
    let premul = RgbaImage { width: wp as u32, height: hp as u32, data };
    crate::straight(&premul)
}

fn swiftui_reference(out: &Path) -> Result<Image, String> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("selftest/scene.swift");
    let bin = out.join("selftest-scene");
    let st = std::process::Command::new("swiftc")
        .args(["-O", "-parse-as-library"])
        .arg(&src)
        .arg("-o")
        .arg(&bin)
        .status()
        .map_err(|e| format!("swiftc: {e}"))?;
    if !st.success() {
        return Err(format!("swiftc failed ({st})"));
    }
    let png = out.join("selftest-swiftui.png");
    let st = std::process::Command::new(&bin).arg(&png).arg(resources_dir().join("fonts")).status().map_err(|e| format!("{}: {e}", bin.display()))?;
    if !st.success() {
        return Err(format!("SwiftUI scene render failed ({st})"));
    }
    Image::read_png(&png)
}

fn crop(img: &Image, x: f64, y: f64, w: f64, h: f64) -> Image {
    let (x0, y0) = ((x * SCALE) as u32, (y * SCALE) as u32);
    let (cw, ch) = (((w * SCALE) as u32).min(img.width - x0), ((h * SCALE) as u32).min(img.height - y0));
    let mut data = Vec::with_capacity((cw * ch * 4) as usize);
    for yy in y0..y0 + ch {
        let i = ((yy * img.width + x0) * 4) as usize;
        data.extend_from_slice(&img.data[i..i + (cw * 4) as usize]);
    }
    Image::new(cw, ch, data)
}

/// Regions of the scene, in points.
const REGIONS: [(&str, &str, [f64; 4]); 6] = [
    ("shadow", "continuous r14 card + accent glow r22 y8 + border", [0.0, 0.0, 195.0, 122.0]),
    ("blur", "circle with CIGaussianBlur 6 / .blur(6)", [182.0, 6.0, 100.0, 100.0]),
    ("conic_mask_blur", "conic gradient through a ring mask, blur 2", [10.0, 120.0, 70.0, 70.0]),
    ("radial", "radial gradient circle", [85.0, 125.0, 60.0, 60.0]),
    ("text", "Core Text Geist-SemiBold 17, Cyrillic", [155.0, 120.0, 165.0, 32.0]),
    ("mask_gradient", "linear gradient with linear alpha mask", [155.0, 155.0, 150.0, 34.0]),
];

fn result(name: String, description: String, w: f64, h: f64, reference: Image, actual: Image, tol: Tolerance) -> CaseResult {
    let (m, d) = compare(&reference, &actual, &tol);
    CaseResult {
        name,
        category: "selftest".into(),
        description,
        scheme: "dark".into(),
        width: w,
        height: h,
        scale: SCALE,
        status: if m.pass { Status::Pass } else { Status::Fail },
        message: None,
        tolerance: tol,
        metrics: Some(m),
        render_ms: None,
        images: Some(CaseImages { reference, actual, diff: d }),
    }
}

/// Opacity animation 0 → 1 over 1 s: `time: Some(0.5)` must render ≈ 50 %, `None` the model value.
fn animation_check() -> Result<(f64, f64), String> {
    let layer = CALayer::new();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setFrame(rect(0.0, 0.0, 10.0, 10.0));
    layer.setBackgroundColor(Some(&cg(0xFFFFFF, 1.0)));
    let anim = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    unsafe {
        anim.setFromValue(Some(&NSNumber::new_f64(0.0)));
        anim.setToValue(Some(&NSNumber::new_f64(1.0)));
    }
    anim.setDuration(1.0);
    anim.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionLinear })));
    layer.addAnimation_forKey(&anim, Some(&NSString::from_str("fade")));
    CATransaction::commit();
    let mid = snapshot_layer(&layer, Size::new(10.0, 10.0), 1.0, ColorScheme::Dark, Some(0.5))?;
    let model = snapshot_layer(&layer, Size::new(10.0, 10.0), 1.0, ColorScheme::Dark, None)?;
    Ok((mid.pixel(5, 5)[3] as f64 / 255.0, model.pixel(5, 5)[3] as f64 / 255.0))
}

pub fn run(out: &Path) -> Result<bool, String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    register_ember_fonts()?;
    let reference = swiftui_reference(out)?;
    let t = std::time::Instant::now();
    let ca = crate::straight(&snapshot_layer(&scene(), Size::new(W, H), SCALE, ColorScheme::Dark, None)?);
    let ca_ms = t.elapsed().as_secs_f64() * 1000.0;
    let ric = render_in_context(&scene());

    let tol = Tolerance::default();
    let mut cases = Vec::new();
    let mut full = result("carenderer_vs_swiftui".into(), "Whole scene: ember_ui::snapshot_layer (CARenderer → Metal) vs SwiftUI ImageRenderer".into(), W, H, reference.clone(), ca.clone(), tol);
    full.render_ms = Some(ca_ms);
    let ok = full.status == Status::Pass;
    cases.push(full);
    let mut regions_ok = true;
    for (name, desc, [x, y, w, h]) in REGIONS {
        let mut r = result(format!("carenderer_{name}"), format!("{desc} — CARenderer vs SwiftUI"), w, h, crop(&reference, x, y, w, h), crop(&ca, x, y, w, h), tol);
        if name == "text" {
            // Glyph weight and baseline depend on the text layer's own drawing settings
            // (metrics::configure_text_context) and line placement, not on the snapshot path.
            r.description.push_str(" — informational: measures ember-ui's text rasterisation settings, not snapshot fidelity");
        } else {
            regions_ok &= r.status == Status::Pass;
        }
        cases.push(r);
    }
    cases.push(result(
        "renderincontext_vs_swiftui".into(),
        "Baseline: CALayer.renderInContext of the same scene (drops shadows, filters) vs SwiftUI — expected to fail".into(),
        W,
        H,
        reference.clone(),
        ric,
        tol,
    ));
    let (mid, model) = animation_check()?;
    let anim_ok = (mid - 0.5).abs() < 0.06 && model == 1.0;
    cases.push(CaseResult {
        name: "presentation_time".into(),
        category: "selftest".into(),
        description: format!("opacity 0→1 over 1 s, linear: time 0.5 s renders alpha {mid:.3} (expected ≈ 0.5), time None renders {model:.3} (expected 1)"),
        scheme: "dark".into(),
        width: 10.0,
        height: 10.0,
        scale: 1.0,
        status: if anim_ok { Status::Pass } else { Status::Fail },
        message: None,
        tolerance: tol,
        metrics: None,
        render_ms: None,
        images: None,
    });
    for c in &cases {
        println!(
            "{:<6} {:<28} {}",
            format!("{:?}", c.status),
            c.name,
            c.metrics.as_ref().map(|m| format!("diff {:.3}% ({} px) AA {} max Δ {} mean Δ {:.2}", m.diff_percent, m.diff_pixels, m.aa_pixels, m.max_channel_delta, m.mean_channel_delta)).unwrap_or_else(|| c.description.clone())
        );
    }
    let html = report::write(out, "ember-ui snapshot self-test (CARenderer vs SwiftUI ImageRenderer)", &out.join("selftest-swiftui.png").display().to_string(), &cases)?;
    println!("report: {}", html.display());
    Ok(ok && regions_ok && anim_ok)
}
