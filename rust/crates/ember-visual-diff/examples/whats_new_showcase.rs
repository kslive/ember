//! Ember 2.0 showcase renders (owner: WhatsNew2). Hosts `whats_new_showcase` in an offscreen,
//! never-shown TestWindow and captures the presentation layer tree (2×), so running animations
//! (entrance springs, the mark's ripples) are captured as they are on screen.
//!
//! cargo run -p ember-visual-diff --features screens --example whats_new_showcase -- <outdir> <mode>
//! Modes: `final` (ru/en × light/dark × 920×600 / 1440×900, motion on, 2.2 s after appearing,
//! plus a Reduce Motion render), `strip` (entrance frames every 60 ms for 1.5 s + contact sheets).

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;

use ember_app::ui::whats_new_showcase::whats_new_showcase;
use ember_core::{AccentPreset, AppLanguage, MemoryPrefs, ThemeManager};
use ember_ui::prelude::*;
use ember_ui::testing::{pump, TestWindow};
use objc2::Message;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace, CGContext};
use objc2_quartz_core::CALayer;

unsafe extern "C" {
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, w: usize, h: usize, bpc: usize, bpr: usize, space: *const CGColorSpace, info: u32) -> *mut CGContext;
    fn CGBitmapContextGetData(ctx: *const CGContext) -> *mut u8;
}

const S: f64 = 2.0;

struct Frame {
    w: usize,
    h: usize,
    /// Premultiplied RGBA8 (opaque here: the showcase paints its background).
    data: Vec<u8>,
}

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

fn capture(root: &CALayer, size: Size) -> Frame {
    display(root);
    let (w, h) = ((size.width * S) as usize, (size.height * S) as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
    // SAFETY: CG-allocated RGBA8 premultiplied bitmap.
    let raw = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, w * 4, &*space, 1 | (4 << 12)) };
    let ctx = unsafe { CFRetained::from_raw(NonNull::new(raw).expect("ctx")) };
    CGContext::translate_ctm(Some(&ctx), 0.0, h as f64);
    CGContext::scale_ctm(Some(&ctx), S, -S);
    let pres = unsafe { root.presentationLayer() }.unwrap_or_else(|| root.retain());
    pres.renderInContext(&ctx);
    // SAFETY: the context owns w*h*4 bytes.
    let data = unsafe { std::slice::from_raw_parts(CGBitmapContextGetData(&*ctx), w * h * 4) }.to_vec();
    Frame { w, h, data }
}

fn write_png(path: &Path, f: &Frame) {
    let file = std::fs::File::create(path).expect("png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), f.w as u32, f.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&f.data).unwrap();
}

/// Box-filter downscale by an integer factor.
fn shrink(f: &Frame, by: usize) -> Frame {
    let (w, h) = (f.w / by, f.h / by);
    let mut data = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dy in 0..by {
                for dx in 0..by {
                    let i = ((y * by + dy) * f.w + x * by + dx) * 4;
                    for c in 0..4 {
                        acc[c] += f.data[i + c] as u32;
                    }
                }
            }
            for c in 0..4 {
                data[(y * w + x) * 4 + c] = (acc[c] / (by * by) as u32) as u8;
            }
        }
    }
    Frame { w, h, data }
}

/// Frames left→right, top→bottom, `cols` per row, 8 px gutters on a neutral grey.
fn sheet(frames: &[Frame], cols: usize) -> Frame {
    let (fw, fh, g) = (frames[0].w, frames[0].h, 8);
    let rows = frames.len().div_ceil(cols);
    let (w, h) = (cols * fw + (cols + 1) * g, rows * fh + (rows + 1) * g);
    let mut data: Vec<u8> = [128u8, 128, 128, 255].repeat(w * h);
    for (n, f) in frames.iter().enumerate() {
        let (ox, oy) = (g + (n % cols) * (fw + g), g + (n / cols) * (fh + g));
        for y in 0..fh {
            let src = &f.data[y * fw * 4..(y + 1) * fw * 4];
            let at = ((oy + y) * w + ox) * 4;
            data[at..at + fw * 4].copy_from_slice(src);
        }
    }
    Frame { w, h, data }
}

struct Shot {
    lang: AppLanguage,
    scheme: ColorScheme,
    size: Size,
    motion: bool,
}

/// Hosts the showcase, then captures at the given wall-clock times (seconds after the first render).
fn run(shot: &Shot, times: &[f64]) -> Vec<(f64, Frame)> {
    let (lang, motion) = (shot.lang, shot.motion);
    let host = Host::new(move || whats_new_showcase(lang, motion, || {}));
    host.set_color_scheme(Some(shot.scheme));
    let win = TestWindow::new(&host, shot.size);
    // Parked far off screen, ordered in behind everything, never key/activated.
    win.window().orderBack(None);
    let layer = host.ns_view().layer().expect("layer");
    let t0 = std::time::Instant::now();
    let mut out = Vec::new();
    for &t in times {
        let now = t0.elapsed().as_secs_f64();
        pump((t - now).max(0.004));
        out.push((t0.elapsed().as_secs_f64(), capture(&layer, shot.size)));
    }
    drop(win);
    out
}

fn tag(l: AppLanguage) -> &'static str {
    if l == AppLanguage::Ru { "ru" } else { "en" }
}

fn scheme_tag(s: ColorScheme) -> &'static str {
    if s == ColorScheme::Dark { "dark" } else { "light" }
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).expect("outdir"));
    let mode = std::env::args().nth(2).unwrap_or_else(|| "final".into());
    std::fs::create_dir_all(&out).unwrap();
    let _ = register_ember_fonts();
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    let small = Size::new(920.0, 600.0);
    let large = Size::new(1440.0, 900.0);
    let schemes = [ColorScheme::Light, ColorScheme::Dark];
    match mode.as_str() {
        "final" => {
            for lang in [AppLanguage::Ru, AppLanguage::En] {
                for scheme in schemes {
                    for size in [small, large] {
                        let shot = Shot { lang, scheme, size, motion: true };
                        let (_, f) = run(&shot, &[2.2]).pop().unwrap();
                        let name = format!("whatsnew2_{}_{}_{}x{}.png", tag(lang), scheme_tag(scheme), size.width, size.height);
                        write_png(&out.join(name), &f);
                    }
                }
            }
            let shot = Shot { lang: AppLanguage::Ru, scheme: ColorScheme::Dark, size: small, motion: false };
            let (_, f) = run(&shot, &[0.3]).pop().unwrap();
            write_png(&out.join("whatsnew2_ru_dark_920x600_reduce_motion.png"), &f);
        }
        "strip" => {
            let times: Vec<f64> = (0..=25).map(|i| 0.016 + 0.06 * i as f64).collect();
            for scheme in schemes {
                let shot = Shot { lang: AppLanguage::Ru, scheme, size: small, motion: true };
                let frames = run(&shot, &times);
                let dir = out.join(format!("strip_ru_{}", scheme_tag(scheme)));
                std::fs::create_dir_all(&dir).unwrap();
                for (t, f) in &frames {
                    write_png(&dir.join(format!("frame_{:04}ms.png", (t * 1000.0).round() as u32)), f);
                }
                let small_frames: Vec<Frame> = frames.iter().step_by(2).map(|(_, f)| shrink(f, 4)).collect();
                write_png(&out.join(format!("entrance_strip_ru_{}.png", scheme_tag(scheme))), &sheet(&small_frames, 5));
                let labels: Vec<String> = frames.iter().step_by(2).map(|(t, _)| format!("{:.0}", t * 1000.0)).collect();
                std::fs::write(dir.join("sheet_times_ms.txt"), labels.join(" ") + "\n").unwrap();
            }
        }
        other => panic!("unknown mode {other}"),
    }
}
