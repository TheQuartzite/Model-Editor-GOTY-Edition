//! The two app icons as line art that can draw itself, stroke by stroke, for the
//! launch animation. Coordinates are those of the icon SVGs (128 × 128).

use egui::{pos2, Color32, Pos2, Rect, Shape, Stroke};

use crate::{p, parallelogram};

/// The lit face of a sign, and what is printed on it.
pub(crate) const PAPER: Color32 = Color32::from_rgb(0xDD, 0xE9, 0xF3);
pub(crate) const INK: Color32 = Color32::from_rgb(0x0B, 0x18, 0x2B);

/// A small picture that says what a page is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pictogram {
    Folder,
    Brush,
    Keys,
    Pointer,
}

impl Pictogram {
    /// Draw it into `rect` (a square) in `ink`; `paper` is what lies behind it.
    pub fn paint(self, painter: &egui::Painter, rect: Rect, ink: Color32, paper: Color32) {
        let k = rect.width() / 24.0;
        let at = |x: f32, y: f32| rect.min + egui::vec2(x, y) * k;
        let shape = |pts: &[(f32, f32)], col| {
            let pts = pts.iter().map(|(x, y)| at(*x, *y)).collect();
            painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
        };
        let block = |x: f32, y: f32, w: f32, h: f32, col| {
            painter.rect_filled(Rect::from_min_max(at(x, y), at(x + w, y + h)), 0.0, col);
        };
        match self {
            Pictogram::Folder => {
                shape(&[(1.0, 3.0), (9.0, 3.0), (11.5, 6.0), (1.0, 6.0)], ink);
                block(1.0, 6.0, 22.0, 15.0, ink);
                block(3.0, 9.0, 18.0, 1.5, paper);
            }
            Pictogram::Brush => {
                shape(&[(20.5, 1.0), (23.0, 3.5), (13.0, 14.5), (9.5, 11.0)], ink);
                shape(&[(8.5, 12.2), (11.8, 15.5), (9.8, 17.5), (6.5, 14.2)], ink);
                shape(
                    &[
                        (5.6, 15.2),
                        (8.8, 18.4),
                        (6.5, 21.8),
                        (1.0, 23.0),
                        (2.6, 17.6),
                    ],
                    ink,
                );
            }
            Pictogram::Keys => {
                for (x, y, w) in [(1.0, 3.0, 10.0), (13.0, 3.0, 10.0), (1.0, 13.0, 22.0)] {
                    block(x, y, w, 8.0, ink);
                }
                block(3.0, 9.0, 6.0, 1.0, paper);
                block(15.0, 9.0, 6.0, 1.0, paper);
                block(3.0, 19.0, 18.0, 1.0, paper);
            }
            Pictogram::Pointer => {
                // A pointer inside the corners of a frame.
                for (x, y, dx, dy) in [
                    (1.0, 1.0, 1.0, 1.0),
                    (23.0, 1.0, -1.0, 1.0),
                    (1.0, 23.0, 1.0, -1.0),
                    (23.0, 23.0, -1.0, -1.0),
                ] {
                    for (w, h) in [(6.0, 2.0), (2.0, 6.0)] {
                        let r = Rect::from_two_pos(at(x, y), at(x + w * dx, y + h * dy));
                        painter.rect_filled(r, 0.0, ink);
                    }
                }
                shape(&[(8.0, 5.0), (17.5, 14.0), (8.0, 14.0)], ink);
                shape(&[(8.0, 13.5), (12.0, 13.5), (8.0, 18.0)], ink);
                shape(
                    &[(11.2, 13.0), (13.6, 12.0), (16.0, 18.0), (13.6, 19.0)],
                    ink,
                );
            }
        }
    }
}

/// One stroke of a drawing.
struct Line {
    pts: Vec<Pos2>,
    width: f32,
    color: Color32,
    /// Flat colour that fades in once the stroke is drawn. Convex shapes only.
    fill: Option<Color32>,
    /// When it is drawn, as a part (0..1) of the whole drawing.
    from: f32,
    to: f32,
}

pub struct Drawing {
    lines: Vec<Line>,
}

/// Builds the points of a stroke with SVG-like moves.
struct Pen(Vec<Pos2>);

impl Pen {
    fn at(x: f32, y: f32) -> Self {
        Pen(vec![pos2(x, y)])
    }

    fn line(mut self, x: f32, y: f32) -> Self {
        self.0.push(pos2(x, y));
        self
    }

    /// A cubic Bézier curve, by absolute points.
    fn curve(mut self, a: [f32; 2], b: [f32; 2], to: [f32; 2]) -> Self {
        let s = *self.0.last().expect("a pen always has a point");
        const N: usize = 14;
        for i in 1..=N {
            let t = i as f32 / N as f32;
            let u = 1.0 - t;
            let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.0.push(pos2(
                k0 * s.x + k1 * a[0] + k2 * b[0] + k3 * to[0],
                k0 * s.y + k1 * a[1] + k2 * b[1] + k3 * to[1],
            ));
        }
        self
    }

    /// A quadratic Bézier curve, by absolute points.
    fn bend(self, c: [f32; 2], to: [f32; 2]) -> Self {
        let s = *self.0.last().expect("a pen always has a point");
        let k = 2.0 / 3.0;
        self.curve(
            [s.x + (c[0] - s.x) * k, s.y + (c[1] - s.y) * k],
            [to[0] + (c[0] - to[0]) * k, to[1] + (c[1] - to[1]) * k],
            to,
        )
    }

    fn close(mut self) -> Self {
        let first = self.0[0];
        self.0.push(first);
        self
    }

    fn circle(x: f32, y: f32, r: f32) -> Self {
        const N: usize = 28;
        Pen((0..=N)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / N as f32 - std::f32::consts::FRAC_PI_2;
                pos2(x + r * a.cos(), y + r * a.sin())
            })
            .collect())
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Self {
        Pen::at(x, y)
            .line(x + w, y)
            .line(x + w, y + h)
            .line(x, y + h)
            .close()
    }

    fn turned(mut self, degrees: f32, cx: f32, cy: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        for q in &mut self.0 {
            let (x, y) = (q.x - cx, q.y - cy);
            *q = pos2(cx + x * c - y * s, cy + x * s + y * c);
        }
        self
    }
}

impl Drawing {
    fn add(
        &mut self,
        pen: Pen,
        width: f32,
        color: Color32,
        fill: Option<Color32>,
        from: f32,
        to: f32,
    ) {
        self.lines.push(Line {
            pts: pen.0,
            width,
            color,
            fill,
            from,
            to,
        });
    }

    /// The model editor's icon: a train, side view, under a dimension line.
    pub fn train() -> Self {
        let c = p();
        let mut d = Drawing { lines: Vec::new() };
        // Dimension line: measured first, like a real drawing.
        for (pen, from, to) in [
            (Pen::at(18.0, 26.0).line(18.0, 36.0), 0.0, 0.1),
            (Pen::at(18.0, 31.0).line(110.0, 31.0), 0.05, 0.4),
            (Pen::at(110.0, 26.0).line(110.0, 36.0), 0.35, 0.45),
        ] {
            d.add(pen, 1.5, c.muted, None, from, to);
        }
        let body = Pen::at(18.0, 80.0)
            .line(18.0, 52.0)
            .bend([18.0, 44.0], [26.0, 44.0])
            .line(76.0, 44.0)
            .bend([96.0, 44.0], [108.0, 60.0])
            .bend([113.0, 67.0], [112.0, 80.0])
            .close();
        d.add(body, 3.5, c.accent, Some(c.panel), 0.1, 0.7);
        d.add(
            Pen::at(18.0, 70.0).line(111.0, 70.0),
            2.5,
            c.accent,
            None,
            0.45,
            0.75,
        );
        d.add(
            Pen::at(86.0, 52.0)
                .bend([97.0, 53.0], [103.0, 62.0])
                .line(86.0, 62.0)
                .close(),
            2.5,
            c.accent,
            Some(c.accent.gamma_multiply(0.35)),
            0.5,
            0.8,
        );
        for (i, x) in [25.0, 41.0, 57.0].into_iter().enumerate() {
            let from = 0.5 + 0.08 * i as f32;
            d.add(
                Pen::rect(x, 52.0, 11.0, 9.0),
                1.0,
                c.text,
                Some(c.text),
                from,
                from + 0.18,
            );
        }
        for (i, x) in [32.0, 48.0, 82.0, 98.0].into_iter().enumerate() {
            let from = 0.55 + 0.07 * i as f32;
            d.add(
                Pen::circle(x, 84.0, 6.0),
                3.0,
                c.accent,
                Some(c.chrome),
                from,
                from + 0.24,
            );
        }
        d
    }

    /// Malen.org's icon: a palette with four paints, and a brush.
    pub fn palette() -> Self {
        let c = p();
        let mut d = Drawing { lines: Vec::new() };
        let palette = Pen::at(60.0, 22.0)
            .curve([34.0, 22.0], [18.0, 40.0], [18.0, 60.0])
            .curve([18.0, 80.0], [34.0, 92.0], [50.0, 92.0])
            .curve([58.0, 92.0], [60.0, 87.0], [58.0, 82.0])
            .curve([56.0, 77.0], [58.0, 72.0], [65.0, 72.0])
            .line(75.0, 72.0)
            .curve([89.0, 72.0], [100.0, 64.0], [100.0, 52.0])
            .curve([100.0, 35.0], [82.0, 22.0], [60.0, 22.0]);
        d.add(palette, 3.5, c.accent, None, 0.0, 0.6);
        d.add(
            Pen::circle(38.0, 66.0, 6.0),
            2.5,
            c.accent,
            None,
            0.35,
            0.55,
        );
        for (i, (x, y, col)) in [
            (36.0, 47.0, c.err),
            (54.0, 35.0, c.warn),
            (75.0, 36.0, c.ok),
            (88.0, 50.0, c.accent),
        ]
        .into_iter()
        .enumerate()
        {
            let from = 0.45 + 0.08 * i as f32;
            d.add(
                Pen::circle(x, y, 6.5),
                1.0,
                col,
                Some(col),
                from,
                from + 0.15,
            );
        }
        let brush = [
            (Pen::rect(88.0, 44.0, 8.0, 34.0), c.text),
            (Pen::rect(87.0, 76.0, 10.0, 7.0), c.muted),
            (
                Pen::at(87.0, 83.0)
                    .line(97.0, 83.0)
                    .curve([97.0, 91.0], [95.0, 97.0], [92.0, 100.0])
                    .curve([89.0, 97.0], [87.0, 91.0], [87.0, 83.0]),
                c.accent,
            ),
        ];
        for (i, (pen, col)) in brush.into_iter().enumerate() {
            let from = 0.65 + 0.08 * i as f32;
            d.add(
                pen.turned(40.0, 92.0, 78.0),
                1.0,
                col,
                Some(col),
                from,
                from + 0.18,
            );
        }
        d
    }

    /// Draw it on a lit sign, into `rect` (a square), `t` of the way through (0..1).
    pub fn paint_on_paper(&self, painter: &egui::Painter, rect: Rect, t: f32) {
        // The accent is too pale to read on a light ground.
        let accent = p().accent;
        let on_paper = |col| {
            if col == accent {
                Color32::from_rgb(0x1D, 0x72, 0x9C)
            } else {
                col
            }
        };
        let k = rect.width() / 128.0;
        let place = |q: Pos2| rect.min + q.to_vec2() * k;
        for l in &self.lines {
            let part = ((t - l.from) / (l.to - l.from)).clamp(0.0, 1.0);
            if part <= 0.0 {
                continue;
            }
            let eased = egui::emath::easing::cubic_in_out(part);
            let pts: Vec<Pos2> = trim(&l.pts, eased).into_iter().map(place).collect();
            if let Some(fill) = l.fill {
                // The colour comes in over the last part of the stroke.
                let a = ((part - 0.6) / 0.4).clamp(0.0, 1.0);
                if a > 0.0 {
                    let all = l.pts[..l.pts.len() - 1]
                        .iter()
                        .copied()
                        .map(place)
                        .collect();
                    painter.add(Shape::convex_polygon(
                        all,
                        fill.gamma_multiply(a),
                        Stroke::NONE,
                    ));
                }
            }
            let tip = pts.last().copied();
            let stroke = Stroke::new(l.width * k, on_paper(l.color));
            // Joined up properly once a closed shape is complete.
            if part >= 1.0 && l.pts.first() == l.pts.last() {
                painter.add(Shape::closed_line(pts[1..].to_vec(), stroke));
            } else {
                painter.add(Shape::line(pts, stroke));
            }
            // The pen's bright point, while it is still moving.
            if let (Some(tip), true) = (tip, part < 1.0) {
                let s = 3.0 * k.max(1.0);
                parallelogram(
                    painter,
                    tip.x - s,
                    tip.y - s,
                    s * 1.4,
                    s * 2.0,
                    s * 0.6,
                    INK,
                );
            }
        }
    }
}

/// The first `t` (0..1) of a polyline, by length.
fn trim(pts: &[Pos2], t: f32) -> Vec<Pos2> {
    if t >= 1.0 {
        return pts.to_vec();
    }
    let total: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = total * t;
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        let len = w[0].distance(w[1]);
        if len >= left {
            out.push(w[0].lerp(w[1], if len > 0.0 { left / len } else { 0.0 }));
            break;
        }
        left -= len;
        out.push(w[1]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_cuts_by_length() {
        let pts = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 30.0)];
        assert_eq!(trim(&pts, 0.5).last(), Some(&pos2(10.0, 10.0)));
        assert_eq!(trim(&pts, 0.0).last(), Some(&pos2(0.0, 0.0)));
        assert_eq!(trim(&pts, 1.0), pts);
    }

    #[test]
    fn drawings_finish_in_time() {
        for d in [Drawing::train(), Drawing::palette()] {
            assert!(d.lines.iter().all(|l| l.from < l.to && l.to <= 1.0));
        }
    }
}
