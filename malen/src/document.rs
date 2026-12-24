//! The image being edited: its layers, selection, and compositing.

use std::sync::Arc;

use image::RgbaImage;
use rayon::prelude::*;

use crate::lift::Lift;
use crate::selection::Mask;

/// How a layer mixes with the layers below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
    Additive,
    ColorDodge,
    ColorBurn,
}

impl BlendMode {
    pub const ALL: [BlendMode; 10] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::Difference,
        BlendMode::Additive,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::Difference => "Difference",
            BlendMode::Additive => "Additive",
            BlendMode::ColorDodge => "Color dodge",
            BlendMode::ColorBurn => "Color burn",
        }
    }

    /// The OpenRaster `composite-op` name.
    pub fn ora_op(self) -> &'static str {
        match self {
            BlendMode::Normal => "svg:src-over",
            BlendMode::Multiply => "svg:multiply",
            BlendMode::Screen => "svg:screen",
            BlendMode::Overlay => "svg:overlay",
            BlendMode::Darken => "svg:darken",
            BlendMode::Lighten => "svg:lighten",
            BlendMode::Difference => "svg:difference",
            BlendMode::Additive => "svg:plus",
            BlendMode::ColorDodge => "svg:color-dodge",
            BlendMode::ColorBurn => "svg:color-burn",
        }
    }

    pub fn from_ora(op: &str) -> BlendMode {
        BlendMode::ALL
            .into_iter()
            .find(|m| m.ora_op() == op)
            .unwrap_or(BlendMode::Normal)
    }

    /// Blend one colour channel. `b` is the backdrop, `s` the source, both 0..1.
    #[inline]
    pub fn mix(self, b: f32, s: f32) -> f32 {
        match self {
            BlendMode::Normal => s,
            BlendMode::Multiply => b * s,
            BlendMode::Screen => b + s - b * s,
            BlendMode::Overlay => {
                if b <= 0.5 {
                    2.0 * b * s
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                }
            }
            BlendMode::Darken => b.min(s),
            BlendMode::Lighten => b.max(s),
            BlendMode::Difference => (b - s).abs(),
            BlendMode::Additive => (b + s).min(1.0),
            BlendMode::ColorDodge => {
                if b <= 0.0 {
                    0.0
                } else if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }
            BlendMode::ColorBurn => {
                if b >= 1.0 {
                    1.0
                } else if s <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - b) / s).min(1.0)
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Layer {
    pub name: String,
    /// Straight (not premultiplied) RGBA. Shared with history snapshots,
    /// so edits go through `Arc::make_mut`, which copies only when needed.
    pub pixels: Arc<RgbaImage>,
    pub opacity: f32,
    pub blend: BlendMode,
    pub visible: bool,
}

impl Layer {
    pub fn new(name: impl Into<String>, pixels: RgbaImage) -> Self {
        Layer {
            name: name.into(),
            pixels: Arc::new(pixels),
            opacity: 1.0,
            blend: BlendMode::Normal,
            visible: true,
        }
    }

    pub fn blank(name: impl Into<String>, w: u32, h: u32) -> Self {
        Self::new(name, RgbaImage::new(w, h))
    }
}

/// Everything that undo/redo restores.
#[derive(Clone)]
pub struct DocState {
    pub width: u32,
    pub height: u32,
    /// Bottom layer first.
    pub layers: Vec<Layer>,
    pub active: usize,
    pub selection: Option<Arc<Mask>>,
    /// The pixels last moved or resized, as they were before.
    pub lift: Option<Arc<Lift>>,
}

impl DocState {
    pub fn new(layer: Layer) -> Self {
        DocState {
            width: layer.pixels.width(),
            height: layer.pixels.height(),
            layers: vec![layer],
            active: 0,
            selection: None,
            lift: None,
        }
    }

    pub fn active_layer(&self) -> &Layer {
        &self.layers[self.active]
    }

    pub fn active_layer_mut(&mut self) -> &mut Layer {
        &mut self.layers[self.active]
    }

    pub fn active_pixels_mut(&mut self) -> &mut RgbaImage {
        Arc::make_mut(&mut self.layers[self.active].pixels)
    }

    /// Bounding box of the selection (or whole image) as (x0, y0, x1, y1), exclusive end.
    pub fn work_bounds(&self) -> (u32, u32, u32, u32) {
        match &self.selection {
            Some(m) => m.bounds().unwrap_or((0, 0, 0, 0)),
            None => (0, 0, self.width, self.height),
        }
    }

    /// Flatten all visible layers into one image (normal compositing, no checkerboard).
    pub fn flatten(&self) -> RgbaImage {
        let mut out = RgbaImage::new(self.width, self.height);
        composite_region(&self.layers, &mut out, 0, 0, self.width, self.height);
        out
    }
}

/// Composite `layers` into `out` (same size as the document) for the given region.
pub fn composite_region(layers: &[Layer], out: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) {
    let w = out.width() as usize;
    let visible: Vec<&Layer> = layers
        .iter()
        .filter(|l| l.visible && l.opacity > 0.0)
        .collect();
    let bytes = x0 as usize * 4..x1 as usize * 4;
    let rows: &mut [u8] = out.as_mut();
    rows.par_chunks_mut(w * 4)
        .enumerate()
        .skip(y0 as usize)
        .take((y1 - y0) as usize)
        .for_each(|(y, row)| {
            // The bottom layer as it is, and only pixels with something above it
            // are worked out.
            let copied = match visible.first() {
                Some(l) if l.opacity >= 1.0 => {
                    let line = &l.pixels.as_raw()[y * w * 4..(y + 1) * w * 4];
                    row[bytes.clone()].copy_from_slice(&line[bytes.clone()]);
                    true
                }
                _ => false,
            };
            if copied && visible.len() == 1 {
                return;
            }
            for x in x0 as usize..x1 as usize {
                let mut acc = [0f32; 4];
                let i = (y * w + x) * 4;
                if copied && visible[1..].iter().all(|l| l.pixels.as_raw()[i + 3] == 0) {
                    continue;
                }
                for (n, layer) in visible.iter().enumerate() {
                    let p = layer.pixels.as_raw();
                    let sa = p[i + 3] as f32 / 255.0 * layer.opacity;
                    let s = [
                        p[i] as f32 / 255.0,
                        p[i + 1] as f32 / 255.0,
                        p[i + 2] as f32 / 255.0,
                    ];
                    if n == 0 {
                        // The bottom layer is taken as-is, so colour hidden under
                        // zero alpha survives. Game textures often use alpha as a
                        // mask or gloss map, and that colour still matters.
                        acc = [s[0], s[1], s[2], sa];
                        continue;
                    }
                    if sa <= 0.0 {
                        continue;
                    }
                    if sa >= 1.0 && layer.blend == BlendMode::Normal {
                        // Opaque normal pixel: hides everything below.
                        acc = [s[0], s[1], s[2], 1.0];
                        continue;
                    }
                    acc = blend_over(acc, s, sa, layer.blend);
                }
                let o = x * 4;
                row[o] = (acc[0] * 255.0 + 0.5) as u8;
                row[o + 1] = (acc[1] * 255.0 + 0.5) as u8;
                row[o + 2] = (acc[2] * 255.0 + 0.5) as u8;
                row[o + 3] = (acc[3] * 255.0 + 0.5) as u8;
            }
        });
}

/// Straight-alpha "source over" with a separable blend mode (W3C compositing).
#[inline]
pub fn blend_over(b: [f32; 4], s: [f32; 3], sa: f32, mode: BlendMode) -> [f32; 4] {
    let ba = b[3];
    let oa = sa + ba * (1.0 - sa);
    if oa <= 0.0 {
        return [0.0; 4];
    }
    let mut o = [0f32; 4];
    for c in 0..3 {
        let mixed = if mode == BlendMode::Normal {
            s[c]
        } else {
            (1.0 - ba) * s[c] + ba * mode.mix(b[c], s[c])
        };
        o[c] = ((mixed * sa + b[c] * ba * (1.0 - sa)) / oa).clamp(0.0, 1.0);
    }
    o[3] = oa;
    o
}

/// Paint a straight-alpha colour over a pixel with coverage `a` (0..1).
#[inline]
pub fn paint_over(dst: [u8; 4], src: [u8; 4], a: f32) -> [u8; 4] {
    let sa = a * src[3] as f32 / 255.0;
    if sa <= 0.0 {
        return dst;
    }
    let b = [
        dst[0] as f32 / 255.0,
        dst[1] as f32 / 255.0,
        dst[2] as f32 / 255.0,
        dst[3] as f32 / 255.0,
    ];
    let s = [
        src[0] as f32 / 255.0,
        src[1] as f32 / 255.0,
        src[2] as f32 / 255.0,
    ];
    let o = blend_over(b, s, sa, BlendMode::Normal);
    [
        (o[0] * 255.0 + 0.5) as u8,
        (o[1] * 255.0 + 0.5) as u8,
        (o[2] * 255.0 + 0.5) as u8,
        (o[3] * 255.0 + 0.5) as u8,
    ]
}

/// Linear interpolation of every channel, alpha included ("overwrite" painting).
#[inline]
pub fn lerp_px(dst: [u8; 4], src: [u8; 4], a: f32) -> [u8; 4] {
    let mut o = [0u8; 4];
    for c in 0..4 {
        o[c] = (dst[c] as f32 + (src[c] as f32 - dst[c] as f32) * a + 0.5) as u8;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_normal_over_transparent() {
        let mut a = RgbaImage::new(2, 1);
        a.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let mut b = RgbaImage::new(2, 1);
        b.put_pixel(0, 0, image::Rgba([0, 0, 255, 128]));
        b.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        let mut st = DocState::new(Layer::new("a", a));
        st.layers.push(Layer::new("b", b));
        let f = st.flatten();
        let p0 = f.get_pixel(0, 0).0;
        assert_eq!(p0[3], 255);
        assert!(p0[0] > 120 && p0[0] < 135 && p0[2] > 120 && p0[2] < 135);
        assert_eq!(f.get_pixel(1, 0).0, [0, 255, 0, 255]);
    }

    #[test]
    fn flatten_keeps_colour_under_zero_alpha() {
        let a = RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 0]));
        assert_eq!(
            DocState::new(Layer::new("a", a))
                .flatten()
                .get_pixel(0, 0)
                .0,
            [10, 20, 30, 0]
        );
    }

    /// The short cuts give exactly what working out every pixel gives.
    #[test]
    fn the_bottom_layer_comes_through_unchanged() {
        let img = RgbaImage::from_fn(256, 8, |x, y| {
            image::Rgba([x as u8, 255 - x as u8, (y * 30) as u8, (x * 7) as u8])
        });
        let mut st = DocState::new(Layer::new("a", img.clone()));
        assert_eq!(st.flatten(), img);
        let mut top = RgbaImage::new(256, 8);
        top.put_pixel(9, 3, image::Rgba([1, 2, 3, 255]));
        st.layers.push(Layer::new("b", top));
        let mut want = img;
        want.put_pixel(9, 3, image::Rgba([1, 2, 3, 255]));
        assert_eq!(st.flatten(), want);
        // Only the region asked for is touched.
        let mut out = RgbaImage::new(256, 8);
        composite_region(&st.layers, &mut out, 9, 3, 11, 4);
        assert_eq!(out.get_pixel(9, 3).0, [1, 2, 3, 255]);
        assert_eq!(out.get_pixel(10, 3), want.get_pixel(10, 3));
        assert_eq!(out.get_pixel(8, 3).0, [0; 4]);
    }

    #[test]
    fn multiply_halves() {
        assert!((BlendMode::Multiply.mix(0.5, 0.5) - 0.25).abs() < 1e-6);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    /// `cargo test --release -- --ignored bench --nocapture`
    #[test]
    #[ignore]
    fn bench_4096() {
        let img = RgbaImage::from_pixel(4096, 4096, image::Rgba([10, 200, 30, 255]));
        let mut st = DocState::new(Layer::new("a", img.clone()));
        st.layers.push(Layer::new(
            "b",
            RgbaImage::from_pixel(4096, 4096, image::Rgba([200, 0, 0, 100])),
        ));
        let mut out = RgbaImage::new(4096, 4096);
        let t = Instant::now();
        composite_region(&st.layers, &mut out, 0, 0, 4096, 4096);
        eprintln!("full composite of 2 layers: {:?}", t.elapsed());
        let t = Instant::now();
        composite_region(&st.layers, &mut out, 1000, 1000, 1100, 1100);
        eprintln!("100x100 dirty composite: {:?}", t.elapsed());
        let t = Instant::now();
        let before = std::sync::Arc::new(img);
        let mut layer = (*before).clone();
        let shape = crate::paint::BrushShape {
            size: 50.0,
            hardness: 0.7,
            antialias: true,
        };
        let mut s = crate::paint::Stroke::new(
            before,
            crate::paint::Ink::Color([0, 0, 0, 255]),
            shape,
            false,
        );
        for i in 0..200 {
            s.to(&mut layer, None, 500.0 + i as f32 * 10.0, 1000.0);
        }
        eprintln!(
            "2000 px brush stroke (incl. stroke setup): {:?}",
            t.elapsed()
        );
        let before = layer.clone();
        let t = Instant::now();
        crate::paint::gradient(
            &before,
            &mut layer,
            None,
            (0.0, 0.0),
            (4096.0, 4096.0),
            Default::default(),
            crate::paint::GradientInk::Colors([0, 0, 0, 255], [255; 4]),
        );
        eprintln!("gradient over everything: {:?}", t.elapsed());
        st.layers.truncate(1);
        let t = Instant::now();
        composite_region(&st.layers, &mut out, 0, 0, 4096, 4096);
        eprintln!("full composite of 1 layer: {:?}", t.elapsed());
        let ctx = eframe::egui::Context::default();
        let mut doc = crate::doc::Doc::new(st, "a".into(), "New");
        let t = Instant::now();
        doc.texture(&ctx);
        eprintln!("whole canvas redrawn: {:?}", t.elapsed());
        let t = Instant::now();
        doc.update_thumbs(&ctx);
        eprintln!("thumbnails after opening: {:?}", t.elapsed());
        doc.state.active_pixels_mut();
        doc.thumbs_dirty = true;
        let t = Instant::now();
        doc.update_thumbs(&ctx);
        eprintln!("thumbnails, same pixels: {:?}", t.elapsed());
        let small = crate::selection::Mask::rect(4096, 4096, 100, 100, 600, 600);
        let t = Instant::now();
        let o = small.offset(5, 5).outline();
        eprintln!("moved selection: {:?} ({} segs)", t.elapsed(), o.len());
        let t = Instant::now();
        let m = crate::selection::Mask::rect(4096, 4096, 100, 100, 3000, 3000);
        let o = m.outline();
        eprintln!("outline of 4096 mask: {:?} ({} segs)", t.elapsed(), o.len());
    }
}
