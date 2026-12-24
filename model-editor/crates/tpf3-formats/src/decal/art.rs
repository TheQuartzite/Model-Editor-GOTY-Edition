//! The decal's image: loading, trimming, and the textures the game gets.

use std::path::Path;

use image::{Rgba32FImage, RgbaImage};

use super::geom::Rect;

/// Largest texture side written. The docs allow 4096; a decal rarely needs half that.
pub const MAX_SIDE: u32 = 2048;
/// Alpha at or below this counts as see-through.
const CLEAR: u8 = 6;
/// The image is split into this many squares along its longer side to find the
/// empty parts.
const COVER_CELLS: u32 = 24;

/// A loaded decal image, with its see-through margin trimmed off.
#[derive(Clone)]
pub struct Art {
    pub image: RgbaImage,
    /// The parts of the image that show something.
    pub cover: Vec<Rect>,
}

impl Art {
    pub fn load(path: &Path) -> Result<Art, String> {
        let is_dds = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dds"));
        let img = if is_dds {
            let (t, _) = crate::texture::load(path)?;
            RgbaImage::from_raw(t.width, t.height, t.pixels).ok_or("the image is cut short")?
        } else {
            image::open(path)
                .map_err(|e| format!("can't read {}: {e}", path.display()))?
                .to_rgba8()
        };
        Art::new(img)
    }

    pub fn new(img: RgbaImage) -> Result<Art, String> {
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
        Ok(Art { image, cover })
    }

    /// Turn the picture over: left to right, top to bottom, or both.
    pub fn turn_over(&mut self, sideways: bool, upside_down: bool) {
        if sideways {
            image::imageops::flip_horizontal_in_place(&mut self.image);
        }
        if upside_down {
            image::imageops::flip_vertical_in_place(&mut self.image);
        }
        self.cover = cover(&self.image);
    }

    /// Width divided by height.
    pub fn aspect(&self) -> f32 {
        self.image.width() as f32 / self.image.height() as f32
    }

    /// The parts to cover once the image is mirrored.
    pub fn cover_for(&self, mirror: bool) -> Vec<Rect> {
        self.cover
            .iter()
            .map(|r| {
                if mirror {
                    [1.0 - r[2], r[1], 1.0 - r[0], r[3]]
                } else {
                    *r
                }
            })
            .collect()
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
        let mut out = resized(&self.image, w, h);
        if mirror {
            image::imageops::flip_horizontal_in_place(&mut out);
        }
        out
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
        let small = image::imageops::resize(&pre, w, h, image::imageops::FilterType::CatmullRom);
        RgbaImage::from_fn(w, h, |x, y| {
            let p = small.get_pixel(x, y).0;
            let a = p[3].clamp(0.0, 1.0);
            let c = |v: f32| ((v / a.max(1e-4)).clamp(0.0, 1.0) * 255.0).round() as u8;
            image::Rgba([c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8])
        })
    };
    bleed(&mut out);
    out
}

/// Give clear pixels the colour of their nearest visible neighbours.
fn bleed(img: &mut RgbaImage) {
    let (w, h) = img.dimensions();
    let mut known: Vec<bool> = img.pixels().map(|p| p.0[3] > 0).collect();
    let mut edge: Vec<(u32, u32)> = Vec::new();
    let near = |x: u32, y: u32| {
        [(0i32, -1i32), (0, 1), (-1, 0), (1, 0)]
            .into_iter()
            .map(move |(dx, dy)| (x as i32 + dx, y as i32 + dy))
            .filter(move |(x, y)| *x >= 0 && *y >= 0 && *x < w as i32 && *y < h as i32)
            .map(|(x, y)| (x as u32, y as u32))
    };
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
                    img.put_pixel(i, j, image::Rgba([c[0], c[1], c[2], 0]));
                    next.push((i, j));
                }
            }
        }
        edge = next;
    }
}

/// Rectangles over everything in the image that isn't see-through.
fn cover(img: &RgbaImage) -> Vec<Rect> {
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
    let (w, h) = img.dimensions();
    let levels = 32 - w.max(h).leading_zeros();
    let format = texpresso::Format::Bc3;
    let mut data = Vec::new();
    let mut first = 0;
    let mut level = img.clone();
    for i in 0..levels {
        if i > 0 {
            let (w, h) = level.dimensions();
            // A sharp filter: soft mip levels are what blurs a decal at a distance.
            level = resized(&level, (w / 2).max(1), (h / 2).max(1));
        }
        let (w, h) = (level.width() as usize, level.height() as usize);
        let at = data.len();
        data.resize(at + format.compressed_size(w, h), 0);
        format.compress(level.as_raw(), w, h, Default::default(), &mut data[at..]);
        if i == 0 {
            first = data.len();
        }
    }
    // The classic 128-byte header.
    let mut head = [0u32; 32];
    head[0] = u32::from_le_bytes(*b"DDS ");
    head[1] = 124;
    // Caps, height, width, pixel format, mip count and size are all given.
    head[2] = 0x1 | 0x2 | 0x4 | 0x1000 | 0x2_0000 | 0x8_0000;
    head[3] = h;
    head[4] = w;
    head[5] = first as u32;
    head[7] = levels;
    head[19] = 32;
    head[20] = 0x4;
    head[21] = u32::from_le_bytes(*b"DXT5");
    // Texture, complex, mipmaps.
    head[27] = 0x1000 | 0x8 | 0x40_0000;
    let mut out: Vec<u8> = head.iter().flat_map(|v| v.to_le_bytes()).collect();
    out.extend(data);
    out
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
        let area: f32 = a.cover.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        assert!(a.cover.len() > 1 && area < 0.5, "{area} {:?}", a.cover);
        // Every visible pixel is under one of the rectangles.
        for (x, y, p) in a.image.enumerate_pixels() {
            let (u, v) = ((x as f32 + 0.5) / 259.0, (y as f32 + 0.5) / 79.0);
            let hit = a
                .cover
                .iter()
                .any(|r| u >= r[0] && u <= r[2] && v >= r[1] && v <= r[3]);
            assert!(p.0[3] == 0 || hit, "{x},{y}");
        }
        assert!(Art::new(RgbaImage::new(8, 8)).is_err());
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
