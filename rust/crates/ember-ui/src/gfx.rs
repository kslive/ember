//! Bitmap contexts, RGBA images and PNG I/O.

use std::path::Path;
use std::ptr::NonNull;

use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{kCGColorSpaceSRGB, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage};

unsafe extern "C" {
    fn CGBitmapContextCreate(data: *mut std::ffi::c_void, w: usize, h: usize, bpc: usize, bpr: usize, space: *const CGColorSpace, info: u32) -> *mut CGContext;
}

/// kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big → RGBA8 premultiplied.
const RGBA_PREMUL: u32 = 1 | (4 << 12);

/// Creates an sRGB RGBA8 premultiplied bitmap context of `w`×`h` pixels (zeroed).
pub(crate) fn bitmap_context(w: usize, h: usize) -> CFRetained<CGContext> {
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB");
    // SAFETY: CG allocates the buffer (data = null).
    let raw = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w.max(1), h.max(1), 8, w.max(1) * 4, &*space, RGBA_PREMUL) };
    unsafe { CFRetained::from_raw(NonNull::new(raw).expect("bitmap context")) }
}

pub(crate) fn context_image(ctx: &CGContext) -> CFRetained<CGImage> {
    CGBitmapContextCreateImage(Some(ctx)).expect("image")
}

/// Premultiplied RGBA8 pixels in sRGB.
#[derive(Clone, Debug, PartialEq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32) -> RgbaImage {
        RgbaImage { width, height, data: vec![0; (width * height * 4) as usize] }
    }

    #[allow(dead_code)] // used by tooling that reads back bitmap contexts
    pub(crate) fn from_context(ctx: &CGContext) -> RgbaImage {
        let w = objc2_core_graphics::CGBitmapContextGetWidth(Some(ctx));
        let h = objc2_core_graphics::CGBitmapContextGetHeight(Some(ctx));
        let bpr = objc2_core_graphics::CGBitmapContextGetBytesPerRow(Some(ctx));
        let p = objc2_core_graphics::CGBitmapContextGetData(Some(ctx)) as *const u8;
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            // SAFETY: CG owns a w*h*4 buffer with `bpr` stride.
            let row = unsafe { std::slice::from_raw_parts(p.add(y * bpr), w * 4) };
            data.extend_from_slice(row);
        }
        RgbaImage { width: w as u32, height: h as u32, data }
    }

    /// Straight (non-premultiplied) alpha copy.
    pub fn unpremultiplied(&self) -> RgbaImage {
        let mut out = self.clone();
        for px in out.data.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in px.iter_mut().take(3) {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        out
    }

    /// Premultiplied copy of a straight-alpha image.
    pub fn premultiplied(&self) -> RgbaImage {
        let mut out = self.clone();
        for px in out.data.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in px.iter_mut().take(3) {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
        out
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    /// Writes a straight-alpha sRGB PNG.
    pub fn write_png(&self, path: &Path) -> Result<(), String> {
        let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let w = std::io::BufWriter::new(f);
        let mut enc = png::Encoder::new(w, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(&self.unpremultiplied().data).map_err(|e| e.to_string())
    }

    /// Reads a PNG into premultiplied RGBA8 (grey/RGB/palette expanded).
    pub fn read_png(path: &Path) -> Result<RgbaImage, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut dec = png::Decoder::new(std::io::BufReader::new(f));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or("png size")?];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let (w, h) = (info.width, info.height);
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        match info.color_type {
            png::ColorType::Rgba => data.extend_from_slice(&buf[..(w * h * 4) as usize]),
            png::ColorType::Rgb => buf[..(w * h * 3) as usize].as_chunks::<3>().0.iter().for_each(|p| data.extend_from_slice(&[p[0], p[1], p[2], 255])),
            png::ColorType::GrayscaleAlpha => buf[..(w * h * 2) as usize].as_chunks::<2>().0.iter().for_each(|p| data.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
            png::ColorType::Grayscale => buf[..(w * h) as usize].iter().for_each(|g| data.extend_from_slice(&[*g, *g, *g, 255])),
            png::ColorType::Indexed => return Err("indexed png not expanded".into()),
        }
        Ok(RgbaImage { width: w, height: h, data }.premultiplied())
    }
}
