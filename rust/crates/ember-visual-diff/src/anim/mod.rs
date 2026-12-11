//! Animation fidelity harness (T27): the Rust capture of the scenarios in `scenarios.rs`, a structural
//! check of the Core Animation animations each trigger adds, and the frame-by-frame comparison with the
//! SwiftUI capture of the same scenarios (rust/tools/swiftui-ref-anim).
//!
//! ```text
//! ember-visual-diff anim capture --out <dir> [--cases <glob>[,…]]
//! ember-visual-diff anim report --swift <dir> --rust <dir> --out <dir> [--cases …]
//! ```
//!
//! Capture (both sides): the view is hosted in an offscreen window, settles for 1 s, `pre.png` is
//! rendered, then the steps run on their schedule and the region of interest is rendered from the
//! presentation tree at every 60 Hz boundary in real time (`frames.json`: `t` = seconds since the first
//! step). The Rust capture also records every Core Animation animation present on the layer tree at each
//! frame (`animations.json`) and the animations present right after launch and during a live resize.
//!
//! Report: per scenario a progress curve α(t) (least-squares projection of each frame onto
//! `last − pre`: 0 = start state, 1 = end state, exact for fades and colour changes, monotone for
//! motion), optional extents of a tracked element along one row, per-frame pixel difference at matched
//! times, and the structural verdict (every animation the Rust tree ran matches one the SwiftUI code
//! applies; nothing animates at launch or resize).

pub mod meeting;
pub mod scenarios;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use ember_ui::prelude::*;
use ember_ui::testing::{pump, TestWindow};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{msg_send, Message};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace, CGContext};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSDictionary, NSPoint, NSProcessInfo, NSString};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode,
    MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{
    kCARendererColorSpace, kCARendererMetalCommandQueue, CAAnimation, CABasicAnimation, CALayer, CAMediaTiming, CARenderer, CASpringAnimation,
    CATransaction, CATransform3D,
};
use serde_json::{json, Value};

use crate::diff::Image;
use scenarios::{Scenario, Step};

unsafe extern "C" {
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, w: usize, h: usize, bpc: usize, bpr: usize, space: *const CGColorSpace, info: u32) -> *mut CGContext;
    fn CGBitmapContextGetData(ctx: *const CGContext) -> *mut u8;
}

fn media_time() -> f64 {
    unsafe extern "C" {
        fn CACurrentMediaTime() -> f64;
    }
    // SAFETY: plain C function.
    unsafe { CACurrentMediaTime() }
}

// ---------------------------------------------------------------- capture

fn display_tree(l: &CALayer) {
    l.displayIfNeeded();
    if let Some(m) = l.mask() {
        display_tree(&m);
    }
    // SAFETY: main-thread read of the sublayer array.
    if let Some(subs) = unsafe { l.sublayers() } {
        for c in subs.iter() {
            display_tree(&c);
        }
    }
}

/// Renders the presentation tree of `root` in `roi` (points, top-left origin) at `scale`.
fn render_roi(root: &CALayer, roi: Rect, scale: f64) -> Image {
    display_tree(root);
    let (wp, hp) = ((roi.width() * scale).round() as usize, (roi.height() * scale).round() as usize);
    // SAFETY: static CF constant.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
    // kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big: RGBA bytes.
    let raw = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), wp, hp, 8, wp * 4, &*space, 1 | (4 << 12)) };
    // SAFETY: CGBitmapContextCreate returns a +1 context (checked non-null).
    let ctx = unsafe { CFRetained::from_raw(NonNull::new(raw).expect("CGBitmapContextCreate")) };
    CGContext::translate_ctm(Some(&ctx), 0.0, hp as f64);
    CGContext::scale_ctm(Some(&ctx), scale, -scale);
    CGContext::translate_ctm(Some(&ctx), -roi.min_x(), -roi.min_y());
    // SAFETY: main thread; the presentation copy is read-only.
    let pres = unsafe { root.presentationLayer() }.unwrap_or_else(|| root.retain());
    pres.renderInContext(&ctx);
    // SAFETY: the context owns wp*hp*4 bytes until it is released below.
    let data = unsafe { std::slice::from_raw_parts(CGBitmapContextGetData(&*ctx), wp * hp * 4) }.to_vec();
    Image::new(wp as u32, hp as u32, data)
}

struct Gpu {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
}

thread_local! {
    static GPU: std::cell::OnceCell<Gpu> = const { std::cell::OnceCell::new() };
}

/// Renders the live (window-attached) tree of `root` with `CARenderer` — Core Animation's own render
/// core, so render-server-only effects (`CATransition` cross-fades, filters) appear like on screen,
/// which `renderInContext:` of the presentation tree drops. The tree is moved under the renderer's
/// container and back to its window superlayer in consecutive transactions (never detached at a
/// commit, so its animations survive), and the region of interest is cropped from the full render.
fn render_roi_ca(root: &CALayer, size: Size, roi: Rect, scale: f64) -> Result<Image, String> {
    display_tree(root);
    GPU.with(|g| -> Result<Image, String> {
        if g.get().is_none() {
            let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
            let queue = device.newCommandQueue().ok_or("no Metal queue")?;
            let _ = g.set(Gpu { device, queue });
        }
        let gpu = g.get().unwrap();
        let (wp, hp) = ((size.width * scale).ceil() as usize, (size.height * scale).ceil() as usize);
        // SAFETY: plain 2D texture descriptor.
        let desc = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::RGBA8Unorm, wp, hp, false) };
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        desc.setStorageMode(MTLStorageMode::Shared);
        let tex = gpu.device.newTextureWithDescriptor(&desc).ok_or("texture")?;
        // SAFETY: static CF constant.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).ok_or("sRGB")?;
        // SAFETY: CF/ObjC objects are valid ids (toll-free bridged).
        let keys: [&NSString; 2] = unsafe { [kCARendererColorSpace, kCARendererMetalCommandQueue] };
        let vals: [&AnyObject; 2] = unsafe { [&*(&*space as *const CGColorSpace as *const AnyObject), &*(Retained::as_ptr(&gpu.queue) as *const AnyObject)] };
        let opts = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &vals);
        // SAFETY: render-target texture, documented option types.
        let renderer = unsafe { CARenderer::rendererWithMTLTexture_options(&tex, Some(&*(Retained::as_ptr(&opts) as *const NSDictionary))) };
        let target = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: wp as f64, height: hp as f64 } };
        let sup = root.superlayer().ok_or("host layer has no superlayer")?;
        // SAFETY: main-thread read of the sublayer array.
        let index = unsafe { sup.sublayers() }.and_then(|subs| subs.iter().position(|l| std::ptr::eq(&*l, root))).unwrap_or(0) as u32;
        let frame = root.frame();
        let container = CALayer::new();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        container.setAnchorPoint(CGPoint { x: 0.0, y: 0.0 });
        container.setPosition(CGPoint { x: 0.0, y: 0.0 });
        container.setBounds(CGRect { origin: frame.origin, size: CGSize { width: size.width, height: size.height } });
        container.setTransform(CATransform3D::new_scale(scale, scale, 1.0));
        container.addSublayer(root);
        renderer.setLayer(Some(&container));
        renderer.setBounds(target);
        CATransaction::commit();
        CATransaction::flush();
        // SAFETY: null timestamp is allowed.
        unsafe { renderer.beginFrameAtTime_timeStamp(media_time(), std::ptr::null_mut()) };
        renderer.addUpdateRect(target);
        renderer.render();
        renderer.endFrame();
        let cb = gpu.queue.commandBuffer().ok_or("command buffer")?;
        cb.commit();
        cb.waitUntilCompleted();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        sup.insertSublayer_atIndex(root, index);
        renderer.setLayer(None);
        CATransaction::commit();
        let mut data = vec![0u8; wp * hp * 4];
        let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: wp, height: hp, depth: 1 } };
        // SAFETY: `data` holds wp*hp RGBA8 texels; shared storage is CPU-readable after completion.
        unsafe { tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(NonNull::new(data.as_mut_ptr().cast()).unwrap(), wp * 4, region, 0) };
        // Crop the ROI. Texture row 0 is the top of an unflipped root (AppKit's backing layer of the
        // flipped host view) and the bottom of a geometry-flipped one (snapshot trees).
        let flipped = root.isGeometryFlipped();
        let (x0, y0) = ((roi.min_x() * scale).round() as usize, (roi.min_y() * scale).round() as usize);
        let (cw, ch) = ((roi.width() * scale).round() as usize, (roi.height() * scale).round() as usize);
        let mut out = vec![0u8; cw * ch * 4];
        for y in 0..ch {
            let src_y = if flipped { hp - 1 - (y0 + y) } else { y0 + y };
            let src = (src_y * wp + x0) * 4;
            out[y * cw * 4..(y + 1) * cw * 4].copy_from_slice(&data[src..src + cw * 4]);
        }
        Ok(Image::new(cw as u32, ch as u32, out))
    })
}

fn deliver(win: &TestWindow, host: &Host, step: &Step) {
    match step {
        Step::Click(p) => win.click(*p),
        Step::Down(p) => win.mouse(NSEventType::LeftMouseDown, *p),
        Step::Up(p) => win.mouse(NSEventType::LeftMouseUp, *p),
        Step::Hover(p) => win.mouse(NSEventType::MouseMoved, *p),
        Step::Exit => {
            let view = host.ns_view();
            // SAFETY: plain event constructor; no user data.
            let e = unsafe { NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
                NSEventType::MouseExited,
                NSPoint::new(-1.0, -1.0),
                NSEventModifierFlags::empty(),
                NSProcessInfo::processInfo().systemUptime(),
                win.window().windowNumber(),
                None,
                0,
                0,
                std::ptr::null_mut(),
            ) }
            .expect("enterExitEvent");
            // Every host view (scroll documents host their own): the pointer left them all.
            fn walk(v: &objc2_app_kit::NSView, e: &NSEvent) {
                // SAFETY: NSResponder method with an event argument.
                let _: () = unsafe { msg_send![v, mouseExited: e] };
                for sub in v.subviews().iter() {
                    walk(&sub, e);
                }
            }
            walk(&view, &e);
        }
        Step::Run(_, f) => f(),
    }
}

/// `float values[2]` parameter: passed as a pointer (C array decay), encoded `[2f]` as the
/// method signature declares (objc2 checks argument encodings in debug builds).
#[repr(transparent)]
struct FloatPair(*mut f32);

// SAFETY: same ABI as `float *`, which is how a `float[2]` parameter is passed.
unsafe impl objc2::encode::Encode for FloatPair {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Array(2, &f32::ENCODING);
}

/// One CA animation on a layer, as the structural check compares it.
fn describe_animation(layer: &CALayer, key: &NSString, a: &CAAnimation) -> Value {
    let class = a.class().name().to_string_lossy().into_owned();
    let mut v = json!({
        "layer": format!("{:p}", layer as *const CALayer),
        "key": key.to_string(),
        "class": class,
        "duration": a.duration(),
        "repeat": if a.repeatCount().is_finite() { json!(a.repeatCount()) } else { json!("inf") },
        "autoreverses": a.autoreverses(),
        "speed": a.speed(),
    });
    if let Some(b) = a.downcast_ref::<CABasicAnimation>() {
        v["keyPath"] = json!(b.keyPath().map(|k| k.to_string()));
        // SAFETY: KVC-free descriptions of CA-compatible values.
        let desc = |o: Option<Retained<AnyObject>>| o.map(|o| unsafe { msg_send![&*o, description] }).map(|d: Retained<NSString>| d.to_string());
        v["from"] = json!(desc(b.fromValue()));
        v["to"] = json!(desc(b.toValue()));
        if let Some(tf) = a.timingFunction() {
            let mut c = [0f32; 2];
            let mut cps = Vec::new();
            for i in 1..3 {
                // SAFETY: index 1 and 2 are the bezier control points; `c` holds two floats.
                let _: () = unsafe { msg_send![&*tf, getControlPointAtIndex: i as usize, values: FloatPair(c.as_mut_ptr())] };
                cps.push(c[0] as f64);
                cps.push(c[1] as f64);
            }
            v["timing"] = json!(cps);
        }
    }
    if let Some(s) = a.downcast_ref::<CASpringAnimation>() {
        v["mass"] = json!(s.mass());
        v["stiffness"] = json!(s.stiffness());
        v["damping"] = json!(s.damping());
    }
    v
}

fn tree_animations(view_layer: &CALayer, out: &mut Vec<Value>) {
    fn walk(l: &CALayer, out: &mut Vec<Value>) {
        if let Some(keys) = l.animationKeys() {
            for k in keys.iter() {
                // SAFETY: key from the layer's own key list.
                if let Some(a) = unsafe { l.animationForKey(&k) } {
                    out.push(describe_animation(l, &k, &a));
                }
            }
        }
        if let Some(m) = l.mask() {
            walk(&m, out);
        }
        // SAFETY: main-thread read of the sublayer array.
        if let Some(subs) = unsafe { l.sublayers() } {
            for c in subs.iter() {
                walk(&c, out);
            }
        }
    }
    walk(view_layer, out);
}

fn is_forever(a: &Value) -> bool {
    a["repeat"].as_str() == Some("inf")
}

/// Captures one scenario into `dir` (frames + frames.json + animations.json).
pub fn capture(s: &Scenario, dir: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    scenarios::reset_globals();
    let build = s.build.clone();
    let (w, h) = (s.width, s.height);
    // The swiftui-ref wrapper: `.frame(w, h, .topLeading).background(#0E0E10)`.
    let host = Host::new(move || build().frame(FrameSpec::fixed(w, h).alignment(Alignment::TOP_LEADING)).background(Color::hex("#0E0E10")));
    host.set_color_scheme(Some(ColorScheme::Dark));
    let win = TestWindow::new(&host, Size::new(s.width, s.height));
    let layer = host.ns_view().layer().ok_or("host view has no layer")?;
    // Launch: nothing but repeat-forever animations may run after the first render.
    pump(0.05);
    let mut launch = Vec::new();
    tree_animations(&layer, &mut launch);
    launch.retain(|a| !is_forever(a));
    pump(0.95);
    // Live resize: no animation may start.
    let mut resize = Vec::new();
    win.live_resize([Size::new(s.width + 40.0, s.height + 20.0), Size::new(s.width + 13.0, s.height + 7.0), Size::new(s.width, s.height)], |_| {
        ember_ui::testing::display_layers(&host.ns_view());
        let mut now = Vec::new();
        tree_animations(&layer, &mut now);
        resize.extend(now.into_iter().filter(|a| !is_forever(a)));
    });
    pump(0.6);
    let scale = s.scale();
    let size = Size::new(s.width, s.height);
    let grab = |l: &CALayer| -> Result<Image, String> {
        if std::env::var_os("EMBER_ANIM_RENDER_IN_CONTEXT").is_some() { Ok(render_roi(l, s.roi, scale)) } else { render_roi_ca(l, size, s.roi, scale) }
    };
    grab(&layer)?.write_png(&dir.join("pre.png"))?;
    let mut before = Vec::new();
    tree_animations(&layer, &mut before);
    let before_keys: std::collections::HashSet<(String, String)> =
        before.iter().map(|a| (a["layer"].as_str().unwrap_or("").to_string(), a["key"].as_str().unwrap_or("").to_string())).collect();

    let mut pending: Vec<&(f64, Step)> = s.steps.iter().collect();
    pending.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut pending = std::collections::VecDeque::from(pending);
    let t0 = media_time();
    // Frames stay in memory until the run ends: encoding a PNG inside the loop (a full window is
    // tens of ms) skipped 60 Hz boundaries and left 35–140 ms gaps in the sampled curve.
    let mut frames: Vec<(f64, Image)> = Vec::new();
    let mut seen: BTreeMap<(String, String), Value> = BTreeMap::new();
    loop {
        let now = media_time() - t0;
        while pending.front().is_some_and(|st| st.0 <= now + 1e-4) {
            let st = pending.pop_front().unwrap();
            deliver(&win, &host, &st.1);
        }
        let next = ((now * 60.0).floor() + 1.0) / 60.0;
        if next > s.duration {
            break;
        }
        pump((next - (media_time() - t0)).max(0.0));
        let t = media_time() - t0;
        frames.push((t, grab(&layer)?));
        let mut anims = Vec::new();
        tree_animations(&layer, &mut anims);
        for a in anims {
            let k = (a["layer"].as_str().unwrap_or("").to_string(), a["key"].as_str().unwrap_or("").to_string());
            if before_keys.contains(&k) && is_forever(&a) {
                continue;
            }
            seen.entry(k).or_insert_with(|| {
                let mut a = a;
                a["first_seen"] = json!(t);
                a
            });
        }
    }
    drop(win);
    let mut frame_meta = Vec::with_capacity(frames.len());
    for (n, (t, img)) in frames.iter().enumerate() {
        let file = format!("f{n:03}.png");
        img.write_png(&dir.join(&file))?;
        frame_meta.push(json!({"t": t, "file": file}));
    }
    let meta = json!({
        "name": s.name,
        "roi": [s.roi.min_x(), s.roi.min_y(), s.roi.width(), s.roi.height()],
        "scale": scale,
        "size": [s.width, s.height],
        "steps": s.steps.iter().map(|(at, st)| json!({"at": at, "what": st.label()})).collect::<Vec<_>>(),
        "frames": frame_meta,
    });
    std::fs::write(dir.join("frames.json"), serde_json::to_string_pretty(&meta).unwrap()).map_err(|e| e.to_string())?;
    let anims = json!({
        "launch": launch,
        "resize": resize,
        "trigger": seen.into_values().collect::<Vec<_>>(),
    });
    std::fs::write(dir.join("animations.json"), serde_json::to_string_pretty(&anims).unwrap()).map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------- analysis

pub struct Seq {
    pub pre: Image,
    pub frames: Vec<(f64, Image, String)>,
    pub scale: f64,
    pub roi: Rect,
}

pub fn load(dir: &Path) -> Result<Seq, String> {
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("frames.json")).map_err(|e| format!("{}: {e}", dir.display()))?)
        .map_err(|e| e.to_string())?;
    let pre = Image::read_png(&dir.join("pre.png"))?;
    let mut frames = Vec::new();
    for f in meta["frames"].as_array().ok_or("frames")? {
        let file = f["file"].as_str().ok_or("file")?.to_string();
        frames.push((f["t"].as_f64().unwrap_or(0.0), Image::read_png(&dir.join(&file))?, file));
    }
    let r = meta["roi"].as_array().ok_or("roi")?;
    let rv: Vec<f64> = r.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
    Ok(Seq { pre, frames, scale: meta["scale"].as_f64().unwrap_or(2.0), roi: Rect::new(rv[0], rv[1], rv[2], rv[3]) })
}

/// α of `f` between `a` (0) and `b` (1): least-squares projection over RGB.
fn alpha(a: &Image, b: &Image, f: &Image) -> f64 {
    let (mut num, mut den) = (0.0f64, 0.0f64);
    let n = a.data.len().min(b.data.len()).min(f.data.len());
    for i in (0..n).step_by(4) {
        for c in 0..3 {
            let d = b.data[i + c] as f64 - a.data[i + c] as f64;
            num += (f.data[i + c] as f64 - a.data[i + c] as f64) * d;
            den += d * d;
        }
    }
    if den < 1.0 { 1.0 } else { num / den }
}

/// Mean absolute RGB difference (0–255) and the share of pixels differing by more than 24 in any channel.
fn pixel_diff(a: &Image, b: &Image) -> (f64, f64) {
    if a.width != b.width || a.height != b.height {
        return (255.0, 1.0);
    }
    let (mut sum, mut over, mut px) = (0.0f64, 0usize, 0usize);
    for i in (0..a.data.len()).step_by(4) {
        let mut m = 0i32;
        for c in 0..3 {
            let d = (a.data[i + c] as i32 - b.data[i + c] as i32).abs();
            sum += d as f64;
            m = m.max(d);
        }
        if m > 24 {
            over += 1;
        }
        px += 1;
    }
    (sum / (px as f64 * 3.0), over as f64 / px.max(1) as f64)
}

fn dist(a: [u8; 4], b: [u8; 4]) -> f64 {
    (0..3).map(|c| (a[c] as f64 - b[c] as f64).powi(2)).sum::<f64>().sqrt()
}

/// Extents (points, view coordinates) along the row through `p` of pixels closer to the element colour
/// (`last` at `p`) than to the start colour (`pre` at `p`).
fn track(seq: &Seq, img: &Image, p: Point) -> Option<(f64, f64)> {
    let px = ((p.x - seq.roi.min_x()) * seq.scale) as i64;
    let py = ((p.y - seq.roi.min_y()) * seq.scale) as i64;
    if px < 0 || py < 0 || px >= img.width as i64 || py >= img.height as i64 {
        return None;
    }
    let last = &seq.frames.last()?.1;
    let obj = last.px(px as u32, py as u32);
    let bg = seq.pre.px(px as u32, py as u32);
    if dist(obj, bg) < 12.0 {
        return None;
    }
    // The contiguous run through `p` (the element may not cover `p` yet: then the run nearest to it).
    let is_obj = |x: u32| {
        let c = img.px(x, py as u32);
        dist(c, obj) < dist(c, bg)
    };
    let row: Vec<bool> = (0..img.width).map(is_obj).collect();
    let seed = (0..img.width as i64)
        .filter(|x| row[*x as usize])
        .min_by_key(|x| (x - px).abs())? as usize;
    let (mut lo, mut hi) = (seed, seed);
    while lo > 0 && row[lo - 1] {
        lo -= 1;
    }
    while hi + 1 < row.len() && row[hi + 1] {
        hi += 1;
    }
    Some((seq.roi.min_x() + lo as f64 / seq.scale, seq.roi.min_x() + (hi + 1) as f64 / seq.scale))
}

#[derive(Default, Clone)]
pub struct Curve {
    pub t: Vec<f64>,
    pub alpha: Vec<f64>,
    /// Mean absolute RGB difference from `pre` (0–255).
    pub d: Vec<f64>,
    pub track: Vec<Option<(f64, f64)>>,
}

impl Curve {
    fn of(seq: &Seq, p: Option<Point>) -> Curve {
        let last = &seq.frames.last().map(|f| f.1.clone()).unwrap_or_else(|| seq.pre.clone());
        let mut c = Curve::default();
        for (t, f, _) in &seq.frames {
            c.t.push(*t);
            c.alpha.push(alpha(&seq.pre, last, f));
            c.d.push(pixel_diff(&seq.pre, f).0);
            c.track.push(p.and_then(|p| track(seq, f, p)));
        }
        c
    }
    /// First time α leaves 0 (> 0.03) and the time after which it stays within 0.02 of 1.
    fn start_end(&self) -> (Option<f64>, Option<f64>) {
        let start = self.t.iter().zip(&self.alpha).find(|(_, a)| a.abs() > 0.03).map(|(t, _)| *t);
        let mut end = None;
        for i in (0..self.t.len()).rev() {
            if (self.alpha[i] - 1.0).abs() > 0.02 {
                end = self.t.get(i + 1).copied();
                break;
            }
        }
        if end.is_none() && !self.t.is_empty() && start.is_some() {
            end = self.t.first().copied();
        }
        (start, end)
    }
    fn at(&self, t: f64) -> f64 {
        if self.t.is_empty() {
            return 0.0;
        }
        if t <= self.t[0] {
            return self.alpha[0];
        }
        for i in 1..self.t.len() {
            if self.t[i] >= t {
                let (t0, t1) = (self.t[i - 1], self.t[i]);
                let w = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
                return self.alpha[i - 1] * (1.0 - w) + self.alpha[i] * w;
            }
        }
        *self.alpha.last().unwrap()
    }
    fn d_at(&self, t: f64) -> f64 {
        let i = self.t.iter().position(|x| *x >= t).unwrap_or(self.t.len().saturating_sub(1));
        let j = i.saturating_sub(1);
        if i == j || self.t[i] <= self.t[j] {
            return self.d.get(i).copied().unwrap_or(0.0);
        }
        let w = ((t - self.t[j]) / (self.t[i] - self.t[j])).clamp(0.0, 1.0);
        self.d[j] * (1.0 - w) + self.d[i] * w
    }
    fn track_at(&self, t: f64) -> Option<(f64, f64)> {
        let i = self.t.iter().position(|x| *x >= t).unwrap_or(self.t.len().saturating_sub(1));
        self.track.get(i).copied().flatten()
    }
}

/// Animation parameters the structural check matches (CA spring params or timing duration + curve).
fn matches_expected(a: &Value, e: &Animation) -> bool {
    let close = |x: f64, y: f64, tol: f64| (x - y).abs() <= tol * y.abs().max(1e-6);
    // A text cross-fade under a spring: `CATransition` timed to reach 99.9 % of the spring.
    if a["class"].as_str() == Some("CATransition")
        && let Some((k, c)) = e.spring_params()
    {
        let mut t999 = 0.0;
        let mut t = 0.0;
        while t < 5.0 {
            if (ember_ui::animation::spring_value(k, c, 1.0, t) - 1.0).abs() > 0.001 {
                t999 = t;
            }
            t += 1.0 / 240.0;
        }
        let d = a["duration"].as_f64().unwrap_or(-1.0);
        return d > 0.15 && d <= t999 + 0.05;
    }
    match (a["stiffness"].as_f64(), a["damping"].as_f64(), e.spring_params()) {
        (Some(k), Some(c), Some((ek, ec))) => close(k, ek, 0.01) && close(c, ec, 0.01),
        (None, None, None) => {
            let d = a["duration"].as_f64().unwrap_or(-1.0);
            let ed = match e.curve {
                ember_ui::animation::Curve::Timing { duration, .. } => duration,
                _ => -1.0,
            };
            let cps_ok = match (a["timing"].as_array(), e.curve) {
                (Some(cps), ember_ui::animation::Curve::Timing { c, .. }) => {
                    cps.iter().zip(c.iter()).all(|(x, y)| (x.as_f64().unwrap_or(9.0) - y).abs() < 0.01)
                }
                (None, _) => a["class"].as_str() == Some("CATransition"),
                _ => false,
            };
            close(d, ed, 0.01) && cps_ok
        }
        _ => false,
    }
}

fn describe_expected(e: &Animation) -> String {
    match e.curve {
        ember_ui::animation::Curve::Spring { response, damping_fraction } => format!("spring({response}, {damping_fraction})"),
        ember_ui::animation::Curve::Interpolating { stiffness, damping } => format!("interpolatingSpring({stiffness}, {damping})"),
        ember_ui::animation::Curve::Timing { c, duration } => {
            let name = match c {
                ember_ui::animation::EASE_IN_OUT => "easeInOut",
                ember_ui::animation::EASE_IN => "easeIn",
                ember_ui::animation::EASE_OUT => "easeOut",
                ember_ui::animation::LINEAR => "linear",
                _ => "timingCurve",
            };
            format!("{name}({duration})")
        }
    }
}

fn describe_actual(a: &Value) -> String {
    let kp = a["keyPath"].as_str().unwrap_or(a["key"].as_str().unwrap_or("?"));
    if let (Some(k), Some(c)) = (a["stiffness"].as_f64(), a["damping"].as_f64()) {
        // Back to response / dampingFraction.
        let r = 2.0 * std::f64::consts::PI / k.sqrt();
        let z = c * r / (4.0 * std::f64::consts::PI);
        return format!("{kp}: spring({r:.3}, {z:.3})");
    }
    let tf = a["timing"].as_array().map(|c| c.iter().map(|x| format!("{:.2}", x.as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(",")).unwrap_or_default();
    format!("{kp}: {} {:.3}s [{tf}]", a["class"].as_str().unwrap_or("?"), a["duration"].as_f64().unwrap_or(0.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Match,
    /// Mismatch on a screen 2.0 changes on purpose (`Scenario::redesign`).
    Deliberate,
    Mismatch,
}

impl Status {
    fn of(ok: bool, deliberate: Option<&str>) -> Status {
        match (ok, deliberate) {
            (true, _) => Status::Match,
            (false, Some(_)) => Status::Deliberate,
            (false, None) => Status::Mismatch,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Status::Match => "MATCH",
            Status::Deliberate => "DELIBERATE 2.0 CHANGE",
            Status::Mismatch => "MISMATCH",
        }
    }
    fn class(self) -> &'static str {
        match self {
            Status::Match => "ok",
            Status::Deliberate => "redesign",
            Status::Mismatch => "bad",
        }
    }
}

pub struct Verdict {
    pub name: String,
    pub status: Status,
    pub lines: Vec<String>,
    pub html: String,
}

fn svg_plot(sw: &Curve, rs: &Curve, dur: f64, round_trip: bool) -> String {
    let (w, h) = (420.0, 140.0);
    let (lo, hi) = {
        let all = if round_trip { sw.d.iter().chain(&rs.d) } else { sw.alpha.iter().chain(&rs.alpha) }.copied().filter(|x| x.is_finite());
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for x in all {
            lo = lo.min(x);
            hi = hi.max(x);
        }
        (lo, hi)
    };
    let x = |t: f64| 30.0 + t / dur.max(1e-3) * (w - 40.0);
    let y = |a: f64| h - 15.0 - (a - lo) / (hi - lo).max(1e-3) * (h - 30.0);
    let path = |c: &Curve| c.t.iter().zip(if round_trip { &c.d } else { &c.alpha }).map(|(t, a)| format!("{:.1},{:.1}", x(*t), y(*a))).collect::<Vec<_>>().join(" ");
    format!(
        "<svg width='{w}' height='{h}' style='background:#151517'><line x1='30' x2='{}' y1='{:.1}' y2='{:.1}' stroke='#444'/><line x1='30' x2='{}' y1='{:.1}' y2='{:.1}' stroke='#444'/>\
         <polyline fill='none' stroke='#4ea1ff' stroke-width='2' points='{}'/><polyline fill='none' stroke='#ff8a3d' stroke-width='2' points='{}'/>\
         <text x='32' y='12' fill='#4ea1ff' font-size='11'>SwiftUI {m}</text><text x='120' y='12' fill='#ff8a3d' font-size='11'>Rust {m}</text>\
         <text x='{}' y='{}' fill='#888' font-size='10'>{:.0} ms</text></svg>",
        w - 10.0,
        y(0.0),
        y(0.0),
        w - 10.0,
        y(1.0),
        y(1.0),
        path(sw),
        path(rs),
        w - 60.0,
        h - 2.0,
        dur * 1000.0,
        m = if round_trip { "d(t)" } else { "α(t)" },
    )
}

struct PhaseAlign {
    tau: f64,
    residual: f64,
    floor: f64,
    amplitude: f64,
}

/// Mean |RGB| difference (0–255) over every 4th pixel: the frame-matching metric of `phase_align`.
fn sparse_mad(a: &Image, b: &Image) -> f64 {
    if a.width != b.width || a.height != b.height {
        return 255.0;
    }
    let (mut sum, mut n) = (0u64, 0u64);
    for i in (0..a.data.len()).step_by(16) {
        for c in 0..3 {
            sum += (a.data[i + c] as i32 - b.data[i + c] as i32).unsigned_abs() as u64;
        }
        n += 3;
    }
    sum as f64 / n.max(1) as f64
}

/// Aligns two captures of a repeating animation frame by frame: the shift τ (± `reach`) minimising
/// the mean difference between each Rust frame at t and the SwiftUI frame nearest t + τ (where the
/// SwiftUI capture covers it, at least half the Rust frames), that difference, the smallest
/// difference of any frame pair (static floor) and the largest of two SwiftUI frames (amplitude).
fn phase_align(sw: &Seq, rs: &Seq, reach: f64) -> PhaseAlign {
    let m: Vec<Vec<f64>> = rs.frames.iter().map(|(_, r, _)| sw.frames.iter().map(|(_, s, _)| sparse_mad(r, s)).collect()).collect();
    let floor = m.iter().flatten().copied().fold(f64::MAX, f64::min);
    let step = sw.frames.len().div_ceil(40).max(1);
    let sample: Vec<&Image> = sw.frames.iter().step_by(step).map(|f| &f.1).collect();
    let mut amplitude: f64 = 0.0;
    for (j, a) in sample.iter().enumerate() {
        for b in &sample[j + 1..] {
            amplitude = amplitude.max(sparse_mad(a, b));
        }
    }
    let (s0, s1) = (sw.frames.first().map_or(0.0, |f| f.0), sw.frames.last().map_or(0.0, |f| f.0));
    let nearest = |t: f64| sw.frames.iter().enumerate().min_by(|a, b| (a.1 .0 - t).abs().total_cmp(&(b.1 .0 - t).abs())).map(|(j, _)| j);
    let mut best = PhaseAlign { tau: 0.0, residual: f64::MAX, floor, amplitude };
    let mut tau = -reach;
    while tau <= reach + 1e-9 {
        let (mut sum, mut n) = (0.0, 0usize);
        for (i, (t, _, _)) in rs.frames.iter().enumerate() {
            let ts = t + tau;
            if ts < s0 || ts > s1 {
                continue;
            }
            if let Some(j) = nearest(ts) {
                sum += m[i][j];
                n += 1;
            }
        }
        if n * 2 >= rs.frames.len() && n > 0 && sum / (n as f64) < best.residual {
            best.residual = sum / n as f64;
            best.tau = tau;
        }
        tau += 1.0 / 120.0;
    }
    best
}

/// Largest |Rust(t) − SwiftUI(t + τ)| of `f` (and the Rust time where it occurs), sampled at the
/// frame times of the sparser capture with the denser one interpolated, where both have frames: an
/// offscreen full-window SwiftUI frame takes 60–100 ms to render, and interpolating those few
/// samples linearly would bend the reference curve, while the dense side's interpolation does not.
fn max_gap(rust: &Curve, swift: &Curve, tau: f64, f: &dyn Fn(&Curve, f64) -> f64) -> (f64, f64) {
    let (r_end, s_end) = (rust.t.last().copied().unwrap_or(0.0), swift.t.last().copied().unwrap_or(0.0));
    let times: Vec<f64> = if swift.t.len() < rust.t.len() { swift.t.iter().map(|t| t - tau).collect() } else { rust.t.clone() };
    let mut worst = (0.0f64, 0.0f64);
    for t in times {
        if t < 0.0 || t > r_end + 1e-9 || t + tau < 0.0 || t + tau > s_end + 1e-9 {
            continue;
        }
        let d = (f(rust, t) - f(swift, t + tau)).abs();
        if d > worst.0 {
            worst = (d, t);
        }
    }
    worst
}

fn analyse(s: &Scenario, swift: &Path, rust: &Path, out: &Path) -> Result<Verdict, String> {
    let sw = load(&swift.join(s.name))?;
    let rs = load(&rust.join(s.name))?;
    let anims: Value = serde_json::from_str(&std::fs::read_to_string(rust.join(s.name).join("animations.json")).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let cs = Curve::of(&sw, s.track);
    let cr = Curve::of(&rs, s.track);
    let mut lines = Vec::new();
    let mut ok = true;

    // Static baseline.
    let (pre_mad, pre_over) = pixel_diff(&sw.pre, &rs.pre);
    // Curve comparison (unshifted).
    let (max_da, worst_t) = max_gap(&cr, &cs, 0.0, &|c, t| c.at(t));
    let (ss, se) = cs.start_end();
    let (rs0, re) = cr.start_end();
    let peak = |c: &Curve| c.alpha.iter().copied().fold(f64::MIN, f64::max) - 1.0;
    // Per-frame pixel diff at matched times: each frame of the sparser capture against the nearest
    // frame of the other.
    let mut max_frame = (0.0f64, 0.0f64, 0.0f64);
    let (sparse, dense) = if sw.frames.len() < rs.frames.len() { (&sw, &rs) } else { (&rs, &sw) };
    for (t, f, _) in &sparse.frames {
        let Some(g) = dense.frames.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())) else { continue };
        let (mad, over) = pixel_diff(&g.1, f);
        if mad > max_frame.0 {
            max_frame = (mad, over, *t);
        }
    }
    // Tracked extents.
    let mut max_px: f64 = 0.0;
    let mut px_t = 0.0;
    if s.track.is_some() {
        for (i, t) in cr.t.iter().enumerate() {
            if let (Some(r), Some(w)) = (cr.track[i], cs.track_at(*t)) {
                let d = (r.0 - w.0).abs().max((r.1 - w.1).abs());
                if d > max_px {
                    max_px = d;
                    px_t = *t;
                }
            }
        }
    }
    let fmt_t = |t: Option<f64>| t.map(|t| format!("{:.0} ms", t * 1000.0)).unwrap_or("—".into());
    lines.push(format!(
        "SwiftUI: start {} settle {} overshoot {:.3} | Rust: start {} settle {} overshoot {:.3}",
        fmt_t(ss),
        fmt_t(se),
        peak(&cs).max(0.0),
        fmt_t(rs0),
        fmt_t(re),
        peak(&cr).max(0.0)
    ));
    lines.push(format!("max |Δα| {:.3} at {:.0} ms; max frame diff {:.1}/255 ({:.1}% px) at {:.0} ms; static pre diff {:.2}/255 ({:.2}% px)", max_da, worst_t * 1000.0, max_frame.0, max_frame.1 * 100.0, max_frame.2 * 1000.0, pre_mad, pre_over * 100.0));
    if s.track.is_some() {
        lines.push(format!("tracked element: max edge deviation {:.1} pt at {:.0} ms", max_px, px_t * 1000.0));
    }
    let settle_dt = match (se, re) {
        (Some(a), Some(b)) => (a - b).abs(),
        (None, None) => 0.0,
        _ => 1.0,
    };
    // Change signal d(t) = mean |frame − pre|: the measure for round trips (hover in/out, pulses), where
    // the end state equals the start and α is undefined.
    let peak_d = cs.d.iter().chain(&cr.d).copied().fold(0.0f64, f64::max);
    let (max_dd, dd_t) = max_gap(&cr, &cs, 0.0, &|c, t| c.d_at(t));
    let end_d = cs.d.last().copied().unwrap_or(0.0).max(cr.d.last().copied().unwrap_or(0.0));
    let round_trip = s.round_trip || s.period.is_some() || end_d < 0.25 * peak_d;
    let rel_dd = if peak_d > 0.05 { max_dd / peak_d } else { 0.0 };
    lines.push(format!(
        "change d(t) = mean|frame − pre|: SwiftUI peak {:.2}, Rust peak {:.2}; max |Δd| {:.2} ({:.0}% of peak) at {:.0} ms{}",
        cs.d.iter().copied().fold(0.0f64, f64::max),
        cr.d.iter().copied().fold(0.0f64, f64::max),
        max_dd,
        rel_dd * 100.0,
        dd_t * 1000.0,
        if round_trip { " (round trip: verdict on d)" } else { "" }
    ));
    // Best time shift τ (Rust frame at t ≈ SwiftUI at t + τ), ±50 ms: separates a start latency
    // (SwiftUI begins a frame or two after the event) from a curve-shape difference.
    let sig = |c: &Curve, t: f64| if round_trip { c.d_at(t) / peak_d.max(1e-6) } else { c.at(t) };
    let reach = 0.05;
    let mut best = (0.0f64, f64::MAX);
    let mut tau = -reach;
    while tau <= reach + 1e-3 {
        let (m, _) = max_gap(&cr, &cs, tau, &sig);
        if m < best.1 {
            best = (tau, m);
        }
        tau += 0.002;
    }
    lines.push(format!("best time shift {:+.0} ms (SwiftUI later if +): residual max |Δ| {:.3}", best.0 * 1000.0, best.1));
    // Start latency: SwiftUI's first visible change lands 1–3 frames after the event in the offscreen
    // capture (Rust: the next commit); a shift up to 50 ms is reported, not failed.
    let max_shift = 0.05 + 1e-3;
    let shape_ok = best.0.abs() <= max_shift && best.1 <= if round_trip { 0.25 } else { 0.15 };
    let curve_ok = if let Some(period) = s.period {
        // Repeating animation: each side's capture (and its `pre`) starts at an arbitrary phase, so
        // d(t) — relative to that side's own `pre` — is not shift-equivalent between the sides.
        // The frames themselves are aligned instead: the mean difference of each Rust frame from
        // the SwiftUI frame at t + τ, at the best τ within ± period / 2, above the static floor
        // (the closest pair of frames: what differs at a matching phase), must stay within a
        // quarter of the animation's own amplitude (the largest difference of two SwiftUI frames).
        let pa = phase_align(&sw, &rs, period / 2.0);
        let excess = (pa.residual - pa.floor).max(0.0);
        lines.push(format!(
            "repeating (period {:.2} s): frames aligned at τ {:+.0} ms, mean frame diff {:.2}/255, static floor {:.2}, SwiftUI amplitude {:.2} → excess {:.0}% of amplitude (verdict)",
            period,
            pa.tau * 1000.0,
            pa.residual,
            pa.floor,
            pa.amplitude,
            excess / pa.amplitude.max(1e-6) * 100.0
        ));
        excess <= 0.25 * pa.amplitude
    } else if round_trip {
        rel_dd <= 0.25 || shape_ok
    } else {
        // Whole curve within 0.15 after at most a 2-frame start shift (the tail included), or
        // unshifted within 0.15 with the same settle time; tracked edges within 3 pt.
        // (The tracked-edge deviation is reported only: its run detection picks neighbouring
        // elements of the same colour, e.g. the other onboarding dot.)
        shape_ok || (max_da <= 0.15 && settle_dt <= 0.034)
    };
    if !curve_ok {
        ok = false;
    }

    // Structural check.
    let expected = &s.expect;
    let mut spurious = Vec::new();
    let mut matched = vec![false; expected.len()];
    for a in anims["trigger"].as_array().into_iter().flatten() {
        if is_forever(a) && expected.is_empty() {
            continue;
        }
        match expected.iter().position(|e| matches_expected(a, e)) {
            Some(i) => matched[i] = true,
            None if is_forever(a) => {}
            None => spurious.push(describe_actual(a)),
        }
    }
    let launch: Vec<String> = anims["launch"].as_array().into_iter().flatten().map(describe_actual).collect();
    let resize: Vec<String> = anims["resize"].as_array().into_iter().flatten().map(describe_actual).collect();
    let dedup = |v: Vec<String>| {
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for x in v {
            *m.entry(x).or_default() += 1;
        }
        m.into_iter().map(|(k, n)| if n > 1 { format!("{k} ×{n}") } else { k }).collect::<Vec<_>>()
    };
    let spurious = dedup(spurious);
    let launch = dedup(launch);
    let resize = dedup(resize);
    lines.push(format!(
        "expected [{}]; matched [{}]",
        expected.iter().map(describe_expected).collect::<Vec<_>>().join(", "),
        expected.iter().zip(&matched).map(|(e, m)| format!("{}:{}", describe_expected(e), if *m { "yes" } else { "no" })).collect::<Vec<_>>().join(", ")
    ));
    if !spurious.is_empty() {
        ok = false;
        lines.push(format!("SPURIOUS on trigger: {}", spurious.join("; ")));
    }
    if !launch.is_empty() {
        ok = false;
        lines.push(format!("SPURIOUS at launch: {}", launch.join("; ")));
    }
    if !resize.is_empty() {
        ok = false;
        lines.push(format!("SPURIOUS during resize: {}", resize.join("; ")));
    }

    // Strip: pre + 9 sample times. Full-size PNGs stay next to the report; the HTML embeds
    // downscaled copies, so it is one self-contained file.
    let sdir = out.join(s.name);
    std::fs::create_dir_all(&sdir).map_err(|e| e.to_string())?;
    let dur = s.duration;
    let mut cells_sw = String::new();
    let mut cells_rs = String::new();
    let mut heads = String::from("<th>pre</th>");
    let width = if s.roi.width() > 400.0 { 260 } else { 200 };
    let cell = |img: &Image, file: String, cells: &mut String| -> Result<(), String> {
        img.write_png(&sdir.join(&file))?;
        cells.push_str(&format!("<td><img src='{}' title='{}/{file}' style='max-width:{width}px'></td>", thumb_uri(img), s.name));
        Ok(())
    };
    cell(&sw.pre, "s_pre.png".into(), &mut cells_sw)?;
    cell(&rs.pre, "r_pre.png".into(), &mut cells_rs)?;
    for k in 0..9 {
        let t = dur * (k as f64 + 0.5) / 9.0;
        let pick = |seq: &Seq| seq.frames.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).map(|f| f.1.clone());
        if let (Some(a), Some(b)) = (pick(&sw), pick(&rs)) {
            cell(&a, format!("s_{k}.png"), &mut cells_sw)?;
            cell(&b, format!("r_{k}.png"), &mut cells_rs)?;
            heads.push_str(&format!("<th>{:.0} ms</th>", t * 1000.0));
        }
    }
    let deliberate = if ok { None } else { s.redesign };
    let status = Status::of(ok, deliberate);
    if let Some(why) = deliberate {
        lines.push(format!("deliberate 2.0 change: {why}"));
    }
    let html = format!(
        "<section id='{n}'><h2 class='{cls}'>{n} — {v}</h2><p class='note'>{note}</p><pre>{lines}</pre>{plot}\
         <div class='strip'><table><tr><th></th>{heads}</tr><tr><th>SwiftUI</th>{cells_sw}</tr><tr><th>Rust</th>{cells_rs}</tr></table></div></section>",
        n = s.name,
        cls = status.class(),
        v = status.label(),
        note = s.note,
        lines = lines.join("\n").replace('<', "&lt;"),
        plot = svg_plot(&cs, &cr, dur, round_trip),
    );
    Ok(Verdict { name: s.name.to_string(), status, lines, html })
}

/// `<img>` source embedding `img` as a PNG data URI, box-downscaled to at most 520 px wide
/// (thumbnails show at ≤ 260 pt).
fn thumb_uri(img: &Image) -> String {
    let k = (img.width as usize).div_ceil(520).max(1);
    let png = if k == 1 {
        img.encode_png()
    } else {
        let (sw, w, h) = (img.width as usize, img.width as usize / k, img.height as usize / k);
        let mut d = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for dy in 0..k {
                        for dx in 0..k {
                            sum += img.data[((y * k + dy) * sw + x * k + dx) * 4 + c] as u32;
                        }
                    }
                    d[(y * w + x) * 4 + c] = (sum / (k * k) as u32) as u8;
                }
            }
        }
        Image::new(w as u32, h as u32, d).encode_png()
    };
    format!("data:image/png;base64,{}", crate::report::base64(&png))
}

pub fn report(swift: &Path, rust: &Path, out: &Path, filter: Option<&str>, matches: impl Fn(&str, &str) -> bool) -> Result<bool, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut verdicts = Vec::new();
    for s in scenarios::all() {
        if filter.is_some_and(|f| !matches(f, s.name)) {
            continue;
        }
        match analyse(&s, swift, rust, out) {
            Ok(v) => verdicts.push(v),
            Err(e) => {
                // A scenario whose 1.7.1 steps no longer apply to a redesigned screen (its capture
                // failed: `error.txt`) is part of the deliberate change.
                let e = std::fs::read_to_string(rust.join(s.name).join("error.txt")).map(|c| format!("Rust capture failed: {c}")).unwrap_or(e);
                let status = if s.redesign.is_some() { Status::Deliberate } else { Status::Mismatch };
                let why = s.redesign.map(|r| format!("\ndeliberate 2.0 change: {r}")).unwrap_or_default();
                verdicts.push(Verdict {
                    name: s.name.into(),
                    status,
                    lines: vec![format!("error: {e}{why}")],
                    html: format!("<section id='{n}'><h2 class='{}'>{n} — ERROR ({})</h2><pre>{}{}</pre></section>", status.class(), status.label(), e.replace('<', "&lt;"), why, n = s.name),
                })
            }
        }
    }
    let count = |st: Status| verdicts.iter().filter(|v| v.status == st).count();
    let (n_ok, n_deliberate, n_bad) = (count(Status::Match), count(Status::Deliberate), count(Status::Mismatch));
    let index = verdicts
        .iter()
        .map(|v| format!("<li class='{}'><a href='#{}'>{}</a> {}</li>", v.status.class(), v.name, v.name, v.status.label().to_lowercase()))
        .collect::<String>();
    let body = verdicts.iter().map(|v| v.html.clone()).collect::<String>();
    let html = format!(
        "<!doctype html><meta charset='utf-8'><title>Ember RS — animation fidelity</title><style>\
         body{{background:#0e0e10;color:#ddd;font:13px -apple-system,sans-serif;margin:24px}} h2.ok{{color:#5fd38d}} h2.bad{{color:#ff6b6b}} h2.redesign{{color:#e0b84e}}\
         li.ok a{{color:#5fd38d}} li.bad a{{color:#ff6b6b}} li.redesign a{{color:#e0b84e}} pre{{background:#151517;padding:8px;white-space:pre-wrap}} .strip{{overflow-x:auto}}\
         td,th{{padding:2px;vertical-align:top;font-weight:normal;color:#999}} img{{border:1px solid #222}} .note{{color:#aaa}}</style>\
         <h1>Animation fidelity: SwiftUI (Ember 1.7.1) vs Rust — {n_ok}/{} match, {n_deliberate} deliberate 2.0 changes, {n_bad} mismatches</h1>\
         <p>Frames captured in real time at 60 Hz on both sides (t = 0 at the trigger). α(t): projection of each frame onto (end − start); \
         curves are compared at the frame times of the sparser capture. A start shift up to 50 ms is reported, not failed; repeating animations compare at the best phase. \
         Structural check: every Core Animation animation the Rust tree ran after the trigger must match an animation the Swift code applies; none at launch or live resize. \
         Deliberate 2.0 change: a mismatch on a screen 2.0 redesigns on purpose.</p><ul>{index}</ul>{body}",
        verdicts.len()
    );
    std::fs::write(out.join("index.html"), html).map_err(|e| e.to_string())?;
    let summary: Vec<Value> =
        verdicts.iter().map(|v| json!({"name": v.name, "ok": v.status == Status::Match, "verdict": v.status.label(), "lines": v.lines})).collect();
    std::fs::write(out.join("summary.json"), serde_json::to_string_pretty(&summary).unwrap()).map_err(|e| e.to_string())?;
    for v in &verdicts {
        println!("{:<22} {}\n    {}", v.status.label(), v.name, v.lines.join("\n    "));
    }
    println!(
        "{n_ok}/{} scenarios match, {n_deliberate} deliberate 2.0 changes, {n_bad} mismatches; report: {}",
        verdicts.len(),
        out.join("index.html").display()
    );
    Ok(n_bad == 0)
}

/// Captures every scenario; one that fails (a step refused on a redesigned screen, say) is reported
/// and recorded in `<name>/error.txt` (the report shows it), and the others still run.
pub fn capture_all(out: &Path, filter: Option<&str>, matches: impl Fn(&str, &str) -> bool) -> Result<(), String> {
    let mut failed = Vec::new();
    for s in scenarios::all() {
        if filter.is_some_and(|f| !matches(f, s.name)) {
            continue;
        }
        let dir = out.join(s.name);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| capture(&s, &dir))).unwrap_or_else(|p| {
            Err(p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|m| m.to_string())).unwrap_or_else(|| "panic".into()))
        });
        match res {
            Ok(()) => println!("{}: captured", s.name),
            Err(e) => {
                let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("error.txt"), &e));
                println!("{}: capture FAILED: {e}", s.name);
                failed.push(s.name);
            }
        }
    }
    if !failed.is_empty() {
        println!("{} capture(s) failed: {}", failed.len(), failed.join(", "));
    }
    Ok(())
}

pub fn default_swift_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/AnimFidelity/swiftui-ref-anim/out")
}
