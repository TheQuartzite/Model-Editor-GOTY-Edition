//! Pixel operations used by the painting tools: brush strokes, fills,
//! gradients, and moving pixels.
//!
//! Strokes are drawn against a copy of the layer from before the stroke
//! started, with a per-pixel coverage buffer, so overlapping dabs in one
//! stroke never build up darker than the brush colour (like Paint.NET).

use image::RgbaImage;

use crate::document::{lerp_px, paint_over};
use crate::selection::Mask;

/// What a stroke writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    /// Normal painting: colour over what is there.
    Color([u8; 4]),
    /// Replace pixels (alpha included) instead of blending over them.
    Overwrite([u8; 4]),
    /// Lower alpha towards zero; colour is left alone.
    Erase,
    /// Write one channel only (0..=3) towards a value. Used when the canvas
    /// shows a single channel such as alpha.
    Channel { ch: usize, value: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushShape {
    /// Diameter in pixels.
    pub size: f32,
    /// 0..1, how much of the radius is fully solid.
    pub hardness: f32,
    pub antialias: bool,
}

pub struct Stroke {
    pub before: std::sync::Arc<RgbaImage>,
    /// Max coverage reached so far at each pixel, 0..1.
    coverage: Vec<f32>,
    pub ink: Ink,
    pub shape: BrushShape,
    /// Pencil: hard 1-pixel dots with no antialiasing.
    pub pencil: bool,
    last: Option<(f32, f32)>,
    /// Region touched since the last call to `take_dirty`, exclusive end.
    dirty: Option<(u32, u32, u32, u32)>,
}

impl Stroke {
    pub fn new(
        before: std::sync::Arc<RgbaImage>,
        ink: Ink,
        shape: BrushShape,
        pencil: bool,
    ) -> Self {
        let n = (before.width() * before.height()) as usize;
        Stroke {
            before,
            coverage: vec![0.0; n],
            ink,
            shape,
            pencil,
            last: None,
            dirty: None,
        }
    }

    pub fn take_dirty(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.dirty.take()
    }

    fn mark(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        self.dirty = Some(match self.dirty {
            None => (x0, y0, x1, y1),
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
        });
    }

    /// Continue the stroke to (x, y) in image coordinates.
    pub fn to(&mut self, layer: &mut RgbaImage, sel: Option<&Mask>, x: f32, y: f32) {
        let from = self.last.unwrap_or((x, y));
        self.last = Some((x, y));
        if self.pencil {
            // Bresenham between pixel centres so lines have no gaps.
            let (mut x0, mut y0) = (from.0.floor() as i64, from.1.floor() as i64);
            let (x1, y1) = (x.floor() as i64, y.floor() as i64);
            let dx = (x1 - x0).abs();
            let dy = -(y1 - y0).abs();
            let sx = if x0 < x1 { 1 } else { -1 };
            let sy = if y0 < y1 { 1 } else { -1 };
            let mut err = dx + dy;
            loop {
                self.dab_pixel(layer, sel, x0, y0);
                if x0 == x1 && y0 == y1 {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy {
                    err += dy;
                    x0 += sx;
                }
                if e2 <= dx {
                    err += dx;
                    y0 += sy;
                }
            }
            return;
        }
        let r = (self.shape.size / 2.0).max(0.5);
        let spacing = (r * 0.25).max(0.5);
        let (dx, dy) = (x - from.0, y - from.1);
        let dist = (dx * dx + dy * dy).sqrt();
        let steps = (dist / spacing).ceil().max(1.0) as usize;
        let start = if self.last == Some(from) && dist == 0.0 {
            0
        } else {
            1
        };
        for i in start.min(steps)..=steps {
            let t = i as f32 / steps as f32;
            self.dab(layer, sel, from.0 + dx * t, from.1 + dy * t);
        }
    }

    fn dab_pixel(&mut self, layer: &mut RgbaImage, sel: Option<&Mask>, x: i64, y: i64) {
        let (w, h) = layer.dimensions();
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            return;
        }
        let (x, y) = (x as u32, y as u32);
        self.apply(layer, sel, x, y, 1.0);
        self.mark(x, y, x + 1, y + 1);
    }

    fn dab(&mut self, layer: &mut RgbaImage, sel: Option<&Mask>, cx: f32, cy: f32) {
        let (w, h) = layer.dimensions();
        let r = (self.shape.size / 2.0).max(0.5);
        let x0 = ((cx - r - 1.0).floor().max(0.0)) as u32;
        let y0 = ((cy - r - 1.0).floor().max(0.0)) as u32;
        let x1 = ((cx + r + 1.0).ceil().min(w as f32)) as u32;
        let y1 = ((cy + r + 1.0).ceil().min(h as f32)) as u32;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let hard_r = r * self.shape.hardness.clamp(0.0, 1.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let cov = if self.shape.hardness >= 0.999 {
                    if self.shape.antialias {
                        (r - d + 0.5).clamp(0.0, 1.0)
                    } else if d <= r {
                        1.0
                    } else {
                        0.0
                    }
                } else if d <= hard_r {
                    1.0
                } else if d >= r {
                    0.0
                } else {
                    // Smooth falloff from the solid core to the edge.
                    let t = (d - hard_r) / (r - hard_r);
                    1.0 - t * t * (3.0 - 2.0 * t)
                };
                if cov > 0.0 {
                    self.apply(layer, sel, x, y, cov);
                }
            }
        }
        self.mark(x0, y0, x1, y1);
    }

    fn apply(&mut self, layer: &mut RgbaImage, sel: Option<&Mask>, x: u32, y: u32, cov: f32) {
        let w = layer.width();
        let i = (y * w + x) as usize;
        let cov = cov * sel.map_or(1.0, |m| m.data[i] as f32 / 255.0);
        if cov <= self.coverage[i] {
            return;
        }
        self.coverage[i] = cov;
        let base = self.before.get_pixel(x, y).0;
        let out = match self.ink {
            Ink::Color(c) => paint_over(base, c, cov),
            Ink::Overwrite(c) => lerp_px(base, c, cov),
            Ink::Erase => {
                let mut p = base;
                p[3] = (base[3] as f32 * (1.0 - cov) + 0.5) as u8;
                p
            }
            Ink::Channel { ch, value } => {
                let mut p = base;
                p[ch] = (base[ch] as f32 + (value as f32 - base[ch] as f32) * cov + 0.5) as u8;
                p
            }
        };
        layer.put_pixel(x, y, image::Rgba(out));
    }
}

/// Fill the masked area of `layer` with `ink` (bucket fill, fill selection).
pub fn fill_mask(layer: &mut RgbaImage, mask: &Mask, sel: Option<&Mask>, ink: Ink) {
    for (i, p) in layer.pixels_mut().enumerate() {
        let k = mask.data[i] as f32 / 255.0 * sel.map_or(1.0, |m| m.data[i] as f32 / 255.0);
        if k <= 0.0 {
            continue;
        }
        p.0 = match ink {
            Ink::Color(c) => paint_over(p.0, c, k),
            Ink::Overwrite(c) => lerp_px(p.0, c, k),
            Ink::Erase => {
                let mut q = p.0;
                q[3] = (q[3] as f32 * (1.0 - k) + 0.5) as u8;
                q
            }
            Ink::Channel { ch, value } => {
                let mut q = p.0;
                q[ch] = (q[ch] as f32 + (value as f32 - q[ch] as f32) * k + 0.5) as u8;
                q
            }
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum GradientShape {
    #[default]
    Linear,
    Reflected,
    Radial,
}

impl GradientShape {
    pub const ALL: [GradientShape; 3] = [
        GradientShape::Linear,
        GradientShape::Reflected,
        GradientShape::Radial,
    ];
    pub fn name(self) -> &'static str {
        match self {
            GradientShape::Linear => "Linear",
            GradientShape::Reflected => "Reflected",
            GradientShape::Radial => "Radial",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientInk {
    /// Blend from one colour to another.
    Colors([u8; 4], [u8; 4]),
    /// Fade the layer's alpha from opaque to transparent.
    Transparency,
    /// Ramp one channel from 255 to 0.
    Channel(usize),
}

/// Draw a gradient from `before` into `layer` between two points.
pub fn gradient(
    before: &RgbaImage,
    layer: &mut RgbaImage,
    sel: Option<&Mask>,
    a: (f32, f32),
    b: (f32, f32),
    shape: GradientShape,
    ink: GradientInk,
) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = (dx * dx + dy * dy).max(1e-6);
    let len = len2.sqrt();
    let w = layer.width();
    for (i, p) in layer.pixels_mut().enumerate() {
        let k = sel.map_or(1.0, |m| m.data[i] as f32 / 255.0);
        let base = before.as_raw()[i * 4..i * 4 + 4].try_into().unwrap();
        if k <= 0.0 {
            p.0 = base;
            continue;
        }
        let x = (i as u32 % w) as f32 + 0.5;
        let y = (i as u32 / w) as f32 + 0.5;
        let t = match shape {
            GradientShape::Linear => ((x - a.0) * dx + (y - a.1) * dy) / len2,
            GradientShape::Reflected => (((x - a.0) * dx + (y - a.1) * dy) / len2).abs(),
            GradientShape::Radial => ((x - a.0).powi(2) + (y - a.1).powi(2)).sqrt() / len,
        }
        .clamp(0.0, 1.0);
        let new: [u8; 4] = match ink {
            GradientInk::Colors(c0, c1) => {
                let c = lerp_px(c0, c1, t);
                paint_over(base, c, 1.0)
            }
            GradientInk::Transparency => {
                let mut q = base;
                q[3] = (base[3] as f32 * (1.0 - t) + 0.5) as u8;
                q
            }
            GradientInk::Channel(ch) => {
                let mut q = base;
                q[ch] = ((1.0 - t) * 255.0 + 0.5) as u8;
                q
            }
        };
        p.0 = if k >= 1.0 { new } else { lerp_px(base, new, k) };
    }
}

/// Lift the selected pixels out of `before` and place them shifted by
/// (dx, dy). Returns the new layer.
pub fn move_pixels(before: &RgbaImage, sel: Option<&Mask>, dx: i64, dy: i64) -> RgbaImage {
    let (w, h) = before.dimensions();
    let mut out = before.clone();
    let k = |x: u32, y: u32| sel.map_or(255, |m| m.get(x, y)) as f32 / 255.0;
    // Cut: remove the selected part.
    for y in 0..h {
        for x in 0..w {
            let s = k(x, y);
            if s > 0.0 {
                let p = out.get_pixel_mut(x, y);
                if s >= 1.0 {
                    p.0 = [0, 0, 0, 0];
                } else {
                    p.0[3] = (p.0[3] as f32 * (1.0 - s) + 0.5) as u8;
                }
            }
        }
    }
    // Paste: the selected part at the offset.
    for y in 0..h {
        let ny = y as i64 + dy;
        if ny < 0 || ny >= h as i64 {
            continue;
        }
        for x in 0..w {
            let nx = x as i64 + dx;
            if nx < 0 || nx >= w as i64 {
                continue;
            }
            let s = k(x, y);
            if s <= 0.0 {
                continue;
            }
            let src = before.get_pixel(x, y).0;
            let dst = out.get_pixel(nx as u32, ny as u32).0;
            let v = if s >= 1.0 && sel.is_none() {
                src
            } else {
                paint_over(dst, src, s)
            };
            out.put_pixel(nx as u32, ny as u32, image::Rgba(v));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn overlapping_dabs_do_not_build_up() {
        let base = Arc::new(RgbaImage::new(20, 20));
        let mut layer = (*base).clone();
        let shape = BrushShape {
            size: 6.0,
            hardness: 1.0,
            antialias: false,
        };
        let mut s = Stroke::new(base, Ink::Color([255, 0, 0, 128]), shape, false);
        s.to(&mut layer, None, 10.0, 10.0);
        s.to(&mut layer, None, 10.5, 10.0);
        s.to(&mut layer, None, 10.0, 10.0);
        assert_eq!(layer.get_pixel(10, 10).0[3], 128);
    }

    #[test]
    fn pencil_line_has_no_gaps() {
        let base = Arc::new(RgbaImage::new(20, 20));
        let mut layer = (*base).clone();
        let shape = BrushShape {
            size: 1.0,
            hardness: 1.0,
            antialias: false,
        };
        let mut s = Stroke::new(base, Ink::Color([0, 0, 0, 255]), shape, true);
        s.to(&mut layer, None, 0.5, 0.5);
        s.to(&mut layer, None, 10.5, 5.5);
        for x in 0..=10 {
            assert!(
                (0..20).any(|y| layer.get_pixel(x, y).0[3] == 255),
                "gap at x={x}"
            );
        }
    }

    #[test]
    fn erase_keeps_colour() {
        let base = Arc::new(RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255])));
        let mut layer = (*base).clone();
        let shape = BrushShape {
            size: 8.0,
            hardness: 1.0,
            antialias: false,
        };
        let mut s = Stroke::new(base, Ink::Erase, shape, false);
        s.to(&mut layer, None, 2.0, 2.0);
        assert_eq!(layer.get_pixel(2, 2).0, [10, 20, 30, 0]);
    }

    #[test]
    fn move_whole_layer() {
        let mut img = RgbaImage::new(3, 1);
        img.put_pixel(0, 0, image::Rgba([1, 1, 1, 255]));
        let out = move_pixels(&img, None, 2, 0);
        assert_eq!(out.get_pixel(2, 0).0, [1, 1, 1, 255]);
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
    }
}
