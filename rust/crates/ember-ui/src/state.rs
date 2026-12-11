//! `@State` / `@Binding` equivalents, invalidation + coalesced re-render scheduling, transactions
//! (`withAnimation`), scopes (`stateful`), namespaces, scroll proxies and timers.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use crate::animation::Animation;
use crate::geometry::UnitPoint;
use crate::view::hash_of;

// ---------------------------------------------------------------- State / Binding

/// SwiftUI `@State` storage cell. `set`/`update` invalidate every host (coalesced re-render).
pub struct State<T>(Rc<RefCell<T>>);

impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        State(self.0.clone())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for State<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "State({:?})", self.0.borrow())
    }
}

impl<T: 'static> State<T> {
    pub fn new(v: T) -> State<T> {
        State(Rc::new(RefCell::new(v)))
    }
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.0.borrow().clone()
    }
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.0.borrow())
    }
    pub fn set(&self, v: T) {
        *self.0.borrow_mut() = v;
        invalidate();
    }
    /// Sets and invalidates only when the value changed (SwiftUI skips equal `Equatable` writes).
    pub fn set_if_changed(&self, v: T)
    where
        T: PartialEq,
    {
        if *self.0.borrow() != v {
            self.set(v);
        }
    }
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        f(&mut self.0.borrow_mut());
        invalidate();
    }
    pub fn binding(&self) -> Binding<T>
    where
        T: Clone,
    {
        let a = self.clone();
        let b = self.clone();
        Binding::new(move || a.get(), move |v| b.set(v))
    }
    pub fn ptr_eq(&self, o: &State<T>) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}

/// SwiftUI `Binding`.
pub struct Binding<T> {
    get: Rc<dyn Fn() -> T>,
    set: Rc<dyn Fn(T)>,
}

impl<T> Clone for Binding<T> {
    fn clone(&self) -> Self {
        Binding { get: self.get.clone(), set: self.set.clone() }
    }
}

impl<T: 'static> Binding<T> {
    pub fn new(get: impl Fn() -> T + 'static, set: impl Fn(T) + 'static) -> Binding<T> {
        Binding { get: Rc::new(get), set: Rc::new(set) }
    }
    pub fn constant(v: T) -> Binding<T>
    where
        T: Clone,
    {
        Binding::new(move || v.clone(), |_| {})
    }
    pub fn get(&self) -> T {
        (self.get)()
    }
    pub fn set(&self, v: T) {
        (self.set)(v)
    }
    pub fn map<U: 'static>(&self, to: impl Fn(T) -> U + 'static, from: impl Fn(U) -> T + 'static) -> Binding<U> {
        let g = self.get.clone();
        let s = self.set.clone();
        Binding::new(move || to(g()), move |u| s(from(u)))
    }
}

// ---------------------------------------------------------------- runtime / scheduling

/// Something that re-renders on flush (window hosts, panels, popovers).
pub(crate) trait Renderable {
    fn render(&self, animation: Option<Animation>);
    fn is_alive(&self) -> bool {
        true
    }
}

#[derive(Default)]
struct Runtime {
    dirty: bool,
    scheduled: bool,
    flushing: bool,
    hosts: Vec<Weak<dyn Renderable>>,
    pending_animation: Option<Animation>,
    disable_animation: bool,
    post_render: Vec<Box<dyn FnOnce()>>,
}

thread_local! {
    static RT: RefCell<Runtime> = RefCell::new(Runtime::default());
    static CURRENT_ANIMATION: RefCell<Option<Option<Animation>>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

pub(crate) fn next_id() -> u64 {
    NEXT_ID.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    })
}

pub(crate) fn register_host(h: Weak<dyn Renderable>) {
    RT.with(|rt| rt.borrow_mut().hosts.push(h));
    invalidate();
}

/// Marks every host dirty; one re-render happens on the next run-loop turn.
/// Safe to call without AppKit/hosts (no-op apart from the flag).
pub fn invalidate() {
    let schedule = RT.with(|rt| {
        let mut rt = rt.borrow_mut();
        rt.dirty = true;
        if let Some(a) = CURRENT_ANIMATION.with(|c| *c.borrow()) {
            match a {
                Some(anim) => rt.pending_animation = Some(anim),
                None => rt.disable_animation = true,
            }
        }
        if rt.scheduled || rt.flushing || rt.hosts.is_empty() {
            return false;
        }
        rt.scheduled = true;
        true
    });
    if schedule {
        schedule_flush();
    }
}

fn schedule_flush() {
    let block = RcBlock::new(|| flush());
    let rl = NSRunLoop::mainRunLoop();
    // SAFETY: common modes keep re-renders running during scroll/menu tracking.
    let modes = NSArray::from_slice(&[unsafe { NSRunLoopCommonModes }]);
    unsafe { rl.performInModes_block(&modes, &block) };
}

/// Returns and clears the dirty flag (offscreen settling loops).
pub(crate) fn take_dirty() -> bool {
    RT.with(|rt| std::mem::replace(&mut rt.borrow_mut().dirty, false))
}

/// Runs `f` after the current/next render completes (lifecycle callbacks).
pub(crate) fn after_render(f: impl FnOnce() + 'static) {
    RT.with(|rt| rt.borrow_mut().post_render.push(Box::new(f)));
}

/// Synchronously re-renders dirty hosts (tests, snapshots, window setup).
pub fn render_now() {
    flush();
}

fn flush() {
    let (hosts, anim) = RT.with(|rt| {
        let mut rt = rt.borrow_mut();
        rt.scheduled = false;
        if !rt.dirty || rt.flushing {
            return (Vec::new(), None);
        }
        rt.dirty = false;
        rt.flushing = true;
        rt.hosts.retain(|h| h.upgrade().map(|h| h.is_alive()).unwrap_or(false));
        let anim = if rt.disable_animation { None } else { rt.pending_animation };
        rt.pending_animation = None;
        rt.disable_animation = false;
        (rt.hosts.iter().filter_map(|h| h.upgrade()).collect::<Vec<_>>(), anim)
    });
    for h in &hosts {
        h.render(anim);
    }
    RT.with(|rt| rt.borrow_mut().flushing = false);
    // Lifecycle callbacks may mutate state → schedules the next pass.
    loop {
        let cbs = RT.with(|rt| std::mem::take(&mut rt.borrow_mut().post_render));
        if cbs.is_empty() {
            break;
        }
        for cb in cbs {
            cb();
        }
    }
    let again = RT.with(|rt| {
        let mut rt = rt.borrow_mut();
        if rt.dirty && !rt.scheduled && !rt.hosts.is_empty() {
            rt.scheduled = true;
            true
        } else {
            false
        }
    });
    if again {
        schedule_flush();
    }
}

/// SwiftUI `withAnimation(_:_:)`: state changes made in `f` animate with `a`.
pub fn with_animation<R>(a: Animation, f: impl FnOnce() -> R) -> R {
    let prev = CURRENT_ANIMATION.with(|c| c.borrow_mut().replace(Some(a)));
    let r = f();
    CURRENT_ANIMATION.with(|c| *c.borrow_mut() = prev);
    r
}

/// Changes made in `f` never animate (`withTransaction(Transaction(animation: nil))`).
pub fn without_animation<R>(f: impl FnOnce() -> R) -> R {
    let prev = CURRENT_ANIMATION.with(|c| c.borrow_mut().replace(None));
    let r = f();
    CURRENT_ANIMATION.with(|c| *c.borrow_mut() = prev);
    r
}

/// The animation of the enclosing `with_animation`, if any.
pub fn current_animation() -> Option<Animation> {
    CURRENT_ANIMATION.with(|c| c.borrow().flatten())
}

// ---------------------------------------------------------------- scopes

/// `@Namespace` id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Namespace(pub u64);

/// Per-identity hook storage.
#[derive(Default)]
pub(crate) struct ScopeStore {
    pub(crate) slots: HashMap<u64, ScopeSlot>,
    pub(crate) frame: u64,
}

pub(crate) struct ScopeSlot {
    values: Vec<Rc<dyn Any>>,
    last_frame: u64,
}

impl ScopeStore {
    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
    }
    /// Drops scopes not rendered in the last frame (SwiftUI state lifetime = identity lifetime).
    pub(crate) fn end_frame(&mut self) {
        let f = self.frame;
        self.slots.retain(|_, s| s.last_frame == f);
    }
}

/// Handle given to `stateful` closures.
pub struct Scope<'a> {
    pub(crate) store: &'a mut ScopeStore,
    pub(crate) key: u64,
    pub(crate) idx: usize,
}

impl Scope<'_> {
    fn slot<T: 'static>(&mut self, make: impl FnOnce() -> T) -> Rc<dyn Any> {
        let frame = self.store.frame;
        let s = self.store.slots.entry(self.key).or_insert_with(|| ScopeSlot { values: Vec::new(), last_frame: frame });
        s.last_frame = frame;
        let i = self.idx;
        self.idx += 1;
        if i < s.values.len() && s.values[i].is::<T>() {
            return s.values[i].clone();
        }
        let v: Rc<dyn Any> = Rc::new(make());
        if i < s.values.len() {
            s.values[i] = v.clone();
        } else {
            s.values.push(v.clone());
        }
        v
    }
    /// `@State var x = init()`.
    pub fn state<T: 'static>(&mut self, init: impl FnOnce() -> T) -> State<T> {
        let rc = self.slot(|| State::new(init()));
        rc.downcast_ref::<State<T>>().expect("state slot").clone()
    }
    /// `@Namespace`.
    pub fn namespace(&mut self) -> Namespace {
        let rc = self.slot(|| Namespace(next_id()));
        *rc.downcast_ref::<Namespace>().unwrap()
    }
    /// `ScrollViewReader` proxy.
    pub fn scroll_proxy(&mut self) -> ScrollProxy {
        let rc = self.slot(ScrollProxy::new);
        rc.downcast_ref::<ScrollProxy>().unwrap().clone()
    }
    /// Arbitrary retained value (e.g. a `KeyMonitor` or `Timer` owned by the view).
    pub fn retained<T: 'static>(&mut self, init: impl FnOnce() -> T) -> Rc<T> {
        let rc = self.slot(|| Rc::new(init()));
        rc.downcast_ref::<Rc<T>>().unwrap().clone()
    }
    /// Identity key of this scope (stable while the view keeps its identity).
    pub fn id(&self) -> u64 {
        self.key
    }
}

// ---------------------------------------------------------------- scroll proxy

pub(crate) trait ScrollTarget {
    fn scroll_to(&self, id: u64, anchor: Option<UnitPoint>, anim: Option<Animation>) -> bool;
}

#[derive(Default)]
pub(crate) struct ScrollProxyInner {
    pub(crate) target: Option<Weak<dyn ScrollTarget>>,
    pub(crate) pending: Option<(u64, Option<UnitPoint>, Option<Animation>)>,
}

/// SwiftUI `ScrollViewProxy`.
#[derive(Clone, Default)]
pub struct ScrollProxy(pub(crate) Rc<RefCell<ScrollProxyInner>>);

impl ScrollProxy {
    pub fn new() -> ScrollProxy {
        ScrollProxy::default()
    }
    /// `proxy.scrollTo(id, anchor:)`; animated when called inside `with_animation`.
    /// Applied after the next layout of the bound scroll view (so freshly inserted rows exist).
    pub fn scroll_to(&self, id: impl Hash, anchor: Option<UnitPoint>) {
        let anim = current_animation();
        self.0.borrow_mut().pending = Some((hash_of(&id), anchor, anim));
        let p = self.clone();
        after_render(move || p.apply_pending());
        invalidate();
    }
    pub(crate) fn apply_pending(&self) {
        let (pending, target) = {
            let b = self.0.borrow();
            (b.pending, b.target.as_ref().and_then(|t| t.upgrade()))
        };
        if let (Some((id, anchor, anim)), Some(t)) = (pending, target) {
            if t.scroll_to(id, anchor, anim) {
                self.0.borrow_mut().pending = None;
            }
        }
    }
}

// ---------------------------------------------------------------- timers

/// `Timer.publish(every:)` / `DispatchQueue.main.asyncAfter` on the main run loop (common modes).
/// Invalidated when dropped.
pub struct Timer {
    timer: Option<Retained<NSTimer>>,
}

impl Timer {
    pub fn repeating(interval: f64, f: impl Fn() + 'static) -> Timer {
        Timer::make(interval, true, f)
    }
    pub fn once(delay: f64, f: impl Fn() + 'static) -> Timer {
        Timer::make(delay, false, f)
    }
    fn make(interval: f64, repeats: bool, f: impl Fn() + 'static) -> Timer {
        let block = RcBlock::new(move |_t: NonNull<NSTimer>| f());
        // SAFETY: block signature matches; timer added to common modes.
        let t = unsafe { NSTimer::timerWithTimeInterval_repeats_block(interval, repeats, &block) };
        unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
        Timer { timer: Some(t) }
    }
    pub fn invalidate(&mut self) {
        if let Some(t) = self.timer.take() {
            t.invalidate();
        }
    }
    pub fn is_valid(&self) -> bool {
        self.timer.as_ref().map(|t| t.isValid()).unwrap_or(false)
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_and_binding_round_trip_headless() {
        let s = State::new(1);
        let b = s.binding();
        b.set(5);
        assert_eq!(s.get(), 5);
        let m = b.map(|v| v * 2, |v| v / 2);
        assert_eq!(m.get(), 10);
        m.set(4);
        assert_eq!(s.get(), 2);
    }

    #[test]
    fn scope_slots_persist_by_order_and_gc() {
        let mut store = ScopeStore::default();
        store.begin_frame();
        let a = {
            let mut sc = Scope { store: &mut store, key: 7, idx: 0 };
            sc.state(|| 3)
        };
        a.set(9);
        store.end_frame();
        store.begin_frame();
        let b = {
            let mut sc = Scope { store: &mut store, key: 7, idx: 0 };
            sc.state(|| 3)
        };
        assert_eq!(b.get(), 9);
        store.end_frame();
        store.begin_frame();
        store.end_frame();
        assert!(store.slots.is_empty());
    }

    #[test]
    fn with_animation_scopes_current_animation() {
        assert!(current_animation().is_none());
        with_animation(Animation::linear(0.2), || assert!(current_animation().is_some()));
        assert!(current_animation().is_none());
    }
}
