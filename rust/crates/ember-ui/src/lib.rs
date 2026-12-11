//! SwiftUI-shaped declarative UI rendered with AppKit + Core Animation + Core Text.
//!
//! Contract: `crates/ember-ui/API.md`. Parity notes: `crates/ember-ui/PORTING_NOTES.md`.

pub(crate) mod accessibility;
pub mod animation;
pub mod appkit;
pub mod canvas;
pub mod color;
pub mod env;
pub mod events;
pub mod font;
pub mod geometry;
pub mod guard;
pub(crate) mod gfx;
pub mod host;
pub mod layout;
pub(crate) mod markdown;
pub mod metrics;
pub mod modifiers;
pub mod native;
pub(crate) mod render;
pub(crate) mod rtree;
pub mod shape;
pub mod snapshot;
pub mod state;
pub mod testing;
pub mod text;
pub mod view;

pub use gfx::RgbaImage;
pub use state::{invalidate, render_now, with_animation, without_animation};
pub use view::{IntoView, View};

/// Everything an Ember screen needs.
pub mod prelude {
    pub use crate::animation::{Animation, Transition};
    pub use crate::canvas::GraphicsContext;
    pub use crate::color::{AngularGradient, Color, ColorScheme, Gradient, LinearGradient, Paint, RadialGradient};
    pub use crate::env::{ControlSize, Env};
    pub use crate::events::{DragGesture, DragValue, Key, KeyEquivalent, KeyEvent, KeyMonitor, KeyPressResult, Modifiers};
    pub use crate::font::{register_ember_fonts, register_fonts, resources_dir, Font, FontWeight};
    pub use crate::geometry::{Alignment, Angle, Axes, Axis, Edge, EdgeInsets, Edges, HAlign, Point, Rect, Size, UnitPoint, VAlign};
    pub use crate::host::Host;
    pub use crate::layout::GeometryProxy;
    pub use crate::modifiers::ViewExt;
    pub use crate::appkit::{
        Menu, MenuLabel, MenuStyle, Picker, ProgressView, SecureField, TextField, WebViewConfig, WebViewController, WebViewHost,
    };
    pub use crate::native::{build_menu, ClosureNative, MenuItem, NativeCx, NativeSpec, NativeView};
    pub use crate::shape::{Capsule, Circle, CornerStyle, Ellipse, LineCap, LineJoin, Path, PathData, Rectangle, RoundedRectangle, StrokeStyle};
    pub use crate::snapshot::{snapshot, snapshot_layer, SnapshotOptions};
    pub use crate::state::{current_animation, invalidate, render_now, with_animation, without_animation, Binding, Namespace, Scope, ScrollProxy, State, Timer};
    pub use crate::text::{Text, TextAlignment, TextCase, TextSpan, TruncationMode};
    pub use crate::view::{
        env_reader, stateful, Button, ButtonStyle, Canvas, CoordinateSpace, Cursor, Divider, EmptyView, ForEach, FrameSpec, GeometryReader, Group, HStack, Image,
        IntoView, LazyVStack, ScrollView, Spacer, VStack, View, ViewThatFits, ZStack,
    };
    pub use crate::views;
    pub use crate::RgbaImage;
}
