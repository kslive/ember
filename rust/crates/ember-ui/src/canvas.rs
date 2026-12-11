//! SwiftUI `Canvas` / `GraphicsContext`: operations are recorded, diffed and replayed with
//! Core Graphics into a drawing layer.

use objc2_core_foundation::{CFRetained, CGAffineTransform, CGPoint};
use objc2_core_graphics::{CGColor, CGContext, CGGradient, CGGradientDrawingOptions, CGPath};

use crate::color::{ColorScheme, Gradient, Paint};
use crate::geometry::{Angle, Rect};
use crate::shape::{PathData, StrokeStyle};

#[derive(Clone, Debug, PartialEq)]
pub enum CanvasOp {
    Fill { path: PathData, paint: Paint, even_odd: bool },
    Stroke { path: PathData, paint: Paint, style: StrokeStyle },
    Save,
    Restore,
    Concat([f64; 6]),
    Opacity(f64),
}

/// Recording graphics context passed to `Canvas` closures.
pub struct GraphicsContext {
    pub(crate) ops: Vec<CanvasOp>,
}

impl GraphicsContext {
    pub(crate) fn new() -> GraphicsContext {
        GraphicsContext { ops: Vec::new() }
    }
    pub fn fill(&mut self, path: &PathData, paint: impl Into<Paint>) {
        self.ops.push(CanvasOp::Fill { path: path.clone(), paint: paint.into(), even_odd: false });
    }
    pub fn fill_even_odd(&mut self, path: &PathData, paint: impl Into<Paint>) {
        self.ops.push(CanvasOp::Fill { path: path.clone(), paint: paint.into(), even_odd: true });
    }
    pub fn stroke(&mut self, path: &PathData, paint: impl Into<Paint>, style: StrokeStyle) {
        self.ops.push(CanvasOp::Stroke { path: path.clone(), paint: paint.into(), style });
    }
    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.ops.push(CanvasOp::Concat([1.0, 0.0, 0.0, 1.0, dx, dy]));
    }
    pub fn scale(&mut self, sx: f64, sy: f64) {
        self.ops.push(CanvasOp::Concat([sx, 0.0, 0.0, sy, 0.0, 0.0]));
    }
    pub fn rotate(&mut self, a: Angle) {
        let (s, c) = a.radians.sin_cos();
        self.ops.push(CanvasOp::Concat([c, s, -s, c, 0.0, 0.0]));
    }
    pub fn concat(&mut self, m: [f64; 6]) {
        self.ops.push(CanvasOp::Concat(m));
    }
    pub fn set_opacity(&mut self, o: f64) {
        self.ops.push(CanvasOp::Opacity(o));
    }
    /// Runs `f` with a saved/restored graphics state (`ctx.drawLayer`-like scoping).
    pub fn with_state(&mut self, f: impl FnOnce(&mut GraphicsContext)) {
        self.ops.push(CanvasOp::Save);
        f(self);
        self.ops.push(CanvasOp::Restore);
    }
}

fn cg_gradient(g: &Gradient, scheme: ColorScheme) -> CFRetained<CGGradient> {
    let colors: Vec<CFRetained<CGColor>> = g.stops.iter().map(|s| s.color.cg(scheme)).collect();
    let locs: Vec<f64> = g.stops.iter().map(|s| s.location.0).collect();
    let arr = objc2_core_foundation::CFArray::from_retained_objects(&colors);
    // SAFETY: array of CGColors, matching locations.
    unsafe { CGGradient::with_colors(None, Some(arr.as_opaque()), locs.as_ptr()) }.expect("gradient")
}

/// Fills the current clip with `paint` over `bounds` (gradients) or the given path (colours).
pub(crate) fn fill_paint(ctx: &CGContext, path: &CGPath, paint: &Paint, bounds: Rect, scheme: ColorScheme, even_odd: bool) {
    let c = Some(ctx);
    match paint {
        Paint::Color(col) => {
            let cg = col.cg(scheme);
            CGContext::set_fill_color_with_color(c, Some(&cg));
            CGContext::add_path(c, Some(path));
            if even_odd { CGContext::eo_fill_path(c) } else { CGContext::fill_path(c) }
        }
        Paint::Foreground => {}
        other => {
            CGContext::save_g_state(c);
            CGContext::add_path(c, Some(path));
            if even_odd { CGContext::eo_clip(c) } else { CGContext::clip(c) }
            draw_gradient(ctx, other, bounds, scheme);
            CGContext::restore_g_state(c);
        }
    }
}

/// Draws a gradient paint covering `bounds` (current clip applies).
pub(crate) fn draw_gradient(ctx: &CGContext, paint: &Paint, bounds: Rect, scheme: ColorScheme) {
    let c = Some(ctx);
    let opts = CGGradientDrawingOptions::DrawsBeforeStartLocation | CGGradientDrawingOptions::DrawsAfterEndLocation;
    match paint {
        Paint::Linear(g) => {
            let gr = cg_gradient(&g.gradient, scheme);
            let s = bounds.point_at(g.start);
            let e = bounds.point_at(g.end);
            CGContext::draw_linear_gradient(c, Some(&gr), CGPoint { x: s.x, y: s.y }, CGPoint { x: e.x, y: e.y }, opts);
        }
        Paint::Radial(g) => {
            let gr = cg_gradient(&g.gradient, scheme);
            let ce = bounds.point_at(g.center);
            let p = CGPoint { x: ce.x, y: ce.y };
            CGContext::draw_radial_gradient(c, Some(&gr), p, g.start_radius, p, g.end_radius, opts);
        }
        Paint::Angular(g) => {
            let gr = cg_gradient(&g.gradient, scheme);
            let ce = bounds.point_at(g.center);
            // CG conic gradients run counter-clockwise in y-up space == clockwise on screen in our
            // y-down contexts; SwiftUI's angle 0 is the trailing direction.
            CGContext::draw_conic_gradient(ctx, Some(&gr), CGPoint { x: ce.x, y: ce.y }, g.start_angle.radians);
        }
        _ => {}
    }
}

pub(crate) fn stroke_paint(ctx: &CGContext, path: &CGPath, paint: &Paint, style: &StrokeStyle, bounds: Rect, scheme: ColorScheme) {
    let c = Some(ctx);
    CGContext::set_line_width(c, style.line_width);
    CGContext::set_line_cap(c, style.line_cap.cg());
    CGContext::set_line_join(c, style.line_join.cg());
    CGContext::set_miter_limit(c, style.miter_limit);
    if !style.dash.is_empty() {
        // SAFETY: valid slice pointer.
        unsafe { CGContext::set_line_dash(c, style.dash_phase, style.dash.as_ptr(), style.dash.len()) };
    }
    match paint {
        Paint::Color(col) => {
            let cg = col.cg(scheme);
            CGContext::set_stroke_color_with_color(c, Some(&cg));
            CGContext::add_path(c, Some(path));
            CGContext::stroke_path(c);
        }
        Paint::Foreground => {}
        other => {
            // Stroke → clip to the stroked outline, then paint the gradient.
            CGContext::save_g_state(c);
            CGContext::add_path(c, Some(path));
            CGContext::replace_path_with_stroked_path(c);
            CGContext::clip(c);
            draw_gradient(ctx, other, bounds, scheme);
            CGContext::restore_g_state(c);
        }
    }
    if !style.dash.is_empty() {
        unsafe { CGContext::set_line_dash(c, 0.0, std::ptr::null(), 0) };
    }
}

/// Replays recorded operations into a y-down context covering `bounds`.
pub(crate) fn replay(ops: &[CanvasOp], ctx: &CGContext, bounds: Rect, scheme: ColorScheme, fg: &Paint) {
    let c = Some(ctx);
    CGContext::save_g_state(c);
    for op in ops {
        match op {
            CanvasOp::Fill { path, paint, even_odd } => {
                let p = path.cg_path();
                fill_paint(ctx, &p, &paint.resolved(fg), bounds, scheme, *even_odd);
            }
            CanvasOp::Stroke { path, paint, style } => {
                let p = path.cg_path();
                stroke_paint(ctx, &p, &paint.resolved(fg), style, bounds, scheme);
            }
            CanvasOp::Save => CGContext::save_g_state(c),
            CanvasOp::Restore => CGContext::restore_g_state(c),
            CanvasOp::Concat(m) => CGContext::concat_ctm(c, CGAffineTransform { a: m[0], b: m[1], c: m[2], d: m[3], tx: m[4], ty: m[5] }),
            CanvasOp::Opacity(o) => CGContext::set_alpha(c, *o),
        }
    }
    CGContext::restore_g_state(c);
}
