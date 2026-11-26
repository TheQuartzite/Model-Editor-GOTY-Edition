//! Colour adjustments and channel operations.

use image::RgbaImage;
use rayon::prelude::*;

use crate::selection::Mask;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adjustment {
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
    },
    BrightnessContrast {
        brightness: f32,
        contrast: f32,
    },
    Levels {
        in_black: u8,
        in_white: u8,
        gamma: f32,
        out_black: u8,
        out_white: u8,
    },
    Invert,
    BlackAndWhite,
}

impl Adjustment {
    pub fn name(&self) -> &'static str {
        match self {
            Adjustment::HueSaturation { .. } => "Hue / Saturation",
            Adjustment::BrightnessContrast { .. } => "Brightness / Contrast",
            Adjustment::Levels { .. } => "Levels",
            Adjustment::Invert => "Invert Colors",
            Adjustment::BlackAndWhite => "Black and White",
        }
    }

    pub fn default_hue_sat() -> Self {
        Adjustment::HueSaturation {
            hue: 0.0,
            saturation: 100.0,
            lightness: 0.0,
        }
    }
    pub fn default_bc() -> Self {
        Adjustment::BrightnessContrast {
            brightness: 0.0,
            contrast: 0.0,
        }
    }
    pub fn default_levels() -> Self {
        Adjustment::Levels {
            in_black: 0,
            in_white: 255,
            gamma: 1.0,
            out_black: 0,
            out_white: 255,
        }
    }

    /// Build a lookup table for adjustments that act on each channel alone.
    fn lut(&self) -> Option<[u8; 256]> {
        let mut t = [0u8; 256];
        match *self {
            Adjustment::BrightnessContrast {
                brightness,
                contrast,
            } => {
                // brightness and contrast are -100..100.
                let c = (contrast / 100.0).clamp(-1.0, 1.0);
                let factor = if c >= 0.0 {
                    1.0 / (1.0 - c * 0.99)
                } else {
                    1.0 + c
                };
                for (i, v) in t.iter_mut().enumerate() {
                    let x = i as f32 / 255.0 + brightness / 200.0;
                    let y = (x - 0.5) * factor + 0.5;
                    *v = (y.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
            Adjustment::Levels {
                in_black,
                in_white,
                gamma,
                out_black,
                out_white,
            } => {
                let lo = in_black as f32;
                let hi = (in_white as f32).max(lo + 1.0);
                for (i, v) in t.iter_mut().enumerate() {
                    let x = ((i as f32 - lo) / (hi - lo)).clamp(0.0, 1.0);
                    let x = x.powf(1.0 / gamma.max(0.01));
                    let y = out_black as f32 + x * (out_white as f32 - out_black as f32);
                    *v = (y.clamp(0.0, 255.0) + 0.5) as u8;
                }
            }
            Adjustment::Invert => {
                for (i, v) in t.iter_mut().enumerate() {
                    *v = 255 - i as u8;
                }
            }
            _ => return None,
        }
        Some(t)
    }

    /// Whether this adjustment makes sense on one channel alone
    /// (used when the canvas is showing a single channel).
    pub fn per_channel(&self) -> bool {
        self.lut().is_some()
    }

    fn apply_px(&self, p: [u8; 4], lut: &Option<[u8; 256]>, channels: [bool; 4]) -> [u8; 4] {
        if let Some(t) = lut {
            let mut o = p;
            for c in 0..4 {
                if channels[c] {
                    o[c] = t[p[c] as usize];
                }
            }
            return o;
        }
        match *self {
            Adjustment::BlackAndWhite => {
                let l = luma(p);
                [l, l, l, p[3]]
            }
            Adjustment::HueSaturation {
                hue,
                saturation,
                lightness,
            } => {
                let (h, s, l) = rgb_to_hsl(p[0], p[1], p[2]);
                let h = (h + hue / 360.0).rem_euclid(1.0);
                let s = (s * saturation / 100.0).clamp(0.0, 1.0);
                let l = if lightness >= 0.0 {
                    l + (1.0 - l) * lightness / 100.0
                } else {
                    l * (1.0 + lightness / 100.0)
                };
                let (r, g, b) = hsl_to_rgb(h, s, l.clamp(0.0, 1.0));
                [r, g, b, p[3]]
            }
            _ => p,
        }
    }
}

/// Rec. 601 luma, what most editors use for "black and white".
#[inline]
pub fn luma(p: [u8; 4]) -> u8 {
    (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32 + 0.5) as u8
}

/// Apply `adj` from `src` into `dst`, only inside the selection, and only to
/// the chosen channels (for per-channel adjustments; RGB-only otherwise).
pub fn apply(
    adj: &Adjustment,
    src: &RgbaImage,
    dst: &mut RgbaImage,
    sel: Option<&Mask>,
    channels: [bool; 4],
) {
    let lut = adj.lut();
    let w = src.width() as usize;
    let s = src.as_raw();
    dst.as_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let i = x * 4;
                let si = y * w * 4 + i;
                let orig = [s[si], s[si + 1], s[si + 2], s[si + 3]];
                let k = sel.map_or(255, |m| m.data[y * w + x]);
                if k == 0 {
                    row[i..i + 4].copy_from_slice(&orig);
                    continue;
                }
                let new = adj.apply_px(orig, &lut, channels);
                let out = if k == 255 {
                    new
                } else {
                    crate::document::lerp_px(orig, new, k as f32 / 255.0)
                };
                row[i..i + 4].copy_from_slice(&out);
            }
        });
}

pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0 + 0.5) as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

// ---------------------------------------------------------------- channels

pub const CHANNEL_NAMES: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

/// What a channel operation does to the active layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChannelOp {
    Copy {
        from: usize,
        to: usize,
    },
    Swap {
        a: usize,
        b: usize,
    },
    Invert(usize),
    Fill {
        ch: usize,
        value: u8,
    },
    /// Put the greyscale (luma) of the RGB into a channel, e.g. to build an alpha mask.
    FromLuma(usize),
}

impl ChannelOp {
    pub fn label(&self) -> String {
        match *self {
            ChannelOp::Copy { from, to } => {
                format!("Copy {} to {}", CHANNEL_NAMES[from], CHANNEL_NAMES[to])
            }
            ChannelOp::Swap { a, b } => {
                format!("Swap {} and {}", CHANNEL_NAMES[a], CHANNEL_NAMES[b])
            }
            ChannelOp::Invert(c) => format!("Invert {}", CHANNEL_NAMES[c]),
            ChannelOp::Fill { ch, value } => format!("Fill {} with {}", CHANNEL_NAMES[ch], value),
            ChannelOp::FromLuma(c) => format!("Greyscale to {}", CHANNEL_NAMES[c]),
        }
    }
}

pub fn channel_op(op: ChannelOp, img: &mut RgbaImage, sel: Option<&Mask>) {
    let w = img.width() as usize;
    img.as_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let k = sel.map_or(255, |m| m.data[y * w + x]);
                if k == 0 {
                    continue;
                }
                let i = x * 4;
                let p = [row[i], row[i + 1], row[i + 2], row[i + 3]];
                let mut n = p;
                match op {
                    ChannelOp::Copy { from, to } => n[to] = p[from],
                    ChannelOp::Swap { a, b } => {
                        n[a] = p[b];
                        n[b] = p[a];
                    }
                    ChannelOp::Invert(c) => n[c] = 255 - p[c],
                    ChannelOp::Fill { ch, value } => n[ch] = value,
                    ChannelOp::FromLuma(c) => n[c] = luma(p),
                }
                let out = if k == 255 {
                    n
                } else {
                    crate::document::lerp_px(p, n, k as f32 / 255.0)
                };
                row[i..i + 4].copy_from_slice(&out);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_roundtrip() {
        for &(r, g, b) in &[(255, 0, 0), (12, 200, 99), (128, 128, 128), (0, 0, 0)] {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            let (r2, g2, b2) = hsl_to_rgb(h, s, l);
            assert!((r as i32 - r2 as i32).abs() <= 1);
            assert!((g as i32 - g2 as i32).abs() <= 1);
            assert!((b as i32 - b2 as i32).abs() <= 1);
        }
    }

    #[test]
    fn invert_alpha_only() {
        let src = RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 40]));
        let mut dst = src.clone();
        apply(
            &Adjustment::Invert,
            &src,
            &mut dst,
            None,
            [false, false, false, true],
        );
        assert_eq!(dst.get_pixel(0, 0).0, [10, 20, 30, 215]);
    }

    #[test]
    fn swap_channels() {
        let mut img = RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 4]));
        channel_op(ChannelOp::Swap { a: 0, b: 3 }, &mut img, None);
        assert_eq!(img.get_pixel(0, 0).0, [4, 2, 3, 1]);
    }
}
