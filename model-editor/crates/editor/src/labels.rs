//! `labelList` labels as TPF3 shows them: text laid out on the label's own
//! rectangle in the model, so it sits on the board in 3D, in perspective, behind
//! whatever is in front of it, lit by the sun (or glowing when `EMISSIVE`).
//!
//! Each label is turned into a small texture (white text, coverage in alpha) and
//! a quad in the label's plane. The preview tints it with the label's colour.
//!
//! Rules, from the TPF2 and TPF3 wikis (`mdl` resource type, Model Editor pages):
//! - `transf` is the lower-left corner; text runs along local +X, up is +Y.
//! - `size = { w, h }`; the height also sets the font size. `nLines` > 1 splits
//!   the height into that many lines.
//! - `alignment` LEFT / CENTER / RIGHT, `verticalAlignment` BOTTOM / CENTER / TOP.
//! - `fitting`: NONE lets text run past the edge, CUT stops it at the edge,
//!   SCALE squeezes it sideways until it fits.
//! - `filter`: NUMBER keeps only digits; CUSTOM looks for `params.expr` (a regular
//!   expression) and shows `params.replace`, filled in from the match, instead of
//!   the whole text. Without a match the label is empty.
//! - Fonts: the game ships Lato (and Noto); the preview always uses Lato.

use ab_glyph::{Font, FontRef, PxScale, PxScaleFont, ScaleFont};
use serde::{Deserialize, Serialize};
use tpf3_formats::scene::Label;
use tpf3_formats::texture::Rgba;

static LATO: &[u8] = include_bytes!("../assets/fonts/Lato-Regular.ttf");

/// Texture pixels per line of text.
const LINE_PX: f32 = 96.0;
/// Widest texture made for one label.
const MAX_PX: f32 = 4096.0;
/// Transparent border round the text, in pixels, so mipmaps don't bleed.
const PAD: u32 = 2;

/// Demo text for each label type, like the official editor's Config options.
/// Saved with the view settings; never written to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelTexts {
    pub line_name: String,
    pub next_stop: String,
    pub station_name: String,
    pub name: String,
    pub company_name: String,
    pub custom: String,
}

impl Default for LabelTexts {
    fn default() -> Self {
        LabelTexts {
            // Letters and digits, as many buses have a label for each.
            line_name: "N12".into(),
            next_stop: "Central Station".into(),
            station_name: "Market Square".into(),
            name: "Vehicle 1".into(),
            company_name: "Transport Co.".into(),
            custom: "Custom text".into(),
        }
    }
}

impl LabelTexts {
    /// Every label type with its friendly name and text, in the order shown.
    pub fn fields(&mut self) -> [(&'static str, &'static str, &mut String); 6] {
        [
            ("LINE_NAME", "Line", &mut self.line_name),
            ("NEXT_STOP", "Next stop", &mut self.next_stop),
            ("STATION_NAME", "Station", &mut self.station_name),
            ("NAME", "Vehicle name", &mut self.name),
            ("COMPANY_NAME", "Company", &mut self.company_name),
            ("CUSTOM", "Custom", &mut self.custom),
        ]
    }

    fn raw(&self, kind: &str) -> &str {
        match kind {
            "LINE_NAME" => &self.line_name,
            "NEXT_STOP" => &self.next_stop,
            "STATION_NAME" => &self.station_name,
            "NAME" => &self.name,
            "COMPANY_NAME" => &self.company_name,
            "CUSTOM" => &self.custom,
            _ => "",
        }
    }

    /// The text a label shows, after its filter.
    pub fn text_for(&self, l: &Label) -> String {
        apply_filter(l, self.raw(&l.kind))
    }
}

/// A label's `filter`. A CUSTOM filter whose expression doesn't compile leaves
/// the text as it is.
pub fn apply_filter(l: &Label, text: &str) -> String {
    match l.filter.as_str() {
        "NUMBER" => text.chars().filter(|c| c.is_ascii_digit()).collect(),
        "CUSTOM" => {
            let Some(expr) = &l.filter_expr else {
                return text.to_string();
            };
            let Ok(re) = regex_lite::Regex::new(expr) else {
                return text.to_string();
            };
            // Lua-style `\1` back-references become `${1}`.
            let rep = l.filter_replace.clone().unwrap_or_default();
            let mut out = String::new();
            let mut chars = rep.chars().peekable();
            while let Some(c) = chars.next() {
                match (c, chars.peek()) {
                    ('\\', Some(d)) if d.is_ascii_digit() => {
                        out.push_str(&format!("${{{d}}}"));
                        chars.next();
                    }
                    ('$', _) => out.push_str("$$"),
                    _ => out.push(c),
                }
            }
            let mut shown = String::new();
            if let Some(found) = re.captures(text) {
                found.expand(&out, &mut shown);
            }
            shown
        }
        _ => text.to_string(),
    }
}

/// A label ready for the GPU: its picture and where it goes.
pub struct LabelImage {
    /// White text, coverage in alpha. Top row first.
    pub image: Rgba,
    /// The quad in the label's plane, in metres from its lower-left corner:
    /// (left, bottom, right, top).
    pub quad: [f32; 4],
}

fn font() -> FontRef<'static> {
    FontRef::try_from_slice(LATO).expect("bundled Lato font")
}

/// Width of `s` in pixels at `scale`, kerning included.
fn width_px(f: &PxScaleFont<&FontRef<'_>>, s: &str) -> f32 {
    let mut w = 0.0;
    let mut prev = None;
    for c in s.chars() {
        let g = f.glyph_id(c);
        if let Some(p) = prev {
            w += f.kern(p, g);
        }
        w += f.h_advance(g);
        prev = Some(g);
    }
    w
}

/// Split `text` into at most `n` lines no wider than `max_px`, by words. What
/// doesn't fit goes on the last line.
fn wrap(f: &PxScaleFont<&FontRef<'_>>, text: &str, n: usize, max_px: f32) -> Vec<String> {
    if n <= 1 {
        return vec![text.to_string()];
    }
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let try_line = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if cur.is_empty() || width_px(f, &try_line) <= max_px || lines.len() + 1 >= n {
            cur = try_line;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        }
    }
    lines.push(cur);
    lines
}

/// Lay out and draw one label's text. None when there's nothing to show.
pub fn render(l: &Label, text: &str) -> Option<LabelImage> {
    let (w, h) = (l.size[0], l.size[1]);
    if text.trim().is_empty() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let n = l.lines.max(1) as usize;
    let line_m = h / n as f32;
    // Measuring is done at LINE_PX pixels per line: `m` turns those into metres.
    let m = line_m / LINE_PX;
    let font = font();
    let base = font.as_scaled(PxScale::from(LINE_PX));
    let lines = wrap(&base, text, n, w / m);
    // Per line: its text, width in metres and sideways squeeze.
    let laid: Vec<(String, f32, f32)> = lines
        .into_iter()
        .map(|s| {
            let wm = width_px(&base, &s) * m;
            let sx = if l.fitting == "SCALE" && wm > w {
                w / wm
            } else {
                1.0
            };
            (s, wm * sx, sx)
        })
        .collect();
    // Text block, in metres from the lower-left corner.
    let block_h = laid.len() as f32 * line_m;
    let block_bottom = match l.valign {
        -1 => 0.0,
        1 => h - block_h,
        _ => (h - block_h) * 0.5,
    };
    let line_x = |wm: f32| -> f32 {
        match l.align {
            -1 => 0.0,
            1 => w - wm,
            _ => (w - wm) * 0.5,
        }
    };
    // The quad: the label's rectangle, grown to fit text that runs past it.
    let mut q = [0.0f32, 0.0, w, h];
    if l.fitting != "CUT" {
        for (_, wm, _) in &laid {
            let x0 = line_x(*wm);
            q[0] = q[0].min(x0);
            q[2] = q[2].max(x0 + wm);
        }
        q[1] = q[1].min(block_bottom);
        q[3] = q[3].max(block_bottom + block_h);
    }
    // Texture pixels per metre.
    let k = (LINE_PX / line_m).min(MAX_PX / (q[2] - q[0]).max(1e-6));
    let scale_px = line_m * k;
    let tw = ((q[2] - q[0]) * k).ceil() as u32 + PAD * 2;
    let th = ((q[3] - q[1]) * k).ceil() as u32 + PAD * 2;
    if tw < 3 || th < 3 {
        return None;
    }
    let mut alpha = vec![0u8; (tw * th) as usize];
    // Metres in the label → texture pixels (y down from the top).
    let to_px = |x: f32, y: f32| (PAD as f32 + (x - q[0]) * k, PAD as f32 + (q[3] - y) * k);
    // CUT: nothing past the label's own rectangle.
    let (clip_x0, clip_x1) = (to_px(0.0, 0.0).0, to_px(w, 0.0).0);
    let cut = l.fitting == "CUT";
    for (i, (s, wm, sx)) in laid.iter().enumerate() {
        let f = font.as_scaled(PxScale {
            x: scale_px * sx,
            y: scale_px,
        });
        // Line i counts from the top of the block.
        let top = block_bottom + block_h - i as f32 * line_m;
        let (mut x, y_top) = to_px(line_x(*wm), top);
        let baseline = y_top + f.ascent();
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                x += f.kern(p, id);
            }
            let g = id.with_scale_and_position(f.scale(), ab_glyph::point(x, baseline));
            x += f.h_advance(id);
            prev = Some(id);
            let Some(o) = font.outline_glyph(g) else {
                continue;
            };
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| {
                let px = b.min.x + gx as f32;
                let py = b.min.y + gy as f32;
                if cut && (px < clip_x0 || px >= clip_x1) {
                    return;
                }
                if px < 0.0 || py < 0.0 || px >= tw as f32 || py >= th as f32 {
                    return;
                }
                let i = py as usize * tw as usize + px as usize;
                let a = (cov.clamp(0.0, 1.0) * 255.0) as u8;
                alpha[i] = alpha[i].saturating_add(a);
            });
        }
    }
    let mut pixels = Vec::with_capacity(alpha.len() * 4);
    for a in alpha {
        pixels.extend_from_slice(&[255, 255, 255, a]);
    }
    // The quad matches the texture, border included.
    let pad_m = PAD as f32 / k;
    let quad = [
        q[0] - pad_m,
        q[3] - (th as f32 / k) + pad_m,
        q[0] - pad_m + tw as f32 / k,
        q[3] + pad_m,
    ];
    Some(LabelImage {
        image: Rgba {
            width: tw,
            height: th,
            pixels,
        },
        quad,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(fitting: &str, align: i8) -> Label {
        Label {
            node: None,
            transf: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
            size: [1.0, 0.2],
            kind: "NEXT_STOP".into(),
            color: [1.0; 3],
            alpha: 1.0,
            emissive: true,
            align,
            valign: 0,
            fitting: fitting.into(),
            lines: 1,
            filter: "NONE".into(),
            ..Default::default()
        }
    }

    /// Columns of the image that have any ink.
    fn ink_columns(img: &Rgba) -> (u32, u32) {
        let mut lo = u32::MAX;
        let mut hi = 0;
        for y in 0..img.height {
            for x in 0..img.width {
                if img.pixels[((y * img.width + x) * 4 + 3) as usize] > 40 {
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
        }
        (lo, hi)
    }

    #[test]
    fn long_text_overflows_cuts_or_squeezes() {
        let long = "A very long destination name indeed";
        let none = render(&label("NONE", -1), long).unwrap();
        assert!(
            none.quad[2] > 1.5,
            "NONE runs past the edge: {:?}",
            none.quad
        );
        let cut = render(&label("CUT", -1), long).unwrap();
        assert!(cut.quad[2] < 1.05, "CUT stays inside: {:?}", cut.quad);
        let (_, hi) = ink_columns(&cut.image);
        assert!(hi as f32 <= cut.image.width as f32 - 1.0);
        let scale = render(&label("SCALE", -1), long).unwrap();
        assert!(scale.quad[2] < 1.05, "SCALE squeezes: {:?}", scale.quad);
        let (lo, hi) = ink_columns(&scale.image);
        let used = (hi - lo) as f32 / scale.image.width as f32;
        assert!(used > 0.9, "SCALE fills the width ({used})");
    }

    #[test]
    fn short_text_follows_alignment() {
        let left = render(&label("NONE", -1), "12").unwrap();
        let right = render(&label("NONE", 1), "12").unwrap();
        let (l0, _) = ink_columns(&left.image);
        let (r0, _) = ink_columns(&right.image);
        assert!(r0 > l0 + left.image.width / 2, "{l0} {r0}");
        assert_eq!(
            left.quad, right.quad,
            "short text keeps the label's rectangle"
        );
    }

    #[test]
    fn filters() {
        let mut l = label("NONE", 0);
        l.filter = "NUMBER".into();
        assert_eq!(apply_filter(&l, "Line 12a"), "12");
        l.filter = "CUSTOM".into();
        l.filter_expr = Some(r"^(\w+) .*$".into());
        l.filter_replace = Some(r"\1!".into());
        assert_eq!(apply_filter(&l, "Central Station"), "Central!");
        l.filter_expr = Some("(".into());
        assert_eq!(apply_filter(&l, "Same"), "Same");
    }

    /// The filters of a TPF2 bus: the line's letters on one label, its number on
    /// another.
    #[test]
    fn a_letters_filter_leaves_the_number_out() {
        let mut l = label("SCALE", 0);
        l.filter = "CUSTOM".into();
        l.filter_expr = Some("([a-zA-Z-]*)".into());
        l.filter_replace = Some(r"\1".into());
        assert_eq!(apply_filter(&l, "N12"), "N");
        assert_eq!(apply_filter(&l, "Eastgate 12"), "Eastgate");
        assert_eq!(apply_filter(&l, "12"), "");
        l.kind = "LINE_NAME".into();
        assert_eq!(LabelTexts::default().text_for(&l), "N");

        // Nothing is shown without a match; \0 is the whole match.
        l.filter_expr = Some("[[:alpha:]]+".into());
        l.filter_replace = Some(r"<\0>".into());
        assert_eq!(apply_filter(&l, "12"), "");
        assert_eq!(apply_filter(&l, "12 North"), "<North>");
    }

    #[test]
    fn several_lines_wrap() {
        let mut l = label("NONE", 0);
        l.lines = 2;
        l.size = [0.6, 0.4];
        let img = render(&l, "Central Station").unwrap();
        // Two lines fit in the label's own rectangle.
        assert!(img.quad[2] < 0.7, "{:?}", img.quad);
    }
}
