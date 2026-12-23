//! A wall of triangles for covering and uncovering things: the triangles that cross
//! the apps' buttons, at the size of the window.

use egui::{pos2, vec2, Color32, Painter, Rect, Shape, Stroke, Vec2};

use crate::p;

/// What shows before the triangles have opened.
pub(crate) const BEHIND: Color32 = Color32::from_rgb(0x03, 0x06, 0x0D);

/// A triangle while it opens or closes, over its resting colour.
const PASSING: Color32 = Color32::from_rgb(0x1F, 0x35, 0x55);

pub(crate) struct Wall {
    rect: Rect,
    /// A triangle's base and height.
    pub cell: Vec2,
}

/// Where a triangle is, for timing its movement. All 0..1.
pub(crate) struct Cell {
    pub from_middle: f32,
    /// From left to right.
    pub along: f32,
    /// Differs from one to the next, but stays the same for each.
    pub chance: f32,
}

impl Wall {
    pub fn new(rect: Rect) -> Self {
        let fit = |len: f32| len / (len / 160.0).round().max(1.0);
        Wall {
            rect,
            cell: vec2(fit(rect.width()), fit(rect.height())),
        }
    }

    /// The same triangles, only those that reach into `rect`.
    pub fn part(&self, rect: Rect) -> Wall {
        let from = ((rect.min - self.rect.min) / self.cell).floor() * self.cell;
        Wall {
            rect: Rect::from_min_max(self.rect.min + from, rect.max),
            cell: self.cell,
        }
    }

    /// Draw the wall. `open` says how large each triangle is: 0 is nothing, and at 1
    /// they meet and hide what is behind them.
    pub fn paint(&self, painter: &Painter, open: impl Fn(&Cell) -> f32) {
        let count = |len: f32, cell: f32| ((len / cell - 0.01).ceil() as usize).max(1);
        // They interlock, so there are two to each cell and half of one at both ends.
        let cols = count(self.rect.width(), self.cell.x) * 2;
        let rows = count(self.rect.height(), self.cell.y);
        let half = self.rect.size() / 2.0;
        let mut passing = Vec::new();
        for row in 0..rows {
            for col in 0..=cols {
                let middle = self.rect.min + vec2(col as f32 / 2.0, row as f32 + 0.5) * self.cell;
                let off = (middle - self.rect.center()) / half;
                let cell = Cell {
                    from_middle: (off.length() / 1.42).min(1.0),
                    along: col as f32 / cols as f32,
                    chance: chance(col, row),
                };
                let z = open(&cell).clamp(0.0, 1.0);
                if z < 0.02 {
                    continue;
                }
                let up = (col + row) % 2 == 0;
                let triangle = |size: f32, col| {
                    let h = self.cell / 2.0 * size * if up { 1.0 } else { -1.0 };
                    let points = vec![
                        middle + vec2(-h.x, h.y),
                        middle + h,
                        pos2(middle.x, middle.y - h.y),
                    ];
                    Shape::convex_polygon(points, col, Stroke::NONE)
                };
                // A hair too large once open, so nothing shines through the joins.
                painter.add(triangle(if z < 1.0 { z } else { 1.02 }, face(cell.chance)));
                let size = (z * std::f32::consts::PI).sin() * 0.8;
                // Only some light up, so the movement stays quiet.
                if z < 1.0 && size > 0.04 && cell.chance > 0.6 {
                    passing.push(triangle(size, PASSING));
                }
            }
        }
        painter.extend(passing);
    }
}

/// Mostly one colour, with a lighter triangle here and there.
fn face(chance: f32) -> Color32 {
    let c = p();
    let light = if chance > 0.8 { 0.4 } else { chance * 0.15 };
    c.panel.lerp_to_gamma(c.raised, 0.5 + light)
}

fn chance(col: usize, row: usize) -> f32 {
    let n = (col as f32 * 12.9898 + row as f32 * 78.233).sin() * 43_758.547;
    n - n.floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangles_fit_the_window_exactly() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(1277.0, 803.0));
        let w = Wall::new(r);
        for (len, cell) in [(1277.0, w.cell.x), (803.0, w.cell.y)] {
            let n: f32 = len / cell;
            assert!((n - n.round()).abs() < 1e-3);
        }
    }

    #[test]
    fn a_part_lines_up_with_the_whole() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let w = Wall::new(r);
        let part = w.part(Rect::from_min_max(
            pos2(w.cell.x * 4.0, 0.0),
            pos2(1280.0, 700.0),
        ));
        assert!(part.rect.min.distance(pos2(w.cell.x * 4.0, 0.0)) < 0.01);
        assert_eq!(part.cell, w.cell);
    }
}
