//! The decal's image: loading, trimming, and the textures the game gets.

use std::path::Path;

use image::imageops::FilterType;
use image::{ImageBuffer, Luma, Rgba32FImage, RgbaImage};

use super::geom::{Cover, Rect};
use super::plate::{outlines, Plate, Raised};
use super::sheet::Area;
use super::tidy::fill;

/// Largest texture side written. The docs allow 4096; a decal rarely needs half that.
pub const MAX_SIDE: u32 = 2048;
/// Alpha at or below this counts as see-through.
pub(super) const CLEAR: u8 = 6;
/// The image is split into this many squares along its longer side to find the
/// empty parts.
const COVER_CELLS: u32 = 24;
/// And into this many to draw a line round what it shows.
const OUTLINE_CELLS: u32 = 96;

/// A loaded decal image, with its see-through margin trimmed off.
#[derive(Clone)]
pub struct Art {
    pub image: RgbaImage,
    /// The parts of the image that show something.
    pub cover: Cover,
    /// Which parts stand out on a plate, 0 to 1 per pixel, when that's known
    /// (letters drawn by the editor). Otherwise it's told by how light they are.
    pub mask: Option<Grey>,
}

/// One value per pixel.
pub type Grey = ImageBuffer<Luma<f32>, Vec<f32>>;

/// Read an image file as it is.
pub fn read(path: &Path) -> Result<RgbaImage, String> {
    let is_dds = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"));
    if is_dds {
        let (t, _) = crate::texture::load(path)?;
        return RgbaImage::from_raw(t.width, t.height, t.pixels)
            .ok_or("the image is cut short".into());
    }
    let img = image::open(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    Ok(img.to_rgba8())
}

impl Art {
    /// The image, or only `area` of it.
    pub fn load(path: &Path, area: Option<Area>) -> Result<Art, String> {
        let img = read(path)?;
        match area {
            Some(a) => Art::from_sheet(&img, a),
            None => Art::new(img),
        }
    }

    /// The part of a sheet that `area` marks.
    pub fn from_sheet(sheet: &RgbaImage, area: Area) -> Result<Art, String> {
        let [x, y, w, h] = area;
        let inside = |at: u32, size: u32, all: u32| {
            size > 0 && at.checked_add(size).is_some_and(|end| end <= all)
        };
        if !inside(x, w, sheet.width()) || !inside(y, h, sheet.height()) {
            return Err("the picked area isn't on the image".into());
        }
        Art::new(image::imageops::crop_imm(sheet, x, y, w, h).to_image())
            .map_err(|_| "the picked area is completely see-through".into())
    }

    pub fn new(img: RgbaImage) -> Result<Art, String> {
        Art::with_mask(img, None)
    }

    /// `mask` has the size of `img`.
    pub fn with_mask(img: RgbaImage, mask: Option<Grey>) -> Result<Art, String> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in img.enumerate_pixels() {
            if p.0[3] > CLEAR {
                (x0, y0) = (x0.min(x), y0.min(y));
                (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
            }
        }
        if x0 >= x1 {
            return Err("the image is completely see-through".into());
        }
        let image = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
        let cover = cover(&image);
        let mask = mask.map(|m| image::imageops::crop_imm(&m, x0, y0, x1 - x0, y1 - y0).to_image());
        Ok(Art { image, cover, mask })
    }

    /// Turn the picture over: left to right, top to bottom, or both.
    pub fn turn_over(&mut self, sideways: bool, upside_down: bool) {
        if sideways {
            image::imageops::flip_horizontal_in_place(&mut self.image);
            if let Some(m) = &mut self.mask {
                image::imageops::flip_horizontal_in_place(m);
            }
        }
        if upside_down {
            image::imageops::flip_vertical_in_place(&mut self.image);
            if let Some(m) = &mut self.mask {
                image::imageops::flip_vertical_in_place(m);
            }
        }
        self.cover = cover(&self.image);
    }

    /// One value per pixel, made `w` × `h`.
    fn field(&self, w: u32, h: u32, mirror: bool, f: impl Fn(u32, u32) -> f32) -> Vec<f32> {
        let g = Grey::from_fn(self.image.width(), self.image.height(), |x, y| {
            Luma([f(x, y)])
        });
        let mut g = if g.dimensions() == (w, h) {
            g
        } else {
            image::imageops::resize(&g, w, h, FilterType::CatmullRom)
        };
        if mirror {
            image::imageops::flip_horizontal_in_place(&mut g);
        }
        g.into_raw()
    }

    /// The picture's outline: 0.5 and up is inside.
    pub fn outline(&self, w: u32, h: u32, mirror: bool) -> Vec<f32> {
        self.field(w, h, mirror, |x, y| {
            self.image.get_pixel(x, y).0[3] as f32 / 255.0
        })
    }

    /// The parts that stand out: 0.5 and up does.
    pub fn raised(&self, w: u32, h: u32, mirror: bool, dark: bool, level: f32) -> Vec<f32> {
        self.field(w, h, mirror, |x, y| {
            let p = self.image.get_pixel(x, y).0;
            let r = match &self.mask {
                Some(m) if dark => 1.0 - m.get_pixel(x, y).0[0],
                Some(m) => m.get_pixel(x, y).0[0],
                // Steep, so colours near the level don't blur the edge.
                None => {
                    let over = (lightness(p) - level) * 3.0;
                    (0.5 + if dark { -over } else { over }).clamp(0.0, 1.0)
                }
            };
            r.min(p[3] as f32 / 255.0)
        })
    }

    /// The lightness that best tells the picture's light and dark parts apart, and
    /// the share of it that's light.
    pub fn split_level(&self) -> (f32, f32) {
        let mut count = [0.0f64; 256];
        for p in self.image.pixels().filter(|p| p.0[3] > 127) {
            count[(lightness(p.0) * 255.0) as usize] += 1.0;
        }
        let total: f64 = count.iter().sum::<f64>().max(1.0);
        let sum: f64 = count.iter().enumerate().map(|(i, n)| i as f64 * n).sum();
        // Otsu's method. Every level in an empty gap is as good: take its middle.
        let (mut below, mut sum_below) = (0.0, 0.0);
        let (mut best, mut first, mut last, mut dark) = (0.0, 127, 127, total);
        for (i, n) in count.iter().enumerate() {
            below += n;
            sum_below += i as f64 * n;
            if below == 0.0 || below == total {
                continue;
            }
            let gap = sum_below / below - (sum - sum_below) / (total - below);
            let score = below * (total - below) * gap * gap;
            if score > best * (1.0 + 1e-9) {
                (best, first, last, dark) = (score, i, i, below);
            } else if *n == 0.0 && last + 1 == i {
                last = i;
            }
        }
        let level = ((first + last) as f64 / 2.0 + 0.5) / 255.0;
        (level.clamp(0.02, 0.98) as f32, (1.0 - dark / total) as f32)
    }

    /// Metal and gloss of a plate, per pixel of its picture.
    pub fn plate_finish(&self, plate: &Plate, mirror: bool, w: u32, h: u32) -> RgbaImage {
        let on = match plate.raised {
            Raised::Nothing => vec![0.0; (w * h) as usize],
            r => self.raised(w, h, mirror, r == Raised::Dark, plate.level),
        };
        let (a, b) = (plate.plate_finish, plate.raised_finish);
        RgbaImage::from_fn(w, h, |x, y| {
            let t = on[(y * w + x) as usize].clamp(0.0, 1.0);
            let mix = |a: f32, b: f32| ((a + (b - a) * t).clamp(0.0, 1.0) * 255.0).round() as u8;
            image::Rgba([mix(a.metal, b.metal), mix(a.gloss, b.gloss), 255, 255])
        })
    }

    /// Width divided by height.
    pub fn aspect(&self) -> f32 {
        self.image.width() as f32 / self.image.height() as f32
    }

    /// The parts to cover once the image is mirrored.
    pub fn cover_for(&self, mirror: bool) -> Cover {
        let mut c = self.cover.clone();
        if mirror {
            for r in &mut c.rects {
                *r = [1.0 - r[2], r[1], 1.0 - r[0], r[3]];
            }
            for p in c.parts.iter_mut().flatten() {
                p[0] = 1.0 - p[0];
            }
        }
        c
    }

    /// The colour texture: sides made powers of two (the square's own size keeps
    /// the proportions right), at most `max`, with colour bled under the
    /// see-through parts so edges don't get a dark rim.
    pub fn texture(&self, mirror: bool, max: u32) -> RgbaImage {
        let (iw, ih) = self.image.dimensions();
        let long = iw.max(ih).clamp(16, max).next_power_of_two().min(max);
        // The short side is the power of two closest to the real proportions. With
        // many more pixels one way than the other, the game picks a smaller mip
        // level for both and the decal goes soft.
        let short = long as f32 * iw.min(ih) as f32 / iw.max(ih) as f32;
        let short = (short.log2().round().exp2() as u32).clamp(16, long);
        let (w, h) = if iw >= ih {
            (long, short)
        } else {
            (short, long)
        };
        let mut image = self.image.clone();
        clean_edges(&mut image);
        let mut out = resized(&image, w, h);
        if mirror {
            image::imageops::flip_horizontal_in_place(&mut out);
        }
        out
    }
}

/// How light a colour looks, 0 to 1.
fn lightness(p: [u8; 4]) -> f32 {
    (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0
}

/// Give the pixels along a hard edge the colour of the picture beside them. What's
/// stored there is often a leftover: of the background a logo was cut out from, or
/// of rounding, which turns the colour of a nearly clear pixel into any other. The
/// game blends those colours in and shows them as a speckled rim.
///
/// Soft shadows and glows stay as they are: they have no solid and clear pixels this
/// close together.
fn clean_edges(img: &mut RgbaImage) {
    const REACH: i64 = 3;
    const SOLID: u8 = 250;
    let from = img.clone();
    let (w, h) = (img.width() as i64, img.height() as i64);
    for (x, y, p) in img.enumerate_pixels_mut() {
        if p.0[3] == 0 || p.0[3] >= SOLID {
            continue;
        }
        let mut clear = false;
        // Distance squared, how many, and the sum of their colours.
        let mut nearest = (i64::MAX, 0u32, [0u32; 3]);
        for dy in -REACH..=REACH {
            for dx in -REACH..=REACH {
                let (i, j) = (x as i64 + dx, y as i64 + dy);
                if i < 0 || j < 0 || i >= w || j >= h {
                    // The margin was trimmed off here.
                    clear = true;
                    continue;
                }
                let c = from.get_pixel(i as u32, j as u32).0;
                clear |= c[3] <= CLEAR;
                let d = dx * dx + dy * dy;
                if c[3] < SOLID || d > nearest.0 {
                    continue;
                }
                if d < nearest.0 {
                    nearest = (d, 0, [0; 3]);
                }
                nearest.1 += 1;
                for (s, v) in nearest.2.iter_mut().zip(c) {
                    *s += v as u32;
                }
            }
        }
        if clear && nearest.1 > 0 {
            for (v, s) in p.0.iter_mut().zip(nearest.2) {
                *v = ((s + nearest.1 / 2) / nearest.1) as u8;
            }
        }
    }
}

/// `img` at another size, with colour weighted by alpha (or clear pixels tint the
/// edges) and bled under the clear parts.
fn resized(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let mut out = if (w, h) == img.dimensions() {
        img.clone()
    } else {
        let pre = Rgba32FImage::from_fn(img.width(), img.height(), |x, y| {
            let p = img.get_pixel(x, y).0.map(|v| v as f32 / 255.0);
            image::Rgba([p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
        });
        let sharp = image::imageops::resize(&pre, w, h, FilterType::CatmullRom);
        // The sharp filter also subtracts. Where little is left, dividing by it gives
        // colours that aren't in the picture, so those come from one that only adds.
        let soft = image::imageops::resize(&pre, w, h, FilterType::Triangle);
        RgbaImage::from_fn(w, h, |x, y| {
            let (p, q) = (sharp.get_pixel(x, y).0, soft.get_pixel(x, y).0);
            let a = p[3].clamp(0.0, 1.0);
            let c = |i: usize| {
                let (p, q) = (p[i] / p[3].max(1e-4), q[i] / q[3].max(1e-4));
                ((q + (p - q) * a * a).clamp(0.0, 1.0) * 255.0).round() as u8
            };
            image::Rgba([c(0), c(1), c(2), (a * 255.0).round() as u8])
        })
    };
    bleed(&mut out);
    out
}

/// Give clear pixels the colour of their nearest visible neighbours. Nearly clear
/// ones get it too: their own colour is mostly rounding.
fn bleed(img: &mut RgbaImage) {
    const SURE: u8 = 32;
    let (w, h) = img.dimensions();
    // A picture that's faint all over has only those colours to go by.
    let most = img.pixels().map(|p| p.0[3]).max().unwrap_or(0);
    let sure = SURE.min(most).max(1);
    let mut known: Vec<bool> = img.pixels().map(|p| p.0[3] >= sure).collect();
    let near = |x: u32, y: u32| {
        [(0i32, -1i32), (0, 1), (-1, 0), (1, 0)]
            .into_iter()
            .map(move |(dx, dy)| (x as i32 + dx, y as i32 + dy))
            .filter(move |(x, y)| *x >= 0 && *y >= 0 && *x < w as i32 && *y < h as i32)
            .map(|(x, y)| (x as u32, y as u32))
    };
    let mut edge: Vec<(u32, u32)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if known[(y * w + x) as usize] {
                edge.push((x, y));
            }
        }
    }
    while !edge.is_empty() {
        let mut next = Vec::new();
        for (x, y) in edge {
            let c = img.get_pixel(x, y).0;
            for (i, j) in near(x, y) {
                let k = (j * w + i) as usize;
                if !known[k] {
                    known[k] = true;
                    let p = img.get_pixel_mut(i, j);
                    *p = image::Rgba([c[0], c[1], c[2], p.0[3]]);
                    next.push((i, j));
                }
            }
        }
        edge = next;
    }
}

/// What of the image isn't see-through.
fn cover(img: &RgbaImage) -> Cover {
    Cover {
        rects: rectangles(img),
        parts: around(img),
    }
}

/// The inside of a line drawn loosely round everything that isn't see-through.
fn around(img: &RgbaImage) -> Vec<[[f32; 2]; 3]> {
    // How far out the line runs, in cells: smoothing spreads the picture's edge, and
    // leaving out corners moves the line in again.
    const OUT: i64 = 2;
    const PAD: u32 = OUT as u32 + 1;
    let (w, h) = img.dimensions();
    let cell = w.max(h) as f32 / OUTLINE_CELLS as f32;
    let cells = |n: u32| ((n as f32 / cell).ceil() as u32).max(1) + 2 * PAD;
    let (nx, ny) = (cells(w), cells(h));
    let mut seen = vec![false; (nx * ny) as usize];
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > CLEAR {
            let at = |v: u32| (v as f32 / cell) as u32 + PAD;
            seen[(at(y) * nx + at(x)) as usize] = true;
        }
    }
    let mut full = vec![0.0; seen.len()];
    for (i, _) in seen.iter().enumerate().filter(|(_, s)| **s) {
        let (x, y) = (i as i64 % nx as i64, i as i64 / nx as i64);
        for dy in -OUT..=OUT {
            for dx in -OUT..=OUT {
                if dx * dx + dy * dy <= OUT * OUT + 1 {
                    full[((y + dy) * nx as i64 + x + dx) as usize] = 1.0;
                }
            }
        }
    }
    let (sx, sy) = (cell / w as f32, cell / h as f32);
    let mut rings = outlines(nx, ny, full, 0.75);
    for p in rings.iter_mut().flatten() {
        let on = |v: f32, n: u32, step: f32| (v * n as f32 - PAD as f32) * step;
        *p = [on(p[0], nx, sx), on(p[1], ny, sy)];
    }
    fill(&rings)
}

/// Rectangles over everything in the image that isn't see-through.
fn rectangles(img: &RgbaImage) -> Vec<Rect> {
    let (w, h) = img.dimensions();
    let cell = w.max(h).div_ceil(COVER_CELLS).max(1);
    let (nx, ny) = (w.div_ceil(cell) as usize, h.div_ceil(cell) as usize);
    let mut full = vec![false; nx * ny];
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > CLEAR {
            // Neighbouring pixels count too: smoothing spreads the edge.
            for (dx, dy) in [(0, 0), (2, 0), (0, 2), (-2, 0), (0, -2)] {
                let (x, y) = (x as i32 + dx, y as i32 + dy);
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    full[(y as u32 / cell) as usize * nx + (x as u32 / cell) as usize] = true;
                }
            }
        }
    }
    let mut out = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            if !full[y * nx + x] {
                continue;
            }
            let mut x1 = x + 1;
            while x1 < nx && full[y * nx + x1] {
                x1 += 1;
            }
            let mut y1 = y + 1;
            while y1 < ny && (x..x1).all(|i| full[y1 * nx + i]) {
                y1 += 1;
            }
            for j in y..y1 {
                full[j * nx + x..j * nx + x1].fill(false);
            }
            let f = |c: usize, n: u32| ((c as u32 * cell) as f32 / n as f32).min(1.0);
            out.push([f(x, w), f(y, h), f(x1, w), f(y1, h)]);
        }
    }
    out
}

/// BC3 (DXT5) `.dds` with every mip level, as the TPF3 docs ask for smooth alpha.
pub fn to_dds(img: &RgbaImage) -> Vec<u8> {
    let mut levels = vec![img.clone()];
    while let Some((w, h)) = levels.last().map(|l| l.dimensions()) {
        if w.max(h) == 1 {
            break;
        }
        // A sharp filter: soft mip levels are what blurs a decal at a distance.
        let next = resized(&levels[levels.len() - 1], (w / 2).max(1), (h / 2).max(1));
        levels.push(next);
    }
    crate::texture::encode_dds(&levels, crate::texture::DdsKind::Bc3)
}

/// A plain metal / gloss / AO texture: not metal, `gloss`, no darkening.
pub fn finish_texture(gloss: f32) -> RgbaImage {
    let g = (gloss.clamp(0.0, 1.0) * 255.0).round() as u8;
    RgbaImage::from_pixel(16, 16, image::Rgba([0, g, 255, 255]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A red disc in the left half and a dot at the right end, with a clear margin.
    fn logo() -> RgbaImage {
        RgbaImage::from_fn(300, 120, |x, y| {
            let (dx, dy) = (x as f32 - 60.0, y as f32 - 60.0);
            let dot = (270..280).contains(&x) && (55..65).contains(&y);
            if dx * dx + dy * dy < 40.0 * 40.0 || dot {
                image::Rgba([220, 10, 10, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        })
    }

    #[test]
    fn trims_the_margin_and_finds_the_shape() {
        let a = Art::new(logo()).unwrap();
        assert_eq!(a.image.dimensions(), (259, 79));
        let rects = &a.cover.rects;
        let area: f32 = rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        assert!(rects.len() > 1 && area < 0.5, "{area} {rects:?}");
        let within = |t: &[[f32; 2]; 3], p: [f32; 2]| {
            let side = |a: [f32; 2], b: [f32; 2]| {
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
            };
            let s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
            s.iter().all(|v| *v >= -1e-6) || s.iter().all(|v| *v <= 1e-6)
        };
        // Every visible pixel is under one of the rectangles, and inside the outline.
        for (x, y, p) in a.image.enumerate_pixels().filter(|(.., p)| p.0[3] > 0) {
            let (u, v) = ((x as f32 + 0.5) / 259.0, (y as f32 + 0.5) / 79.0);
            let hit = rects
                .iter()
                .any(|r| u >= r[0] && u <= r[2] && v >= r[1] && v <= r[3]);
            let inside = a.cover.parts.iter().any(|t| within(t, [u, v]));
            assert!(hit && inside, "{x},{y} {p:?}");
        }
        // Without a staircase: a few corners round the disc, a few round the dot.
        assert!(a.cover.parts.len() < 40, "{}", a.cover.parts.len());
        assert!(Art::new(RgbaImage::new(8, 8)).is_err());
    }

    #[test]
    fn takes_only_the_picked_area_of_a_sheet() {
        // The dot at the right end of the logo.
        let a = Art::from_sheet(&logo(), [200, 0, 100, 120]).unwrap();
        assert_eq!(a.image.dimensions(), (10, 10));
        assert!(
            Art::from_sheet(&logo(), [110, 0, 100, 120]).is_err(),
            "empty"
        );
        assert!(
            Art::from_sheet(&logo(), [250, 0, 100, 10]).is_err(),
            "outside"
        );
        assert!(Art::from_sheet(&logo(), [u32::MAX, 0, 2, 10]).is_err());
    }

    #[test]
    fn texture_is_a_power_of_two_without_dark_rims() {
        let t = Art::new(logo()).unwrap().texture(false, MAX_SIDE);
        assert_eq!(t.dimensions(), (512, 128));
        assert!(
            t.pixels().all(|p| p.0[0] > 200 && p.0[1] < 30),
            "colour bled everywhere"
        );
        let big = Art::new(RgbaImage::from_pixel(5000, 40, image::Rgba([1, 2, 3, 255]))).unwrap();
        assert_eq!(big.texture(false, MAX_SIDE).dimensions(), (2048, 16));
        // Never more than half a level sharper one way than the other.
        for (w, h) in [(130, 52), (52, 130), (70, 70), (90, 50)] {
            let t = Art::new(RgbaImage::from_pixel(w, h, image::Rgba([9, 9, 9, 255])))
                .unwrap()
                .texture(false, MAX_SIDE);
            let k = (t.width() as f32 / w as f32) / (t.height() as f32 / h as f32);
            assert!(k.log2().abs() <= 0.51, "{w}x{h}: {k}");
        }
    }

    #[test]
    fn stray_colours_in_an_edge_dont_reach_the_texture() {
        // A dark disc whose smooth edge holds bright green, as a badly cut out logo.
        let disc = |edge: [u8; 3]| {
            RgbaImage::from_fn(300, 300, |x, y| {
                let d = (x as f32 - 150.0).hypot(y as f32 - 150.0);
                let a = ((100.0 - d) / 2.0 + 0.5).clamp(0.0, 1.0);
                let a = (a * 255.0).round() as u8;
                let [r, g, b] = if a >= 250 { [30, 33, 36] } else { edge };
                image::Rgba([r, g, b, a])
            })
        };
        let t = Art::new(disc([90, 255, 0]))
            .unwrap()
            .texture(false, MAX_SIDE);
        let mut level = t.clone();
        for _ in 0..5 {
            assert!(
                level.pixels().all(|p| p.0[1] < 40),
                "{:?}",
                level.pixels().max_by_key(|p| p.0[1])
            );
            level = resized(&level, level.width() / 2, level.height() / 2);
        }
        // The edge is still smooth.
        assert!(t.pixels().any(|p| (60..200).contains(&p.0[3])));
    }

    #[test]
    fn a_soft_shadow_keeps_its_colour() {
        // A red square on a wide, half clear black shadow.
        let img = RgbaImage::from_fn(256, 256, |x, y| {
            let far = (x as i32 - 128).abs().max((y as i32 - 128).abs());
            image::Rgba(match far {
                0..=60 => [220, 10, 10, 255],
                61..=100 => [0, 0, 0, 110],
                _ => [0, 0, 0, 0],
            })
        });
        let t = Art::new(img.clone()).unwrap();
        let mut cleaned = t.image.clone();
        clean_edges(&mut cleaned);
        assert!(cleaned == t.image);
        let small = resized(&img, 128, 128);
        assert_eq!(small.get_pixel(64 + 40, 64).0, [0, 0, 0, 110]);
        // One that's faint all over keeps its own colour too.
        let faint = resized(
            &RgbaImage::from_pixel(8, 8, image::Rgba([200, 100, 50, 9])),
            4,
            4,
        );
        assert!(faint.pixels().all(|p| p.0[0] > 190 && p.0[3] == 9));
    }

    #[test]
    fn finds_the_level_between_letters_and_plate() {
        let a = Art::new(RgbaImage::from_fn(100, 50, |x, _| {
            image::Rgba(if x < 20 {
                [220, 220, 220, 255]
            } else {
                [60, 60, 60, 255]
            })
        }))
        .unwrap();
        let (level, light) = a.split_level();
        assert!((0.5..0.6).contains(&level), "{level}");
        assert!((light - 0.2).abs() < 1e-6);
        // One colour all over has nothing to tell apart.
        let a = Art::new(RgbaImage::from_pixel(9, 9, image::Rgba([80, 80, 80, 255]))).unwrap();
        assert!(a.split_level().0 > 0.4);
    }

    #[test]
    fn dds_reads_back() {
        let t = Art::new(logo()).unwrap().texture(false, MAX_SIDE);
        let b = to_dds(&t);
        let back = crate::texture::decode_dds(&b).unwrap();
        assert_eq!((back.width, back.height), (512, 128));
        let mid = (64 * 512 + 80) * 4;
        assert!(back.pixels[mid] > 200 && back.pixels[mid + 3] == 255);
        // Mip levels are there.
        assert_eq!(u32::from_le_bytes(b[28..32].try_into().unwrap()), 10);
    }
}
