//! RecordingView motion timelines (owner: Shell). Hosts the real `recording_view` in an offscreen,
//! never-shown TestWindow, drives the same scripted scenarios as
//! `rust/tools/swiftui-ref-shell` (`swiftui-ref-shell timeline <outdir> <scenario>`), and writes
//! presentation-layer frames `rust_<scenario>_<ms>.png` (2×).
//!
//! cargo run -p ember-visual-diff --features screens --example shell_timeline -- <outdir> <scenario|all>
//! Scenarios: silence, reveal, final, overflow.

use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use ember_app::ui::recording::{RecordingProps, recording_view};
use ember_core::{AccentPreset, AppLanguage, LocaleManager, MemoryPrefs, ThemeManager, TranscriptSegment, TranscriptSource};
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

const W: f64 = 760.0;
const H: f64 = 640.0;
const S: f64 = 2.0;

/// Shared with Timeline.swift (same texts, ids, times).
mod script {
    pub const SHORT: &str = "Расходы на";
    pub const LONG: &str = "Расходы на маркетинг выросли на двадцать процентов за квартал, и основную часть съели контекстная реклама и два больших офлайн-мероприятия в Москве";
    pub const LONG_FINAL: &str = "Расходы на маркетинг выросли на двадцать процентов за квартал, основную часть съели контекстная реклама и два больших офлайн-мероприятия в Москве.";
    pub const NEXT: &str = "А по срокам что у нас?";
    pub fn filler(i: usize) -> String {
        format!("Реплика номер {i}: обсуждаем план релиза, сроки и кто за что отвечает на этой неделе.")
    }
}

fn seg(id: &str, text: &str, start: f64, source: TranscriptSource) -> TranscriptSegment {
    TranscriptSegment { id: id.into(), meeting_id: "live".into(), text: text.into(), start_seconds: start, end_seconds: start + 4.0, source }
}

fn base() -> Vec<TranscriptSegment> {
    vec![
        seg("s1", "Всем привет, начинаем планёрку.", 1.0, TranscriptSource::Mic),
        seg("s2", "Да, у меня обновления по релизу.", 5.0, TranscriptSource::System),
    ]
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

/// Renders the presentation tree into RGBA8 (kept in memory: encoding PNGs between frames would
/// let wall-clock animations — CA, AppKit `animator` scrolls, timers — run ahead of the clock).
fn capture(root: &CALayer) -> Vec<u8> {
    display(root);
    let (wp, hp) = ((W * S) as usize, (H * S) as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
    // SAFETY: CG-allocated RGBA8 premultiplied bitmap.
    let raw = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), wp, hp, 8, wp * 4, &*space, 1 | (4 << 12)) };
    let ctx = unsafe { CFRetained::from_raw(NonNull::new(raw).expect("ctx")) };
    CGContext::translate_ctm(Some(&ctx), 0.0, hp as f64);
    CGContext::scale_ctm(Some(&ctx), S, -S);
    let pres = unsafe { root.presentationLayer() }.unwrap_or_else(|| root.retain());
    pres.renderInContext(&ctx);
    // SAFETY: the context owns wp*hp*4 bytes.
    unsafe { std::slice::from_raw_parts(CGBitmapContextGetData(&*ctx), wp * hp * 4) }.to_vec()
}

fn write_png(path: &std::path::Path, data: &[u8]) {
    let (wp, hp) = ((W * S) as u32, (H * S) as u32);
    let f = std::fs::File::create(path).expect("png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), wp, hp);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(data).unwrap();
}

type Step = (f64, Box<dyn Fn(&mut RecordingProps)>);

/// (initial segments, pre-roll seconds, steps at t ≥ 0, frame interval, duration).
fn scenario(name: &str) -> (Vec<TranscriptSegment>, f64, Vec<Step>, f64, f64) {
    use script::*;
    match name {
        // Recording just started, nobody speaks: empty transcript, blinking caret, timer ticks.
        "silence" => (
            Vec::new(),
            0.0,
            vec![
                (1.0, Box::new(|p: &mut RecordingProps| p.elapsed = 1.0) as Box<dyn Fn(&mut RecordingProps)>),
                (2.0, Box::new(|p: &mut RecordingProps| p.elapsed = 2.0)),
                (3.0, Box::new(|p: &mut RecordingProps| p.elapsed = 3.0)),
            ],
            0.1,
            3.0,
        ),
        // A new live row appears, then its hypothesis grows into a wrapping line.
        "reveal" => (
            base(),
            1.0,
            vec![
                (0.0, Box::new(|p: &mut RecordingProps| p.segments.push(seg("s3", SHORT, 9.0, TranscriptSource::Mic))) as Box<dyn Fn(&mut RecordingProps)>),
                (0.6, Box::new(|p: &mut RecordingProps| p.segments[2].text = LONG.into())),
            ],
            0.05,
            1.6,
        ),
        // Same as `reveal`, sparse captures (reveal pace without capture stalls).
        "reveal_sparse" => {
            let (s, pre, steps, _, dur) = scenario("reveal");
            (s, pre, steps, 0.2, dur)
        }
        // The live row is finalized (text corrected) and a new live row starts.
        "final" => {
            let mut s = base();
            s.push(seg("s3", LONG, 9.0, TranscriptSource::Mic));
            (
                s,
                2.0,
                vec![(
                    0.0,
                    Box::new(|p: &mut RecordingProps| {
                        p.segments[2].text = LONG_FINAL.into();
                        p.segments.push(seg("s4", NEXT, 17.0, TranscriptSource::System));
                    }) as Box<dyn Fn(&mut RecordingProps)>,
                )],
                0.05,
                1.0,
            )
        }
        // Transcript taller than the viewport: a new row scrolls the view to the bottom.
        "overflow" => {
            let s: Vec<TranscriptSegment> = (0..12)
                .map(|i| seg(&format!("f{i}"), &filler(i), 2.0 + 4.0 * i as f64, if i % 2 == 0 { TranscriptSource::Mic } else { TranscriptSource::System }))
                .collect();
            (
                s,
                2.0,
                vec![(0.0, Box::new(|p: &mut RecordingProps| p.segments.push(seg("f12", &filler(12), 50.0, TranscriptSource::Mic))) as Box<dyn Fn(&mut RecordingProps)>)],
                0.03,
                0.6,
            )
        }
        other => panic!("unknown scenario {other}"),
    }
}

fn run(out: &std::path::Path, name: &str) {
    let (segments, preroll, steps, every, duration) = scenario(name);
    let locale = State::new(LocaleManager::new(Some(AppLanguage::Ru)));
    let props = State::new(RecordingProps { elapsed: 0.0, paused: false, levels: vec![0.3; 15], segments, preview_reveal_all: false });
    let (l2, p2) = (locale.clone(), props.clone());
    let host = Host::new(move || recording_view(&l2, &p2.get(), Rc::new(|| {}), Rc::new(|| {})));
    host.set_color_scheme(Some(ColorScheme::Dark));
    let win = TestWindow::new(&host, Size::new(W, H));
    // Like the SwiftUI side: the window stays parked far off screen but is ordered in (behind
    // everything, never key/activated) — AppKit runs `animator` scroll animations only for a
    // visible window.
    win.window().orderBack(None);
    let layer = host.ns_view().layer().expect("layer");
    if preroll > 0.0 {
        pump(preroll);
    }
    // Wall clock from t = 0 (animations, timers and AppKit scrolls run on it): steps due at the
    // current time are applied, the run loop runs for one frame interval (16 ms first), then the
    // frame is captured and labelled with the real elapsed time. Timeline.swift does the same.
    let mut frames: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
    let t0 = std::time::Instant::now();
    let mut next = 0;
    let mut first = true;
    loop {
        let now = t0.elapsed().as_secs_f64();
        if now > duration + every {
            break;
        }
        while next < steps.len() && steps[next].0 <= now + 1e-9 {
            props.update(|p| (steps[next].1)(p));
            next += 1;
        }
        pump(if first { 0.016 } else { every });
        first = false;
        let clock = t0.elapsed().as_secs_f64();
        frames.push((out.join(format!("rust_{name}_{:04}.png", (clock * 1000.0).round() as u32)), capture(&layer)));
    }
    drop(win);
    for (p, d) in &frames {
        write_png(p, d);
    }
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("outdir"));
    let which = std::env::args().nth(2).unwrap_or_else(|| "all".into());
    std::fs::create_dir_all(&out).unwrap();
    let _ = register_ember_fonts();
    ThemeManager::with_prefs(Arc::new(MemoryPrefs::new())).set_accent(AccentPreset::preset("ember"));
    let names = if which == "all" { vec!["silence", "reveal", "final", "overflow"] } else { vec![which.as_str()] };
    for n in names {
        run(&out, n);
    }
}
