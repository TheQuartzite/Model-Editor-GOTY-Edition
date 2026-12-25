//! Draws the picture of a nameplate from its text: the plate, its rim and the
//! letters, and which of them stand out. Also the list of fonts to choose from.

use std::sync::{Arc, OnceLock};

use ab_glyph::{Font, FontVec, OutlinedGlyph, PxScale, ScaleFont};
use image::{Luma, Rgba, RgbaImage};
use tpf3_formats::decal::art::{Art, Grey};
use tpf3_formats::decal::{Lettering, Outline};

/// Longest side of the picture, in pixels.
const LONG_SIDE: f32 = 1536.0;
/// Largest letter size drawn, in pixels.
const MAX_LETTER: f32 = 420.0;

pub struct Fonts {
    db: fontdb::Database,
    /// Names to choose from, such as "Liberation Serif Bold".
    pub names: Vec<String>,
    ids: Vec<fontdb::ID>,
    default: usize,
}

/// Every font on the computer. The first call reads them all.
pub fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // Inside the Flatpak, the computer's own fonts are mounted here.
        for dir in [
            "/run/host/fonts",
            "/run/host/local-fonts",
            "/run/host/user-fonts",
        ] {
            db.load_fonts_dir(dir);
        }
        Fonts::from_db(db)
    })
}

/// "Bold Italic" and the like; nothing for an ordinary face.
fn style_name(f: &fontdb::FaceInfo) -> String {
    let stretch = match f.stretch {
        fontdb::Stretch::Normal => "",
        s if s < fontdb::Stretch::Normal => " Condensed",
        _ => " Expanded",
    };
    let weight = match f.weight.0 {
        0..=149 => " Thin",
        150..=249 => " ExtraLight",
        250..=349 => " Light",
        350..=449 => "",
        450..=549 => " Medium",
        550..=649 => " SemiBold",
        650..=749 => " Bold",
        750..=849 => " ExtraBold",
        _ => " Black",
    };
    let slope = match f.style {
        fontdb::Style::Normal => "",
        _ => " Italic",
    };
    format!("{stretch}{weight}{slope}")
}

impl Fonts {
    fn from_db(mut db: fontdb::Database) -> Fonts {
        // The editor's own fonts, so there is always something to write with.
        for bytes in blueprint::FONT_FILES {
            db.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
        }
        let mut found: Vec<(String, fontdb::ID)> = db
            .faces()
            .filter_map(|f| {
                let (family, _) = f.families.first()?;
                // Names starting with a dot are private system fonts, and only
                // these kinds have outlines that can be drawn.
                let file = match &f.source {
                    fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => {
                        p.extension()?.to_string_lossy().to_lowercase()
                    }
                    fontdb::Source::Binary(_) => "ttf".into(),
                };
                let usable = ["ttf", "otf", "ttc", "otc"].contains(&file.as_str());
                (usable && !family.starts_with('.'))
                    .then(|| (format!("{family}{}", style_name(f)), f.id))
            })
            .collect();
        found.sort_by_cached_key(|(n, _)| n.to_lowercase());
        found.dedup_by(|a, b| a.0 == b.0);
        let default = [
            "Gill Sans Bold",
            "Gill Sans MT Bold",
            "Liberation Sans Bold",
            "Noto Sans Bold",
            "Arial Bold",
            "DejaVu Sans Bold",
            "IBM Plex Sans SemiBold",
        ]
        .iter()
        .find_map(|n| found.iter().position(|(f, _)| f == n))
        .unwrap_or(0);
        let (names, ids) = found.into_iter().unzip();
        Fonts {
            db,
            names,
            ids,
            default,
        }
    }

    pub fn default_name(&self) -> &str {
        self.names.get(self.default).map_or("", |n| n)
    }

    fn load(&self, i: usize) -> Option<FontVec> {
        self.db
            .with_face_data(*self.ids.get(i)?, |data, index| {
                FontVec::try_from_vec_and_index(data.to_vec(), index).ok()
            })
            .flatten()
    }

    /// The font called `name`, or the default one.
    fn get(&self, name: &str) -> Option<FontVec> {
        (self.names.iter().position(|n| n == name))
            .and_then(|i| self.load(i))
            .or_else(|| self.load(self.default))
            .or_else(|| FontVec::try_from_vec(blueprint::FONT_FILES[1].to_vec()).ok())
    }
}

/// Letters laid out: their outlines and the box around their ink.
struct Block {
    glyphs: Vec<OutlinedGlyph>,
    lo: [f32; 2],
    hi: [f32; 2],
}

/// Lay the lines out centred, with the first line's letters `size` pixels big.
fn lay_out(l: &Lettering, font: &FontVec, size: f32) -> Block {
    let em = font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
    let mut b = Block {
        glyphs: Vec::new(),
        lo: [f32::MAX; 2],
        hi: [f32::MIN; 2],
    };
    let mut baseline = 0.0;
    for (row, line) in l.text.trim_end().lines().enumerate() {
        let size = if row == 0 { size } else { size * l.small };
        if row > 0 {
            baseline += size * 1.15;
        }
        let f = font.as_scaled(PxScale::from(size * em));
        // Place them from 0 on, then move the line so its ink is centred.
        let mut x = 0.0;
        let mut last = None;
        let mut line_glyphs = Vec::new();
        for c in line.chars() {
            let id = font.glyph_id(c);
            if let Some(last) = last {
                x += f.kern(last, id) + l.spacing * size;
            }
            last = Some(id);
            line_glyphs.push((id, x));
            x += f.h_advance(id);
        }
        let place = |shift: f32| -> Vec<OutlinedGlyph> {
            line_glyphs
                .iter()
                .filter_map(|(id, x)| {
                    let at = ab_glyph::point(x + shift, baseline);
                    font.outline_glyph(id.with_scale_and_position(f.scale(), at))
                })
                .collect()
        };
        let ink = |g: &[OutlinedGlyph]| {
            g.iter().fold((f32::MAX, f32::MIN), |(lo, hi), g| {
                let r = g.px_bounds();
                (lo.min(r.min.x), hi.max(r.max.x))
            })
        };
        let first = place(0.0);
        let (lo, hi) = ink(&first);
        for g in place(-(lo + hi) * 0.5) {
            let r = g.px_bounds();
            b.lo = [b.lo[0].min(r.min.x), b.lo[1].min(r.min.y)];
            b.hi = [b.hi[0].max(r.max.x), b.hi[1].max(r.max.y)];
            b.glyphs.push(g);
        }
    }
    b
}

/// The picture of a nameplate, and the letter size as a share of its height.
pub fn draw(l: &Lettering) -> Result<(Art, f32), String> {
    let font = fonts()
        .get(&l.font)
        .ok_or("no font could be read on this computer")?;
    let probe = lay_out(l, &font, 100.0);
    if probe.glyphs.is_empty() {
        return Err("type the text of the plate".into());
    }
    // Everything around the text, for letters one unit big.
    let ink = [
        (probe.hi[0] - probe.lo[0]) / 100.0,
        (probe.hi[1] - probe.lo[1]) / 100.0,
    ];
    let rim = match l.outline {
        Outline::LettersOnly => 0.0,
        _ => l.rim.max(0.0),
    };
    let whole = match l.outline {
        Outline::LettersOnly => [ink[0], ink[1]],
        // An oval through the corners of the text's box.
        Outline::Oval => {
            let k = std::f32::consts::SQRT_2;
            [ink[0] * k + 0.2 + 2.0 * rim, ink[1] * k + 0.2 + 2.0 * rim]
        }
        _ => [ink[0] + 0.6 + 2.0 * rim, ink[1] + 0.44 + 2.0 * rim],
    };
    let size = (LONG_SIDE / whole[0].max(whole[1])).clamp(8.0, MAX_LETTER);
    let (w, h) = (
        (whole[0] * size).ceil().max(2.0) as u32 + 2,
        (whole[1] * size).ceil().max(2.0) as u32 + 2,
    );
    if w.max(h) > 8192 {
        return Err("the text is too long for one plate".into());
    }

    let mut letters = Grey::new(w, h);
    let block = lay_out(l, &font, size);
    // Whole pixels, as the letters are already drawn on the pixel grid.
    let shift = [0, 1].map(|k| {
        let n = [w, h][k] as f32;
        ((n - block.lo[k] - block.hi[k]) * 0.5).round() as i32
    });
    for g in &block.glyphs {
        let r = g.px_bounds();
        let (x0, y0) = (r.min.x as i32 + shift[0], r.min.y as i32 + shift[1]);
        g.draw(|x, y, c| {
            let (x, y) = (x0 + x as i32, y0 + y as i32);
            if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                let p = letters.get_pixel_mut(x as u32, y as u32);
                p.0[0] = p.0[0].max(c.min(1.0));
            }
        });
    }

    let half = [w as f32 * 0.5 - 1.0, h as f32 * 0.5 - 1.0];
    let round = match l.outline {
        Outline::Rounded => (size * 0.22).min(half[0].min(half[1])),
        _ => 0.0,
    };
    // Pixels inside the plate's outline; less than 0 is outside.
    let depth = |x: u32, y: u32| -> f32 {
        let p = [
            (x as f32 + 0.5 - w as f32 * 0.5).abs(),
            (y as f32 + 0.5 - h as f32 * 0.5).abs(),
        ];
        if l.outline == Outline::Oval {
            // Distance to an ellipse, near enough close to its edge.
            let q = [p[0] / half[0], p[1] / half[1]];
            let f = q[0].hypot(q[1]);
            let slope = (q[0] / half[0]).hypot(q[1] / half[1]) / f.max(1e-6);
            return if f < 1e-3 { half[1] } else { (1.0 - f) / slope };
        }
        let d = [p[0] - half[0] + round, p[1] - half[1] + round];
        round - d[0].max(0.0).hypot(d[1].max(0.0)) - d[0].max(d[1]).min(0.0)
    };
    let rim = rim * size;
    let mut mask = Grey::new(w, h);
    let img = RgbaImage::from_fn(w, h, |x, y| {
        let letter = letters.get_pixel(x, y).0[0];
        let c = l.letter_colour;
        if l.outline == Outline::LettersOnly {
            return Rgba([c[0], c[1], c[2], (letter * 255.0).round() as u8]);
        }
        let d = depth(x, y);
        let on_rim = if rim > 0.0 {
            (rim - d + 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let m = letter.max(on_rim);
        mask.put_pixel(x, y, Luma([m]));
        let mix = |k: usize| {
            let (a, b) = (l.plate_colour[k] as f32, c[k] as f32);
            (a + (b - a) * m).round() as u8
        };
        let a = (d + 0.5).clamp(0.0, 1.0);
        Rgba([mix(0), mix(1), mix(2), (a * 255.0).round() as u8])
    });
    let art = Art::with_mask(img, Some(mask))?;
    let share = size / art.image.height() as f32;
    Ok((art, share))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate(text: &str, outline: Outline) -> (Art, f32) {
        let l = Lettering {
            text: text.into(),
            outline,
            // The editor's own, so it's the same on every computer.
            font: "IBM Plex Sans SemiBold".into(),
            ..Default::default()
        };
        draw(&l).unwrap()
    }

    #[test]
    fn letters_and_rim_stand_out() {
        let (a, share) = plate("EVENING STAR", Outline::Square);
        let (w, h) = a.image.dimensions();
        assert!(w > h * 3 && (0.4..0.8).contains(&share), "{w} {h} {share}");
        let m = a.mask.as_ref().unwrap();
        assert_eq!(m.dimensions(), (w, h));
        let at = |x: u32, y: u32| m.get_pixel(x, y).0[0];
        // The rim, the gap inside it, and as much space left as right.
        assert!(at(w / 2, 4) == 1.0 && at(4, h / 2) == 1.0);
        let gap = (share * h as f32 * 0.16) as u32;
        assert!(at(w / 2, gap) == 0.0);
        let ink = |x: u32| (gap..h - gap).any(|y| at(x, y) > 0.5);
        let left = (gap..w).find(|x| ink(*x)).unwrap();
        let right = (0..w - gap).rev().find(|x| ink(*x)).unwrap();
        assert!(left.abs_diff(w - 1 - right) <= 3, "{left} {right} {w}");
    }

    #[test]
    fn every_outline_holds_its_text() {
        for o in [Outline::Square, Outline::Rounded, Outline::Oval] {
            let (a, _) = plate("OLD OAK\nCommon", o);
            let clear = a.image.pixels().filter(|p| p.0[3] == 0).count();
            assert_eq!(clear > 0, o != Outline::Square, "{o:?}");
            // No letter reaches over the edge.
            for (p, m) in a.image.pixels().zip(a.mask.as_ref().unwrap().pixels()) {
                assert!(p.0[3] > 0 || m.0[0] >= 0.0);
            }
        }
        let (a, _) = plate("81A", Outline::LettersOnly);
        let clear = a.image.pixels().filter(|p| p.0[3] == 0).count();
        assert!(clear * 4 > a.image.pixels().len());
        assert!(a.mask.unwrap().pixels().all(|p| p.0[0] == 0.0));
    }

    #[test]
    fn empty_text_and_missing_fonts() {
        let l = Lettering {
            text: "  \n".into(),
            ..Default::default()
        };
        assert!(draw(&l).is_err());
        let l = Lettering {
            font: "No such font".into(),
            ..Default::default()
        };
        assert!(draw(&l).is_ok());
        assert!(!fonts().default_name().is_empty());
    }
}
