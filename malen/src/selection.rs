//! Selection masks: building them from shapes or colour regions, combining
//! them, and tracing their outlines for the "marching ants".

use image::RgbaImage;

/// A per-pixel selection strength, 0 (out) to 255 (fully in).
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SelectMode {
    #[default]
    Replace,
    Add,
    Subtract,
    Intersect,
}

impl SelectMode {
    pub const ALL: [SelectMode; 4] = [
        SelectMode::Replace,
        SelectMode::Add,
        SelectMode::Subtract,
        SelectMode::Intersect,
    ];
    pub fn name(self) -> &'static str {
        match self {
            SelectMode::Replace => "Replace",
            SelectMode::Add => "Add (union)",
            SelectMode::Subtract => "Subtract",
            SelectMode::Intersect => "Intersect",
        }
    }
}

impl Mask {
    pub fn new(w: u32, h: u32) -> Self {
        Mask {
            w,
            h,
            data: vec![0; (w * h) as usize],
        }
    }

    pub fn full(w: u32, h: u32) -> Self {
        Mask {
            w,
            h,
            data: vec![255; (w * h) as usize],
        }
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> u8 {
        if x < self.w && y < self.h {
            self.data[(y * self.w + x) as usize]
        } else {
            0
        }
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, v: u8) {
        if x < self.w && y < self.h {
            self.data[(y * self.w + x) as usize] = v;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.data.iter().all(|&v| v == 0)
    }

    /// Bounding box of selected pixels, exclusive end. `None` if nothing is selected.
    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.h {
            let row = &self.data[(y * self.w) as usize..((y + 1) * self.w) as usize];
            if let Some(first) = row.iter().position(|&v| v > 0) {
                let last = row.iter().rposition(|&v| v > 0).unwrap();
                x0 = x0.min(first as u32);
                x1 = x1.max(last as u32 + 1);
                y0 = y0.min(y);
                y1 = y + 1;
            }
        }
        (x1 > 0).then_some((x0, y0, x1, y1))
    }

    pub fn rect(w: u32, h: u32, x0: i64, y0: i64, x1: i64, y1: i64) -> Self {
        let mut m = Mask::new(w, h);
        let (ax, bx) = (
            x0.min(x1).clamp(0, w as i64) as u32,
            x0.max(x1).clamp(0, w as i64) as u32,
        );
        let (ay, by) = (
            y0.min(y1).clamp(0, h as i64) as u32,
            y0.max(y1).clamp(0, h as i64) as u32,
        );
        for y in ay..by {
            let row = (y * w) as usize;
            m.data[row + ax as usize..row + bx as usize].fill(255);
        }
        m
    }

    /// Antialiased ellipse inscribed in the given box (image coordinates, floats).
    pub fn ellipse(w: u32, h: u32, x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        let mut m = Mask::new(w, h);
        let (ax, bx) = (x0.min(x1), x0.max(x1));
        let (ay, by) = (y0.min(y1), y0.max(y1));
        let (cx, cy) = ((ax + bx) / 2.0, (ay + by) / 2.0);
        let (rx, ry) = ((bx - ax) / 2.0, (by - ay) / 2.0);
        if rx < 0.5 || ry < 0.5 {
            return m;
        }
        let ys = (ay.floor().max(0.0)) as u32;
        let ye = (by.ceil().min(h as f32)) as u32;
        let xs = (ax.floor().max(0.0)) as u32;
        let xe = (bx.ceil().min(w as f32)) as u32;
        for y in ys..ye {
            for x in xs..xe {
                // 4x4 supersampling for a soft edge.
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                        let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                        let dx = (px - cx) / rx;
                        let dy = (py - cy) / ry;
                        if dx * dx + dy * dy <= 1.0 {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    m.set(x, y, ((hits * 255) / 16) as u8);
                }
            }
        }
        m
    }

    /// Fill a closed polygon (even-odd rule), sampling pixel centres.
    pub fn polygon(w: u32, h: u32, pts: &[(f32, f32)]) -> Self {
        let mut m = Mask::new(w, h);
        if pts.len() < 3 {
            return m;
        }
        let mut xs = Vec::new();
        for y in 0..h {
            let py = y as f32 + 0.5;
            xs.clear();
            for i in 0..pts.len() {
                let (ax, ay) = pts[i];
                let (bx, by) = pts[(i + 1) % pts.len()];
                if (ay <= py && by > py) || (by <= py && ay > py) {
                    xs.push(ax + (py - ay) / (by - ay) * (bx - ax));
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for pair in xs.chunks(2) {
                if pair.len() < 2 {
                    break;
                }
                let s = (pair[0] - 0.5).ceil().max(0.0) as u32;
                let e = ((pair[1] - 0.5).floor() + 1.0).clamp(0.0, w as f32) as u32;
                for x in s..e.min(w) {
                    m.set(x, y, 255);
                }
            }
        }
        m
    }

    /// Combine `self` (the existing selection) with `new` using `mode`.
    pub fn combine(existing: Option<&Mask>, new: Mask, mode: SelectMode) -> Mask {
        let Some(old) = existing else {
            return match mode {
                SelectMode::Subtract | SelectMode::Intersect => Mask::new(new.w, new.h),
                _ => new,
            };
        };
        let mut out = new;
        for (o, &e) in out.data.iter_mut().zip(old.data.iter()) {
            *o = match mode {
                SelectMode::Replace => *o,
                SelectMode::Add => (*o).max(e),
                SelectMode::Subtract => ((e as u16 * (255 - *o as u16)) / 255) as u8,
                SelectMode::Intersect => ((e as u16 * *o as u16) / 255) as u8,
            };
        }
        out
    }

    pub fn inverted(&self) -> Mask {
        Mask {
            w: self.w,
            h: self.h,
            data: self.data.iter().map(|v| 255 - v).collect(),
        }
    }

    /// Shift by a whole-pixel offset; pixels moved off the canvas are lost.
    pub fn offset(&self, dx: i64, dy: i64) -> Mask {
        let mut m = Mask::new(self.w, self.h);
        let (w, h) = (self.w as i64, self.h as i64);
        // The columns that stay on the canvas.
        let (x0, x1) = ((-dx).clamp(0, w), (w - dx).clamp(0, w));
        if x0 >= x1 {
            return m;
        }
        for y in (-dy).clamp(0, h)..(h - dy).clamp(0, h) {
            let from = (y * w + x0) as usize..(y * w + x1) as usize;
            let to = ((y + dy) * w + x0 + dx) as usize;
            m.data[to..to + from.len()].copy_from_slice(&self.data[from]);
        }
        m
    }

    /// Outline segments (in pixel-edge coordinates) between selected and
    /// unselected pixels, merged into runs. Threshold is 50%.
    pub fn outline(&self) -> Vec<[(f32, f32); 2]> {
        let (w, h) = (self.w as usize, self.h as usize);
        // Nothing to find outside the box around the selection.
        let Some((bx0, by0, bx1, by1)) = self.bounds() else {
            return Vec::new();
        };
        let (bx0, by0) = (bx0 as usize, by0 as usize);
        let (bx1, by1) = (bx1 as usize, by1 as usize);
        let at = |x: usize, y: usize| self.data[y * w + x] >= 128;
        let mut segs = Vec::new();
        // Horizontal edges: between row y-1 and row y.
        for y in by0..=by1 {
            let mut run: Option<usize> = None;
            for x in bx0..=bx1 {
                let edge = x < w && {
                    let above = y > 0 && at(x, y - 1);
                    let below = y < h && at(x, y);
                    above != below
                };
                match (edge, run) {
                    (true, None) => run = Some(x),
                    (false, Some(s)) => {
                        segs.push([(s as f32, y as f32), (x as f32, y as f32)]);
                        run = None;
                    }
                    _ => {}
                }
            }
        }
        // Vertical edges: between column x-1 and column x. Track open runs per
        // column while walking rows, which keeps memory access row-ordered.
        let mut open: Vec<Option<usize>> = vec![None; w + 1];
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let edge = y < h && {
                    let left = x > 0 && at(x - 1, y);
                    let right = x < w && at(x, y);
                    left != right
                };
                match (edge, open[x]) {
                    (true, None) => open[x] = Some(y),
                    (false, Some(s)) => {
                        segs.push([(x as f32, s as f32), (x as f32, y as f32)]);
                        open[x] = None;
                    }
                    _ => {}
                }
            }
        }
        segs
    }
}

/// Pixels similar in colour to the one at (x, y): the magic wand and the
/// paint bucket share this. `tolerance` is 0..=1.
pub fn color_region(img: &RgbaImage, x: u32, y: u32, tolerance: f32, contiguous: bool) -> Mask {
    let (w, h) = img.dimensions();
    let mut m = Mask::new(w, h);
    if x >= w || y >= h {
        return m;
    }
    let target = img.get_pixel(x, y).0;
    // Distance over RGBA, scaled so tolerance 1.0 matches everything.
    let max_d = (tolerance * tolerance) * (4.0 * 255.0 * 255.0);
    let similar = |p: [u8; 4]| -> bool {
        let mut d = 0f32;
        for c in 0..4 {
            let v = p[c] as f32 - target[c] as f32;
            d += v * v;
        }
        d <= max_d
    };
    if !contiguous {
        for (i, p) in img.pixels().enumerate() {
            if similar(p.0) {
                m.data[i] = 255;
            }
        }
        return m;
    }
    // Scanline flood fill.
    let mut stack = vec![(x, y)];
    while let Some((sx, sy)) = stack.pop() {
        if m.get(sx, sy) != 0 || !similar(img.get_pixel(sx, sy).0) {
            continue;
        }
        let mut l = sx;
        while l > 0 && m.get(l - 1, sy) == 0 && similar(img.get_pixel(l - 1, sy).0) {
            l -= 1;
        }
        let mut r = sx;
        while r + 1 < w && m.get(r + 1, sy) == 0 && similar(img.get_pixel(r + 1, sy).0) {
            r += 1;
        }
        for xx in l..=r {
            m.set(xx, sy, 255);
            if sy > 0 && m.get(xx, sy - 1) == 0 {
                stack.push((xx, sy - 1));
            }
            if sy + 1 < h && m.get(xx, sy + 1) == 0 {
                stack.push((xx, sy + 1));
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_bounds() {
        let m = Mask::rect(10, 10, 2, 3, 5, 7);
        assert_eq!(m.bounds(), Some((2, 3, 5, 7)));
        assert_eq!(m.outline().len(), 4);
    }

    #[test]
    fn moved_selections_lose_what_leaves_the_canvas() {
        let m = Mask::rect(10, 8, 2, 3, 5, 7);
        assert_eq!(m.offset(1, -2), Mask::rect(10, 8, 3, 1, 6, 5));
        assert_eq!(m.offset(-3, 2), Mask::rect(10, 8, 0, 5, 2, 8));
        assert_eq!(m.offset(7, 0), Mask::rect(10, 8, 9, 3, 10, 7));
        for far in [(20, 0), (-20, 0), (0, 20), (0, -20)] {
            assert!(m.offset(far.0, far.1).is_empty());
        }
        // Up against every edge of the canvas.
        assert_eq!(Mask::full(10, 8).outline().len(), 4);
        assert!(Mask::new(10, 8).outline().is_empty());
    }

    #[test]
    fn combine_modes() {
        let a = Mask::rect(4, 1, 0, 0, 2, 1);
        let b = Mask::rect(4, 1, 1, 0, 3, 1);
        assert_eq!(
            Mask::combine(Some(&a), b.clone(), SelectMode::Add).data,
            vec![255, 255, 255, 0]
        );
        assert_eq!(
            Mask::combine(Some(&a), b.clone(), SelectMode::Subtract).data,
            vec![255, 0, 0, 0]
        );
        assert_eq!(
            Mask::combine(Some(&a), b, SelectMode::Intersect).data,
            vec![0, 255, 0, 0]
        );
    }

    #[test]
    fn flood_stops_at_edges() {
        let mut img = RgbaImage::from_pixel(5, 1, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(2, 0, image::Rgba([255, 255, 255, 255]));
        let m = color_region(&img, 0, 0, 0.1, true);
        assert_eq!(m.data, vec![255, 255, 0, 0, 0]);
        let g = color_region(&img, 0, 0, 0.1, false);
        assert_eq!(g.data, vec![255, 255, 0, 255, 255]);
    }

    #[test]
    fn polygon_square() {
        let m = Mask::polygon(4, 4, &[(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]);
        assert_eq!(m.bounds(), Some((1, 1, 3, 3)));
    }
}
