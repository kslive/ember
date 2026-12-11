//! SwiftUI's layout algorithm: proposals → sizes → placement, producing the render tree.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use crate::animation::Animation;
use crate::canvas::GraphicsContext;
use crate::color::{Color, Paint};
use crate::env::Env;
use crate::events::{KeyEquivalent, Modifiers};
use crate::geometry::{
    round_to_pixel, Alignment, Axes, Axis, HAlign, Point, Proposal, Rect, Size, VAlign,
};
use crate::metrics::{self, SpacingKind};
use crate::native::NativeCx;
use crate::rtree::{Effect2D, Frame, Interaction, Lifecycle, PopoverReq, RKind, RNode, RScroll, RShadow, Shortcut};
use crate::shape::{Shape, ShapeDraw};
use crate::state::{Scope, ScopeStore};
use crate::text::{layout_text, TextLayout, TextStyle};
use crate::view::{ButtonStyle, CoordinateSpace, FrameSpec, ImageSource, Modifier, Node, StackNode, View};

/// SwiftUI `GeometryProxy`.
#[derive(Clone, Debug)]
pub struct GeometryProxy {
    size: Size,
    origin: Point,
    spaces: Rc<Vec<(Rc<str>, Point)>>,
    global: Point,
}

impl GeometryProxy {
    pub fn size(&self) -> Size {
        self.size
    }
    pub fn frame_in(&self, space: &CoordinateSpace) -> Rect {
        let o = match space {
            CoordinateSpace::Local => Point::ZERO,
            CoordinateSpace::Global => Point::new(self.origin.x + self.global.x, self.origin.y + self.global.y),
            CoordinateSpace::Named(_) => {
                let s = crate::rtree::space_origin(&self.spaces, space);
                Point::new(self.origin.x - s.x, self.origin.y - s.y)
            }
        };
        Rect::from_origin_size(o, self.size)
    }
}

pub(crate) fn child_key(parent: u64, part: u64) -> u64 {
    let mut h = DefaultHasher::new();
    parent.hash(&mut h);
    part.hash(&mut h);
    h.finish()
}

const K_BG: u64 = 0xB6;
const K_OV: u64 = 0x0E;
const K_MASK: u64 = 0x3A;
const K_BODY: u64 = 0xB0;
const K_SCROLL: u64 = 0x5C;
const K_IDBOX: u64 = 0x1D;
const K_ROW: u64 = 0x20;
const K_ANIM: u64 = 0xA4;
/// `.branch(tag)`: conditional-content identity (mixed with the tag's hash).
const K_BRANCH: u64 = 0xB7A1_0000_0000_0000;
/// Per-`.animation`-slot record of the nodes it produced (count, then keys).
const K_ANIM_NODES: u64 = 0x5107_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct EdgeSet {
    text: Option<f64>,
    image: bool,
    other: bool,
}

impl EdgeSet {
    fn other() -> EdgeSet {
        EdgeSet { text: None, image: false, other: true }
    }
    fn is_empty(&self) -> bool {
        self.text.is_none() && !self.image && !self.other
    }
    fn union(self, o: EdgeSet) -> EdgeSet {
        EdgeSet {
            text: match (self.text, o.text) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            image: self.image || o.image,
            other: self.other || o.other,
        }
    }
}

/// SwiftUI `ViewSpacing` per edge (top, leading, bottom, trailing).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spacing {
    top: EdgeSet,
    leading: EdgeSet,
    bottom: EdgeSet,
    trailing: EdgeSet,
}

impl Spacing {
    fn all(e: EdgeSet) -> Spacing {
        Spacing { top: e, leading: e, bottom: e, trailing: e }
    }
}

/// Default distance between `a` (before) and `b` (after) along `axis` (calibrated, see metrics).
fn distance(a: &Spacing, b: &Spacing, axis: Axis) -> f64 {
    let (x, y) = match axis {
        Axis::Horizontal => (a.trailing, b.leading),
        Axis::Vertical => (a.bottom, b.top),
    };
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    if axis == Axis::Horizontal {
        return metrics::default_spacing(SpacingKind::Other, SpacingKind::Other, axis);
    }
    let mut d: f64 = 0.0;
    let froms: Vec<(u8, f64)> = [(x.text.map(|s| (0u8, s))), x.image.then_some((1, 0.0)), x.other.then_some((2, 0.0))].into_iter().flatten().collect();
    let tos: Vec<(u8, f64)> = [(y.text.map(|s| (0u8, s))), y.image.then_some((1, 0.0)), y.other.then_some((2, 0.0))].into_iter().flatten().collect();
    for (fk, fs) in &froms {
        for (tk, ts) in &tos {
            d = d.max(metrics::vertical_pair_spacing(*fk, *fs, *tk, *ts));
        }
    }
    d
}

#[derive(Clone)]
struct PCtx {
    origin: Point,
    anim: Option<Animation>,
    enabled: bool,
    spaces: Rc<Vec<(Rc<str>, Point)>>,
    shortcut: Option<(KeyEquivalent, Modifiers)>,
    native: NativeCx,
    button_style: Option<ButtonStyle>,
    text_selection: bool,
    space_origin: Point,
    /// Inside a scroll document: the rect (document coordinates) lazy stacks lay rows out in.
    window: Option<Rect>,
    /// Key of the innermost enclosing scroll view: rects are in its document's coordinates.
    scroll: Option<u64>,
    /// `(node key, n)`: the n-th `.animation` modifier met while descending this node's modifier
    /// chain from the outside — its value slot, stable whatever the wrapped content is.
    anim_slot: (u64, u64),
}

type SizeKey = (usize, usize, u64, u64, u64);

/// Last measured size of a `LazyVStack` row (persistent across renders, `Host`-owned).
#[derive(Clone, Copy, Debug)]
pub(crate) struct LazyRow {
    /// Cross-axis proposal it was measured with (`f64::to_bits`).
    cross: u64,
    size: Size,
    /// Render it was measured in (rows in the visible window are re-measured once per render).
    measured: u64,
    /// Render it was last used in (eviction).
    used: u64,
}

pub(crate) struct LazyRows {
    rows: FxHashMap<u64, LazyRow>,
    frame: u64,
}

impl Default for LazyRows {
    fn default() -> Self {
        LazyRows { rows: FxHashMap::default(), frame: 1 }
    }
}

impl LazyRows {
    /// Starts a render.
    pub fn begin(&mut self) {
        self.frame += 1;
    }

    /// Ends a render: rows of lists no longer laid out are forgotten.
    pub fn end(&mut self) {
        let f = self.frame;
        self.rows.retain(|_, r| r.used == f);
    }
}

pub(crate) struct LayoutCx<'a> {
    pub scopes: &'a mut ScopeStore,
    pub pressed: Option<u64>,
    pub scale: f64,
    pub global_offset: Point,
    pub prev_anim_values: &'a HashMap<u64, u64>,
    pub anim_values: HashMap<u64, u64>,
    /// See [`RNode::removal_anims`].
    removal_anims: Vec<(u64, Animation)>,
    sizes: FxHashMap<SizeKey, Size>,
    envs: FxHashMap<(usize, usize), Rc<Env>>,
    built: FxHashMap<(u64, usize, usize, bool), View>,
    keep: Vec<Rc<Env>>,
    lifecycle: Vec<(u64, Lifecycle)>,
    popovers: Vec<PopoverReq>,
    shortcuts: Vec<Shortcut>,
    /// Visible rect (document coordinates) of each mounted scroll view, by scroll node key, at
    /// the start of this render: `LazyVStack` rows outside it (± a screen) are not laid out.
    pub scroll_windows: HashMap<u64, Rect>,
    /// `.id`s of lazy rows skipped this frame with their document rects (`ScrollProxy`).
    lazy_ids: Vec<(u64, Rect)>,
    /// Row sizes of lazy stacks from earlier renders: rows outside the visible window keep their
    /// last measured height (also across width changes — SwiftUI's estimate) instead of being
    /// measured again; `None` (snapshots, tests) measures every row.
    pub lazy_rows: Option<&'a mut LazyRows>,
    /// End (main axis, document coordinates) of the enclosing scroll view's lazy window while its
    /// content is sized/placed: never-measured lazy rows beyond it are estimated.
    lazy_window_end: Option<f64>,
}

impl<'a> LayoutCx<'a> {
    pub fn new(scopes: &'a mut ScopeStore, prev_anim_values: &'a HashMap<u64, u64>, pressed: Option<u64>, scale: f64) -> Self {
        LayoutCx {
            scopes,
            pressed,
            scale,
            global_offset: Point::ZERO,
            prev_anim_values,
            anim_values: HashMap::new(),
            removal_anims: Vec::new(),
            sizes: FxHashMap::default(),
            envs: FxHashMap::default(),
            built: FxHashMap::default(),
            keep: Vec::new(),
            lifecycle: Vec::new(),
            popovers: Vec::new(),
            shortcuts: Vec::new(),
            scroll_windows: HashMap::new(),
            lazy_ids: Vec::new(),
            lazy_rows: None,
            lazy_window_end: None,
        }
    }

    /// Size of lazy row `k` for proposal `cp`: the cached estimate unless `fresh` (a row about to
    /// be built) or never measured.
    fn lazy_row_size(&mut self, v: &View, k: u64, env: &Rc<Env>, axis: Axis, cp: Proposal, fresh: bool) -> Size {
        let cross = cp.along(axis.other()).unwrap_or(f64::NAN).to_bits();
        if let Some(cache) = self.lazy_rows.as_deref_mut() {
            let frame = cache.frame;
            if let Some(r) = cache.rows.get_mut(&k) {
                r.used = frame;
                let current = r.measured == frame && r.cross == cross;
                if !fresh || current {
                    // Estimate: the main-axis extent last measured; the cross axis as measured
                    // when the cross proposal is unchanged (a row narrower than the stack keeps
                    // its own width and alignment), else as proposed.
                    let main = r.size.along(axis);
                    let other = if r.cross == cross {
                        r.size.along(axis.other())
                    } else {
                        cp.along(axis.other()).unwrap_or(r.size.along(axis.other()))
                    };
                    return if current { r.size } else { Size::from_axis(axis, main, other) };
                }
            }
        }
        let size = self.child_size_in_stack(v, k, env, axis, cp);
        if let Some(cache) = self.lazy_rows.as_deref_mut() {
            let frame = cache.frame;
            cache.rows.insert(k, LazyRow { cross, size, measured: frame, used: frame });
        }
        size
    }

    fn derive_env(&mut self, env: &Rc<Env>, m: &Rc<dyn Fn(&mut Env)>) -> Rc<Env> {
        let k = (Rc::as_ptr(env) as usize, Rc::as_ptr(m) as *const () as usize);
        if let Some(e) = self.envs.get(&k) {
            return e.clone();
        }
        let mut e = (**env).clone();
        m(&mut e);
        let e = Rc::new(e);
        self.keep.push(e.clone());
        self.envs.insert(k, e.clone());
        e
    }

    fn env_disabled(&mut self, env: &Rc<Env>, disabled: bool) -> Rc<Env> {
        if !disabled || !env.enabled {
            return env.clone();
        }
        let k = (Rc::as_ptr(env) as usize, 1usize);
        if let Some(e) = self.envs.get(&k) {
            return e.clone();
        }
        let mut e = (**env).clone();
        e.enabled = false;
        let e = Rc::new(e);
        self.keep.push(e.clone());
        self.envs.insert(k, e.clone());
        e
    }

    /// Builds dynamic content (stateful / env reader / button style) once per frame per identity.
    fn build(&mut self, v: &View, key: u64, env: &Rc<Env>) -> View {
        let pressed = self.pressed == Some(key);
        let k = (key, v.ptr(), Rc::as_ptr(env) as usize, pressed);
        if let Some(b) = self.built.get(&k) {
            return b.clone();
        }
        let out = match v.node() {
            Node::Stateful(f) => {
                let mut s = Scope { store: self.scopes, key, idx: 0 };
                f(&mut s)
            }
            Node::EnvReader(f) => f(env),
            _ => View::empty(),
        };
        self.built.insert(k, out.clone());
        out
    }

    fn button_body(&mut self, label: &View, key: u64, style: &Option<ButtonStyle>) -> View {
        let pressed = self.pressed == Some(key);
        // Style identity: Plain 0, no style 1 (custom styles: the closure's address) — sizing
        // passes ask without the style, and must not hand the undimmed label to placement.
        let k = (key, label.ptr(), style.as_ref().map(|s| match s {
            ButtonStyle::Plain => 0,
            ButtonStyle::Custom(f) => Rc::as_ptr(f) as *const () as usize,
        }).unwrap_or(1), pressed);
        if let Some(b) = self.built.get(&k) {
            return b.clone();
        }
        let out = match style {
            Some(ButtonStyle::Custom(f)) => f(label.clone(), pressed),
            // macOS `PlainButtonStyle`: the label is drawn at opacity 0.75 while pressed, switched
            // instantly (measured: white 255 → 191, a red leaf over it → (239, 48, 48)).
            Some(ButtonStyle::Plain) if pressed => crate::modifiers::ViewExt::opacity(label.clone(), 0.75),
            _ => label.clone(),
        };
        self.built.insert(k, out.clone());
        out
    }

    fn text_style(&self, env: &Env) -> TextStyle {
        TextStyle::from_env(env)
    }

    fn text_layout(&self, t: &crate::text::Text, env: &Env, p: Proposal) -> Rc<TextLayout> {
        layout_text(&t.spans, &self.text_style(env), p)
    }

    fn text_size(&self, l: &TextLayout, p: Proposal) -> Size {
        crate::text::reported_size(l, p, self.scale)
    }

    // ------------------------------------------------------------ sizing

    pub fn size(&mut self, v: &View, key: u64, env: &Rc<Env>, p: Proposal) -> Size {
        let (pw, ph) = p.bits();
        let sk = (v.ptr(), Rc::as_ptr(env) as usize, key, pw, ph);
        if let Some(s) = self.sizes.get(&sk) {
            return *s;
        }
        let s = self.size_uncached(v, key, env, p);
        self.sizes.insert(sk, s);
        s
    }

    fn size_uncached(&mut self, v: &View, key: u64, env: &Rc<Env>, p: Proposal) -> Size {
        match v.node() {
            Node::Empty => Size::ZERO,
            Node::Text(t) => {
                let l = self.text_layout(t, env, p);
                self.text_size(&l, p)
            }
            Node::Shape(_) | Node::Canvas(_) | Node::Geometry(_) => p.replacing_unspecified(Size::new(10.0, 10.0)),
            Node::Image(img) => self.image_size(img, env, p),
            Node::Stack(s) => self.stack_size(s, key, env, p),
            Node::ZStack(a, children) => {
                let ch = flatten(children, key);
                self.zstack_size(&ch, *a, env, p)
            }
            Node::Group(children) => {
                let ch = flatten(children, key);
                self.zstack_size(&ch, Alignment::CENTER, env, p)
            }
            Node::ForEach(items) => {
                let ch: Vec<(u64, View)> = items.iter().map(|(id, v)| (child_key(key, *id), v.clone())).collect();
                self.zstack_size(&ch, Alignment::CENTER, env, p)
            }
            Node::Spacer(min) => {
                let m = min.unwrap_or(metrics::SPACER_DEFAULT_MIN);
                Size::new(p.width.unwrap_or(m).max(m), p.height.unwrap_or(m).max(m))
            }
            Node::Divider => Size::new(p.width.unwrap_or(10.0), metrics::DIVIDER_THICKNESS),
            Node::Modified(c, m) => self.modified_size(c, m, key, env, p),
            Node::Scroll(s) => {
                let ck = child_key(key, K_SCROLL);
                let cp = Proposal::from_axis(s.axis, None, p.along(s.axis.other()));
                // Same lazy window as placement (visible rect ± one viewport; top when never
                // shown), so sizing the scroll view measures only the rows near it.
                let viewport = p.along(s.axis).filter(|v| v.is_finite()).unwrap_or(0.0);
                let start = self.scroll_windows.get(&key).map(|v| match s.axis {
                    Axis::Vertical => v.min_y(),
                    Axis::Horizontal => v.min_x(),
                });
                let end = start.unwrap_or(0.0) + viewport + viewport.max(200.0);
                let outer_end = self.lazy_window_end.replace(end);
                let cs = self.size(&s.content, ck, env, cp);
                self.lazy_window_end = outer_end;
                let main = p.along(s.axis).unwrap_or(cs.along(s.axis));
                Size::from_axis(s.axis, main, cs.along(s.axis.other()))
            }
            Node::ThatFits(axes, children) => {
                let ch = flatten(children, key);
                match self.that_fits_choice(&ch, *axes, env, p) {
                    Some((k, c)) => self.size(&c, k, env, p),
                    None => Size::ZERO,
                }
            }
            Node::Native(spec) => spec.size_that_fits(p, env),
            Node::EnvReader(_) | Node::Stateful(_) => {
                let b = self.build(v, key, env);
                self.size(&b, child_key(key, K_BODY), env, p)
            }
            Node::Button(b) => {
                let body = self.button_body(&b.label, key, &None);
                self.size(&body, child_key(key, K_BODY), env, p)
            }
        }
    }

    fn image_size(&self, img: &crate::view::ImageNode, env: &Env, p: Proposal) -> Size {
        let natural = match &img.source {
            ImageSource::System(name) => {
                let font = env.font.clone().unwrap_or_else(crate::font::Font::body);
                crate::native::symbol_metrics(name, &font).0
            }
            ImageSource::Ns(i) => {
                let s = i.size();
                Size::new(s.width, s.height)
            }
            ImageSource::File(path) => crate::native::file_image_size(path),
        };
        if !img.resizable {
            return natural;
        }
        let target = p.replacing_unspecified(natural);
        match img.aspect_fit {
            None => target,
            Some(fit) => {
                if natural.width <= 0.0 || natural.height <= 0.0 {
                    return target;
                }
                let sx = target.width / natural.width;
                let sy = target.height / natural.height;
                let s = if fit { sx.min(sy) } else { sx.max(sy) };
                Size::new(natural.width * s, natural.height * s)
            }
        }
    }

    fn modified_size(&mut self, c: &View, m: &Modifier, key: u64, env: &Rc<Env>, p: Proposal) -> Size {
        match m {
            Modifier::Padding(i) => {
                let cp = Proposal::new(p.width.map(|w| (w - i.horizontal()).max(0.0)), p.height.map(|h| (h - i.vertical()).max(0.0)));
                let s = self.size(c, key, env, cp);
                Size::new(s.width + i.horizontal(), s.height + i.vertical())
            }
            Modifier::Frame(f) => self.frame_size(c, f, key, env, p),
            Modifier::FixedSize(h, vv) => {
                let cp = Proposal::new(if *h { None } else { p.width }, if *vv { None } else { p.height });
                self.size(c, key, env, cp)
            }
            Modifier::Position(..) => {
                let _ = self.size(c, key, env, p);
                p.replacing_unspecified(Size::new(10.0, 10.0))
            }
            Modifier::Env(f) => {
                let e = self.derive_env(env, f);
                self.size(c, key, &e, p)
            }
            Modifier::Disabled(d) => {
                let e = self.env_disabled(env, *d);
                self.size(c, key, &e, p)
            }
            Modifier::Id(id) => self.size(c, child_key(key, *id), env, p),
            Modifier::Branch(tag) => self.size(c, child_key(key, K_BRANCH ^ *tag), env, p),
            Modifier::ButtonStyle(_) => self.size(c, key, env, p),
            _ => self.size(c, key, env, p),
        }
    }

    fn frame_size(&mut self, c: &View, f: &FrameSpec, key: u64, env: &Rc<Env>, p: Proposal) -> Size {
        if f.is_fixed() {
            let cp = Proposal::new(f.width.or(p.width), f.height.or(p.height));
            let cs = self.size(c, key, env, cp);
            return Size::new(f.width.unwrap_or(cs.width), f.height.unwrap_or(cs.height));
        }
        let cp = Proposal::new(
            flex_child_proposal(p.width, f.min_width, f.ideal_width, f.max_width),
            flex_child_proposal(p.height, f.min_height, f.ideal_height, f.max_height),
        );
        let cs = self.size(c, key, env, cp);
        Size::new(
            flex_result(p.width, f.min_width, f.ideal_width, f.max_width, cs.width),
            flex_result(p.height, f.min_height, f.ideal_height, f.max_height, cs.height),
        )
    }

    fn zstack_size(&mut self, ch: &[(u64, View)], a: Alignment, env: &Rc<Env>, p: Proposal) -> Size {
        let ch: Vec<&(u64, View)> = ch.iter().filter(|(_, v)| !v.is_empty()).collect();
        if ch.is_empty() {
            return Size::ZERO;
        }
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for (k, v) in &ch {
            let s = self.size(v, *k, env, p);
            let gx = self.h_guide(v, env, s, a.h);
            let gy = self.v_guide(v, *k, env, s, a.v);
            x0 = x0.min(-gx);
            x1 = x1.max(s.width - gx);
            y0 = y0.min(-gy);
            y1 = y1.max(s.height - gy);
        }
        Size::new(x1 - x0, y1 - y0)
    }

    fn that_fits_choice(&mut self, ch: &[(u64, View)], axes: Axes, env: &Rc<Env>, p: Proposal) -> Option<(u64, View)> {
        for (k, v) in ch {
            let ideal_p = Proposal::new(if axes.contains(Axis::Horizontal) { None } else { p.width }, if axes.contains(Axis::Vertical) { None } else { p.height });
            let s = self.size(v, *k, env, ideal_p);
            let fits_w = !axes.contains(Axis::Horizontal) || p.width.map(|w| s.width <= w + 0.001).unwrap_or(true);
            let fits_h = !axes.contains(Axis::Vertical) || p.height.map(|h| s.height <= h + 0.001).unwrap_or(true);
            if fits_w && fits_h {
                return Some((*k, v.clone()));
            }
        }
        ch.last().cloned()
    }

    // ------------------------------------------------------------ stacks

    fn stack_children(&self, s: &StackNode, key: u64) -> Vec<(u64, View)> {
        flatten(&s.children, key).into_iter().filter(|(_, v)| !v.is_empty()).collect()
    }

    fn child_size_in_stack(&mut self, v: &View, k: u64, env: &Rc<Env>, axis: Axis, p: Proposal) -> Size {
        match strip(v).node() {
            Node::Spacer(min) if is_plain_spacer(v) => {
                let m = min.unwrap_or(metrics::SPACER_DEFAULT_MIN);
                let main = p.along(axis).unwrap_or(m).max(m);
                Size::from_axis(axis, main, 0.0)
            }
            Node::Divider if is_plain_divider(v) => match axis {
                Axis::Vertical => Size::new(p.width.unwrap_or(10.0), metrics::DIVIDER_THICKNESS),
                Axis::Horizontal => Size::new(metrics::DIVIDER_THICKNESS, p.height.unwrap_or(10.0)),
            },
            _ => self.size(v, k, env, p),
        }
    }

    fn stack_spacings(&mut self, s: &StackNode, ch: &[(u64, View)], env: &Rc<Env>) -> Vec<f64> {
        let mut out = Vec::new();
        for i in 1..ch.len() {
            let d = match s.spacing {
                Some(sp) => {
                    // Explicit spacing still collapses next to spacers? No: SwiftUI applies it between all.
                    sp
                }
                None => {
                    let a = self.spacing_of(&ch[i - 1].1, ch[i - 1].0, env);
                    let b = self.spacing_of(&ch[i].1, ch[i].0, env);
                    distance(&a, &b, s.axis)
                }
            };
            out.push(d);
        }
        out
    }

    /// Main-axis sizes for the children given a proposal (SwiftUI distribution).
    fn distribute(&mut self, s: &StackNode, ch: &[(u64, View)], env: &Rc<Env>, p: Proposal, spacings: &[f64]) -> Vec<Size> {
        self.distribute_p(s, ch, env, p, spacings).into_iter().map(|(sz, _)| sz).collect()
    }

    /// Distribution returning each child's size and the proposal that produced it.
    fn distribute_p(&mut self, s: &StackNode, ch: &[(u64, View)], env: &Rc<Env>, p: Proposal, spacings: &[f64]) -> Vec<(Size, Proposal)> {
        let axis = s.axis;
        let cross = p.along(axis.other());
        let n = ch.len();
        let mut sizes = vec![(Size::ZERO, Proposal::UNSPECIFIED); n];
        let main = p.along(axis);
        let Some(main) = main else {
            // Lazy rows past the visible window that were never measured get the mean extent of
            // the rows measured so far (SwiftUI estimates them too); they are measured for real
            // when scrolled near.
            let estimate_past = if s.lazy && self.lazy_rows.is_some() { self.lazy_window_end } else { None };
            let (mut acc, mut sum, mut count) = (0.0, 0.0, 0usize);
            for (i, (k, v)) in ch.iter().enumerate() {
                let cp = Proposal::from_axis(axis, None, cross);
                let size = if !s.lazy {
                    self.child_size_in_stack(v, *k, env, axis, cp)
                } else if let Some(end) = estimate_past
                    && acc > end
                    && count > 0
                    && !self.lazy_rows.as_deref().is_some_and(|c| c.rows.contains_key(k))
                {
                    Size::from_axis(axis, sum / count as f64, cross.unwrap_or(0.0))
                } else {
                    self.lazy_row_size(v, *k, env, axis, cp, false)
                };
                acc += size.along(axis) + spacings.get(i).copied().unwrap_or(0.0);
                sum += size.along(axis);
                count += 1;
                sizes[i] = (size, cp);
            }
            return sizes;
        };
        let total_spacing: f64 = spacings.iter().sum();
        let mut remaining = main - total_spacing;
        // Flexibility and priority. Spacers are not part of the equal-share division: their minimum
        // is reserved up front and they take what is left at the end (measured with Layout probes:
        // `HStack{Text(long); Spacer()}` gives the text everything minus 8, `HStack{Text; Color}` 50/50).
        let mut info: Vec<(usize, f64, f64, f64)> = Vec::with_capacity(n); // idx, priority, flex, min
        let mut spacers: Vec<(usize, f64)> = Vec::new();
        for (i, (k, v)) in ch.iter().enumerate() {
            let min = self.child_size_in_stack(v, *k, env, axis, Proposal::from_axis(axis, Some(0.0), cross)).along(axis);
            if is_plain_spacer(v) {
                spacers.push((i, min));
                continue;
            }
            let pri = layout_priority(v);
            let max = self.child_size_in_stack(v, *k, env, axis, Proposal::from_axis(axis, Some(f64::INFINITY), cross)).along(axis);
            info.push((i, pri, max - min, min));
        }
        remaining -= spacers.iter().map(|s| s.1).sum::<f64>();
        let mut priorities: Vec<f64> = info.iter().map(|x| x.1).collect();
        priorities.sort_by(|a, b| b.partial_cmp(a).unwrap());
        priorities.dedup();
        for pri in priorities {
            let mut group: Vec<(usize, f64, f64, f64)> = info.iter().filter(|x| x.1 == pri).cloned().collect();
            group.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
            let lower_min: f64 = info.iter().filter(|x| x.1 < pri).map(|x| x.3).sum();
            let mut avail = remaining - lower_min;
            let mut left = group.len();
            let mut used = 0.0;
            for (i, _, _, _) in group {
                let share = (avail / left as f64).max(0.0);
                let (k, v) = &ch[i];
                let cp = Proposal::from_axis(axis, Some(share), cross);
                let sz = self.child_size_in_stack(v, *k, env, axis, cp);
                sizes[i] = (sz, cp);
                avail -= sz.along(axis);
                used += sz.along(axis);
                left -= 1;
            }
            remaining -= used;
        }
        // Spacers share the rest (each at least its minimum).
        let mut left = spacers.len();
        let mut avail = remaining + spacers.iter().map(|s| s.1).sum::<f64>();
        for (i, _) in spacers {
            let share = (avail / left as f64).max(0.0);
            let (k, v) = &ch[i];
            let cp = Proposal::from_axis(axis, Some(share), cross);
            let sz = self.child_size_in_stack(v, *k, env, axis, cp);
            sizes[i] = (sz, cp);
            avail -= sz.along(axis);
            left -= 1;
        }
        sizes
    }

    fn stack_size(&mut self, s: &StackNode, key: u64, env: &Rc<Env>, p: Proposal) -> Size {
        let ch = self.stack_children(s, key);
        if ch.is_empty() {
            return Size::ZERO;
        }
        let spacings = self.stack_spacings(s, &ch, env);
        let sizes = self.distribute(s, &ch, env, p, &spacings);
        let main: f64 = sizes.iter().map(|z| z.along(s.axis)).sum::<f64>() + spacings.iter().sum::<f64>();
        let cross = self.stack_cross_extent(s, &ch, &sizes, env);
        let mut out = Size::from_axis(s.axis, main, cross.1 - cross.0);
        if s.lazy {
            // LazyVStack takes the proposed width and clamps its height to a finite proposal.
            if let Some(w) = p.width {
                out.width = w;
            }
            if let Some(h) = p.height
                && h.is_finite() {
                    out.height = out.height.min(h);
                }
        }
        out
    }

    /// (min, max) of children along the cross axis relative to the alignment line.
    fn stack_cross_extent(&mut self, s: &StackNode, ch: &[(u64, View)], sizes: &[Size], env: &Rc<Env>) -> (f64, f64) {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for (i, (k, v)) in ch.iter().enumerate() {
            let sz = sizes[i];
            let g = match s.axis {
                Axis::Horizontal => self.v_guide(v, *k, env, sz, s.v_align),
                Axis::Vertical => self.h_guide(v, env, sz, s.h_align),
            };
            let extent = sz.along(s.axis.other());
            lo = lo.min(-g);
            hi = hi.max(extent - g);
        }
        (lo, hi)
    }

    // ------------------------------------------------------------ alignment guides

    pub fn h_guide(&mut self, v: &View, env: &Rc<Env>, s: Size, g: HAlign) -> f64 {
        if let Node::Modified(c, m) = v.node() {
            match m {
                Modifier::AlignmentGuideH(gg, f) if *gg == g => return f(s),
                Modifier::Padding(i) => {
                    let cs = Size::new((s.width - i.horizontal()).max(0.0), (s.height - i.vertical()).max(0.0));
                    return match g {
                        HAlign::Leading => 0.0,
                        HAlign::Center => s.width / 2.0,
                        HAlign::Trailing => s.width,
                    }
                    .min(i.leading + self.h_guide(c, env, cs, g).max(0.0) + if g == HAlign::Trailing { i.trailing } else { 0.0 })
                    .max(0.0);
                }
                Modifier::Env(f) => {
                    let e = self.derive_env(env, f);
                    return self.h_guide(c, &e, s, g);
                }
                _ => {}
            }
        }
        match g {
            HAlign::Leading => 0.0,
            HAlign::Center => s.width / 2.0,
            HAlign::Trailing => s.width,
        }
    }

    pub fn v_guide(&mut self, v: &View, key: u64, env: &Rc<Env>, s: Size, g: VAlign) -> f64 {
        match g {
            VAlign::Top => 0.0,
            VAlign::Center => s.height / 2.0,
            VAlign::Bottom => s.height,
            VAlign::FirstTextBaseline | VAlign::LastTextBaseline => {
                let first = g == VAlign::FirstTextBaseline;
                self.baseline(v, key, env, s, first).unwrap_or(s.height)
            }
        }
    }

    /// Explicit text baseline of a view placed at size `s`, if it has text.
    fn baseline(&mut self, v: &View, key: u64, env: &Rc<Env>, s: Size, first: bool) -> Option<f64> {
        match v.node() {
            Node::Text(t) => {
                let l = self.text_layout(t, env, Proposal::size(s));
                Some(if first { l.first_baseline } else { l.last_baseline })
            }
            Node::Image(img) => {
                if let ImageSource::System(name) = &img.source {
                    let font = env.font.clone().unwrap_or_else(crate::font::Font::body);
                    Some(crate::native::symbol_metrics(name, &font).1)
                } else {
                    None
                }
            }
            Node::Modified(c, m) => match m {
                Modifier::AlignmentGuideV(gg, f)
                    if (*gg == VAlign::FirstTextBaseline && first) || (*gg == VAlign::LastTextBaseline && !first) =>
                {
                    Some(f(s))
                }
                Modifier::Padding(i) => {
                    let cs = Size::new((s.width - i.horizontal()).max(0.0), (s.height - i.vertical()).max(0.0));
                    self.baseline(c, key, env, cs, first).map(|b| b + i.top)
                }
                Modifier::Frame(f) => {
                    let cs = self.frame_child_size(c, f, key, env, s);
                    let off = self.align_offset_v(c, key, env, cs, s, f.alignment.v);
                    self.baseline(c, key, env, cs, first).map(|b| b + off)
                }
                Modifier::Env(f) => {
                    let e = self.derive_env(env, f);
                    self.baseline(c, key, &e, s, first)
                }
                Modifier::Id(id) => self.baseline(c, child_key(key, *id), env, s, first),
                Modifier::Branch(tag) => self.baseline(c, child_key(key, K_BRANCH ^ *tag), env, s, first),
                Modifier::Background(..) | Modifier::Overlay(..) | Modifier::Mask(..) => self.baseline(c, key, env, s, first),
                Modifier::FixedSize(..) | Modifier::LayoutPriority(_) | Modifier::Offset(..) => self.baseline(c, key, env, s, first),
                _ => self.baseline(c, key, env, s, first),
            },
            Node::Stack(st) => {
                let ch = self.stack_children(st, key);
                if ch.is_empty() {
                    return None;
                }
                let placed = self.stack_layout(st, &ch, env, s);
                let order: Vec<usize> = if first { (0..ch.len()).collect() } else { (0..ch.len()).rev().collect() };
                for i in order {
                    let (k, v) = &ch[i];
                    let r = placed[i];
                    if let Some(b) = self.baseline(v, *k, env, r.size, first) {
                        return Some(r.origin.y + b);
                    }
                }
                None
            }
            Node::EnvReader(_) | Node::Stateful(_) => {
                let b = self.build(v, key, env);
                self.baseline(&b, child_key(key, K_BODY), env, s, first)
            }
            Node::Button(b) => {
                let body = self.button_body(&b.label, key, &None);
                self.baseline(&body, child_key(key, K_BODY), env, s, first)
            }
            _ => None,
        }
    }

    fn frame_child_size(&mut self, c: &View, f: &FrameSpec, key: u64, env: &Rc<Env>, s: Size) -> Size {
        if f.is_fixed() {
            let cp = Proposal::new(Some(f.width.unwrap_or(s.width)), Some(f.height.unwrap_or(s.height)));
            return self.size(c, key, env, cp);
        }
        let cp = Proposal::new(
            flex_child_proposal(Some(s.width), f.min_width, f.ideal_width, f.max_width),
            flex_child_proposal(Some(s.height), f.min_height, f.ideal_height, f.max_height),
        );
        self.size(c, key, env, cp)
    }

    fn align_offset_v(&mut self, c: &View, key: u64, env: &Rc<Env>, cs: Size, outer: Size, a: VAlign) -> f64 {
        let og = match a {
            VAlign::Top => 0.0,
            VAlign::Center => outer.height / 2.0,
            VAlign::Bottom => outer.height,
            _ => self.v_guide(c, key, env, cs, a),
        };
        let cg = self.v_guide(c, key, env, cs, a);
        if matches!(a, VAlign::FirstTextBaseline | VAlign::LastTextBaseline) { 0.0 } else { og - cg }
    }

    /// Child rects (relative to the stack origin) for a stack placed at `size`.
    fn stack_layout(&mut self, s: &StackNode, ch: &[(u64, View)], env: &Rc<Env>, size: Size) -> Vec<Rect> {
        self.stack_layout_p(s, ch, env, Proposal::size(size), size).into_iter().map(|(r, _)| r).collect()
    }

    /// Like SwiftUI `placeSubviews(in:proposal:)`: children are distributed for the proposal the
    /// stack received (not its bounds) and placed inside `size`.
    fn stack_layout_p(&mut self, s: &StackNode, ch: &[(u64, View)], env: &Rc<Env>, p: Proposal, size: Size) -> Vec<(Rect, Proposal)> {
        let spacings = self.stack_spacings(s, ch, env);
        let sized = self.distribute_p(s, ch, env, p, &spacings);
        let sizes: Vec<Size> = sized.iter().map(|x| x.0).collect();
        let (lo, _hi) = self.stack_cross_extent(s, ch, &sizes, env);
        let mut out = Vec::with_capacity(ch.len());
        let mut pos = 0.0;
        for (i, (k, v)) in ch.iter().enumerate() {
            if i > 0 {
                pos += spacings[i - 1];
            }
            let sz = sizes[i];
            let g = match s.axis {
                Axis::Horizontal => self.v_guide(v, *k, env, sz, s.v_align),
                Axis::Vertical => self.h_guide(v, env, sz, s.h_align),
            };
            // Cross position: alignment line sits at -lo from the stack's cross origin.
            let cross_total = size.along(s.axis.other());
            let content_cross = {
                let (l2, h2) = (lo, _hi);
                h2 - l2
            };
            // Centre the aligned content inside the stack's cross extent (frames larger than content).
            let extra = (cross_total - content_cross).max(0.0);
            let base = match s.axis {
                Axis::Horizontal => match s.v_align {
                    VAlign::Top => 0.0,
                    VAlign::Bottom => extra,
                    _ => extra / 2.0,
                },
                Axis::Vertical => match s.h_align {
                    HAlign::Leading => 0.0,
                    HAlign::Trailing => extra,
                    HAlign::Center => extra / 2.0,
                },
            };
            let cross = base + (-lo) - g;
            let r = match s.axis {
                Axis::Horizontal => Rect::new(pos, cross, sz.width, sz.height),
                Axis::Vertical => Rect::new(cross, pos, sz.width, sz.height),
            };
            out.push((r, sized[i].1));
            pos += sz.along(s.axis);
        }
        out
    }

    // ------------------------------------------------------------ spacing preferences

    fn spacing_of(&mut self, v: &View, key: u64, env: &Rc<Env>) -> Spacing {
        match v.node() {
            Node::Empty => Spacing::default(),
            Node::Spacer(_) => Spacing::default(),
            Node::Text(t) => {
                let size = t.spans.iter().filter_map(|s| s.font.as_ref().map(|f| f.size)).fold(None::<f64>, |a, b| Some(a.map_or(b, |a| a.max(b))));
                let size = size.unwrap_or_else(|| env.font.as_ref().map(|f| f.size).unwrap_or(13.0));
                Spacing::all(EdgeSet { text: Some(size), image: false, other: false })
            }
            Node::Image(img) if matches!(img.source, ImageSource::System(_)) => Spacing::all(EdgeSet { text: None, image: true, other: false }),
            Node::Stack(s) => {
                let ch = self.stack_children(s, key);
                if ch.is_empty() {
                    return Spacing::default();
                }
                let sp: Vec<Spacing> = ch.iter().map(|(k, v)| self.spacing_of(v, *k, env)).collect();
                let union = |f: fn(&Spacing) -> EdgeSet| sp.iter().fold(EdgeSet::default(), |a, s| a.union(f(s)));
                match s.axis {
                    Axis::Vertical => Spacing { top: sp[0].top, bottom: sp[sp.len() - 1].bottom, leading: union(|s| s.leading), trailing: union(|s| s.trailing) },
                    Axis::Horizontal => Spacing { leading: sp[0].leading, trailing: sp[sp.len() - 1].trailing, top: union(|s| s.top), bottom: union(|s| s.bottom) },
                }
            }
            Node::ZStack(_, children) | Node::Group(children) => {
                let ch = flatten(children, key);
                ch.iter().fold(Spacing::default(), |a, (k, v)| {
                    let s = self.spacing_of(v, *k, env);
                    Spacing { top: a.top.union(s.top), leading: a.leading.union(s.leading), bottom: a.bottom.union(s.bottom), trailing: a.trailing.union(s.trailing) }
                })
            }
            Node::Modified(c, m) => match m {
                Modifier::Padding(i) => {
                    let mut s = self.spacing_of(c, key, env);
                    if i.top > 0.0 {
                        s.top = EdgeSet::other();
                    }
                    if i.bottom > 0.0 {
                        s.bottom = EdgeSet::other();
                    }
                    if i.leading > 0.0 {
                        s.leading = EdgeSet::other();
                    }
                    if i.trailing > 0.0 {
                        s.trailing = EdgeSet::other();
                    }
                    s
                }
                Modifier::Env(f) => {
                    let e = self.derive_env(env, f);
                    self.spacing_of(c, key, &e)
                }
                Modifier::Id(id) => self.spacing_of(c, child_key(key, *id), env),
                Modifier::Branch(tag) => self.spacing_of(c, child_key(key, K_BRANCH ^ *tag), env),
                _ => self.spacing_of(c, key, env),
            },
            Node::EnvReader(_) | Node::Stateful(_) => {
                let b = self.build(v, key, env);
                self.spacing_of(&b, child_key(key, K_BODY), env)
            }
            Node::Button(b) => {
                let body = self.button_body(&b.label, key, &None);
                self.spacing_of(&body, child_key(key, K_BODY), env)
            }
            _ => Spacing::all(EdgeSet::other()),
        }
    }

    // ------------------------------------------------------------ placement

    pub fn run(mut self, root: &View, env: Rc<Env>, bounds: Size, root_anim: Option<Animation>) -> (Frame, HashMap<u64, u64>) {
        let key = 1u64;
        let p = Proposal::size(bounds);
        let s = self.size(root, key, &env, p);
        let ideal = self.size(root, key, &env, Proposal::UNSPECIFIED);
        // Root content is centred in the host bounds (NSHostingView behaviour).
        let o = Point::new(round_to_pixel((bounds.width - s.width) / 2.0, self.scale), round_to_pixel((bounds.height - s.height) / 2.0, self.scale));
        let mut root_node = RNode::new(0, Rect::from_origin_size(Point::ZERO, bounds), RKind::Group);
        root_node.anim = root_anim;
        let ctx = PCtx {
            origin: Point::ZERO,
            anim: root_anim,
            enabled: true,
            spaces: Rc::new(Vec::new()),
            shortcut: None,
            native: NativeCx::default(),
            button_style: None,
            text_selection: false,
            space_origin: Point::ZERO,
            window: None,
            scroll: None,
            anim_slot: (u64::MAX, 0),
        };
        let mut children = Vec::new();
        self.place(root, key, &env, Rect::from_origin_size(o, s), p, &ctx, &mut children);
        sort_z(&mut children);
        root_node.children = children;
        if !self.removal_anims.is_empty() {
            root_node.removal_anims = Some(Rc::new(std::mem::take(&mut self.removal_anims)));
        }
        crate::render::distribute_shadows(&mut root_node);
        let frame = Frame { root: root_node, lifecycle: std::mem::take(&mut self.lifecycle), popovers: std::mem::take(&mut self.popovers), shortcuts: std::mem::take(&mut self.shortcuts), ideal_size: ideal };
        crate::text::end_layout_pass();
        (frame, std::mem::take(&mut self.anim_values))
    }

    fn rel(&self, ctx: &PCtx, r: Rect) -> Rect {
        Rect::new(r.origin.x - ctx.origin.x, r.origin.y - ctx.origin.y, r.size.width, r.size.height)
    }

    fn leaf(&self, key: u64, ctx: &PCtx, r: Rect, kind: RKind) -> RNode {
        let mut n = RNode::new(key, self.rel(ctx, r), kind);
        n.anim = ctx.anim;
        n
    }

    fn container(&self, key: u64, ctx: &PCtx, r: Rect) -> (RNode, PCtx) {
        let mut n = RNode::new(key, self.rel(ctx, r), RKind::Group);
        n.anim = ctx.anim;
        let mut c = ctx.clone();
        c.origin = r.origin;
        (n, c)
    }

    #[allow(clippy::too_many_arguments)] // SwiftUI placeSubviews(in:proposal:) + identity, environment, context, output
    fn place(&mut self, v: &View, key: u64, env: &Rc<Env>, r: Rect, p: Proposal, ctx: &PCtx, out: &mut Vec<RNode>) {
        let r = Rect::new(round_to_pixel(r.origin.x, self.scale), round_to_pixel(r.origin.y, self.scale), r.size.width, r.size.height);
        match v.node() {
            Node::Empty | Node::Spacer(_) => {}
            Node::Text(t) => {
                let l = self.text_layout(t, env, p);
                out.push(self.leaf(key, ctx, r, RKind::Text { layout: l, selectable: ctx.text_selection }));
            }
            Node::Shape(sv) => {
                out.push(self.leaf(key, ctx, r, RKind::Shape { shape: sv.shape.clone(), draw: sv.draw.clone(), trim: sv.trim, fg: env.foreground_paint() }));
            }
            Node::Divider => {
                let sep = Color::dynamic(Color::srgb(0.0, 0.0, 0.0, 0.1), Color::srgb(1.0, 1.0, 1.0, 0.1));
                out.push(self.leaf(key, ctx, r, RKind::Shape { shape: Shape::Rectangle, draw: ShapeDraw::Fill(Paint::Color(sep)), trim: None, fg: env.foreground_paint() }));
            }
            Node::Image(img) => {
                let font = env.font.clone().unwrap_or_else(crate::font::Font::body);
                let tint = match env.foreground_paint() {
                    Paint::Color(c) => Some(c),
                    _ => None,
                };
                let weight = font.weight.map(|w| w.ns_value()).unwrap_or(0.0);
                out.push(self.leaf(key, ctx, r, RKind::Image { source: img.source.clone(), size: r.size, point_size: font.size, weight, tint }));
            }
            Node::Canvas(f) => {
                let mut g = GraphicsContext::new();
                f(&mut g, r.size);
                out.push(self.leaf(key, ctx, r, RKind::Canvas { ops: g.ops, fg: env.foreground_paint() }));
            }
            Node::Stack(s) => {
                let ch = self.stack_children(s, key);
                let mut rects = self.stack_layout_p(s, &ch, env, p, r.size);
                if s.lazy
                    && let Some(win) = ctx.window
                    && self.lazy_rows.is_some()
                {
                    // Rows about to be built are measured for this render (others keep their
                    // estimate); a changed extent re-places the stack.
                    let mut changed = false;
                    for (i, (k, cv)) in ch.iter().enumerate() {
                        let (rr, cp) = rects[i];
                        if rr.offset(r.origin.x, r.origin.y).intersects(&win) {
                            let fresh = self.lazy_row_size(cv, *k, env, s.axis, cp, true);
                            changed |= fresh != rr.size;
                        }
                    }
                    if changed {
                        rects = self.stack_layout_p(s, &ch, env, p, r.size);
                    }
                }
                let start = out.len();
                for (i, (k, cv)) in ch.iter().enumerate() {
                    let (rr, cp) = rects[i];
                    let cr = rr.offset(r.origin.x, r.origin.y);
                    if s.lazy {
                        // SwiftUI `LazyVStack` inside a scroll view: only rows near the visible
                        // window are built; the rest keep their measured slot.
                        if let Some(win) = ctx.window
                            && !cr.intersects(&win)
                        {
                            if let Some(id) = explicit_id(cv) {
                                self.lazy_ids.push((id, cr));
                            }
                            continue;
                        }
                        let (mut row, rctx) = self.container(child_key(*k, K_ROW), ctx, cr);
                        let mut rc = Vec::new();
                        self.place(cv, *k, env, cr, cp, &rctx, &mut rc);
                        sort_z(&mut rc);
                        row.children = rc;
                        row.lazy_rows = true;
                        out.push(row);
                    } else {
                        self.place(cv, *k, env, cr, cp, ctx, out);
                    }
                }
                sort_z(&mut out[start..]);
            }
            Node::ZStack(a, children) => {
                let ch = flatten(children, key);
                self.place_zstack(&ch, *a, env, r, p, ctx, out);
            }
            Node::Group(children) => {
                let ch = flatten(children, key);
                self.place_zstack(&ch, Alignment::CENTER, env, r, p, ctx, out);
            }
            Node::ForEach(items) => {
                let ch: Vec<(u64, View)> = items.iter().map(|(id, v)| (child_key(key, *id), v.clone())).collect();
                self.place_zstack(&ch, Alignment::CENTER, env, r, p, ctx, out);
            }
            Node::Modified(c, m) => self.place_modified(c, m, key, env, r, p, ctx, out),
            Node::Scroll(s) => {
                let ck = child_key(key, K_SCROLL);
                let cp = Proposal::from_axis(s.axis, None, Some(r.size.along(s.axis.other())));
                // Lazy rows are laid out within the visible rect (last frame's scroll offset; top
                // on first layout) ± one viewport, so scrolling has rows ready before they show.
                let visible = self.scroll_windows.get(&key).copied().unwrap_or(Rect::from_origin_size(Point::ZERO, r.size));
                let window = match s.axis {
                    Axis::Vertical => {
                        let m = r.size.height.max(200.0);
                        Rect::new(-1e9, visible.min_y() - m, 2e9, visible.height() + 2.0 * m)
                    }
                    Axis::Horizontal => {
                        let m = r.size.width.max(200.0);
                        Rect::new(visible.min_x() - m, -1e9, visible.width() + 2.0 * m, 2e9)
                    }
                };
                let outer_end = self.lazy_window_end.replace(match s.axis {
                    Axis::Vertical => window.max_y(),
                    Axis::Horizontal => window.max_x(),
                });
                let cs = self.size(&s.content, ck, env, cp);
                let content_size = match s.axis {
                    Axis::Vertical => Size::new(r.size.width.max(cs.width), cs.height),
                    Axis::Horizontal => Size::new(cs.width, r.size.height.max(cs.height)),
                };
                // Content is laid out in document coordinates (origin 0,0), cross-centred like SwiftUI.
                let cross_off = match s.axis {
                    Axis::Vertical => Point::new(round_to_pixel((content_size.width - cs.width) / 2.0, self.scale), 0.0),
                    Axis::Horizontal => Point::new(0.0, round_to_pixel((content_size.height - cs.height) / 2.0, self.scale)),
                };
                let mut doc_ctx = ctx.clone();
                doc_ctx.origin = Point::ZERO;
                doc_ctx.window = Some(window);
                doc_ctx.scroll = Some(key);
                let mut doc = RNode::new(ck, Rect::from_origin_size(Point::ZERO, content_size), RKind::Group);
                doc.anim = ctx.anim;
                let mut dc = Vec::new();
                let ids_from = self.lazy_ids.len();
                self.place(&s.content, ck, env, Rect::from_origin_size(cross_off, cs), cp, &doc_ctx, &mut dc);
                self.lazy_window_end = outer_end;
                let lazy_ids = self.lazy_ids.split_off(ids_from);
                sort_z(&mut dc);
                doc.children = dc;
                let rs = RScroll { axis: s.axis, shows_indicators: s.shows_indicators, content_size, content: Rc::new(doc), proxy: s.proxy.clone(), window, lazy_ids };
                out.push(self.leaf(key, ctx, r, RKind::Scroll(Box::new(rs))));
            }
            Node::Geometry(f) => {
                let proxy = GeometryProxy { size: r.size, origin: r.origin, spaces: ctx.spaces.clone(), global: self.global_offset };
                let content = f(&proxy);
                let ck = child_key(key, K_BODY);
                let cs = self.size(&content, ck, env, Proposal::size(r.size));
                // GeometryReader places its content at the top-leading corner.
                self.place(&content, ck, env, Rect::from_origin_size(r.origin, cs), Proposal::size(r.size), ctx, out);
            }
            Node::ThatFits(axes, children) => {
                let ch = flatten(children, key);
                if let Some((k, c)) = self.that_fits_choice(&ch, *axes, env, p) {
                    self.place(&c, k, env, r, p, ctx, out);
                }
            }
            Node::Native(spec) => {
                let mut ncx = ctx.native.clone();
                ncx.env = Some((**env).clone());
                ncx.enabled = env.enabled;
                out.push(self.leaf(key, ctx, r, RKind::Native { spec: spec.clone(), cx: ncx }));
            }
            Node::EnvReader(_) | Node::Stateful(_) => {
                let b = self.build(v, key, env);
                self.place(&b, child_key(key, K_BODY), env, r, p, ctx, out);
            }
            Node::Button(b) => {
                let style = ctx.button_style.clone();
                let body = self.button_body(&b.label, key, &style);
                if let Some((k, m)) = ctx.shortcut
                    && env.enabled {
                        self.shortcuts.push(Shortcut { key: k, modifiers: m, action: b.action.clone() });
                    }
                let (mut node, mut nctx) = self.container(key, ctx, r);
                nctx.shortcut = None;
                nctx.button_style = None;
                let mut inter = Interaction::new(env.enabled && ctx.enabled);
                inter.button = Some(b.action.clone());
                node.interaction = Some(Rc::new(inter));
                let mut ch = Vec::new();
                let bk = child_key(key, K_BODY);
                // Plain/custom style: the label decides its own size within the button frame.
                self.place(&body, bk, env, r, p, &nctx, &mut ch);
                sort_z(&mut ch);
                node.children = ch;
                out.push(node);
            }
        }
    }

    #[allow(clippy::too_many_arguments)] // SwiftUI placeSubviews(in:proposal:) + identity, environment, context, output
    fn place_zstack(&mut self, ch: &[(u64, View)], a: Alignment, env: &Rc<Env>, r: Rect, p: Proposal, ctx: &PCtx, out: &mut Vec<RNode>) {
        let ch: Vec<&(u64, View)> = ch.iter().filter(|(_, v)| !v.is_empty()).collect();
        let mut sized = Vec::new();
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for (k, v) in &ch {
            let s = self.size(v, *k, env, p);
            let gx = self.h_guide(v, env, s, a.h);
            let gy = self.v_guide(v, *k, env, s, a.v);
            x0 = x0.min(-gx);
            x1 = x1.max(s.width - gx);
            y0 = y0.min(-gy);
            y1 = y1.max(s.height - gy);
            sized.push((s, gx, gy));
        }
        if ch.is_empty() {
            return;
        }
        let (cw, chh) = (x1 - x0, y1 - y0);
        let ox = r.origin.x + align_factor_h(a.h) * (r.size.width - cw) - x0;
        let oy = r.origin.y + align_factor_v(a.v) * (r.size.height - chh) - y0;
        let start = out.len();
        for (i, (k, v)) in ch.iter().enumerate() {
            let (s, gx, gy) = sized[i];
            let cr = Rect::new(ox - gx, oy - gy, s.width, s.height);
            self.place(v, *k, env, cr, p, ctx, out);
        }
        sort_z(&mut out[start..]);
    }

    #[allow(clippy::too_many_arguments)] // SwiftUI placeSubviews(in:proposal:) + identity, environment, context, output
    fn place_aligned(&mut self, v: &View, key: u64, env: &Rc<Env>, outer: Rect, a: Alignment, ctx: &PCtx, out: &mut Vec<RNode>) {
        let s = self.size(v, key, env, Proposal::size(outer.size));
        let gx = self.h_guide(v, env, s, a.h);
        let gy = self.v_guide(v, key, env, s, a.v);
        let ogx = match a.h {
            HAlign::Leading => 0.0,
            HAlign::Center => outer.size.width / 2.0,
            HAlign::Trailing => outer.size.width,
        };
        let ogy = match a.v {
            VAlign::Top => 0.0,
            VAlign::Center => outer.size.height / 2.0,
            VAlign::Bottom => outer.size.height,
            _ => gy,
        };
        let cr = Rect::new(outer.origin.x + ogx - gx, outer.origin.y + ogy - gy, s.width, s.height);
        self.place(v, key, env, cr, Proposal::size(outer.size), ctx, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn place_modified(&mut self, c: &View, m: &Modifier, key: u64, env: &Rc<Env>, r: Rect, p: Proposal, ctx: &PCtx, out: &mut Vec<RNode>) {
        match m {
            Modifier::Padding(i) => {
                let cr = Rect::new(r.origin.x + i.leading, r.origin.y + i.top, (r.size.width - i.horizontal()).max(0.0), (r.size.height - i.vertical()).max(0.0));
                let cp = Proposal::new(p.width.map(|w| (w - i.horizontal()).max(0.0)), p.height.map(|h| (h - i.vertical()).max(0.0)));
                self.place(c, key, env, cr, cp, ctx, out);
            }
            Modifier::Frame(f) => {
                let cp = if f.is_fixed() {
                    Proposal::new(f.width.or(p.width), f.height.or(p.height))
                } else {
                    Proposal::new(
                        flex_child_proposal(p.width, f.min_width, f.ideal_width, f.max_width),
                        flex_child_proposal(p.height, f.min_height, f.ideal_height, f.max_height),
                    )
                };
                let cs = self.size(c, key, env, cp);
                let gx = self.h_guide(c, env, cs, f.alignment.h);
                let gy = self.v_guide(c, key, env, cs, f.alignment.v);
                let ogx = align_factor_h(f.alignment.h) * r.size.width;
                let ogy = match f.alignment.v {
                    VAlign::FirstTextBaseline | VAlign::LastTextBaseline => gy,
                    v => align_factor_v(v) * r.size.height,
                };
                let cr = Rect::new(r.origin.x + ogx - gx, r.origin.y + ogy - gy, cs.width, cs.height);
                self.place(c, key, env, cr, cp, ctx, out);
            }
            Modifier::FixedSize(h, vv) => {
                let cp = Proposal::new(if *h { None } else { p.width }, if *vv { None } else { p.height });
                let cs = self.size(c, key, env, cp);
                // A fixed-size child larger than the slot is centred on it (overflows both sides).
                let cr = Rect::new(r.origin.x + (r.size.width - cs.width) / 2.0, r.origin.y + (r.size.height - cs.height) / 2.0, cs.width, cs.height);
                self.place(c, key, env, cr, cp, ctx, out);
            }
            Modifier::LayoutPriority(_) | Modifier::IgnoresSafeArea | Modifier::AlignmentGuideH(..) | Modifier::AlignmentGuideV(..) | Modifier::Tag(_) => {
                self.place(c, key, env, r, p, ctx, out)
            }
            Modifier::Offset(x, y) => {
                let start = out.len();
                self.place(c, key, env, r.offset(*x, *y), p, ctx, out);
                // The renderer tells offset moves (render effects) from layout moves.
                for n in &mut out[start..] {
                    n.offset = Point::new(n.offset.x + x, n.offset.y + y);
                }
            }
            Modifier::Position(x, y) => {
                let cs = self.size(c, key, env, p);
                let cr = Rect::new(r.origin.x + x - cs.width / 2.0, r.origin.y + y - cs.height / 2.0, cs.width, cs.height);
                self.place(c, key, env, cr, p, ctx, out);
            }
            Modifier::Background(bg, a) => {
                self.place_aligned(bg, child_key(key, K_BG ^ (chain_depth(c) << 16)), env, r, *a, ctx, out);
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::Overlay(ov, a) => {
                self.place(c, key, env, r, p, ctx, out);
                self.place_aligned(ov, child_key(key, K_OV ^ (chain_depth(c) << 16)), env, r, *a, ctx, out);
            }
            Modifier::Env(f) => {
                let e = self.derive_env(env, f);
                self.place(c, key, &e, r, p, ctx, out);
            }
            Modifier::Disabled(d) => {
                let e = self.env_disabled(env, *d);
                let mut nc = ctx.clone();
                nc.enabled = ctx.enabled && !*d;
                self.place(c, key, &e, r, p, &nc, out);
            }
            Modifier::ButtonStyle(s) => {
                let mut nc = ctx.clone();
                nc.button_style = Some(s.clone());
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::KeyboardShortcut(k, mm) => {
                let mut nc = ctx.clone();
                nc.shortcut = Some((*k, *mm));
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::Focused(b) => {
                let mut nc = ctx.clone();
                nc.native.focused = Some(b.clone());
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::OnSubmit(f) => {
                let mut nc = ctx.clone();
                nc.native.on_submit = Some(f.clone());
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::OnKeyPress(k, f) => {
                let mut nc = ctx.clone();
                nc.native.key_press.push((*k, f.clone()));
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::TextSelection(on) => {
                let mut nc = ctx.clone();
                nc.text_selection = *on;
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::CoordinateSpace(name) => {
                let mut nc = ctx.clone();
                let mut sp = (*ctx.spaces).clone();
                sp.push((name.clone(), r.origin));
                nc.spaces = Rc::new(sp);
                self.place(c, key, env, r, p, &nc, out);
            }
            Modifier::Animation(a, value) => {
                // One slot per `.animation` modifier: chained ones on the same view (shell:
                // `.animation(_, lang)…animation(_, toast)`) share the node key, and a shared slot
                // made each see the other's value as "changed" — every render animated. The slot
                // is the modifier's rank counted from the OUTSIDE of the chain: counting the
                // wrapped content's depth changed the slot whenever the content swapped structure
                // (AppShell dialogs: EmptyView ↔ dialog.transition(..)), so that change never animated.
                let idx = if ctx.anim_slot.0 == key { ctx.anim_slot.1 + 1 } else { 0 };
                let ak = child_key(key, K_ANIM ^ (idx << 16));
                let prev = self.prev_anim_values.get(&ak).copied();
                self.anim_values.insert(ak, *value);
                let mut nc = ctx.clone();
                nc.anim_slot = (key, idx);
                let changed = prev.is_some() && prev != Some(*value);
                if changed {
                    nc.anim = *a;
                }
                let start = out.len();
                self.place(c, key, env, r, p, &nc, out);
                // The keys of the top-level nodes this modifier produced persist with the values
                // (slot `ak`, entries `K_ANIM_NODES + i`): when a later change drops one (content
                // emptied — AppShell dialogs — or an overlay sibling gone — the toast), its removal
                // still animates with `a`; its parent sits outside the modifier.
                let prev_n = self.prev_anim_values.get(&child_key(ak, K_ANIM_NODES)).copied().unwrap_or(0);
                if changed && let Some(a) = a {
                    for i in 0..prev_n {
                        if let Some(k) = self.prev_anim_values.get(&child_key(ak, K_ANIM_NODES + 1 + i))
                            && !out[start..].iter().any(|n| n.key == *k)
                        {
                            self.removal_anims.push((*k, *a));
                        }
                    }
                }
                let produced = out.len() - start;
                if produced > 0 || prev_n > 0 {
                    self.anim_values.insert(child_key(ak, K_ANIM_NODES), produced as u64);
                    for (i, n) in out[start..].iter().enumerate() {
                        self.anim_values.insert(child_key(ak, K_ANIM_NODES + 1 + i as u64), n.key);
                    }
                }
            }
            Modifier::OnAppear(f) => {
                self.lifecycle.push((key, Lifecycle::Appear(f.clone())));
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::OnDisappear(f) => {
                self.lifecycle.push((key, Lifecycle::Disappear(f.clone())));
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::OnChange(h, f) => {
                self.lifecycle.push((key, Lifecycle::Change(*h, f.clone())));
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::Task(h, f) => {
                self.lifecycle.push((key, Lifecycle::Task(*h, f.clone())));
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::OnGeometryChange(f) => {
                self.lifecycle.push((key, Lifecycle::Geometry(r.size, f.clone())));
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::Popover(b, edge, content) => {
                self.popovers.push(PopoverReq { key, presented: b.clone(), edge: *edge, content: content.clone(), anchor: r, scroll: ctx.scroll, scheme: env.color_scheme });
                self.place(c, key, env, r, p, ctx, out);
            }
            Modifier::Equatable(_) => self.place(c, key, env, r, p, ctx, out),
            // Accessibility marks the nodes the content produced (no container: no layer, no
            // geometry change). Hidden hides their subtrees; the outermost label wins (SwiftUI).
            Modifier::AccessibilityHidden(h) => {
                let start = out.len();
                self.place(c, key, env, r, p, ctx, out);
                if *h {
                    for n in &mut out[start..] {
                        n.ax_hidden = true;
                    }
                }
            }
            Modifier::AccessibilityLabel(l) => {
                let start = out.len();
                self.place(c, key, env, r, p, ctx, out);
                for n in &mut out[start..] {
                    n.ax_label = Some(l.clone());
                }
            }
            Modifier::Branch(tag) => self.place(c, child_key(key, K_BRANCH ^ *tag), env, r, p, ctx, out),
            Modifier::Id(id) => {
                let k = child_key(key, *id);
                // The container needs its own key: the content keeps `k` as its identity.
                let (mut n, nctx) = self.container(child_key(k, K_IDBOX), ctx, r);
                n.explicit_id = Some(*id);
                let mut ch = Vec::new();
                self.place(c, k, env, r, p, &nctx, &mut ch);
                sort_z(&mut ch);
                n.children = ch;
                out.push(n);
            }
            Modifier::ZIndex(z) => {
                let start = out.len();
                self.place(c, key, env, r, p, ctx, out);
                for n in &mut out[start..] {
                    n.z = *z;
                }
            }
            _ => {
                // Effect-bearing modifiers → container node.
                let ck = child_key(key, modifier_tag(m) ^ (chain_depth(c) << 16));
                let (mut n, mut nctx) = self.container(ck, ctx, r);
                match m {
                    Modifier::Opacity(o) => {
                        n.opacity = *o;
                        // `.compositingGroup().opacity(x)` fades the flattened group as one image.
                        if matches!(c.node(), Node::Modified(_, Modifier::CompositingGroup)) {
                            n.group_opacity = true;
                        }
                    }
                    Modifier::Hidden => n.opacity = 0.0,
                    Modifier::Scale(sx, sy, a) => n.effect = Effect2D { sx: *sx, sy: *sy, rotation: 0.0, anchor: *a },
                    Modifier::Rotation(ang, a) => n.effect = Effect2D { sx: 1.0, sy: 1.0, rotation: ang.radians, anchor: *a },
                    Modifier::Shadow(s) => n.shadow = Some(RShadow { color: s.color, radius: s.radius, x: s.x, y: s.y }),
                    Modifier::Blur(b) => n.blur = *b,
                    Modifier::Clip(s) => n.clip = Some(s.clone()),
                    Modifier::CompositingGroup => n.group_opacity = true,
                    Modifier::Transition(t) => n.transition = Some(t.clone()),
                    Modifier::MatchedGeometry(id, ns) => {
                        // Shared identity: the same layer moves between the two positions; the
                        // structural slot tells the reconciler when it moved to another view.
                        n.matched = Some((ns.0, n.key));
                        n.key = child_key(ns.0 ^ 0x6d67_0000_0000, *id);
                    }
                    Modifier::Mask(mv, a) => {
                        let mut mctx = nctx.clone();
                        mctx.origin = r.origin;
                        let mut mm = RNode::new(child_key(key, K_MASK), Rect::from_origin_size(Point::ZERO, r.size), RKind::Group);
                        let mut mc = Vec::new();
                        self.place_aligned(mv, child_key(key, K_MASK), env, r, *a, &mctx, &mut mc);
                        mm.children = mc;
                        n.mask = Some(Box::new(mm));
                    }
                    Modifier::HitTesting(b) => n.hit_testing = *b,
                    _ => {
                        let mut inter = Interaction::new(ctx.enabled && env.enabled);
                        match m {
                            Modifier::Tap(cnt, f) => inter.taps.push((*cnt, f.clone())),
                            Modifier::Hover(f) => inter.hover.push(f.clone()),
                            Modifier::Drag(g) => {
                                inter.drag = Some(g.clone());
                                inter.drag_space_origin = match &g.space {
                                    CoordinateSpace::Local => r.origin,
                                    CoordinateSpace::Global => Point::new(-self.global_offset.x, -self.global_offset.y),
                                    s => crate::rtree::space_origin(&ctx.spaces, s),
                                };
                            }
                            Modifier::ContextMenu(f) => inter.context_menu = Some(f.clone()),
                            Modifier::Help(h) => inter.help = Some(h.clone()),
                            Modifier::Cursor(cu) => inter.cursor = Some(*cu),
                            Modifier::ContentShape(s) => inter.content_shape = Some(s.clone()),
                            _ => {}
                        }
                        n.interaction = Some(Rc::new(inter));
                    }
                }
                nctx.space_origin = r.origin;
                let mut ch = Vec::new();
                // Matched geometry: the content's identity follows the shared id too, so the one
                // element moves between positions instead of fading out at one and in at the other.
                let base = if n.matched.is_some() { child_key(n.key, K_BODY) } else { key };
                self.place(c, base, env, r, p, &nctx, &mut ch);
                sort_z(&mut ch);
                n.children = ch;
                out.push(n);
            }
        }
    }
}

/// Number of modifier levels wrapped by `v` (distinguishes secondary views/effects of nested
/// modifiers that share the content's identity key).
fn chain_depth(v: &View) -> u64 {
    let mut d = 0;
    let mut cur = v;
    while let Node::Modified(c, _) = cur.node() {
        d += 1;
        cur = c;
    }
    d
}

fn modifier_tag(m: &Modifier) -> u64 {
    match m {
        Modifier::Opacity(_) => 101,
        Modifier::Hidden => 102,
        Modifier::Scale(..) => 103,
        Modifier::Rotation(..) => 104,
        Modifier::Shadow(_) => 105,
        Modifier::Blur(_) => 106,
        Modifier::Clip(_) => 107,
        Modifier::CompositingGroup => 108,
        Modifier::Transition(_) => 109,
        Modifier::MatchedGeometry(..) => 110,
        Modifier::Mask(..) => 111,
        Modifier::HitTesting(_) => 112,
        Modifier::Tap(..) => 113,
        Modifier::Hover(_) => 114,
        Modifier::Drag(_) => 115,
        Modifier::ContextMenu(_) => 116,
        Modifier::Help(_) => 117,
        Modifier::Cursor(_) => 118,
        Modifier::ContentShape(_) => 119,
        _ => 199,
    }
}

fn align_factor_h(h: HAlign) -> f64 {
    match h {
        HAlign::Leading => 0.0,
        HAlign::Center => 0.5,
        HAlign::Trailing => 1.0,
    }
}

fn align_factor_v(v: VAlign) -> f64 {
    match v {
        VAlign::Top => 0.0,
        VAlign::Bottom => 1.0,
        _ => 0.5,
    }
}

fn sort_z(nodes: &mut [RNode]) {
    if nodes.iter().any(|n| n.z != 0.0) {
        nodes.sort_by(|a, b| a.z.partial_cmp(&b.z).unwrap_or(std::cmp::Ordering::Equal));
    }
}

/// The outermost `.id(…)` of `v` (a lazy row's `ScrollProxy` target), if any.
fn explicit_id(v: &View) -> Option<u64> {
    let mut cur = v;
    while let Node::Modified(c, m) = cur.node() {
        if let Modifier::Id(id) = m {
            return Some(*id);
        }
        cur = c;
    }
    None
}

/// Proposal a flexible frame forwards to its child in one dimension.
fn flex_child_proposal(p: Option<f64>, min: Option<f64>, ideal: Option<f64>, max: Option<f64>) -> Option<f64> {
    let v = p.or(ideal)?;
    let mut v = v;
    if let Some(mx) = max {
        v = v.min(mx);
    }
    if let Some(mn) = min {
        v = v.max(mn);
    }
    Some(v)
}

/// Size of a flexible frame in one dimension (SwiftUI `frame(minWidth:idealWidth:maxWidth:…)` docs).
fn flex_result(p: Option<f64>, min: Option<f64>, ideal: Option<f64>, max: Option<f64>, child: f64) -> f64 {
    match (min, max) {
        (None, None) => match (p, ideal) {
            (None, Some(i)) => i,
            _ => child,
        },
        (Some(mn), Some(mx)) => {
            let v = p.or(ideal).unwrap_or(child);
            v.min(mx).max(mn)
        }
        (Some(mn), None) => {
            let p = p.or(ideal);
            match p {
                Some(pv) if pv < child => pv.max(mn),
                _ => child.max(mn),
            }
        }
        (None, Some(mx)) => {
            let p = p.or(ideal);
            match p {
                Some(pv) if pv > child => pv.min(mx),
                _ => child.min(mx),
            }
        }
    }
}

/// Flattens `Group`/`ForEach` children into (identity key, view) pairs.
pub(crate) fn flatten(children: &[View], parent: u64) -> Vec<(u64, View)> {
    let mut out = Vec::new();
    for (i, c) in children.iter().enumerate() {
        let k = child_key(parent, i as u64);
        push_flat(c, k, &mut out);
    }
    out
}

fn push_flat(v: &View, k: u64, out: &mut Vec<(u64, View)>) {
    match v.node() {
        Node::Group(ch) => {
            for (i, c) in ch.iter().enumerate() {
                push_flat(c, child_key(k, i as u64), out);
            }
        }
        Node::ForEach(items) => {
            for (id, c) in items {
                push_flat(c, child_key(k, *id), out);
            }
        }
        _ => out.push((k, v.clone())),
    }
}

/// The view with layout-neutral env/identity modifiers removed (for spacer/divider detection).
fn strip(v: &View) -> &View {
    match v.node() {
        Node::Modified(c, Modifier::Env(_)) => strip(c),
        _ => v,
    }
}

fn is_plain_spacer(v: &View) -> bool {
    matches!(strip(v).node(), Node::Spacer(_))
}

fn is_plain_divider(v: &View) -> bool {
    matches!(strip(v).node(), Node::Divider)
}

fn layout_priority(v: &View) -> f64 {
    match v.node() {
        Node::Modified(_, Modifier::LayoutPriority(p)) => *p,
        Node::Modified(c, _) => layout_priority(c),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    fn size_of(v: impl IntoView, p: Proposal) -> Size {
        crate::font::register_ember_fonts().unwrap();
        let mut scopes = ScopeStore::default();
        let prev = HashMap::new();
        let mut cx = LayoutCx::new(&mut scopes, &prev, None, 2.0);
        let env = Rc::new(Env::new(ColorScheme::Dark));
        cx.size(&v.into_view(), 1, &env, p)
    }

    fn t(s: &str) -> Text {
        Text::new(s).font(Font::custom("Geist-Regular", 13.0))
    }

    fn w(v: Option<f64>) -> Proposal {
        Proposal::new(v, None)
    }

    #[test]
    fn hstack_with_spacer_matches_probe() {
        let mk = || HStack::new(views![t("Left"), Spacer::new(), t("Right")]);
        assert_eq!(size_of(mk(), w(None)), Size::new(63.5, 17.0));
        assert_eq!(size_of(mk(), w(Some(0.0))), Size::new(8.0, 85.0));
        assert_eq!(size_of(mk(), w(Some(300.0))), Size::new(300.0, 17.0));
        assert_eq!(size_of(mk(), w(Some(f64::INFINITY))).width, f64::INFINITY);
    }

    #[test]
    fn vstack_text_text_has_zero_default_spacing() {
        // Probe: VStack{Text 13; Text 13} = 17 + 17.
        assert_eq!(size_of(VStack::new(views![t("Top"), t("Bottom")]), w(None)), Size::new(43.5, 34.0));
    }

    #[test]
    fn vstack_text_rect_spacing() {
        let v = VStack::new(views![t("A"), Rectangle::new().size(10.0, 10.0)]);
        let s = size_of(v, w(None));
        assert!((s.height - (17.0 + 9.670039672851562 + 10.0)).abs() < 1e-3, "{s:?}");
        let v = VStack::new(views![Rectangle::new().size(10.0, 10.0), t("A")]);
        assert!((size_of(v, w(None)).height - (10.0 + 5.8349761962890625 + 17.0)).abs() < 1e-3);
    }

    #[test]
    fn spacers_and_dividers_match_probe() {
        assert_eq!(size_of(HStack::new(views![Spacer::new()]), Proposal::ZERO), Size::new(8.0, 0.0));
        assert_eq!(size_of(VStack::new(views![Spacer::new()]), Proposal::new(Some(100.0), Some(100.0))), Size::new(0.0, 100.0));
        assert_eq!(size_of(HStack::new(views![Divider::new()]), w(None)), Size::new(1.0, 10.0));
        assert_eq!(size_of(VStack::new(views![Divider::new()]), Proposal::new(Some(100.0), Some(100.0))), Size::new(100.0, 1.0));
    }

    #[test]
    fn default_padding_is_16() {
        assert_eq!(size_of(Color::CLEAR.size(10.0, 10.0).padding_default(), w(None)), Size::new(42.0, 42.0));
    }

    #[test]
    fn scroll_and_lazy_sizes_match_probe() {
        let sv = || ScrollView::vertical(VStack::new(views![Rectangle::new().size(100.0, 400.0)]));
        assert_eq!(size_of(sv(), Proposal::UNSPECIFIED), Size::new(100.0, 400.0));
        assert_eq!(size_of(sv(), Proposal::new(Some(200.0), Some(300.0))), Size::new(100.0, 300.0));
        let lz = || LazyVStack::new(views![Rectangle::new().size(100.0, 40.0), Rectangle::new().size(100.0, 40.0), Rectangle::new().size(100.0, 40.0)]);
        assert_eq!(size_of(lz(), Proposal::UNSPECIFIED), Size::new(100.0, 136.0));
        assert_eq!(size_of(lz(), Proposal::new(Some(200.0), Some(300.0))), Size::new(200.0, 136.0));
        assert_eq!(size_of(lz(), Proposal::ZERO), Size::new(0.0, 0.0));
    }

    #[test]
    fn stack_distribution_matches_layout_probe() {
        // swiftui-ref Rec probes: Text+Spacer → text gets all but 8; Text+Color 50/50; hstack_flex.
        let long = "The quick brown fox jumps over the lazy dog again and again";
        let tx = || Text::new(long).font(Font::system(13.0, FontWeight::Regular)).line_limit(Some(1));
        let mut scopes = ScopeStore::default();
        let prev = HashMap::new();
        let mut cx = LayoutCx::new(&mut scopes, &prev, None, 2.0);
        let env = Rc::new(Env::new(ColorScheme::Dark));
        let st = HStack::new(views![Color::BLACK, Color::WHITE.frame(FrameSpec::new().max_width(50.0)), tx()]).spacing(0.0).into_view();
        let Node::Stack(s) = st.node() else { panic!() };
        let ch = cx.stack_children(s, 1);
        let rects = cx.stack_layout(s, &ch, &env, Size::new(260.0, 24.0));
        assert_eq!(rects[1].size.width, 50.0);
        assert!((rects[0].size.width - 106.0).abs() <= 1.0, "{:?}", rects);
    }

    /// Chained `.animation(_, a).animation(_, b)` on one view: unchanged values never animate
    /// (each modifier keeps its own previous value), a changed one animates only its subtree.
    #[test]
    fn branches_have_distinct_identities() {
        crate::font::register_ember_fonts().unwrap();
        let env = Rc::new(Env::new(ColorScheme::Dark));
        let mut scopes = ScopeStore::default();
        let prev = HashMap::new();
        let mut keys = |tab: u8| {
            let child = |w: f64| Rectangle::new().frame(FrameSpec::fixed(w, 10.0)).branch(tab);
            let v = VStack::new(vec![child(10.0), child(20.0)]).into_view();
            let cx = LayoutCx::new(&mut scopes, &prev, None, 2.0);
            let (f, _) = cx.run(&v, env.clone(), Size::new(100.0, 100.0), None);
            fn all(n: &RNode, out: &mut Vec<u64>) {
                out.push(n.key);
                for c in &n.children {
                    all(c, out);
                }
            }
            let mut out = Vec::new();
            all(&f.root, &mut out);
            out
        };
        let (a, a2, b) = (keys(0), keys(0), keys(1));
        assert_eq!(a, a2, "the same branch keeps its identity");
        let shared: Vec<_> = a.iter().filter(|k| b.contains(k)).collect();
        // Only the root is shared (the stack is laid out without a node of its own): every node of
        // the branch content differs.
        assert_eq!(shared, vec![&0u64], "branch content shares no identity across branches");
    }

    #[test]
    fn chained_animation_modifiers_track_values_separately() {
        crate::font::register_ember_fonts().unwrap();
        fn any_anim(n: &RNode) -> bool {
            n.anim.is_some() || n.children.iter().any(any_anim)
        }
        let mk = |a: u64, b: u64| {
            Rectangle::new()
                .frame(FrameSpec::fixed(10.0, 10.0))
                .animation(Animation::ease_in_out(0.3), a)
                .animation(Animation::spring(0.4, 0.85), b)
        };
        let env = Rc::new(Env::new(ColorScheme::Dark));
        let mut scopes = ScopeStore::default();
        let mut prev = HashMap::new();
        let mut frame = |v: View, prev: &mut HashMap<u64, u64>| {
            let cx = LayoutCx::new(&mut scopes, prev, None, 2.0);
            let (f, values) = cx.run(&v, env.clone(), Size::new(100.0, 100.0), None);
            *prev = values;
            f.root
        };
        frame(mk(1, 2), &mut prev);
        assert!(!any_anim(&frame(mk(1, 2), &mut prev)), "unchanged values must not animate");
        assert!(!any_anim(&frame(mk(1, 2), &mut prev)));
        assert!(any_anim(&frame(mk(1, 3), &mut prev)), "a changed value animates");
        assert!(!any_anim(&frame(mk(1, 3), &mut prev)));
        // The wrapped content swaps structure with the value (AppShell dialogs: nothing ↔ a
        // dialog with a transition): the slot must not move, so the first change animates.
        let swap = |on: bool| {
            let content = if on {
                Rectangle::new().frame(FrameSpec::fixed(10.0, 10.0)).transition(crate::animation::Transition::opacity())
            } else {
                EmptyView::new().into_view()
            };
            content.animation(Animation::ease_in_out(0.18), on).animation(Animation::ease_in_out(0.18), 7u8)
        };
        frame(swap(false), &mut prev);
        assert!(!any_anim(&frame(swap(false), &mut prev)));
        assert!(any_anim(&frame(swap(true), &mut prev)), "insertion under a changed value animates");
        assert!(!any_anim(&frame(swap(true), &mut prev)));
        // Removal: the content is empty now; the removed node's key carries the animation.
        let shown = frame(swap(true), &mut prev);
        let removed = frame(swap(false), &mut prev);
        let anims = removed.removal_anims.expect("removal under a changed value animates");
        assert!(anims.iter().any(|(k, _)| shown.children.iter().any(|c| c.key == *k)), "keyed by the removed node");
        assert!(frame(swap(false), &mut prev).removal_anims.is_none());
    }
}
