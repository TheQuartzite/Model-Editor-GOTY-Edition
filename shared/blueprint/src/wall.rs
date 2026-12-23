//! A wall of square panels on hinges, for covering and uncovering things.

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use crate::p;

/// What shows between and behind the panels.
pub(crate) const BEHIND: Color32 = Color32::from_rgb(0x03, 0x06, 0x0D);

/// A panel facing the light.
const FACE: Color32 = Color32::from_rgb(0x23, 0x3B, 0x5C);

pub(crate) struct Wall {
    rect: Rect,
    pub cell: Vec2,
}

/// Where a panel is, for timing its movement. All 0..1.
pub(crate) struct Cell {
    pub from_middle: f32,
    /// From the top left to the bottom right.
    pub along: f32,
    /// Differs from panel to panel, but stays the same for each.
    pub chance: f32,
}

impl Wall {
    pub fn new(rect: Rect) -> Self {
        let fit = |len: f32| len / (len / 128.0).round().max(1.0);
        Wall {
            rect,
            cell: vec2(fit(rect.width()), fit(rect.height())),
        }
    }

    /// The same panels, only those that reach into `rect`.
    pub fn part(&self, rect: Rect) -> Wall {
        let from = ((rect.min - self.rect.min) / self.cell).floor() * self.cell;
        Wall {
            rect: Rect::from_min_max(self.rect.min + from, rect.max),
            cell: self.cell,
        }
    }

    /// Draw every panel. `turned` says how far each is turned away: 0 is shut, 1 is
    /// edge-on and so out of sight.
    pub fn paint(&self, painter: &Painter, turned: impl Fn(&Cell) -> f32) {
        let count = |len: f32, cell: f32| ((len / cell - 0.01).ceil() as usize).max(1);
        let cols = count(self.rect.width(), self.cell.x);
        let rows = count(self.rect.height(), self.cell.y);
        let half = self.rect.size() / 2.0;
        for row in 0..rows {
            for col in 0..cols {
                let min = self.rect.min + vec2(col as f32, row as f32) * self.cell;
                let r = Rect::from_min_size(min, self.cell);
                let off = (r.center() - self.rect.center()) / half;
                let cell = Cell {
                    from_middle: (off.length() / 1.4).min(1.0),
                    along: (col + row) as f32 / (cols + rows - 2).max(1) as f32,
                    chance: chance(col, row),
                };
                panel(painter, r, turned(&cell), cell.chance);
            }
        }
    }
}

fn chance(col: usize, row: usize) -> f32 {
    let n = (col as f32 * 12.9898 + row as f32 * 78.233).sin() * 43_758.547;
    n - n.floor()
}

/// One panel, hinged along its top edge, with the arm that moves it.
fn panel(painter: &Painter, r: Rect, turned: f32, chance: f32) {
    if turned >= 0.999 {
        return;
    }
    let c = p();
    let r = r.shrink(1.0);
    let (sin, cos) = (turned * std::f32::consts::FRAC_PI_2).sin_cos();
    // The free edge is further away than the hinge, so it looks shorter.
    let far = 1.0 / (1.0 + 0.45 * sin);
    let mid = r.center().x;
    let free_y = r.top() + r.height() * cos * far;
    let half = r.width() / 2.0;
    if turned > 0.02 {
        let foot = pos2(mid, r.bottom());
        let grip = pos2(mid, r.top() + (free_y - r.top()) * 0.6);
        let elbow = pos2(mid + r.width() * 0.22 * sin, (foot.y + grip.y) / 2.0);
        let line = Stroke::new(5.0, c.line_strong);
        painter.line_segment([foot, elbow], line);
        painter.line_segment([elbow, grip], line);
        painter.circle_filled(elbow, 5.0, c.muted);
    }
    // Each panel a slightly different shade, darker as it turns from the light.
    let face = c
        .chrome
        .lerp_to_gamma(FACE, 0.45 + 0.3 * chance)
        .lerp_to_gamma(BEHIND, 0.6 * sin.clamp(0.0, 1.0));
    let corners: Vec<Pos2> = vec![
        r.left_top(),
        r.right_top(),
        pos2(mid + half * far, free_y),
        pos2(mid - half * far, free_y),
    ];
    painter.add(Shape::convex_polygon(corners, face, Stroke::NONE));
    // The lamps above catch the hinged edge.
    let edge = Stroke::new(1.0, face.lerp_to_gamma(c.text, 0.16));
    painter.hline(r.x_range(), r.top() + 0.5, edge);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_fit_the_window_exactly() {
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
        let part = w.part(Rect::from_min_max(pos2(384.0, 0.0), pos2(1280.0, 700.0)));
        assert_eq!(part.rect.min, pos2(384.0, 0.0));
        assert_eq!(part.cell, w.cell);
    }
}
