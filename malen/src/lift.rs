//! Moving, resizing and turning pixels: what you paste, what you selected, or
//! the whole layer.
//!
//! The pixels are lifted off their layer once and kept as they were, next to
//! the layer without them. Every change draws them again from that original,
//! so shrinking a logo and growing it back loses nothing. The undo history
//! holds the lift with each step. It counts for as long as nothing else has
//! touched the layer or the selection (see [`DocState::live_lift`]).

use std::sync::Arc;

use image::RgbaImage;
use rayon::prelude::*;

use crate::doc::Doc;
use crate::document::{DocState, Layer, paint_over};
use crate::selection::Mask;
use crate::shapes::{self, Area, ShapeBox};

/// How pixels are worked out when a lift isn't at its own size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Sampling {
    #[default]
    Smooth,
    /// Every pixel is a copy of the closest original one.
    Nearest,
}

/// An image, and how much of each pixel was selected (`None` is all of it).
#[derive(Clone)]
struct Piece {
    pixels: Arc<RgbaImage>,
    cover: Option<Arc<Vec<u8>>>,
}

impl Piece {
    fn cover(&self, i: usize) -> u8 {
        self.cover.as_ref().map_or(255, |c| c[i])
    }

    fn px(&self, i: usize) -> [u8; 4] {
        self.pixels.as_raw()[i * 4..i * 4 + 4].try_into().unwrap()
    }
}

/// Pixels taken off a layer, and where they are now.
#[derive(Clone)]
pub struct Lift {
    /// The layer without them.
    base: Arc<RgbaImage>,
    src: Piece,
    pub bx: ShapeBox,
    pub sampling: Sampling,
    /// The layer and selection this made. Once either is another one, the
    /// lift is out of date.
    pixels: Arc<RgbaImage>,
    selection: Option<Arc<Mask>>,
}

impl Lift {
    /// Take the selected pixels (or the whole layer) off the active layer.
    /// `None` when the selection is empty.
    fn take(st: &DocState, sampling: Sampling) -> Option<Lift> {
        let layer = &st.active_layer().pixels;
        let (w, h) = layer.dimensions();
        let (x0, y0, x1, y1) = st.work_bounds();
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let (base, src) = match &st.selection {
            None => (
                RgbaImage::new(w, h),
                Piece {
                    pixels: layer.clone(),
                    cover: None,
                },
            ),
            Some(sel) => {
                let mut base = (**layer).clone();
                for y in y0..y1 {
                    for x in x0..x1 {
                        let k = sel.get(x, y);
                        let p = base.get_pixel_mut(x, y);
                        match k {
                            0 => {}
                            255 => p.0 = [0; 4],
                            _ => p.0[3] = (p.0[3] as f32 * (1.0 - k as f32 / 255.0) + 0.5) as u8,
                        }
                    }
                }
                let cut = image::imageops::crop_imm(&**layer, x0, y0, x1 - x0, y1 - y0).to_image();
                let cover: Vec<u8> = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| sel.get(x, y)))
                    .collect();
                let whole = cover.iter().all(|c| *c == 255);
                (
                    base,
                    Piece {
                        pixels: Arc::new(cut),
                        cover: (!whole).then(|| Arc::new(cover)),
                    },
                )
            }
        };
        Some(Lift {
            base: Arc::new(base),
            src,
            bx: ShapeBox::from_corners((x0 as f32, y0 as f32), (x1 as f32, y1 as f32)),
            sampling,
            pixels: layer.clone(),
            selection: st.selection.clone(),
        })
    }

    /// Whether this is still what the active layer and selection show.
    fn is_live(&self, st: &DocState) -> bool {
        let same_selection = match (&self.selection, &st.selection) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        same_selection && Arc::ptr_eq(&self.pixels, &st.active_layer().pixels)
    }

    /// Height for each pixel of width, to keep the proportions. Uses the
    /// original's when it still has them, so rounding never adds up.
    fn ratio(&self) -> f32 {
        let (w, h) = self.src.pixels.dimensions();
        let own = h as f32 / w as f32;
        let (bw, bh) = (self.bx.hw.abs() * 2.0, self.bx.hh.abs() * 2.0);
        if (own * bw - bh).abs() <= 1.0 || (bh / own - bw).abs() <= 1.0 {
            own
        } else {
            bh / bw
        }
    }

    /// Whether nothing else is on the layer.
    fn is_all_of_layer(&self) -> bool {
        self.selection.is_none() || self.base.pixels().all(|p| p.0[3] == 0)
    }

    /// The middle of what can be seen of the pixels, including parts outside
    /// the image. `None` when they are all transparent.
    fn visible_middle(&self) -> Option<(f32, f32)> {
        let (w, h) = self.src.pixels.dimensions();
        let mut seen = Mask::new(w, h);
        for (i, k) in seen.data.iter_mut().enumerate() {
            *k = self.src.px(i)[3].min(self.src.cover(i));
        }
        let (x0, y0, x1, y1) = seen.bounds()?;
        // Its corners where they are now, which may be turned.
        let at = |x: u32, y: u32| {
            let u = (x as f32 / w as f32, y as f32 / h as f32);
            self.bx.at((u.0 * 2.0 - 1.0, u.1 * 2.0 - 1.0))
        };
        let pts = [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        let mid = |v: [f32; 4]| {
            let lo = v.into_iter().fold(f32::MAX, f32::min);
            let hi = v.into_iter().fold(f32::MIN, f32::max);
            (lo + hi) / 2.0
        };
        Some((mid(pts.map(|p| p.0)), mid(pts.map(|p| p.1))))
    }

    /// At its own size and upright, where sampling makes no difference.
    pub fn is_plain(&self) -> bool {
        let (w, h) = self.src.pixels.dimensions();
        self.bx.angle == 0.0 && self.bx.hw * 2.0 == w as f32 && self.bx.hh * 2.0 == h as f32
    }

    /// Bytes of pixels only this holds, for the history's memory limit.
    pub fn parts(&self) -> [(usize, usize); 2] {
        [&self.base, &self.src.pixels].map(|p| (Arc::as_ptr(p) as usize, p.as_raw().len()))
    }
}

impl DocState {
    /// The lift the active layer shows, if nothing changed it since.
    pub fn live_lift(&self) -> Option<&Arc<Lift>> {
        self.lift.as_ref().filter(|l| l.is_live(self))
    }

    /// Put `img` on a new layer with its top left corner at `at`, selected.
    /// Parts outside the image are kept for when it is moved or shrunk.
    pub fn paste_layer(&mut self, img: Arc<RgbaImage>, at: (u32, u32)) {
        let (w, h) = (self.width, self.height);
        let mut px = RgbaImage::new(w, h);
        image::imageops::replace(&mut px, &*img, at.0 as i64, at.1 as i64);
        let end = (at.0 + img.width(), at.1 + img.height());
        let layer = Layer::new("Pasted", px);
        self.selection = Some(Arc::new(Mask::rect(
            w,
            h,
            at.0 as i64,
            at.1 as i64,
            end.0 as i64,
            end.1 as i64,
        )));
        self.lift = Some(Arc::new(Lift {
            base: Arc::new(RgbaImage::new(w, h)),
            src: Piece {
                pixels: img,
                cover: None,
            },
            bx: ShapeBox::from_corners(
                (at.0 as f32, at.1 as f32),
                (end.0 as f32, end.1 as f32),
            ),
            sampling: Sampling::Smooth,
            pixels: layer.pixels.clone(),
            selection: self.selection.clone(),
        }));
        self.active += 1;
        self.layers.insert(self.active, layer);
    }
}

/// A lift being changed: a drag, or a size being entered.
pub struct LiftEdit {
    pub doc: usize,
    pub lift: Lift,
    start: (ShapeBox, Sampling),
    /// The proportions it started with.
    ratio: f32,
    history_id: u64,
    /// What was last drawn: where, and how covered each pixel there is.
    drawn: Option<((ShapeBox, Sampling), Option<Area>, Vec<u8>)>,
}

impl LiftEdit {
    pub fn new(idx: usize, doc: &Doc, sampling: Sampling) -> Option<Self> {
        let lift = match doc.state.live_lift() {
            Some(l) => (**l).clone(),
            None => Lift::take(&doc.state, sampling)?,
        };
        Some(LiftEdit::of(idx, doc, lift))
    }

    fn of(idx: usize, doc: &Doc, lift: Lift) -> Self {
        LiftEdit {
            doc: idx,
            start: (lift.bx, lift.sampling),
            ratio: lift.ratio(),
            history_id: doc.history.current_id(),
            lift,
            drawn: None,
        }
    }

    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    pub fn start_box(&self) -> ShapeBox {
        self.start.0
    }

    /// Something else changed the image meanwhile.
    fn is_stale(&self, doc: &Doc) -> bool {
        doc.history.current_id() != self.history_id
    }

    /// Show the lift where it is now, if that changed.
    pub fn draw(&mut self, doc: &mut Doc) {
        let now = (self.lift.bx, self.lift.sampling);
        let shown = self.drawn.as_ref().map_or(self.start, |d| d.0);
        if now == shown || self.is_stale(doc) {
            return;
        }
        let layer = &mut doc.state.layers[doc.state.active].pixels;
        let old = match &self.drawn {
            Some(d) => {
                shapes::restore_area(&self.lift.base, Arc::make_mut(layer), d.1);
                d.1
            }
            None => {
                *layer = Arc::new((*self.lift.base).clone());
                Some((0, 0, layer.width(), layer.height()))
            }
        };
        let (area, cover) = render(&self.lift, Arc::make_mut(layer));
        if let Some(r) = shapes::union(area, old) {
            doc.redraw(r);
        }
        self.drawn = Some((now, area, cover));
    }

    /// Keep the change, as one undo step.
    pub fn finish(self, doc: &mut Doc) {
        self.finish_as(doc, None);
    }

    /// The same, with a name for the undo step.
    fn finish_as(mut self, doc: &mut Doc, name: Option<&str>) {
        self.draw(doc);
        if self.is_stale(doc) {
            return;
        }
        let Some((now, area, cover)) = self.drawn else {
            return;
        };
        if now == self.start {
            doc.revert();
            return;
        }
        let st = &mut doc.state;
        if self.lift.selection.is_some() {
            let mut m = Mask::new(st.width, st.height);
            if let Some((x0, y0, x1, y1)) = area {
                let w = (x1 - x0) as usize;
                for y in y0..y1 {
                    let from = (y - y0) as usize * w;
                    let to = (y * st.width + x0) as usize;
                    m.data[to..to + w].copy_from_slice(&cover[from..from + w]);
                }
            }
            self.lift.selection = Some(Arc::new(m));
        }
        st.selection = self.lift.selection.clone();
        self.lift.pixels = st.active_layer().pixels.clone();
        let (a, b) = (self.start.0, now.0);
        st.lift = Some(Arc::new(self.lift));
        doc.commit(if let Some(name) = name {
            name
        } else if a.angle != b.angle {
            "Rotate Pixels"
        } else if (a.hw, a.hh) != (b.hw, b.hh) {
            "Resize Pixels"
        } else if a.c != b.c {
            "Move Selected Pixels"
        } else {
            "Change Sampling"
        });
    }

    /// Put everything back.
    pub fn cancel(self, doc: &mut Doc) {
        if self.drawn.is_some() && !self.is_stale(doc) {
            doc.revert();
        }
    }
}

/// Move the selected pixels to the middle of the image. Without a selection,
/// or with `whole_layer`, it is the middle of what can be seen on the layer.
/// False when there is nothing to move, or it is there already.
pub fn centre(idx: usize, doc: &mut Doc, whole_layer: bool) -> bool {
    // A paste that is alone on its layer is the layer, and keeps its originals.
    let alone = doc.state.live_lift().is_some_and(|l| l.is_all_of_layer());
    let edit = if whole_layer && !alone && doc.state.selection.is_some() {
        let mut st = doc.state.clone();
        st.selection = None;
        Lift::take(&st, Sampling::Smooth).map(|l| LiftEdit::of(idx, doc, l))
    } else {
        LiftEdit::new(idx, doc, Sampling::Smooth)
    };
    let Some(mut e) = edit else { return false };
    let middle = if e.lift.selection.is_none() {
        e.lift.visible_middle()
    } else {
        Some(e.lift.bx.c)
    };
    let Some(middle) = middle else { return false };
    // Whole pixels only. Half a pixel off is as close as it gets.
    let by = |size: u32, at: f32| {
        let d = size as f32 / 2.0 - at;
        (d.abs() - 0.501).ceil().max(0.0).copysign(d)
    };
    let d = (by(doc.state.width, middle.0), by(doc.state.height, middle.1));
    if d.0 == 0.0 && d.1 == 0.0 {
        return false;
    }
    e.lift.bx.c = (e.lift.bx.c.0 + d.0, e.lift.bx.c.1 + d.1);
    let name = if whole_layer { "Centre Layer" } else { "Centre Pixels" };
    e.finish_as(doc, Some(name));
    true
}

/// Line a box up with the pixels again, so nothing blurs that needn't: whole
/// sizes and corners when it is upright or turned by quarters. Never thinner
/// than a pixel. The box point `anchor` stays where it is.
pub fn tidy(mut b: ShapeBox, anchor: (f32, f32)) -> ShapeBox {
    let quarter = std::f32::consts::FRAC_PI_2;
    let turns = (b.angle / quarter).round();
    let square = (b.angle - turns * quarter).abs() < 1e-3;
    let size = |half: f32| {
        let full = half.abs() * 2.0;
        let full = if square { full.round() } else { full };
        (full.max(1.0) / 2.0).copysign(half)
    };
    let fixed = b.at(anchor);
    b.hw = size(b.hw);
    b.hh = size(b.hh);
    let to = |b: &mut ShapeBox, p: (f32, f32)| {
        let at = b.at(anchor);
        b.c = (b.c.0 + p.0 - at.0, b.c.1 + p.1 - at.1);
    };
    to(&mut b, fixed);
    if square {
        b.angle = turns.rem_euclid(4.0) * quarter;
        let at = b.at(anchor);
        to(&mut b, (at.0.round(), at.1.round()));
    }
    b
}

/// Draw the lift over `layer`, which holds its base. Returns the area it may
/// have touched, and how covered each pixel there is.
fn render(lift: &Lift, layer: &mut RgbaImage) -> (Option<Area>, Vec<u8>) {
    let b = lift.bx;
    let (w, h) = layer.dimensions();
    let outline: Vec<(f32, f32)> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .iter()
        .map(|u| b.at(*u))
        .collect();
    let Some(area) = shapes::bounds(&[outline], w, h) else {
        return (None, Vec::new());
    };
    let (sw, sh) = lift.src.pixels.dimensions();
    let (tw, th) = (b.hw.abs() * 2.0, b.hh.abs() * 2.0);
    let own_size = (tw - sw as f32).abs() < 1e-3 && (th - sh as f32).abs() < 1e-3;
    let smooth = lift.sampling == Sampling::Smooth;

    let (piece, origin) = if b.angle == 0.0 && smooth && !own_size {
        // Upright: work out just the part on the image.
        let left = (b.c.0 - b.hw.abs()).round() as i64;
        let top = (b.c.1 - b.hh.abs()).round() as i64;
        let (tw, th) = (tw.round() as u32, th.round() as u32);
        let clip = (
            (-left).clamp(0, tw as i64) as u32,
            (-top).clamp(0, th as i64) as u32,
            (w as i64 - left).clamp(0, tw as i64) as u32,
            (h as i64 - top).clamp(0, th as i64) as u32,
        );
        if clip.0 >= clip.2 || clip.1 >= clip.3 {
            return (None, Vec::new());
        }
        let p = resize(&lift.src, (tw, th), (b.hw < 0.0, b.hh < 0.0), clip);
        (p, Some((left + clip.0 as i64, top + clip.1 as i64)))
    } else if smooth && !own_size {
        // Turned: resize first, then turn. The limit only softens
        // enlargements far bigger than any texture.
        let t = (
            (tw.round() as u32).clamp(1, sw.max(8192)),
            (th.round() as u32).clamp(1, sh.max(8192)),
        );
        (resize(&lift.src, t, (false, false), (0, 0, t.0, t.1)), None)
    } else {
        (lift.src.clone(), None)
    };

    let (pw, ph) = piece.pixels.dimensions();
    let (sin, cos) = b.angle.sin_cos();
    // The piece's pixel and coverage for an image pixel.
    let sample = |x: u32, y: u32| -> ([u8; 4], u8) {
        if let Some((ox, oy)) = origin {
            let (sx, sy) = (x as i64 - ox, y as i64 - oy);
            if sx < 0 || sy < 0 || sx >= pw as i64 || sy >= ph as i64 {
                return ([0; 4], 0);
            }
            let i = sy as usize * pw as usize + sx as usize;
            return (piece.px(i), piece.cover(i));
        }
        let (dx, dy) = (x as f32 + 0.5 - b.c.0, y as f32 + 0.5 - b.c.1);
        let (lx, ly) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let fx = (lx / b.hw + 1.0) / 2.0 * pw as f32;
        let fy = (ly / b.hh + 1.0) / 2.0 * ph as f32;
        if b.angle == 0.0 || !smooth {
            let (sx, sy) = (fx.floor(), fy.floor());
            if sx < 0.0 || sy < 0.0 || sx >= pw as f32 || sy >= ph as f32 {
                return ([0; 4], 0);
            }
            let i = sy as usize * pw as usize + sx as usize;
            return (piece.px(i), piece.cover(i));
        }
        let (fx, fy) = (fx - 0.5, fy - 0.5);
        if fx <= -1.0 || fy <= -1.0 || fx >= pw as f32 || fy >= ph as f32 {
            return ([0; 4], 0);
        }
        let (ix, iy) = (fx.floor(), fy.floor());
        let (kx, ky) = (fx - ix, fy - iy);
        let mut sum = Sum::default();
        for (cy, wy) in [(iy as i64, 1.0 - ky), (iy as i64 + 1, ky)] {
            for (cx, wx) in [(ix as i64, 1.0 - kx), (ix as i64 + 1, kx)] {
                if cx >= 0 && cy >= 0 && cx < pw as i64 && cy < ph as i64 {
                    let i = cy as usize * pw as usize + cx as usize;
                    sum.add(&Sum::of(piece.px(i), piece.cover(i)), wx * wy);
                }
            }
        }
        sum.pixel()
    };

    let aw = (area.2 - area.0) as usize;
    let mut cover = vec![0u8; aw * (area.3 - area.1) as usize];
    layer
        .as_mut()
        .par_chunks_mut(w as usize * 4)
        .skip(area.1 as usize)
        .zip(cover.par_chunks_mut(aw))
        .enumerate()
        .for_each(|(row, (line, cov))| {
            let y = area.1 + row as u32;
            for (i, k) in cov.iter_mut().enumerate() {
                let x = area.0 + i as u32;
                let (src, c) = sample(x, y);
                *k = c;
                if c == 0 {
                    continue;
                }
                let o = x as usize * 4;
                let dst: [u8; 4] = line[o..o + 4].try_into().unwrap();
                // Over nothing, a pixel arrives as it is, with the colour it
                // may have under zero alpha.
                let out = if c == 255 && dst[3] == 0 {
                    src
                } else {
                    paint_over(dst, src, c as f32 / 255.0)
                };
                line[o..o + 4].copy_from_slice(&out);
            }
        });
    (Some(area), cover)
}

/// A weighted sum of pixels: colour times alpha times coverage, alpha times
/// coverage, coverage, and colour times coverage. The last is for pixels that
/// end up fully transparent, whose colour would be lost otherwise.
#[derive(Clone, Copy, Default)]
struct Sum([f32; 8]);

impl Sum {
    fn of(p: [u8; 4], cover: u8) -> Sum {
        let c = cover as f32 / 255.0;
        let a = p[3] as f32 / 255.0 * c;
        let [r, g, b] = [p[0] as f32, p[1] as f32, p[2] as f32];
        Sum([r * a, g * a, b * a, a, c, r * c, g * c, b * c])
    }

    #[inline]
    fn add(&mut self, o: &Sum, k: f32) {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a += b * k;
        }
    }

    fn pixel(&self) -> ([u8; 4], u8) {
        let s = &self.0;
        let c = s[4].min(1.0);
        let cover = (c * 255.0 + 0.5) as u8;
        if cover == 0 {
            return ([0; 4], 0);
        }
        let a = s[3].clamp(0.0, c);
        let alpha = (a / c * 255.0 + 0.5) as u8;
        let (from, k) = if alpha > 0 { (0, s[3]) } else { (5, s[4]) };
        let ch = |i: usize| (s[from + i] / k + 0.5).clamp(0.0, 255.0) as u8;
        ([ch(0), ch(1), ch(2), alpha], cover)
    }
}

/// Which source pixels make one target pixel, and how much of each.
struct Taps {
    first: usize,
    weights: Vec<f32>,
}

/// Catmull-Rom weights for target pixels `from..to` of `target`, widened
/// when shrinking so that every source pixel counts.
fn taps(source: u32, target: u32, flip: bool, from: u32, to: u32) -> Vec<Taps> {
    let scale = source as f32 / target as f32;
    let wide = scale.max(1.0);
    let kernel = |x: f32| {
        let x = x.abs();
        if x < 1.0 {
            (1.5 * x - 2.5) * x * x + 1.0
        } else if x < 2.0 {
            ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
        } else {
            0.0
        }
    };
    (from..to)
        .map(|i| {
            let i = if flip { target - 1 - i } else { i };
            let at = (i as f32 + 0.5) * scale;
            let first = (at - 2.0 * wide).floor().max(0.0) as usize;
            let last = ((at + 2.0 * wide).ceil() as usize).min(source as usize);
            let mut weights: Vec<f32> = (first..last)
                .map(|s| kernel((s as f32 + 0.5 - at) / wide))
                .collect();
            let sum: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|w| *w /= sum);
            Taps { first, weights }
        })
        .collect()
}

/// Resize to `target`, mirrored if asked, and return only the part `clip`.
fn resize(src: &Piece, target: (u32, u32), flip: (bool, bool), clip: Area) -> Piece {
    let (sw, sh) = src.pixels.dimensions();
    let across = taps(sw, target.0, flip.0, clip.0, clip.2);
    let down = taps(sh, target.1, flip.1, clip.1, clip.3);
    // Only these source columns are needed.
    let x0 = across.iter().map(|t| t.first).min().unwrap_or(0);
    let x1 = across.iter().map(|t| t.first + t.weights.len()).max().unwrap_or(0);
    let mut out = RgbaImage::new(clip.2 - clip.0, clip.3 - clip.1);
    let w = out.width() as usize;
    let mut cover = vec![0u8; w * out.height() as usize];
    out.as_mut()
        .par_chunks_mut(w * 4)
        .zip(cover.par_chunks_mut(w))
        .zip(&down)
        .for_each_init(
            || vec![Sum::default(); x1 - x0],
            |line, ((px, cov), rows)| {
                line.fill(Sum::default());
                for (n, k) in rows.weights.iter().enumerate() {
                    let row = (rows.first + n) * sw as usize;
                    for (i, s) in line.iter_mut().enumerate() {
                        let at = row + x0 + i;
                        s.add(&Sum::of(src.px(at), src.cover(at)), *k);
                    }
                }
                for (i, t) in across.iter().enumerate() {
                    let mut sum = Sum::default();
                    for (s, k) in line[t.first - x0..].iter().zip(&t.weights) {
                        sum.add(s, *k);
                    }
                    let (p, c) = sum.pixel();
                    px[i * 4..i * 4 + 4].copy_from_slice(&p);
                    cov[i] = c;
                }
            },
        );
    Piece {
        pixels: Arc::new(out),
        cover: src.cover.is_some().then(|| Arc::new(cover)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const TOP_LEFT: (f32, f32) = (-1.0, -1.0);

    fn doc(w: u32, h: u32) -> Doc {
        let st = DocState::new(Layer::new("a", RgbaImage::new(w, h)));
        Doc::new(st, "t".into(), "New")
    }

    /// Left half red, right half blue, the top row transparent green.
    fn logo(w: u32, h: u32) -> Arc<RgbaImage> {
        Arc::new(RgbaImage::from_fn(w, h, |x, y| {
            Rgba(if y == 0 {
                [0, 255, 0, 0]
            } else if x < w / 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        }))
    }

    fn pasted(w: u32, h: u32, img: Arc<RgbaImage>) -> Doc {
        let mut d = doc(w, h);
        d.state.paste_layer(img, (0, 0));
        d.commit("Paste");
        d
    }

    fn change(d: &mut Doc, f: impl FnOnce(&mut ShapeBox)) {
        let mut e = LiftEdit::new(0, d, Sampling::Smooth).unwrap();
        f(&mut e.lift.bx);
        e.lift.bx = tidy(e.lift.bx, TOP_LEFT);
        e.finish(d);
    }

    fn to(d: &mut Doc, a: (f32, f32), b: (f32, f32)) {
        change(d, |bx| *bx = ShapeBox::from_corners(a, b));
    }

    fn px(d: &Doc, x: u32, y: u32) -> [u8; 4] {
        d.state.active_layer().pixels.get_pixel(x, y).0
    }

    #[test]
    fn shrink_then_grow_back_loses_nothing() {
        let img = logo(16, 8);
        let mut d = pasted(32, 32, img.clone());
        to(&mut d, (0.0, 0.0), (4.0, 2.0));
        assert_eq!(d.state.selection.as_ref().unwrap().bounds(), Some((0, 0, 4, 2)));
        assert_eq!(px(&d, 0, 1), [255, 0, 0, 255]);
        assert_eq!(px(&d, 5, 1)[3], 0, "the old place is empty");
        to(&mut d, (3.0, 5.0), (19.0, 13.0));
        let back = image::imageops::crop_imm(&*d.state.active_layer().pixels, 3, 5, 16, 8).to_image();
        assert_eq!(back, *img, "transparent colour included");
    }

    #[test]
    fn enlarging_fills_the_box() {
        let mut d = pasted(32, 32, logo(4, 4));
        to(&mut d, (0.0, 0.0), (16.0, 16.0));
        assert_eq!(px(&d, 0, 15), [255, 0, 0, 255]);
        assert_eq!(px(&d, 15, 15), [0, 0, 255, 255]);
        assert_eq!(px(&d, 16, 15)[3], 0);
        assert_eq!(px(&d, 2, 0), [0, 255, 0, 0], "colour under zero alpha stays");
    }

    #[test]
    fn dragging_past_the_other_side_mirrors() {
        for sampling in [Sampling::Smooth, Sampling::Nearest] {
            let mut d = pasted(32, 32, logo(8, 8));
            let mut e = LiftEdit::new(0, &d, sampling).unwrap();
            e.lift.sampling = sampling;
            e.lift.bx = ShapeBox::from_corners((16.0, 0.0), (0.0, 16.0));
            e.finish(&mut d);
            assert_eq!(px(&d, 1, 10), [0, 0, 255, 255]);
            assert_eq!(px(&d, 14, 10), [255, 0, 0, 255]);
        }
    }

    #[test]
    fn a_paste_bigger_than_the_image_can_be_shrunk_to_fit() {
        let mut d = pasted(16, 16, logo(64, 64));
        assert_eq!(px(&d, 15, 15), [255, 0, 0, 255], "only its left half fits");
        to(&mut d, (0.0, 0.0), (16.0, 16.0));
        assert_eq!(px(&d, 14, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn off_the_image_and_back() {
        let img = logo(8, 8);
        let mut d = pasted(16, 16, img.clone());
        change(&mut d, |b| b.c.0 -= 100.0);
        assert!(d.state.active_layer().pixels.pixels().all(|p| p.0[3] == 0));
        change(&mut d, |b| b.c.0 += 100.0);
        assert_eq!(px(&d, 7, 7), [0, 0, 255, 255]);
    }

    #[test]
    fn four_quarter_turns_are_exact() {
        // An odd by even size, where the middle falls between pixels.
        let img = logo(9, 6);
        let mut d = pasted(32, 32, img.clone());
        to(&mut d, (10.0, 10.0), (19.0, 16.0));
        change(&mut d, |b| b.angle += std::f32::consts::FRAC_PI_2);
        let (x0, y0, x1, y1) = d.state.selection.as_ref().unwrap().bounds().unwrap();
        assert_eq!((x1 - x0, y1 - y0), (6, 9));
        assert_eq!(px(&d, x0, y0), [255, 0, 0, 255], "left is now up");
        assert_eq!(px(&d, x0, y1 - 1), [0, 0, 255, 255]);
        for _ in 0..3 {
            change(&mut d, |b| b.angle += std::f32::consts::FRAC_PI_2);
        }
        let (x, y, ..) = d.state.selection.as_ref().unwrap().bounds().unwrap();
        let back = image::imageops::crop_imm(&*d.state.active_layer().pixels, x, y, 9, 6).to_image();
        assert_eq!(back, *img);
    }

    #[test]
    fn turned_edges_have_no_dark_fringe() {
        let white = Arc::new(RgbaImage::from_pixel(10, 10, Rgba([255; 4])));
        let mut d = pasted(32, 32, white);
        change(&mut d, |b| {
            b.c = (16.0, 16.0);
            b.angle = 0.5;
        });
        for p in d.state.active_layer().pixels.pixels() {
            assert!(p.0[3] == 0 || p.0[0] >= 254, "{p:?}");
        }
        assert_eq!(px(&d, 16, 16), [255; 4]);
    }

    #[test]
    fn moving_a_selection_leaves_a_hole() {
        let mut d = doc(8, 1);
        d.state.active_pixels_mut().put_pixel(0, 0, Rgba([1, 1, 1, 255]));
        d.state.active_pixels_mut().put_pixel(1, 0, Rgba([2, 2, 2, 255]));
        d.state.selection = Some(Arc::new(Mask::rect(8, 1, 0, 0, 1, 1)));
        d.commit("Set up");
        change(&mut d, |b| b.c.0 += 1.0);
        assert_eq!(px(&d, 0, 0)[3], 0);
        assert_eq!(px(&d, 1, 0), [1, 1, 1, 255]);
        change(&mut d, |b| b.c.0 += 3.0);
        assert_eq!(px(&d, 1, 0), [2, 2, 2, 255], "what it covered is back");
        assert_eq!(px(&d, 4, 0), [1, 1, 1, 255]);
    }

    #[test]
    fn whole_layer_moves_without_a_selection() {
        let mut d = doc(3, 1);
        d.state.active_pixels_mut().put_pixel(0, 0, Rgba([1, 1, 1, 255]));
        d.commit("Set up");
        change(&mut d, |b| b.c.0 += 2.0);
        assert_eq!(px(&d, 2, 0), [1, 1, 1, 255]);
        assert_eq!(px(&d, 0, 0)[3], 0);
        assert!(d.state.selection.is_none());
    }

    #[test]
    fn partly_selected_edges_keep_their_softness() {
        let mut d = doc(8, 1);
        for p in d.state.active_pixels_mut().pixels_mut() {
            p.0 = [200, 100, 50, 255];
        }
        let mut m = Mask::new(8, 1);
        m.set(0, 0, 255);
        m.set(1, 0, 128);
        d.state.selection = Some(Arc::new(m));
        d.commit("Set up");
        change(&mut d, |b| b.c.0 += 4.0);
        assert_eq!(px(&d, 1, 0)[3], 127, "half of it stayed");
        assert_eq!(d.state.selection.as_ref().unwrap().get(5, 0), 128);
    }

    #[test]
    fn undo_brings_the_lift_back_and_painting_ends_it() {
        let mut d = pasted(32, 32, logo(16, 8));
        to(&mut d, (0.0, 0.0), (4.0, 2.0));
        to(&mut d, (0.0, 0.0), (8.0, 4.0));
        d.undo();
        assert_eq!(d.state.live_lift().unwrap().bx.at((1.0, 1.0)), (4.0, 2.0));
        d.redo();
        assert_eq!(d.state.live_lift().unwrap().bx.at((1.0, 1.0)), (8.0, 4.0));
        d.state.active_pixels_mut().put_pixel(0, 0, Rgba([9; 4]));
        assert!(d.state.live_lift().is_none());
        d.commit("Paint");
        // Now the painted pixels are what gets lifted.
        change(&mut d, |b| b.c.0 += 10.0);
        assert_eq!(px(&d, 10, 0), [9; 4]);
    }

    #[test]
    fn the_opposite_corner_stays_put() {
        let b = ShapeBox::from_corners((2.0, 2.0), (12.0, 12.0));
        // Half way between pixels, where both ends could round.
        let t = tidy(b.drag_handle((-1, -1), (4.5, 4.5), None), (1.0, 1.0));
        assert_eq!(t.at((1.0, 1.0)), (12.0, 12.0));
        // Never down to nothing.
        let t = tidy(b.drag_handle((1, 1), (2.0, 2.0), None), TOP_LEFT);
        assert_eq!((t.hw * 2.0, t.hh * 2.0), (1.0, 1.0));
    }

    #[test]
    fn a_paste_centres_and_keeps_its_originals() {
        let mut d = pasted(32, 32, logo(16, 8));
        to(&mut d, (0.0, 0.0), (7.0, 4.0));
        for whole_layer in [false, true] {
            assert!(centre(0, &mut d, whole_layer));
            let b = d.state.selection.as_ref().unwrap().bounds().unwrap();
            assert_eq!((b.1, b.3), (14, 18));
            assert!(b.0 == 12 || b.0 == 13, "{b:?}");
            assert_eq!(b.2 - b.0, 7);
            // Half a pixel off can't get better, so it stays.
            assert!(!centre(0, &mut d, whole_layer));
            change(&mut d, |b| b.c.0 += 9.0);
        }
        change(&mut d, |b| {
            b.c.0 -= 9.0;
            *b = b.resized(16.0, 8.0);
        });
        let b = d.state.selection.as_ref().unwrap().bounds().unwrap();
        let px = &d.state.active_layer().pixels;
        let back = image::imageops::crop_imm(&**px, b.0, b.1, 16, 8).to_image();
        assert_eq!(back, *logo(16, 8));
    }

    #[test]
    fn a_paste_bigger_than_the_image_centres() {
        let mut d = pasted(16, 16, logo(64, 64));
        assert!(centre(0, &mut d, false));
        assert_eq!(px(&d, 7, 8), [255, 0, 0, 255]);
        assert_eq!(px(&d, 8, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn a_layer_centres_by_what_can_be_seen() {
        let mut d = doc(20, 20);
        assert!(!centre(0, &mut d, true), "an empty layer has no middle");
        for (x, y) in [(1, 2), (2, 2), (1, 3), (2, 3)] {
            d.state.active_pixels_mut().put_pixel(x, y, Rgba([5, 6, 7, 255]));
        }
        // Part of it selected: the layer still moves as one.
        d.state.selection = Some(Arc::new(Mask::rect(20, 20, 1, 2, 2, 3)));
        d.commit("Set up");
        assert!(centre(0, &mut d, true));
        for y in 0..20 {
            for x in 0..20 {
                let inside = (9..11).contains(&x) && (9..11).contains(&y);
                assert_eq!(px(&d, x, y)[3] == 255, inside, "{x} {y}");
            }
        }
        assert!(d.state.selection.is_none());
        assert!(!centre(0, &mut d, true));
    }

    #[test]
    fn a_change_taken_back_records_nothing() {
        let mut d = pasted(32, 32, logo(8, 8));
        let steps = d.history.len();
        let before = d.state.active_layer().pixels.clone();
        let mut e = LiftEdit::new(0, &d, Sampling::Smooth).unwrap();
        let at = e.lift.bx;
        e.lift.bx.c.0 += 5.0;
        e.draw(&mut d);
        assert_ne!(*d.state.active_layer().pixels, *before);
        e.lift.bx = at;
        e.finish(&mut d);
        assert_eq!(d.history.len(), steps);
        assert_eq!(*d.state.active_layer().pixels, *before);
    }
}
