//! Perceptual, anti-aliasing-aware per-pixel image comparison (pixelmatch algorithm: YIQ colour
//! distance, Kotsarenko & Ramos 2009; anti-aliasing detection after Vysniauskas 2009) plus
//! raw channel metrics, difference regions and visualisations.
//!
//! Works on straight-alpha sRGB RGBA8; pixels are blended over white before measuring, exactly like
//! pixelmatch, so translucent and opaque references are handled the same way.

use serde::Serialize;

/// Straight-alpha sRGB RGBA8 image (row-major, top row first).
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Image {
        assert_eq!(data.len(), width as usize * height as usize * 4, "RGBA buffer size");
        Image { width, height, data }
    }

    pub fn filled(width: u32, height: u32, px: [u8; 4]) -> Image {
        Image { width, height, data: px.repeat(width as usize * height as usize) }
    }

    #[inline]
    pub fn px(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    #[inline]
    fn set(&mut self, x: u32, y: u32, p: [u8; 4]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.data[i..i + 4].copy_from_slice(&p);
    }

    /// Decodes a PNG (any bit depth / colour type) into straight RGBA8.
    pub fn read_png(path: &std::path::Path) -> Result<Image, String> {
        let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Image::decode_png(std::io::BufReader::new(f)).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn decode_png<R: std::io::BufRead + std::io::Seek>(r: R) -> Result<Image, String> {
        let mut dec = png::Decoder::new(r);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let (w, h) = (info.width, info.height);
        let n = w as usize * h as usize;
        let src = &buf[..info.buffer_size()];
        let data = match info.color_type {
            png::ColorType::Rgba => src.to_vec(),
            png::ColorType::Rgb => src.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => src.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Grayscale => src.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
        };
        if data.len() != n * 4 {
            return Err(format!("unexpected PNG buffer size {} for {w}x{h}", data.len()));
        }
        Ok(Image { width: w, height: h, data })
    }

    /// Encodes as an 8-bit sRGB RGBA PNG.
    pub fn encode_png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width, self.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            let mut w = enc.write_header().expect("in-memory PNG header");
            w.write_image_data(&self.data).expect("in-memory PNG data");
        }
        out
    }

    pub fn write_png(&self, path: &std::path::Path) -> Result<(), String> {
        std::fs::write(path, self.encode_png()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Comparison tolerance. Defaults are tuned on the CARenderer ↔ SwiftUI `ImageRenderer`
/// validation scene (see `selftest`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Tolerance {
    /// Perceptual threshold 0..1 on the normalised YIQ distance (pixelmatch `threshold`).
    pub threshold: f64,
    /// A case passes when at most this percentage of pixels differ beyond `threshold`.
    pub max_diff_percent: f64,
    /// Count anti-aliased pixels as differences (pixelmatch `includeAA`).
    pub include_aa: bool,
}

impl Default for Tolerance {
    fn default() -> Tolerance {
        Tolerance { threshold: 0.1, max_diff_percent: 0.1, include_aa: false }
    }
}

/// Axis-aligned pixel box (inclusive min, exclusive max).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PixelBox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// Differing pixels inside the box.
    pub pixels: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Metrics {
    pub width: u32,
    pub height: u32,
    /// `Some((w, h))` of the actual image when it differs from the reference size.
    pub size_mismatch: Option<(u32, u32)>,
    pub total_pixels: u64,
    /// Pixels beyond the perceptual threshold (anti-aliased ones excluded unless `include_aa`).
    pub diff_pixels: u64,
    /// Pixels beyond the threshold classified as anti-aliasing.
    pub aa_pixels: u64,
    pub diff_percent: f64,
    /// Largest absolute channel difference (R, G, B or A, straight alpha) over the image.
    pub max_channel_delta: u8,
    /// Mean absolute channel difference over all pixels and RGBA channels.
    pub mean_channel_delta: f64,
    /// Largest normalised perceptual distance 0..1.
    pub max_perceptual: f64,
    /// Connected difference regions (8-neighbourhood after a 2 px dilation), largest first.
    pub boxes: Vec<PixelBox>,
    pub pass: bool,
}

/// Result images of a comparison.
pub struct DiffImages {
    /// Faded greyscale reference with differences in red and anti-aliasing in yellow.
    pub diff: Image,
    /// Perceptual distance per pixel through a black→blue→magenta→red→yellow colour map.
    pub heatmap: Image,
}

const MAX_YIQ_DELTA: f64 = 35215.0;
const MAX_BOXES: usize = 24;

/// Compares `actual` against `reference`. Images of different sizes are compared on the reference
/// canvas; pixels missing from either side count as fully different.
pub fn compare(reference: &Image, actual: &Image, tol: &Tolerance) -> (Metrics, DiffImages) {
    let (w, h) = (reference.width, reference.height);
    let size_mismatch = (actual.width != w || actual.height != h).then_some((actual.width, actual.height));
    let max_delta = MAX_YIQ_DELTA * tol.threshold * tol.threshold;
    let mut mask = vec![0u8; w as usize * h as usize]; // 0 same, 1 aa, 2 diff
    let mut diff = Image::filled(w, h, [0, 0, 0, 255]);
    let mut heat = Image::filled(w, h, [0, 0, 0, 255]);
    let (mut diff_pixels, mut aa_pixels) = (0u64, 0u64);
    let mut max_channel = 0u8;
    let mut sum_channel = 0u64;
    let mut max_perc = 0f64;

    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let r = reference.px(x, y);
            let inside = x < actual.width && y < actual.height;
            let (delta, chan) = if inside {
                let a = actual.px(x, y);
                let chan = (0..4).map(|c| r[c].abs_diff(a[c])).max().unwrap_or(0);
                sum_channel += (0..4).map(|c| r[c].abs_diff(a[c]) as u64).sum::<u64>();
                (color_delta(r, a, false), chan)
            } else {
                sum_channel += 255 * 4;
                (MAX_YIQ_DELTA, 255)
            };
            max_channel = max_channel.max(chan);
            let perc = (delta.abs() / MAX_YIQ_DELTA).sqrt().min(1.0);
            max_perc = max_perc.max(perc);
            heat.set(x, y, heat_color(perc));
            let grey = fade(r);
            if delta.abs() > max_delta {
                let aa = inside && !tol.include_aa && (antialiased(reference, actual, x, y) || antialiased(actual, reference, x, y));
                if aa {
                    aa_pixels += 1;
                    mask[i] = 1;
                    diff.set(x, y, [255, 210, 0, 255]);
                } else {
                    diff_pixels += 1;
                    mask[i] = 2;
                    diff.set(x, y, [255, 0, 64, 255]);
                }
            } else {
                diff.set(x, y, [grey, grey, grey, 255]);
            }
        }
    }
    let total = w as u64 * h as u64;
    let diff_percent = if total == 0 { 0.0 } else { diff_pixels as f64 * 100.0 / total as f64 };
    let boxes = regions(&mask, w, h);
    let metrics = Metrics {
        width: w,
        height: h,
        size_mismatch,
        total_pixels: total,
        diff_pixels,
        aa_pixels,
        diff_percent,
        max_channel_delta: max_channel,
        mean_channel_delta: if total == 0 { 0.0 } else { sum_channel as f64 / (total as f64 * 4.0) },
        max_perceptual: max_perc,
        boxes,
        pass: size_mismatch.is_none() && diff_percent <= tol.max_diff_percent,
    };
    (metrics, DiffImages { diff, heatmap: heat })
}

/// Blends a straight-alpha pixel over white (pixelmatch semantics).
#[inline]
fn blend(p: [u8; 4]) -> [f64; 3] {
    let a = p[3] as f64 / 255.0;
    [255.0 + (p[0] as f64 - 255.0) * a, 255.0 + (p[1] as f64 - 255.0) * a, 255.0 + (p[2] as f64 - 255.0) * a]
}

#[inline]
fn yiq(c: [f64; 3]) -> (f64, f64, f64) {
    let [r, g, b] = c;
    (
        r * 0.29889531 + g * 0.58662247 + b * 0.11448223,
        r * 0.59597799 - g * 0.27417610 - b * 0.32180189,
        r * 0.21147017 - g * 0.52261711 + b * 0.31114694,
    )
}

/// Squared YIQ distance (signed: negative when `b` is lighter); `y_only` returns the brightness delta.
fn color_delta(a: [u8; 4], b: [u8; 4], y_only: bool) -> f64 {
    if a == b {
        return 0.0;
    }
    let (y1, i1, q1) = yiq(blend(a));
    let (y2, i2, q2) = yiq(blend(b));
    let dy = y1 - y2;
    if y_only {
        return dy;
    }
    let (di, dq) = (i1 - i2, q1 - q2);
    let d = 0.5053 * dy * dy + 0.299 * di * di + 0.1957 * dq * dq;
    if y1 > y2 { -d } else { d }
}

/// Pixelmatch anti-aliasing test: the pixel is AA if among its 8 neighbours there are both darker
/// and brighter ones, and the darkest or brightest neighbour sits on a flat region in both images.
fn antialiased(img: &Image, other: &Image, x: u32, y: u32) -> bool {
    let (w, h) = (img.width, img.height);
    let x0 = x.saturating_sub(1);
    let y0 = y.saturating_sub(1);
    let x2 = (x + 1).min(w - 1);
    let y2 = (y + 1).min(h - 1);
    let mut zeroes = if x == x0 || x == x2 || y == y0 || y == y2 { 1 } else { 0 };
    let (mut min, mut max) = (0f64, 0f64);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0, 0, 0, 0);
    let c = img.px(x, y);
    for ny in y0..=y2 {
        for nx in x0..=x2 {
            if nx == x && ny == y {
                continue;
            }
            let delta = color_delta(c, img.px(nx, ny), true);
            if delta == 0.0 {
                zeroes += 1;
                if zeroes > 2 {
                    return false;
                }
            } else if delta < min {
                min = delta;
                min_x = nx;
                min_y = ny;
            } else if delta > max {
                max = delta;
                max_x = nx;
                max_y = ny;
            }
        }
    }
    if min == 0.0 || max == 0.0 {
        return false;
    }
    (has_many_siblings(img, min_x, min_y) && has_many_siblings(other, min_x, min_y))
        || (has_many_siblings(img, max_x, max_y) && has_many_siblings(other, max_x, max_y))
}

/// True if at least 3 neighbours of (x, y) have exactly the same colour.
fn has_many_siblings(img: &Image, x: u32, y: u32) -> bool {
    if x >= img.width || y >= img.height {
        return false;
    }
    let x0 = x.saturating_sub(1);
    let y0 = y.saturating_sub(1);
    let x2 = (x + 1).min(img.width - 1);
    let y2 = (y + 1).min(img.height - 1);
    let mut zeroes = if x == x0 || x == x2 || y == y0 || y == y2 { 1 } else { 0 };
    let c = img.px(x, y);
    for ny in y0..=y2 {
        for nx in x0..=x2 {
            if (nx != x || ny != y) && img.px(nx, ny) == c {
                zeroes += 1;
                if zeroes > 2 {
                    return true;
                }
            }
        }
    }
    false
}

#[inline]
fn fade(p: [u8; 4]) -> u8 {
    let [r, g, b] = blend(p);
    let y = r * 0.29889531 + g * 0.58662247 + b * 0.11448223;
    (255.0 + (y - 255.0) * 0.1).round() as u8
}

/// Black → blue → magenta → red → yellow for t in 0..1 (sqrt-scaled so small deltas stay visible).
fn heat_color(t: f64) -> [u8; 4] {
    if t <= 0.0 {
        return [0, 0, 0, 255];
    }
    let t = t.sqrt().min(1.0);
    const STOPS: [(f64, [f64; 3]); 5] =
        [(0.0, [0.0, 0.0, 0.0]), (0.25, [30.0, 60.0, 255.0]), (0.5, [220.0, 40.0, 220.0]), (0.75, [255.0, 30.0, 30.0]), (1.0, [255.0, 240.0, 0.0])];
    for win in STOPS.windows(2) {
        let ((t0, c0), (t1, c1)) = (win[0], win[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return [(c0[0] + (c1[0] - c0[0]) * f) as u8, (c0[1] + (c1[1] - c0[1]) * f) as u8, (c0[2] + (c1[2] - c0[2]) * f) as u8, 255];
        }
    }
    [255, 240, 0, 255]
}

/// Bounding boxes of connected difference regions (mask value 2), merged within 2 px.
fn regions(mask: &[u8], w: u32, h: u32) -> Vec<PixelBox> {
    const GAP: i64 = 2;
    let (wu, hu) = (w as usize, h as usize);
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if mask[start] != 2 || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0u32);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % wu, i / wu);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
            for dy in -GAP..=GAP {
                for dx in -GAP..=GAP {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= wu as i64 || ny >= hu as i64 {
                        continue;
                    }
                    let j = ny as usize * wu + nx as usize;
                    if mask[j] == 2 && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        out.push(PixelBox { x: x0 as u32, y: y0 as u32, width: (x1 - x0 + 1) as u32, height: (y1 - y0 + 1) as u32, pixels: n });
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.pixels));
    out.truncate(MAX_BOXES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: u32, h: u32) -> Image {
        let mut img = Image::filled(w, h, [20, 20, 20, 255]);
        for y in 4..12 {
            for x in 4..12 {
                img.set(x, y, [240, 240, 240, 255]);
            }
        }
        img
    }

    #[test]
    fn identical_images_pass_with_zero_metrics() {
        let a = checker(16, 16);
        let (m, _) = compare(&a, &a, &Tolerance::default());
        assert_eq!((m.diff_pixels, m.aa_pixels, m.max_channel_delta), (0, 0, 0));
        assert!(m.pass && m.boxes.is_empty());
    }

    #[test]
    fn solid_change_is_reported_with_its_box() {
        let a = checker(16, 16);
        let mut b = a.clone();
        for y in 1..3 {
            for x in 13..15 {
                b.set(x, y, [255, 0, 0, 255]);
            }
        }
        let (m, imgs) = compare(&a, &b, &Tolerance::default());
        assert_eq!(m.diff_pixels, 4);
        assert_eq!(m.boxes, vec![PixelBox { x: 13, y: 1, width: 2, height: 2, pixels: 4 }]);
        assert_eq!(m.max_channel_delta, 235);
        assert!(!m.pass);
        assert_eq!(imgs.diff.px(13, 1), [255, 0, 64, 255]);
    }

    #[test]
    fn one_pixel_edge_shift_is_antialiasing() {
        // A soft vertical edge 20→240 with a single intermediate column, shifted by one column.
        let mk = |edge: u32| {
            let mut img = Image::filled(16, 16, [20, 20, 20, 255]);
            for y in 0..16 {
                img.set(edge, y, [130, 130, 130, 255]);
                for x in edge + 1..16 {
                    img.set(x, y, [240, 240, 240, 255]);
                }
            }
            img
        };
        let (m, _) = compare(&mk(7), &mk(8), &Tolerance::default());
        assert_eq!(m.diff_pixels, 0, "{m:?}");
        assert!(m.aa_pixels > 0);
        let strict = Tolerance { include_aa: true, ..Tolerance::default() };
        assert!(compare(&mk(7), &mk(8), &strict).0.diff_pixels > 0);
    }

    #[test]
    fn size_mismatch_fails() {
        let (m, _) = compare(&checker(16, 16), &checker(15, 16), &Tolerance::default());
        assert_eq!(m.size_mismatch, Some((15, 16)));
        assert!(!m.pass);
        assert_eq!(m.diff_pixels, 16);
    }

    #[test]
    fn png_round_trip() {
        let a = checker(16, 16);
        let b = Image::decode_png(std::io::Cursor::new(a.encode_png())).unwrap();
        assert_eq!(a, b);
    }
}
