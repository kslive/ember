//! Offscreen snapshots (API.md §8): the SwiftUI `ImageRenderer` equivalent.
//!
//! Layer trees are rendered with `CARenderer` into a Metal texture — Core Animation's own render
//! core, the code the window server uses on screen — so CA shadows, continuous corner curves,
//! gradients (axial/radial/conic), `CIFilter` layer filters (blur), masks and Core Text drawing
//! all appear exactly as composited on screen. (`CALayer.renderInContext` drops filters and
//! `NSView.cacheDisplayInRect` drops CA shadows — research/ui-framework.md §2.4, §5.4.)
//! Validated against SwiftUI `ImageRenderer` with `ember-visual-diff selftest`.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
use objc2_foundation::{NSDictionary, NSString};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode,
    MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{kCARendererColorSpace, kCARendererMetalCommandQueue, CACurrentMediaTime, CALayer, CARenderer, CATransaction, CATransform3D};

use crate::color::ColorScheme;
use crate::geometry::Size;
use crate::gfx::RgbaImage;
use crate::view::IntoView;

/// Largest texture edge Metal guarantees on Apple silicon.
const MAX_PIXELS: f64 = 16384.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotOptions {
    /// Size proposed to the root view; `None` renders at the view's ideal size.
    pub proposal: Option<Size>,
    /// Pixels per point (Ember's references use 2).
    pub scale: f64,
    pub color_scheme: ColorScheme,
    /// `None`: model state (running animations are removed first, like `ImageRenderer`).
    /// `Some(t)`: presentation state `t` seconds after the snapshot commits the tree (animations
    /// added since the last commit start at that commit).
    pub time: Option<f64>,
}

impl Default for SnapshotOptions {
    fn default() -> SnapshotOptions {
        SnapshotOptions { proposal: None, scale: 2.0, color_scheme: ColorScheme::Dark, time: None }
    }
}

/// Lays out and renders `view` offscreen (no window, no activation). Main thread only.
/// The image is `ceil(size × scale)` pixels, premultiplied sRGB RGBA8; areas the view does not
/// paint stay transparent.
pub fn snapshot(view: impl IntoView, opts: &SnapshotOptions) -> Result<RgbaImage, String> {
    let view = view.into_view();
    with_appearance(opts.color_scheme, || {
        let (root, size) = crate::host::snapshot_tree(view, opts.proposal, opts.scale, opts.color_scheme)?;
        render(&root, size, opts.scale, opts.time)
    })
}

/// Renders a detached layer tree (no superlayer, not an `NSView` backing layer): the region
/// `size` (points) from the layer's top-left corner, at `scale`, with dynamic colours / symbols drawn
/// under `scheme`'s appearance. `time` as in [`SnapshotOptions::time`] (`None` strips animations
/// from the tree). Core Animation drops animations of a detached tree at the next commit, so for
/// `Some(t)` add them in the current, unflushed transaction. The layer's geometry is left untouched.
pub fn snapshot_layer(root: &CALayer, size: Size, scale: f64, scheme: ColorScheme, time: Option<f64>) -> Result<RgbaImage, String> {
    with_appearance(scheme, || render(root, size, scale, time))
}

fn with_appearance<R>(scheme: ColorScheme, f: impl FnOnce() -> Result<R, String>) -> Result<R, String> {
    if MainThreadMarker::new().is_none() {
        return Err("snapshot must run on the main thread".into());
    }
    // SAFETY: static AppKit appearance names.
    let name = unsafe {
        match scheme {
            ColorScheme::Dark => NSAppearanceNameDarkAqua,
            ColorScheme::Light => NSAppearanceNameAqua,
        }
    };
    let appearance = NSAppearance::appearanceNamed(name).ok_or("NSAppearance unavailable")?;
    let f = Cell::new(Some(f));
    let out = RefCell::new(None);
    let block = RcBlock::new(|| {
        if let Some(f) = f.take() {
            *out.borrow_mut() = Some(f());
        }
    });
    appearance.performAsCurrentDrawingAppearance(&block);
    drop(block);
    out.into_inner().unwrap_or_else(|| Err("appearance block did not run".into()))
}

struct Gpu {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
}

thread_local! {
    static GPU: RefCell<Option<std::rc::Rc<Gpu>>> = const { RefCell::new(None) };
}

fn gpu() -> Result<std::rc::Rc<Gpu>, String> {
    GPU.with(|g| {
        if let Some(gpu) = &*g.borrow() {
            return Ok(gpu.clone());
        }
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let queue = device.newCommandQueue().ok_or("MTLCommandQueue creation failed")?;
        let gpu = std::rc::Rc::new(Gpu { device, queue });
        *g.borrow_mut() = Some(gpu.clone());
        Ok(gpu)
    })
}

fn cg_rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect { origin: CGPoint { x, y }, size: CGSize { width: w, height: h } }
}

fn render(root: &CALayer, size: Size, scale: f64, time: Option<f64>) -> Result<RgbaImage, String> {
    if root.superlayer().is_some() {
        return Err("snapshot_layer needs a detached layer (it has a superlayer)".into());
    }
    if !(scale > 0.0 && size.width > 0.0 && size.height > 0.0 && size.width.is_finite() && size.height.is_finite()) {
        return Err(format!("invalid snapshot size {}×{} @{scale}x", size.width, size.height));
    }
    let (wf, hf) = ((size.width * scale).ceil(), (size.height * scale).ceil());
    if wf > MAX_PIXELS || hf > MAX_PIXELS {
        return Err(format!("snapshot too large: {wf}×{hf} px"));
    }
    let (wp, hp) = (wf as usize, hf as usize);
    let gpu = gpu()?;

    // SAFETY: plain 2D texture descriptor.
    let desc = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::RGBA8Unorm, wp, hp, false) };
    desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    desc.setStorageMode(MTLStorageMode::Shared);
    let tex = gpu.device.newTextureWithDescriptor(&desc).ok_or("Metal texture allocation failed")?;

    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).ok_or("sRGB colour space")?;
    // SAFETY: CF/ObjC objects are valid `id`s (toll-free bridged).
    let keys: [&NSString; 2] = unsafe { [kCARendererColorSpace, kCARendererMetalCommandQueue] };
    let vals: [&AnyObject; 2] = unsafe { [&*(&*space as *const CGColorSpace as *const AnyObject), &*(Retained::as_ptr(&gpu.queue) as *const AnyObject)] };
    let opts = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &vals);
    // SAFETY: the texture is a render target; options carry the documented key types.
    let renderer = unsafe { CARenderer::rendererWithMTLTexture_options(&tex, Some(&*(Retained::as_ptr(&opts) as *const NSDictionary))) };
    let target = cg_rect(0.0, 0.0, wp as f64, hp as f64);

    // The container maps points → pixels like a backing-scale window: its bounds origin is the
    // root's top-left corner, its transform scales by `scale` around (0, 0). The tree joins the
    // renderer's context before anything is committed: a detached layer loses its pending
    // animations at the next commit, so this order keeps them for `time: Some(_)`.
    let frame = root.frame();
    let container = CALayer::new();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    container.setAnchorPoint(CGPoint { x: 0.0, y: 0.0 });
    container.setPosition(CGPoint { x: 0.0, y: 0.0 });
    container.setBounds(cg_rect(frame.origin.x, frame.origin.y, size.width, size.height));
    container.setTransform(CATransform3D::new_scale(scale, scale, 1.0));
    container.addSublayer(root);
    prepare(root, time.is_none());
    renderer.setLayer(Some(&container));
    renderer.setBounds(target);
    CATransaction::commit();
    CATransaction::flush();
    let t = CACurrentMediaTime() + time.unwrap_or(0.0);
    // SAFETY: null timestamp is allowed.
    unsafe { renderer.beginFrameAtTime_timeStamp(t, std::ptr::null_mut()) };
    renderer.addUpdateRect(target);
    renderer.render();
    renderer.endFrame();
    // CARenderer encodes on our queue; an empty buffer committed after it completes after it.
    let cb = gpu.queue.commandBuffer().ok_or("MTLCommandBuffer creation failed")?;
    cb.commit();
    cb.waitUntilCompleted();
    renderer.setLayer(None);
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    root.removeFromSuperlayer();
    CATransaction::commit();

    let mut data = vec![0u8; wp * hp * 4];
    let region = MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: wp, height: hp, depth: 1 } };
    let ptr = NonNull::new(data.as_mut_ptr().cast()).ok_or("buffer")?;
    // SAFETY: `data` holds wp*hp RGBA8 texels; shared storage is CPU-readable after completion.
    unsafe { tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(ptr, wp * 4, region, 0) };
    // CA renders y-up; texture row 0 is the top of the Metal texture → bottom of the image.
    let row = wp * 4;
    for y in 0..hp / 2 {
        let (a, b) = data.split_at_mut((hp - 1 - y) * row);
        a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
    }
    Ok(RgbaImage { width: wp as u32, height: hp as u32, data })
}

/// Runs pending layout and `drawInContext:` for the whole tree (masks included), optionally
/// removing animations so the model state is rendered.
fn prepare(layer: &CALayer, strip_animations: bool) {
    layer.layoutIfNeeded();
    layer.displayIfNeeded();
    if strip_animations {
        layer.removeAllAnimations();
    }
    if let Some(m) = layer.mask() {
        prepare(&m, strip_animations);
    }
    // SAFETY: reading the sublayer array on the main thread.
    if let Some(subs) = unsafe { layer.sublayers() } {
        for s in subs.iter() {
            prepare(&s, strip_animations);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test` runs tests off the main thread; rendering itself is covered on the main thread by
    /// `ember-visual-diff selftest` (scene fidelity + presentation time).
    #[test]
    fn refuses_to_run_off_the_main_thread() {
        let err = std::thread::spawn(|| snapshot_layer(&CALayer::new(), Size::new(1.0, 1.0), 1.0, ColorScheme::Dark, None).unwrap_err()).join().unwrap();
        assert!(err.contains("main thread"), "{err}");
    }
}
