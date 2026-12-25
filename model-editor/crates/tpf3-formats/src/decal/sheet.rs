//! Decal sheets: one image with many decals on it. [`Pieces`] finds the separate
//! pictures on a sheet, so one can be picked with a click.

use image::RgbaImage;

use super::art::CLEAR;

/// Part of an image in pixels: left, top, width, height.
pub type Area = [u32; 4];

/// The sheet is looked at in at most this many squares along its longer side.
const CELLS: u32 = 1024;
/// How far a pixel may be off the colour of the sheet's background and still count
/// as background.
const NEAR: u8 = 12;

/// Where a sheet shows something.
pub struct Pieces {
    /// Side of a square in pixels.
    cell: u32,
    nx: usize,
    ny: usize,
    /// For each square, the pixels in it that show something: left, top, right,
    /// bottom.
    filled: Vec<Option<[u32; 4]>>,
}

impl Pieces {
    pub fn new(img: &RgbaImage) -> Pieces {
        let (w, h) = img.dimensions();
        let cell = w.max(h).div_ceil(CELLS).max(1);
        let (nx, ny) = (w.div_ceil(cell) as usize, h.div_ceil(cell) as usize);
        let paper = paper(img);
        let mut filled: Vec<Option<[u32; 4]>> = vec![None; nx * ny];
        for (x, y, p) in img.enumerate_pixels() {
            let p = p.0;
            let empty =
                p[3] <= CLEAR || paper.is_some_and(|c| (0..3).all(|i| p[i].abs_diff(c[i]) <= NEAR));
            if !empty {
                let c = &mut filled[(y / cell) as usize * nx + (x / cell) as usize];
                let b = c.get_or_insert([x, y, x + 1, y + 1]);
                *b = union(*b, [x, y, x + 1, y + 1]);
            }
        }
        Pieces {
            cell,
            nx,
            ny,
            filled,
        }
    }

    /// The separate pictures, top to bottom. Parts up to about `gap` pixels from each
    /// other count as one, so a number stays whole.
    pub fn find(&self, gap: u32) -> Vec<Area> {
        let (nx, ny) = (self.nx, self.ny);
        // Grow every filled square by half the gap: what touches then is one piece.
        // Neighbouring squares touch as they are, with no gap at all.
        let reach = (gap as f32 / self.cell as f32 / 2.0).round() as usize;
        let row: Vec<bool> = self.filled.iter().map(Option::is_some).collect();
        let grown = grow(&row, nx, ny, 1, nx, reach);
        let grown = grow(&grown, ny, nx, nx, 1, reach);

        let mut seen = vec![false; nx * ny];
        let mut out = Vec::new();
        let mut todo = Vec::new();
        for start in 0..nx * ny {
            if !grown[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            todo.push(start);
            let mut bounds: Option<[u32; 4]> = None;
            while let Some(i) = todo.pop() {
                if let Some(b) = self.filled[i] {
                    bounds = Some(bounds.map_or(b, |a| union(a, b)));
                }
                let (x, y) = (i % nx, i / nx);
                for j in y.saturating_sub(1)..(y + 2).min(ny) {
                    for i in x.saturating_sub(1)..(x + 2).min(nx) {
                        let k = j * nx + i;
                        if grown[k] && !seen[k] {
                            seen[k] = true;
                            todo.push(k);
                        }
                    }
                }
            }
            out.extend(bounds.map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]));
        }
        out.sort_by_key(|a| (a[1], a[0]));
        out
    }
}

/// The smallest area around both.
pub fn join(a: Area, b: Area) -> Area {
    let ends = |a: Area| [a[0], a[1], a[0] + a[2], a[1] + a[3]];
    let u = union(ends(a), ends(b));
    [u[0], u[1], u[2] - u[0], u[3] - u[1]]
}

fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The background colour of a sheet without see-through parts: the one all four
/// corners have.
fn paper(img: &RgbaImage) -> Option<[u8; 4]> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || img.pixels().any(|p| p.0[3] <= CLEAR) {
        return None;
    }
    let c = img.get_pixel(0, 0).0;
    [(w - 1, 0), (0, h - 1), (w - 1, h - 1)]
        .iter()
        .all(|(x, y)| (0..3).all(|i| img.get_pixel(*x, *y).0[i].abs_diff(c[i]) <= NEAR))
        .then_some(c)
}

/// Spread what's set by `reach` squares along lines of `n` squares, `step` apart.
/// There are `lines` of them, `across` apart.
fn grow(
    on: &[bool],
    n: usize,
    lines: usize,
    step: usize,
    across: usize,
    reach: usize,
) -> Vec<bool> {
    if reach == 0 {
        return on.to_vec();
    }
    let mut out = vec![false; on.len()];
    for l in 0..lines {
        // Up to where this line is filled already, so no square is set twice.
        let mut done = 0;
        for i in (0..n).filter(|i| on[l * across + i * step]) {
            for k in done.max(i.saturating_sub(reach))..(i + reach + 1).min(n) {
                out[l * across + k * step] = true;
            }
            done = i + reach + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// Two digits 6 pixels apart, and a logo well below them.
    fn sheet(back: Rgba<u8>) -> RgbaImage {
        let mut img = RgbaImage::from_pixel(400, 300, back);
        for [x, y, w, h] in [[20, 10, 30, 50], [56, 10, 30, 50], [100, 200, 120, 40]] {
            for j in y..y + h {
                for i in x..x + w {
                    img.put_pixel(i, j, Rgba([200, 30, 30, 255]));
                }
            }
        }
        img
    }

    #[test]
    fn finds_the_pictures_on_a_sheet() {
        // On a clear sheet and on plain white paper.
        for back in [Rgba([0, 0, 0, 0]), Rgba([255, 255, 255, 255])] {
            let p = Pieces::new(&sheet(back));
            let logo = [100, 200, 120, 40];
            assert_eq!(p.find(0), [[20, 10, 30, 50], [56, 10, 30, 50], logo]);
            assert_eq!(p.find(10), [[20, 10, 66, 50], logo]);
            assert_eq!(p.find(400), [[20, 10, 200, 230]]);
        }
    }

    #[test]
    fn big_sheets_keep_exact_edges() {
        let mut img = RgbaImage::new(4000, 1000);
        for (x, y) in [(1001, 503), (1003, 507), (3999, 999)] {
            img.put_pixel(x, y, Rgba([9, 9, 9, 255]));
        }
        let p = Pieces::new(&img);
        assert_eq!(p.find(8), [[1001, 503, 3, 5], [3999, 999, 1, 1]]);
        assert!(Pieces::new(&RgbaImage::new(64, 64)).find(9).is_empty());
    }

    #[test]
    fn joins_areas() {
        assert_eq!(join([10, 10, 5, 5], [30, 0, 10, 12]), [10, 0, 30, 15]);
    }
}
