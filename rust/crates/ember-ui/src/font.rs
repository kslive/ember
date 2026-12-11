//! Fonts: `Font.custom(name, fixedSize:)`, `Font.system(size:weight:)`, registration
//! (`EmberFonts.register()` = `CTFontManagerRegisterFontsForURL(.process)`), CTFont cache.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2_app_kit::NSFont;
use objc2_core_foundation::{CFRetained, CFString, CFURL};
use objc2_core_text::{kCTFontWeightTrait, CTFont, CTFontManagerRegisterFontsForURL, CTFontManagerScope, CTFontSymbolicTraits};
use objc2_foundation::{NSNumber, NSString, NSURL};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontWeight {
    UltraLight,
    Thin,
    Light,
    Regular,
    Medium,
    Semibold,
    Bold,
    Heavy,
    Black,
}

impl FontWeight {
    /// `NSFont.Weight` raw values.
    pub fn ns_value(self) -> f64 {
        match self {
            FontWeight::UltraLight => -0.8,
            FontWeight::Thin => -0.6,
            FontWeight::Light => -0.4,
            FontWeight::Regular => 0.0,
            FontWeight::Medium => 0.23,
            FontWeight::Semibold => 0.3,
            FontWeight::Bold => 0.4,
            FontWeight::Heavy => 0.56,
            FontWeight::Black => 0.62,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FontFamily {
    /// PostScript name (`Font.custom(_, fixedSize:)`, no Dynamic Type).
    Custom(Rc<str>),
    System,
    SystemMono,
}

/// SwiftUI `Font`.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: FontFamily,
    pub size: f64,
    pub weight: Option<FontWeight>,
    pub bold: bool,
    pub italic: bool,
}

impl Eq for Font {}

impl Hash for Font {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.family.hash(h);
        self.size.to_bits().hash(h);
        self.weight.hash(h);
        self.bold.hash(h);
        self.italic.hash(h);
    }
}

impl Font {
    pub fn custom(postscript_name: &str, size: f64) -> Font {
        Font { family: FontFamily::Custom(Rc::from(postscript_name)), size, weight: None, bold: false, italic: false }
    }
    pub fn system(size: f64, weight: FontWeight) -> Font {
        Font { family: FontFamily::System, size, weight: Some(weight), bold: false, italic: false }
    }
    pub fn system_mono(size: f64, weight: FontWeight) -> Font {
        Font { family: FontFamily::SystemMono, size, weight: Some(weight), bold: false, italic: false }
    }
    /// SwiftUI `.body` on macOS = system 13 regular.
    pub fn body() -> Font {
        Font::system(13.0, FontWeight::Regular)
    }
    pub fn weight(mut self, w: FontWeight) -> Font {
        self.weight = Some(w);
        self
    }
    pub fn bold(mut self) -> Font {
        self.bold = true;
        self
    }
    pub fn italic(mut self) -> Font {
        self.italic = true;
        self
    }
    /// `NSFont.userFixedPitchFont(ofSize:)` (Menlo unless the user changed it): SwiftUI's
    /// `.monospaced()` fallback for families without a monospaced face (probe: Geist → Menlo).
    pub fn user_fixed_pitch(size: f64) -> Font {
        let name = NSFont::userFixedPitchFontOfSize(size).map(|f| f.fontName().to_string());
        Font::custom(name.as_deref().unwrap_or("Menlo-Regular"), size)
    }

    /// Core Text font for this description (cached per thread).
    pub fn ct_font(&self) -> CFRetained<CTFont> {
        thread_local! {
            static CACHE: RefCell<HashMap<Font, CFRetained<CTFont>>> = RefCell::new(HashMap::new());
        }
        if let Some(f) = CACHE.with(|c| c.borrow().get(self).cloned()) {
            return f;
        }
        let f = self.make_ct_font();
        CACHE.with(|c| c.borrow_mut().insert(self.clone(), f.clone()));
        f
    }

    /// The same font as `NSFont` (toll-free bridged).
    pub fn ns_font(&self) -> Retained<NSFont> {
        let ct = self.ct_font();
        // SAFETY: CTFont and NSFont are toll-free bridged.
        unsafe { Retained::retain(CFRetained::as_ptr(&ct).as_ptr() as *mut NSFont).expect("font") }
    }

    fn make_ct_font(&self) -> CFRetained<CTFont> {
        let base: CFRetained<CTFont> = match &self.family {
            FontFamily::Custom(name) => {
                let cf = objc2_core_foundation::CFString::from_str(name);
                // SAFETY: valid CFString, null matrix.
                unsafe { CTFont::with_name(&cf, self.size, std::ptr::null()) }
            }
            FontFamily::System | FontFamily::SystemMono => {
                let w = self.weight.unwrap_or(FontWeight::Regular).ns_value();
                let nf = if self.family == FontFamily::System {
                    NSFont::systemFontOfSize_weight(self.size, w)
                } else {
                    NSFont::monospacedSystemFontOfSize_weight(self.size, w)
                };
                // SAFETY: NSFont is toll-free bridged to CTFont.
                unsafe { CFRetained::retain(std::ptr::NonNull::new(Retained::into_raw(nf) as *mut CTFont).unwrap()) }
            }
        };
        let mut traits = CTFontSymbolicTraits::empty();
        let custom_bold = matches!(self.family, FontFamily::Custom(_)) && (self.bold || matches!(self.weight, Some(FontWeight::Bold | FontWeight::Heavy | FontWeight::Black)));
        let system_bold = !matches!(self.family, FontFamily::Custom(_)) && self.bold;
        if custom_bold || system_bold {
            traits |= CTFontSymbolicTraits::TraitBold;
        }
        if self.italic {
            traits |= CTFontSymbolicTraits::TraitItalic;
        }
        if traits.is_empty() {
            return base;
        }
        // SAFETY: plain CT call; returns None when the family has no such face.
        let with = unsafe { base.copy_with_symbolic_traits(0.0, std::ptr::null(), traits, traits) };
        match with {
            Some(f) => f,
            None if self.italic && traits.contains(CTFontSymbolicTraits::TraitBold) => {
                let b = CTFontSymbolicTraits::TraitBold;
                unsafe { base.copy_with_symbolic_traits(0.0, std::ptr::null(), b, b) }.unwrap_or(base)
            }
            None => base,
        }
    }

    /// True when `.italic()` was requested but the family has no italic face (Geist):
    /// the renderer then applies a synthetic oblique (see PORTING_NOTES §Text).
    pub fn needs_synthetic_italic(&self) -> bool {
        if !self.italic {
            return false;
        }
        let f = self.ct_font();
        // SAFETY: plain getter.
        !unsafe { f.symbolic_traits() }.contains(CTFontSymbolicTraits::TraitItalic)
    }

    /// `kCTFontWeightTrait` of the resolved face (Regular 0, Medium 0.23, Bold 0.4, Light -0.4).
    pub fn weight_trait(&self) -> f64 {
        let f = self.ct_font();
        // SAFETY: CTFontCopyTraits returns a dictionary whose weight value is a CFNumber
        // (toll-free bridged to NSNumber).
        unsafe {
            let traits = f.traits();
            let v = traits.value(kCTFontWeightTrait as *const CFString as *const std::ffi::c_void);
            if v.is_null() {
                0.0
            } else {
                (*(v as *const NSNumber)).doubleValue()
            }
        }
    }

    pub fn metrics(&self) -> FontMetrics {
        let f = self.ct_font();
        // SAFETY: plain getters.
        unsafe { FontMetrics { ascent: f.ascent(), descent: f.descent(), leading: f.leading(), cap_height: f.cap_height(), x_height: f.x_height() } }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f64,
    pub descent: f64,
    pub leading: f64,
    pub cap_height: f64,
    pub x_height: f64,
}

/// The 7 Geist faces Ember bundles (`EmberFonts.swift:5-13`).
pub const EMBER_FONT_FACES: [&str; 7] = [
    "Geist-Light",
    "Geist-Regular",
    "Geist-Medium",
    "Geist-SemiBold",
    "Geist-Bold",
    "GeistMono-Regular",
    "GeistMono-Medium",
];

/// `CTFontManagerRegisterFontsForURL(url, .process, &err)` for `dir/<name>.ttf`; errors are collected
/// (Ember ignores them; already-registered fonts report an error too).
pub fn register_fonts(dir: &Path, names: &[&str]) -> Result<(), String> {
    let mut errs = Vec::new();
    for name in names {
        let path = dir.join(format!("{name}.ttf"));
        if !path.exists() {
            errs.push(format!("missing {}", path.display()));
            continue;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        // SAFETY: NSURL is toll-free bridged to CFURL.
        let cf: &CFURL = unsafe { &*(Retained::as_ptr(&url) as *const CFURL) };
        let ok = unsafe { CTFontManagerRegisterFontsForURL(cf, CTFontManagerScope::Process, std::ptr::null_mut()) };
        if !ok && NSFont::fontWithName_size(&NSString::from_str(name), 12.0).is_none() {
            errs.push(format!("register failed: {name}"));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs.join("; ")) }
}

/// Registers the bundled Geist faces once (idempotent).
pub fn register_ember_fonts() -> Result<(), String> {
    thread_local! { static DONE: RefCell<Option<Result<(), String>>> = const { RefCell::new(None) }; }
    if let Some(r) = DONE.with(|d| d.borrow().clone()) {
        return r;
    }
    let r = register_fonts(&resources_dir().join("fonts"), &EMBER_FONT_FACES);
    DONE.with(|d| *d.borrow_mut() = Some(r.clone()));
    r
}

/// `Contents/Resources` of the main bundle when bundled, else `rust/resources` of the checkout.
pub fn resources_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(contents) = exe.parent().and_then(|p| p.parent()) {
            let res = contents.join("Resources");
            if contents.file_name().map(|n| n == "Contents").unwrap_or(false) && res.join("fonts").exists() {
                return res;
            }
        }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources")
}
