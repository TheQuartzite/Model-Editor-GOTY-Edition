//! The Text tool's working parts: finding fonts, laying text out, editing
//! it, and drawing it. What the mouse and keyboard do with it is in
//! `text_tool.rs`.
//!
//! Text is laid out in its own frame, in pixels: x = 0 is the point you
//! clicked (the left edge, middle or right edge of the lines, depending on
//! alignment) and y = 0 the top of the first line. `Placement` puts that
//! frame on the image. Glyph outlines become polygons and go through the
//! same rasteriser as shapes, so any size and angle comes out sharp.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::{Mutex, OnceLock};

use fontdb::{Database, Family, ID, Query, Source, Stretch, Style, Weight};
use harfrust::{Direction, ShapeOptions, ShaperData, ShaperInstance, UnicodeBuffer};
use image::RgbaImage;
use rayon::prelude::*;
use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};
use unicode_segmentation::UnicodeSegmentation;

use crate::paint::Ink;
use crate::selection::Mask;
use crate::shapes::{self, Area, Contour, Cover, Fill, ShapeBox};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

impl Align {
    pub const ALL: [Align; 3] = [Align::Left, Align::Center, Align::Right];

    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "Left",
            Align::Center => "Center",
            Align::Right => "Right",
        }
    }

    /// Where the lines' shared edge sits in a box from `x0` to `x1`.
    pub fn edge(self, x0: f32, x1: f32) -> f32 {
        match self {
            Align::Left => x0,
            Align::Center => (x0 + x1) / 2.0,
            Align::Right => x1,
        }
    }
}

/// How text looks, apart from its colour. Remembered between sessions.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// A name from `Fonts::entries`; empty or missing means the default.
    pub font: String,
    /// Em size in image pixels.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub align: Align,
}

pub const MIN_SIZE: f32 = 4.0;
pub const MAX_SIZE: f32 = 2000.0;

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: String::new(),
            size: 48.0,
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            align: Align::Left,
        }
    }
}

// ---------------------------------------------------------------- fonts

/// One line in the font list. Bold and italic are the toolbar's business,
/// but other weights and widths ("Light", "Condensed") get their own line.
#[derive(Clone, Debug, PartialEq)]
pub struct FontEntry {
    pub name: String,
    family: String,
    weight: Weight,
    stretch: Stretch,
}

pub struct Fonts {
    db: Database,
    pub entries: Vec<FontEntry>,
    default: usize,
    /// Which font has a character the chosen one lacks.
    fallback: Mutex<HashMap<char, Option<ID>>>,
}

/// A font file picked for a style, and what has to be faked.
struct Face {
    id: ID,
    /// Variable font settings.
    axes: Vec<(Tag, f32)>,
    embolden: bool,
    slant: bool,
}

/// Every font on the computer. The first call reads them all, so `preload`
/// does that in the background as soon as the tool is picked.
pub fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(Fonts::load)
}

pub fn preload() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(fonts);
    });
}

fn weight_name(w: Weight) -> &'static str {
    match w.0 {
        0..=149 => " Thin",
        150..=249 => " ExtraLight",
        250..=349 => " Light",
        350..=449 => "",
        450..=549 => " Medium",
        550..=649 => " SemiBold",
        650..=749 => "",
        750..=849 => " ExtraBold",
        _ => " Black",
    }
}

fn stretch_name(s: Stretch) -> &'static str {
    match s {
        Stretch::UltraCondensed => " UltraCondensed",
        Stretch::ExtraCondensed => " ExtraCondensed",
        Stretch::Condensed => " Condensed",
        Stretch::SemiCondensed => " SemiCondensed",
        Stretch::Normal => "",
        Stretch::SemiExpanded => " SemiExpanded",
        Stretch::Expanded => " Expanded",
        Stretch::ExtraExpanded => " ExtraExpanded",
        Stretch::UltraExpanded => " UltraExpanded",
    }
}

impl Fonts {
    fn load() -> Self {
        let mut db = Database::new();
        db.load_system_fonts();
        // Inside the Flatpak, the computer's own fonts are mounted here.
        for dir in [
            "/run/host/fonts",
            "/run/host/local-fonts",
            "/run/host/user-fonts",
        ] {
            db.load_fonts_dir(dir);
        }
        Self::from_db(db)
    }

    fn from_db(mut db: Database) -> Self {
        // Malen's own fonts, so there is always something to write with.
        for bytes in blueprint::FONT_FILES {
            db.load_font_source(Source::Binary(std::sync::Arc::new(bytes)));
        }
        let mut found: BTreeMap<String, FontEntry> = BTreeMap::new();
        for f in db.faces() {
            let Some((family, _)) = f.families.first() else {
                continue;
            };
            // Names starting with a dot are private system fonts.
            if family.starts_with('.') {
                continue;
            }
            let suffix = format!("{}{}", stretch_name(f.stretch), weight_name(f.weight));
            let name = format!("{family}{suffix}");
            let weight = if weight_name(f.weight).is_empty() {
                Weight::NORMAL
            } else {
                f.weight
            };
            found
                .entry(name.to_lowercase())
                .or_insert_with(|| FontEntry {
                    name,
                    family: family.clone(),
                    weight,
                    stretch: f.stretch,
                });
        }
        let entries: Vec<FontEntry> = found.into_values().collect();
        let default = [
            "Noto Sans",
            "Arial",
            "Segoe UI",
            "Liberation Sans",
            "DejaVu Sans",
            "IBM Plex Sans",
        ]
        .iter()
        .find_map(|n| entries.iter().position(|e| e.name == *n))
        .unwrap_or(0);
        Fonts {
            db,
            entries,
            default,
            fallback: Default::default(),
        }
    }

    /// The list entry called `name`, or the default font.
    pub fn entry(&self, name: &str) -> &FontEntry {
        self.entries
            .iter()
            .find(|e| e.name == name)
            .unwrap_or(&self.entries[self.default])
    }

    fn face(&self, style: &TextStyle) -> Option<Face> {
        let e = self.entry(&style.font);
        // Bold on an ordinary weight means bold; a heavier one stays put.
        let weight = if style.bold {
            Weight(e.weight.0.max(Weight::BOLD.0))
        } else {
            e.weight
        };
        let slope = if style.italic {
            Style::Italic
        } else {
            Style::Normal
        };
        let id = self.db.query(&Query {
            families: &[Family::Name(&e.family)],
            weight,
            stretch: e.stretch,
            style: slope,
        })?;
        let info = self.db.face(id)?;
        let mut face = Face {
            id,
            axes: Vec::new(),
            embolden: style.bold && info.weight.0 < 600,
            slant: style.italic && info.style == Style::Normal,
        };
        self.with(id, |font| {
            let axes = font.axes();
            // A variable font's default can be anything, so always set these.
            if axes.get_by_tag(Tag::new(b"wght")).is_some() {
                face.axes.push((Tag::new(b"wght"), weight.0 as f32));
                face.embolden = false;
            }
            if face.slant {
                if axes.get_by_tag(Tag::new(b"ital")).is_some() {
                    face.axes.push((Tag::new(b"ital"), 1.0));
                    face.slant = false;
                } else if let Some(a) = axes.get_by_tag(Tag::new(b"slnt")) {
                    face.axes.push((Tag::new(b"slnt"), a.min_value()));
                    face.slant = false;
                }
            }
        });
        Some(face)
    }

    fn with<T>(&self, id: ID, f: impl FnOnce(&FontRef) -> T) -> Option<T> {
        self.db
            .with_face_data(id, |data, index| {
                FontRef::from_index(data, index).ok().map(|r| f(&r))
            })
            .flatten()
    }

    /// Some other font that can draw `c`.
    fn fallback(&self, c: char) -> Option<ID> {
        let mut cache = self.fallback.lock().unwrap_or_else(|e| e.into_inner());
        *cache.entry(c).or_insert_with(|| {
            let can_draw = |id: ID| {
                self.with(id, |font| {
                    font.charmap().map(c).is_some_and(|g| {
                        g != GlyphId::NOTDEF && font.outline_glyphs().get(g).is_some()
                    })
                })
                .unwrap_or(false)
            };
            let mut faces: Vec<_> = self.db.faces().collect();
            faces.sort_by_key(|f| {
                (
                    f.style != Style::Normal,
                    f.stretch != Stretch::Normal,
                    f.weight.0.abs_diff(Weight::NORMAL.0),
                )
            });
            faces.iter().map(|f| f.id).find(|id| can_draw(*id))
        })
    }
}

// ---------------------------------------------------------------- layout

struct Line {
    /// Bytes of the text on this line, without the line break.
    range: Range<usize>,
    /// Every place the caret can stand: byte position and x.
    stops: Vec<(usize, f32)>,
    x0: f32,
    x1: f32,
}

pub struct Layout {
    lines: Vec<Line>,
    /// Closed outlines, one set per glyph (and per underline).
    glyphs: Vec<Vec<Contour>>,
    line_h: f32,
    pub x0: f32,
    pub x1: f32,
}

impl Layout {
    pub fn new(text: &str, style: &TextStyle) -> Self {
        let fonts = fonts();
        let size = style.size.clamp(MIN_SIZE, MAX_SIZE);
        let mut out = Layout {
            lines: Vec::new(),
            glyphs: Vec::new(),
            line_h: (size * 1.2).round(),
            x0: 0.0,
            x1: 0.0,
        };
        let face = fonts.face(style);
        let metrics = face.as_ref().and_then(|face| {
            fonts.with(face.id, |font| {
                font.metrics(Size::new(size), &font.axes().location(&face.axes))
            })
        });
        // Whole pixels between lines, so every line is equally sharp.
        let mut ascent = size.round();
        if let Some(m) = &metrics {
            ascent = m.ascent.round();
            out.line_h = (m.ascent - m.descent + m.leading).round().max(1.0);
        }
        let mut start = 0;
        for (row, line) in text.split('\n').enumerate() {
            let range = start..start + line.len();
            start = range.end + 1;
            let baseline = row as f32 * out.line_h + ascent;
            let first = out.glyphs.len();
            let mut stops = vec![(range.start, 0.0)];
            let mut pen = 0.0;
            if let Some(face) = &face {
                for (run, id) in split_runs(fonts, face, line) {
                    let borrowed;
                    let run_face = if id == face.id {
                        face
                    } else {
                        borrowed = Face {
                            id,
                            axes: Vec::new(),
                            embolden: style.bold,
                            slant: style.italic,
                        };
                        &borrowed
                    };
                    let shaped = fonts.with(id, |font| {
                        shape_run(font, run_face, size, &line[run.clone()], pen, baseline)
                    });
                    if let Some(s) = shaped {
                        out.glyphs.extend(s.glyphs);
                        let base = range.start + run.start;
                        stops.extend(s.stops.into_iter().map(|(b, x)| (base + b, x)));
                        pen = s.end;
                    }
                }
            }
            stops.push((range.end, pen));
            stops.dedup_by_key(|s| s.0);
            if let (Some(m), true) = (&metrics, pen > 0.0) {
                let mut bar = |d: Option<skrifa::metrics::Decoration>, y: f32| {
                    let t = d.map_or(size / 16.0, |d| d.thickness).round().max(1.0);
                    let top = (baseline - d.map_or(y, |d| d.offset)).round();
                    out.glyphs.push(vec![vec![
                        (0.0, top),
                        (pen, top),
                        (pen, top + t),
                        (0.0, top + t),
                    ]]);
                };
                if style.underline {
                    bar(m.underline, -size * 0.1);
                }
                if style.strikeout {
                    bar(m.strikeout, size * 0.3);
                }
            }
            let shift = -style.align.edge(0.0, pen).round();
            for p in out.glyphs[first..].iter_mut().flatten().flatten() {
                p.0 += shift;
            }
            for s in &mut stops {
                s.1 += shift;
            }
            out.x0 = out.x0.min(shift);
            out.x1 = out.x1.max(pen + shift);
            out.lines.push(Line {
                range,
                stops,
                x0: shift,
                x1: pen + shift,
            });
        }
        out
    }

    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_h
    }

    pub fn line_height(&self) -> f32 {
        self.line_h
    }

    fn row_of(&self, byte: usize) -> usize {
        self.lines
            .iter()
            .position(|l| byte <= l.range.end)
            .unwrap_or(self.lines.len() - 1)
    }

    /// The caret before `byte`: its x, and its row's top.
    pub fn caret(&self, byte: usize) -> (f32, f32) {
        let row = self.row_of(byte);
        let stops = &self.lines[row].stops;
        let i = stops.partition_point(|s| s.0 < byte).min(stops.len() - 1);
        (stops[i].1, row as f32 * self.line_h)
    }

    /// The caret position nearest to a point in the text's frame.
    pub fn hit(&self, p: (f32, f32)) -> usize {
        let row = (p.1 / self.line_h).floor().max(0.0) as usize;
        self.nearest(row.min(self.lines.len() - 1), p.0)
    }

    fn nearest(&self, row: usize, x: f32) -> usize {
        self.lines[row]
            .stops
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(0, |s| s.0)
    }

    /// One line up or down from `byte`, aiming for column `x`.
    pub fn vertical(&self, byte: usize, x: f32, down: bool) -> usize {
        let row = self.row_of(byte);
        match (down, row) {
            (false, 0) => 0,
            (true, r) if r + 1 == self.lines.len() => self.lines[r].range.end,
            (true, r) => self.nearest(r + 1, x),
            (false, r) => self.nearest(r - 1, x),
        }
    }

    /// Start and end of the line `byte` is on.
    pub fn line_ends(&self, byte: usize) -> Range<usize> {
        self.lines[self.row_of(byte)].range.clone()
    }

    /// Boxes (x0, y0, x1, y1) covering a selected range.
    pub fn highlight(&self, sel: &Range<usize>) -> Vec<(f32, f32, f32, f32)> {
        let mut out = Vec::new();
        for (row, l) in self.lines.iter().enumerate() {
            if sel.start > l.range.end || sel.end < l.range.start {
                continue;
            }
            let y = row as f32 * self.line_h;
            let a = if sel.start <= l.range.start {
                l.x0
            } else {
                self.caret(sel.start).0
            };
            // A selected line break shows as a little extra width.
            let b = if sel.end > l.range.end {
                l.x1 + self.line_h * 0.2
            } else {
                self.caret(sel.end).0
            };
            if a != b {
                out.push((a.min(b), y, a.max(b), y + self.line_h));
            }
        }
        out
    }
}

/// Cut a line into stretches one font can draw.
fn split_runs(fonts: &Fonts, face: &Face, line: &str) -> Vec<(Range<usize>, ID)> {
    let ids: Vec<(usize, ID)> = fonts
        .with(face.id, |font| {
            let map = font.charmap();
            line.grapheme_indices(true)
                .map(|(i, g)| {
                    let missing = g
                        .chars()
                        .find(|c| !c.is_whitespace() && !is_joiner(*c) && map.map(*c).is_none());
                    let id = missing.and_then(|c| fonts.fallback(c)).unwrap_or(face.id);
                    (i, id)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut runs: Vec<(Range<usize>, ID)> = Vec::new();
    for (k, (i, id)) in ids.iter().enumerate() {
        let end = ids.get(k + 1).map_or(line.len(), |n| n.0);
        match runs.last_mut() {
            Some((r, last)) if last == id => r.end = end,
            _ => runs.push((*i..end, *id)),
        }
    }
    runs
}

/// Characters that only steer how their neighbours are drawn.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' | '\u{2060}')
}

struct Shaped {
    glyphs: Vec<Vec<Contour>>,
    stops: Vec<(usize, f32)>,
    end: f32,
}

fn shape_run(font: &FontRef, face: &Face, size: f32, text: &str, x: f32, baseline: f32) -> Shaped {
    let location: Location = font.axes().location(&face.axes);
    let data = ShaperData::new(font);
    let instance = ShaperInstance::from_coords(font, location.coords().iter().copied());
    let shaper = data.shaper(font).instance(Some(&instance)).build();
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let rtl = buffer.direction() == Direction::RightToLeft;
    let shaped = shaper.shape(buffer, ShapeOptions::new());

    let k = size / shaper.units_per_em().max(1) as f32;
    let bolder = if face.embolden { size / 24.0 } else { 0.0 };
    let outlines = font.outline_glyphs();
    let mut out = Shaped {
        glyphs: Vec::new(),
        stops: Vec::new(),
        end: x,
    };
    // (first byte, x at its start, x at its end) of each cluster: letters
    // that were shaped together, such as a ligature.
    let mut clusters: Vec<(usize, f32, f32)> = Vec::new();
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let mut advance = pos.x_advance as f32 * k;
        if advance > 0.0 {
            advance += bolder;
        }
        let mut pen = Outline {
            at: (
                out.end + pos.x_offset as f32 * k,
                baseline - pos.y_offset as f32 * k,
            ),
            slant: if face.slant { 0.21 } else { 0.0 },
            step: (size / 100.0).clamp(1.0, 6.0),
            contours: Vec::new(),
            last: (0.0, 0.0),
        };
        if let Some(g) = outlines.get(GlyphId::new(info.glyph_id)) {
            // A broken glyph draws as far as it got.
            let _ = g.draw(DrawSettings::unhinted(Size::new(size), &location), &mut pen);
        }
        if !pen.contours.is_empty() {
            let mut glyph = pen.contours;
            if bolder > 0.0 {
                // Fake bold: the same outline again, nudged right.
                let plain = glyph.clone();
                for n in 1..=2 {
                    let dx = bolder * n as f32 / 2.0;
                    glyph.extend(
                        plain
                            .iter()
                            .map(|c| c.iter().map(|p| (p.0 + dx, p.1)).collect::<Contour>()),
                    );
                }
            }
            out.glyphs.push(glyph);
        }
        let (a, b) = (out.end, out.end + advance);
        let byte = info.cluster as usize;
        match clusters.last_mut() {
            Some(c) if c.0 == byte => {
                if rtl {
                    c.1 = b;
                } else {
                    c.2 = b;
                }
            }
            _ if rtl => clusters.push((byte, b, a)),
            _ => clusters.push((byte, a, b)),
        }
        out.end = b;
    }
    clusters.sort_by_key(|c| c.0);
    for (i, &(byte, a, b)) in clusters.iter().enumerate() {
        let end = clusters.get(i + 1).map_or(text.len(), |c| c.0);
        // The caret can still stand inside a ligature: share out its width.
        let letters: Vec<usize> = text[byte..end]
            .grapheme_indices(true)
            .map(|(o, _)| byte + o)
            .collect();
        for (n, at) in letters.iter().enumerate() {
            let t = n as f32 / letters.len() as f32;
            out.stops.push((*at, a + (b - a) * t));
        }
    }
    out
}

/// Turns a glyph's curves into polygons in the text's frame.
struct Outline {
    at: (f32, f32),
    slant: f32,
    /// Roughly how long, in pixels, each straight piece of a curve may be.
    step: f32,
    contours: Vec<Contour>,
    last: (f32, f32),
}

impl Outline {
    fn push(&mut self, x: f32, y: f32) {
        self.last = (x, y);
        if let Some(c) = self.contours.last_mut() {
            c.push((self.at.0 + x + y * self.slant, self.at.1 - y));
        }
    }

    fn pieces(&self, pts: &[(f32, f32)]) -> usize {
        let mut len = 0.0;
        let mut p = self.last;
        for q in pts {
            len += (q.0 - p.0).hypot(q.1 - p.1);
            p = *q;
        }
        ((len / self.step).ceil() as usize).clamp(3, 32)
    }
}

impl OutlinePen for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        self.push(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let a = self.last;
        let n = self.pieces(&[(cx, cy), (x, y)]);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let f = |a: f32, c: f32, b: f32| u * u * a + 2.0 * u * t * c + t * t * b;
            self.push(f(a.0, cx, x), f(a.1, cy, y));
        }
    }

    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        let a = self.last;
        let n = self.pieces(&[(cx, cy), (dx, dy), (x, y)]);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let f = |a: f32, c: f32, d: f32, b: f32| {
                u * u * u * a + 3.0 * u * u * t * c + 3.0 * u * t * t * d + t * t * t * b
            };
            self.push(f(a.0, cx, dx, x), f(a.1, cy, dy, y));
        }
    }

    fn close(&mut self) {}
}

// ---------------------------------------------------------------- drawing

/// Where the text's frame sits on the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub at: (f32, f32),
    /// Radians, clockwise on screen.
    pub angle: f32,
}

impl Placement {
    pub fn rot(&self, v: (f32, f32)) -> (f32, f32) {
        let (s, c) = self.angle.sin_cos();
        (v.0 * c - v.1 * s, v.0 * s + v.1 * c)
    }

    pub fn to_image(self, p: (f32, f32)) -> (f32, f32) {
        let r = self.rot(p);
        (self.at.0 + r.0, self.at.1 + r.1)
    }

    pub fn to_text(self, p: (f32, f32)) -> (f32, f32) {
        let back = Placement {
            at: (0.0, 0.0),
            angle: -self.angle,
        };
        back.rot((p.0 - self.at.0, p.1 - self.at.1))
    }

    /// The box around the text.
    pub fn frame(self, l: &Layout) -> ShapeBox {
        ShapeBox {
            c: self.to_image(((l.x0 + l.x1) / 2.0, l.height() / 2.0)),
            hw: (l.x1 - l.x0) / 2.0,
            hh: l.height() / 2.0,
            angle: self.angle,
        }
    }

    /// Whole pixels while upright, so stems and baselines stay sharp.
    pub fn snapped(mut self) -> Self {
        if self.angle == 0.0 {
            self.at = (self.at.0.round(), self.at.1.round());
        }
        self
    }
}

/// How much of each pixel the text covers, over the part that is on a
/// `w` by `h` image.
pub fn cover(l: &Layout, place: Placement, antialias: bool, w: u32, h: u32) -> Option<Cover> {
    let size_guess = l.line_h;
    let subs = match antialias {
        false => 1,
        // Small text needs finer steps for its thin horizontal strokes.
        true if size_guess < 100.0 => 16,
        true => 5,
    };
    let parts: Vec<Cover> = l
        .glyphs
        .par_iter()
        .filter_map(|g| {
            let g: Vec<Contour> = g
                .iter()
                .map(|c| c.iter().map(|p| place.to_image(*p)).collect())
                .collect();
            let r = shapes::bounds(&g, w, h)?;
            Some(shapes::rasterize(&g, r, subs, Fill::NonZero))
        })
        .collect();
    let area = parts
        .iter()
        .fold(None, |a, c| shapes::union(a, Some(c.r)))?;
    let row = (area.2 - area.0) as usize;
    let mut data = vec![0.0f32; row * (area.3 - area.1) as usize];
    for c in &parts {
        let cw = (c.r.2 - c.r.0) as usize;
        for (n, src) in c.data.chunks_exact(cw).enumerate() {
            let at = (c.r.1 - area.1) as usize * row + n * row + (c.r.0 - area.0) as usize;
            for (d, s) in data[at..at + cw].iter_mut().zip(src) {
                *d = 1.0 - (1.0 - *d) * (1.0 - s);
            }
        }
    }
    Some(Cover { r: area, data })
}

/// Draw the text over `before` into `layer`; see `shapes::render`.
#[allow(clippy::too_many_arguments)]
pub fn render(
    before: &RgbaImage,
    layer: &mut RgbaImage,
    sel: Option<&Mask>,
    layout: &Layout,
    place: Placement,
    antialias: bool,
    ink: Ink,
    restore: Option<Area>,
) -> Option<Area> {
    shapes::restore_area(before, layer, restore);
    let c = cover(layout, place, antialias, layer.width(), layer.height())?;
    let area = c.r;
    shapes::lay(layer, sel, area, &[(c, ink)]);
    Some(area)
}

// ---------------------------------------------------------------- editing

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Type,
    Delete,
    Other,
}

/// The text being typed: caret, selection, and its own undo steps.
#[derive(Default)]
pub struct Editor {
    text: String,
    caret: usize,
    /// The other end of the selection (same as `caret` for none).
    mark: usize,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// Typing in one go is one undo step.
    last: Option<Edit>,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.mark)..self.caret.max(self.mark)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Move the caret; `extend` grows the selection instead of dropping it.
    pub fn go(&mut self, to: usize, extend: bool) {
        self.caret = to.min(self.text.len());
        if !extend {
            self.mark = self.caret;
        }
        self.last = None;
    }

    pub fn select_all(&mut self) {
        self.mark = 0;
        self.go(self.text.len(), true);
    }

    pub fn select_word(&mut self, at: usize) {
        let hit = self
            .text
            .split_word_bound_indices()
            .map(|(i, w)| i..i + w.len())
            .find(|r| at < r.end);
        if let Some(r) = hit {
            self.mark = r.start;
            self.go(r.end, true);
        }
    }

    /// The position one letter (or word) left or right of the caret.
    pub fn beside(&self, right: bool, word: bool) -> usize {
        let c = self.caret;
        match (right, word) {
            (true, false) => {
                let next = self.text[c..].graphemes(true).next();
                c + next.map_or(0, str::len)
            }
            (false, false) => {
                let prev = self.text[..c].graphemes(true).next_back();
                c - prev.map_or(0, str::len)
            }
            // Words stop where the next one starts.
            (true, true) => self.text[c..]
                .split_word_bound_indices()
                .skip(1)
                .find(|(_, w)| !w.trim().is_empty())
                .map_or(self.text.len(), |(i, _)| c + i),
            (false, true) => self.text[..c]
                .split_word_bound_indices()
                .rfind(|(_, w)| !w.trim().is_empty())
                .map_or(0, |(i, _)| i),
        }
    }

    /// Left and right arrows: a selection first collapses to its end.
    pub fn step(&mut self, right: bool, word: bool, extend: bool) {
        let sel = self.selection();
        let to = if extend || word || sel.is_empty() {
            self.beside(right, word)
        } else if right {
            sel.end
        } else {
            sel.start
        };
        self.go(to, extend);
    }

    fn remember(&mut self, kind: Edit) {
        if self.last != Some(kind) || kind == Edit::Other {
            self.undo.push((self.text.clone(), self.caret));
        }
        self.redo.clear();
        self.last = Some(kind);
    }

    fn replace(&mut self, r: Range<usize>, with: &str, kind: Edit) {
        self.remember(kind);
        self.text.replace_range(r.clone(), with);
        self.caret = r.start + with.len();
        self.mark = self.caret;
    }

    /// Type or paste over the selection.
    pub fn insert(&mut self, s: &str) {
        let clean: String = s
            .replace("\r\n", "\n")
            .replace('\t', "    ")
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        let one = clean.graphemes(true).count() == 1 && clean != "\n";
        let kind = if one && self.selection().is_empty() {
            Edit::Type
        } else {
            Edit::Other
        };
        self.replace(self.selection(), &clean, kind);
    }

    /// Backspace (`right` false) and Delete.
    pub fn delete(&mut self, right: bool, word: bool) {
        let sel = self.selection();
        if !sel.is_empty() {
            self.replace(sel, "", Edit::Other);
            return;
        }
        let to = self.beside(right, word);
        if to != self.caret {
            let r = to.min(self.caret)..to.max(self.caret);
            self.replace(r, "", Edit::Delete);
        }
    }

    fn travel(&mut self, undo: bool) -> bool {
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some((text, caret)) = from.pop() else {
            return false;
        };
        to.push((std::mem::replace(&mut self.text, text), self.caret));
        self.go(caret, false);
        true
    }

    /// Take back the last bit of typing. False when there is none left.
    pub fn undo(&mut self) -> bool {
        self.travel(true)
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn redo(&mut self) -> bool {
        self.travel(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font Malen brings along, so tests don't depend on the computer.
    fn style() -> TextStyle {
        TextStyle {
            font: "IBM Plex Sans".into(),
            size: 40.0,
            ..Default::default()
        }
    }

    const AT: Placement = Placement {
        at: (100.0, 50.0),
        angle: 0.0,
    };

    fn ink_of(l: &Layout, p: Placement) -> (Area, f32) {
        let c = cover(l, p, true, 400, 400).expect("draws something");
        (c.r, c.data.iter().sum())
    }

    #[test]
    fn draws_inside_its_frame() {
        let l = Layout::new("Hxg", &style());
        let (r, sum) = ink_of(&l, AT);
        assert!(sum > 100.0);
        assert!(r.0 >= 98 && r.2 as f32 <= 102.0 + l.x1 + 100.0, "{r:?}");
        assert!(r.1 >= 50 && r.3 as f32 <= 52.0 + l.height(), "{r:?}");
    }

    #[test]
    fn letters_keep_their_holes() {
        let l = Layout::new("O", &style());
        let c = cover(&l, AT, true, 400, 400).unwrap();
        let mid = (c.r.3 - c.r.1) / 2 * (c.r.2 - c.r.0) + (c.r.2 - c.r.0) / 2;
        assert_eq!(c.data[mid as usize], 0.0);
    }

    #[test]
    fn no_antialiasing_means_whole_pixels() {
        let l = Layout::new("Rs", &style());
        let c = cover(&l, AT, false, 400, 400).unwrap();
        assert!(c.data.iter().all(|v| *v == 0.0 || *v == 1.0));
        assert!(c.data.contains(&1.0));
    }

    #[test]
    fn bold_italic_and_lines_add_ink() {
        let plain = ink_of(&Layout::new("Hill", &style()), AT).1;
        for f in [
            |s: &mut TextStyle| s.bold = true,
            |s: &mut TextStyle| s.underline = true,
            |s: &mut TextStyle| s.strikeout = true,
        ] {
            let mut s = style();
            f(&mut s);
            assert!(ink_of(&Layout::new("Hill", &s), AT).1 > plain * 1.05);
        }
        // Plex Sans comes without an italic, so it is slanted: wider overall.
        let mut s = style();
        s.italic = true;
        let (a, _) = ink_of(&Layout::new("H", &style()), AT);
        let (b, _) = ink_of(&Layout::new("H", &s), AT);
        assert!(b.2 - b.0 > a.2 - a.0 + 3);
    }

    #[test]
    fn alignment_moves_lines_around_the_click() {
        let mut s = style();
        for (align, x0, x1) in [
            (Align::Left, 0.0, 1.0),
            (Align::Center, -0.5, 0.5),
            (Align::Right, -1.0, 0.0),
        ] {
            s.align = align;
            let l = Layout::new("wide line\nno", &s);
            let w = l.x1 - l.x0;
            assert!((l.x0 - x0 * w).abs() <= 1.0, "{align:?}");
            assert!((l.x1 - x1 * w).abs() <= 1.0, "{align:?}");
        }
    }

    #[test]
    fn caret_and_mouse_agree() {
        let text = "Ab c\n\nfi é";
        let l = Layout::new(text, &style());
        for (i, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let (x, y) = l.caret(i);
            assert_eq!(l.hit((x, y + 1.0)), i, "at {i}");
        }
        assert_eq!(l.hit((-50.0, -50.0)), 0);
        assert_eq!(l.hit((9999.0, 9999.0)), text.len());
        assert_eq!(l.vertical(1, l.caret(1).0, true), 5);
        assert_eq!(l.vertical(0, 0.0, false), 0);
        assert_eq!(l.line_ends(7), 6..text.len());
    }

    #[test]
    fn missing_letters_do_not_panic() {
        for t in ["", "\n", "日本語 → שלום 🚂", "e\u{301}\u{200d}"] {
            let l = Layout::new(t, &style());
            for (i, _) in t.char_indices() {
                l.caret(i);
            }
            cover(&l, AT, true, 400, 400);
        }
    }

    #[test]
    fn placement_round_trips() {
        let p = Placement {
            at: (10.0, 20.0),
            angle: 0.6,
        };
        let q = p.to_text(p.to_image((5.0, -7.0)));
        assert!((q.0 - 5.0).abs() < 1e-3 && (q.1 + 7.0).abs() < 1e-3);
    }

    #[test]
    fn typing_editing_and_undo() {
        let mut e = Editor::default();
        for c in ["D", "B", "é"] {
            e.insert(c);
        }
        assert_eq!(e.text(), "DBé");
        e.delete(false, false);
        assert_eq!((e.text(), e.caret()), ("DB", 2));
        e.insert(" Cargo\r\none\ttwo");
        assert_eq!(e.text(), "DB Cargo\none    two");
        assert!(e.undo() && e.text() == "DB");
        assert!(e.redo() && e.text().ends_with("two"));
        assert!(e.undo() && e.undo());
        assert_eq!(e.text(), "DBé");
        assert!(e.undo() && e.text().is_empty());
        assert!(!e.undo());
    }

    #[test]
    fn words_and_selection() {
        let mut e = Editor::default();
        e.insert("one two three");
        e.step(false, true, false);
        assert_eq!(e.caret(), 8);
        e.step(false, true, true);
        assert_eq!(e.selected(), "two ");
        e.insert("2 ");
        assert_eq!(e.text(), "one 2 three");
        e.go(0, false);
        e.step(true, true, false);
        assert_eq!(e.caret(), 4);
        e.select_word(8);
        assert_eq!(e.selected(), "three");
        e.step(false, false, false);
        assert_eq!((e.caret(), e.selected()), (6, ""));
        e.select_all();
        e.delete(true, false);
        assert_eq!(e.text(), "");
    }
}
