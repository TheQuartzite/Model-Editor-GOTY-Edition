//! Malen.org's own tool icons, drawn as simple vector shapes so there are
//! no image assets to ship (and nothing borrowed from other apps).

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};

use crate::settings::Tool;

pub fn tool_icon(p: &Painter, r: Rect, tool: Tool, fg: Color32) {
    let s = Stroke::new(1.6, fg);
    let thin = Stroke::new(1.0, fg);
    let c = r.center();
    let u = r.width().min(r.height()) / 20.0; // design grid: 20 units across
    let pt = |x: f32, y: f32| -> Pos2 { c + vec2(x * u, y * u) };
    let dashed = |a: Pos2, b: Pos2| Shape::dashed_line(&[a, b], thin, 2.0 * u, 1.5 * u);
    match tool {
        Tool::RectSelect => {
            let (a, b, cc, d) = (pt(-7.0, -6.0), pt(7.0, -6.0), pt(7.0, 6.0), pt(-7.0, 6.0));
            for (x, y) in [(a, b), (b, cc), (cc, d), (d, a)] {
                p.extend(dashed(x, y));
            }
        }
        Tool::EllipseSelect => {
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    pt(7.5 * t.cos(), 5.5 * t.sin())
                })
                .collect();
            p.extend(Shape::dashed_line(&pts, thin, 2.0 * u, 1.5 * u));
        }
        Tool::Lasso => {
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    pt(6.5 * t.cos() + 0.8 * (3.0 * t).sin(), -1.5 + 4.5 * t.sin())
                })
                .collect();
            p.extend(Shape::dashed_line(&pts, thin, 2.0 * u, 1.5 * u));
            p.line_segment([pt(-1.0, 3.0), pt(-3.0, 8.0)], s);
        }
        Tool::MagicWand => {
            p.line_segment([pt(-6.0, 7.0), pt(3.0, -2.0)], Stroke::new(2.2, fg));
            for (dx, dy) in [(0.0, -5.0), (5.0, 0.0), (3.5, -3.5), (6.5, -6.5)] {
                let q = pt(4.0 + dx * 0.6, -3.0 + dy * 0.6);
                p.line_segment([q - vec2(1.2 * u, 0.0), q + vec2(1.2 * u, 0.0)], thin);
                p.line_segment([q - vec2(0.0, 1.2 * u), q + vec2(0.0, 1.2 * u)], thin);
            }
        }
        Tool::MoveSelected | Tool::MoveSelection => {
            if tool == Tool::MoveSelected {
                p.rect_filled(
                    Rect::from_center_size(c, vec2(7.0 * u, 7.0 * u)),
                    1.0,
                    fg.gamma_multiply(0.45),
                );
            } else {
                let (a, b, cc, d) = (pt(-3.5, -3.5), pt(3.5, -3.5), pt(3.5, 3.5), pt(-3.5, 3.5));
                for (x, y) in [(a, b), (b, cc), (cc, d), (d, a)] {
                    p.extend(dashed(x, y));
                }
            }
            for dir in [
                vec2(1.0, 0.0),
                vec2(-1.0, 0.0),
                vec2(0.0, 1.0),
                vec2(0.0, -1.0),
            ] {
                let tip = c + dir * 8.5 * u;
                let side = vec2(-dir.y, dir.x);
                p.line_segment([c + dir * 4.5 * u, tip], s);
                p.add(Shape::convex_polygon(
                    vec![
                        tip,
                        tip - dir * 2.5 * u + side * 2.0 * u,
                        tip - dir * 2.5 * u - side * 2.0 * u,
                    ],
                    fg,
                    Stroke::NONE,
                ));
            }
        }
        Tool::Zoom => {
            p.circle_stroke(pt(-2.0, -2.0), 5.0 * u, s);
            p.line_segment([pt(1.8, 1.8), pt(7.0, 7.0)], Stroke::new(2.6, fg));
            p.line_segment([pt(-4.5, -2.0), pt(0.5, -2.0)], thin);
            p.line_segment([pt(-2.0, -4.5), pt(-2.0, 0.5)], thin);
        }
        Tool::Pan => {
            // An open hand: palm plus four fingers and a thumb.
            p.rect_stroke(
                Rect::from_min_max(pt(-4.5, -1.0), pt(4.5, 7.0)),
                3.0 * u,
                s,
                eframe::egui::StrokeKind::Middle,
            );
            for (i, x) in [-3.5f32, -1.2, 1.2, 3.5].iter().enumerate() {
                let top = if i == 1 || i == 2 { -8.0 } else { -6.5 };
                p.line_segment([pt(*x, -1.0), pt(*x, top)], s);
            }
            p.line_segment([pt(-4.5, 2.5), pt(-7.5, -0.5)], s);
        }
        Tool::Brush => {
            p.line_segment([pt(7.0, -7.0), pt(-1.0, 1.0)], Stroke::new(2.2, fg));
            p.add(Shape::convex_polygon(
                vec![
                    pt(-0.5, 0.0),
                    pt(1.0, 1.5),
                    pt(-3.0, 7.5),
                    pt(-7.0, 7.5),
                    pt(-6.0, 3.5),
                ],
                fg,
                Stroke::NONE,
            ));
        }
        Tool::Pencil => {
            p.line_segment([pt(6.0, -6.0), pt(-4.0, 4.0)], Stroke::new(3.5, fg));
            p.add(Shape::convex_polygon(
                vec![pt(-3.0, 5.5), pt(-5.5, 3.0), pt(-7.0, 7.0)],
                fg,
                Stroke::NONE,
            ));
        }
        Tool::Eraser => {
            let poly = vec![pt(-1.0, -6.0), pt(7.0, 2.0), pt(2.0, 7.0), pt(-6.0, -1.0)];
            p.add(Shape::closed_line(poly, s));
            p.add(Shape::convex_polygon(
                vec![pt(-6.0, -1.0), pt(-1.0, -6.0), pt(2.5, -2.5), pt(-2.5, 2.5)],
                fg,
                Stroke::NONE,
            ));
        }
        Tool::Bucket => {
            let body = vec![pt(-6.0, -1.0), pt(0.0, -7.0), pt(6.0, -1.0), pt(0.0, 5.0)];
            p.add(Shape::closed_line(body, s));
            p.add(Shape::convex_polygon(
                vec![pt(6.0, -1.0), pt(8.0, 4.0), pt(6.5, 6.5), pt(5.0, 4.0)],
                fg,
                Stroke::NONE,
            ));
        }
        Tool::Gradient => {
            let n = 8;
            for i in 0..n {
                let t = i as f32 / (n - 1) as f32;
                let x0 = -7.0 + 14.0 * i as f32 / n as f32;
                let col = fg.gamma_multiply(1.0 - t * 0.9);
                p.rect_filled(
                    Rect::from_min_max(pt(x0, -6.0), pt(x0 + 14.0 / n as f32, 6.0)),
                    0.0,
                    col,
                );
            }
            p.rect_stroke(
                Rect::from_min_max(pt(-7.0, -6.0), pt(7.0, 6.0)),
                0.0,
                thin,
                eframe::egui::StrokeKind::Middle,
            );
        }
        Tool::Picker => {
            p.line_segment([pt(-6.5, 6.5), pt(2.0, -2.0)], Stroke::new(2.2, fg));
            p.circle_filled(pt(4.5, -4.5), 3.2 * u, fg);
        }
    }
}

/// App icon: a palette-like circle with three colour dots. Used for the window.
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 / 2.0;
    let dots = [
        (0.30, 0.38, [214, 64, 52]),
        (0.52, 0.27, [242, 182, 50]),
        (0.70, 0.45, [52, 120, 214]),
    ];
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((fx - c).powi(2) + (fy - c).powi(2)).sqrt() / c;
            let i = ((y * size + x) * 4) as usize;
            if d <= 0.92 {
                let mut col = [238u8, 232, 220, 255];
                // A thumb hole, so it reads as a palette.
                let h =
                    ((fx / size as f32 - 0.38).powi(2) + (fy / size as f32 - 0.70).powi(2)).sqrt();
                if h < 0.09 {
                    continue;
                }
                for (dx, dy, dc) in dots {
                    let dd =
                        ((fx / size as f32 - dx).powi(2) + (fy / size as f32 - dy).powi(2)).sqrt();
                    if dd < 0.09 {
                        col = [dc[0], dc[1], dc[2], 255];
                    }
                }
                buf[i..i + 4].copy_from_slice(&col);
            } else if d <= 1.0 {
                buf[i..i + 4].copy_from_slice(&[60, 52, 44, 255]);
            }
        }
    }
    buf
}
