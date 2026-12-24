//! "Numbers" in the preview's Labels row: every `labelList` label highlighted,
//! with its number in the list, so a misplaced one can be found in the `.mdl`.
//!
//! Drawn over the 3D view, so labels inside or behind the body show too. One
//! that faces away from the camera, where the game wouldn't show its text, is
//! drawn faintly.

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use tpf3_formats::scene::Label;

use crate::theme;

/// A label as it lies on the screen.
struct Mark {
    /// Index into the scene's labels.
    index: usize,
    /// Lower left, lower right, upper right, upper left of its rectangle.
    corners: [Pos2; 4],
    /// Its text faces the camera.
    facing: bool,
    distance: f32,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| a[k] - b[k])
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

fn at(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

/// Where a point lands on screen, also past the edges of the view: a label that
/// is only partly in view is still drawn.
fn project(view_proj: &[f32; 16], p: [f32; 3], rect: Rect) -> Option<Pos2> {
    let m = view_proj;
    let c: [f32; 4] =
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
    (c[3] > 1e-3).then(|| {
        egui::pos2(
            rect.left() + (c[0] / c[3] * 0.5 + 0.5) * rect.width(),
            rect.top() + (0.5 - c[1] / c[3] * 0.5) * rect.height(),
        )
    })
}

/// The labels in view, nearest first. `pose` is where the playing animation has
/// moved each label's node.
fn marks(
    labels: &[Label],
    pose: &[[f32; 16]],
    view_proj: &[f32; 16],
    eye: [f32; 3],
    rect: Rect,
) -> Vec<Mark> {
    let mut out: Vec<Mark> = labels
        .iter()
        .enumerate()
        .filter_map(|(index, l)| {
            let [w, h] = l.size;
            let c = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(|[x, y]| {
                let p = at(&l.transf, [x, y, 0.0]);
                pose.get(index).map_or(p, |m| at(m, p))
            });
            let mut corners = [Pos2::ZERO; 4];
            for (to, p) in corners.iter_mut().zip(c) {
                *to = project(view_proj, p, rect)?;
            }
            if !Rect::from_points(&corners).intersects(rect) {
                return None;
            }
            // The text faces along X × Y, whatever the third column says.
            let (x, y) = (sub(c[1], c[0]), sub(c[3], c[0]));
            let normal = [
                x[1] * y[2] - x[2] * y[1],
                x[2] * y[0] - x[0] * y[2],
                x[0] * y[1] - x[1] * y[0],
            ];
            let middle = [0, 1, 2].map(|k| (c[0][k] + c[2][k]) * 0.5);
            let to_eye = sub(eye, middle);
            Some(Mark {
                index,
                corners,
                facing: dot(normal, to_eye) > 0.0,
                distance: dot(to_eye, to_eye),
            })
        })
        .collect();
    // Labels that face the camera get the better places for their numbers.
    out.sort_by(|a, b| {
        b.facing
            .cmp(&a.facing)
            .then(a.distance.total_cmp(&b.distance))
    });
    out
}

/// A place for a number of `size` left of its label, clear of those in `taken`:
/// beside the label if there's room, else a row or more up or down. Kept in view.
fn place(corners: &[Pos2; 4], size: Vec2, view: Rect, taken: &[Rect]) -> Rect {
    let b = Rect::from_points(corners);
    let row = size.y + 2.0;
    let room = view.shrink(4.0);
    let try_at = |dy: f32| {
        let c = egui::pos2(b.left() - 5.0 - size.x * 0.5, b.center().y + dy);
        let half = size * 0.5;
        let c = c.max(room.min + half).min(room.max - half);
        Rect::from_center_size(c, size)
    };
    let free = |r: &Rect| !taken.iter().any(|t| t.intersects(*r));
    (0..12)
        .flat_map(|i| [-(i as f32) * row, i as f32 * row])
        .map(try_at)
        .find(free)
        .unwrap_or_else(|| try_at(0.0))
}

/// Draw the highlights and numbers. Returns the label whose number was clicked;
/// `clickable` is off while a tool or a drag has the mouse.
pub fn show(
    ui: &egui::Ui,
    rect: Rect,
    labels: &[Label],
    pose: &[[f32; 16]],
    view_proj: &[f32; 16],
    eye: [f32; 3],
    clickable: bool,
) -> Option<usize> {
    let marks = marks(labels, pose, view_proj, eye, rect);
    let painter = ui.painter_at(rect);
    let p = theme::p();
    let font = egui::FontId::new(13.0, theme::semibold());
    let mut taken: Vec<Rect> = Vec::new();
    let mut clicked = None;
    let placed: Vec<_> = marks
        .iter()
        .map(|m| {
            let text = labels[m.index].number.to_string();
            let g = painter.layout_no_wrap(text, font.clone(), Color32::PLACEHOLDER);
            let size = egui::vec2((g.size().x + 10.0).max(20.0), 19.0);
            let r = place(&m.corners, size, rect, &taken);
            taken.push(r);
            (m, g, r)
        })
        .collect();
    // Farthest first, so what's near ends up on top.
    for (m, g, r) in placed.into_iter().rev() {
        let l = &labels[m.index];
        let sense = if clickable {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let id = ui.scope_id().with(("label-number", m.index));
        let resp = ui.interact(r, id, sense);
        let hot = resp.hovered();
        let strength = if m.facing || hot { 1.0 } else { 0.45 };
        let line = p.accent.gamma_multiply(strength);
        let fill = match (hot, m.facing) {
            (true, _) => 0.45,
            (false, true) => 0.22,
            (false, false) => 0.0,
        };
        painter.add(egui::Shape::convex_polygon(
            m.corners.to_vec(),
            p.accent.gamma_multiply(fill),
            egui::Stroke::NONE,
        ));
        // A dark edge keeps the line visible on a livery of the same colour.
        let dark = p.viewport.gamma_multiply(strength);
        for (width, c) in [(4.0, dark), (if hot { 2.5 } else { 1.5 }, line)] {
            painter.add(egui::Shape::closed_line(
                m.corners.to_vec(),
                egui::Stroke::new(width, c),
            ));
        }
        // Tie a number that had to move to its label.
        let b = Rect::from_points(&m.corners);
        let side = egui::pos2(b.left(), b.center().y);
        if r.distance_to_pos(side) > 8.0 {
            painter.line_segment([r.right_center(), side], egui::Stroke::new(1.0, line));
        }
        let (back, ink) = if m.facing || hot {
            (p.accent, p.on_accent)
        } else {
            (p.viewport.gamma_multiply(0.8), p.accent)
        };
        painter.rect_filled(r, 2.0, back);
        painter.rect_stroke(
            r,
            2.0,
            egui::Stroke::new(1.0, if m.facing { p.viewport } else { line }),
            egui::StrokeKind::Outside,
        );
        painter.galley_with_override_text_color(r.center() - g.size() * 0.5, g, ink);
        let resp = resp.on_hover_ui(|ui| about(ui, l, m.facing, clickable));
        if resp.clicked() {
            clicked = Some(m.index);
        }
    }
    clicked
}

fn about(ui: &mut egui::Ui, l: &Label, facing: bool, clickable: bool) {
    ui.strong(format!("Label {}: {}", l.number, l.kind));
    if let Some(car) = &l.car {
        ui.label(format!("Car {car}"));
    }
    ui.label(format!("{} × {} m", l.size[0], l.size[1]));
    if !facing {
        ui.label("Its text faces away from here.");
    }
    if clickable && l.car.is_none() {
        ui.weak("Click to see its values.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Rect = Rect {
        min: Pos2::ZERO,
        max: egui::pos2(800.0, 600.0),
    };

    /// A 1 × 0.2 m label on the side at `y`, its text facing -Y, or +Y if `far`.
    fn label(number: usize, y: f32, far: bool) -> Label {
        let s = if far { -1.0 } else { 1.0 };
        Label {
            number,
            transf: [
                s, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, y, 2.0, 1.0,
            ],
            size: [1.0, 0.2],
            ..Default::default()
        }
    }

    fn seen(labels: &[Label], pose: &[[f32; 16]], eye: [f32; 3]) -> Vec<Mark> {
        let vp = crate::viewport::camera_for_tests(eye, [0.0, 0.0, 2.0], 800.0 / 600.0);
        marks(labels, pose, &vp, eye, VIEW)
    }

    #[test]
    fn labels_facing_the_camera_come_first() {
        let labels = [label(1, 1.4, true), label(2, -1.4, false)];
        let m = seen(&labels, &[], [0.0, -8.0, 2.0]);
        assert_eq!(m.len(), 2);
        assert!(m[0].facing && m[0].index == 1);
        assert!(!m[1].facing && m[1].index == 0);
        // From the other side it's the other way round.
        let m = seen(&labels, &[], [0.0, 8.0, 2.0]);
        assert!(m[0].facing && m[0].index == 0);
    }

    #[test]
    fn follows_an_animated_node() {
        let labels = [label(1, -1.4, false)];
        let eye = [0.0, -8.0, 2.0];
        let mut up = [0.0; 16];
        (up[0], up[5], up[10], up[15], up[14]) = (1.0, 1.0, 1.0, 1.0, 0.5);
        let (rest, moved) = (seen(&labels, &[], eye), seen(&labels, &[up], eye));
        assert!(moved[0].corners[0].y < rest[0].corners[0].y - 10.0);
    }

    #[test]
    fn numbers_in_one_spot_dont_cover_each_other() {
        let corners = [
            (300.0, 210.0),
            (340.0, 210.0),
            (340.0, 200.0),
            (300.0, 200.0),
        ]
        .map(|(x, y)| egui::pos2(x, y));
        let mut taken = Vec::new();
        for _ in 0..6 {
            let r = place(&corners, egui::vec2(20.0, 19.0), VIEW, &taken);
            assert!(taken.iter().all(|t: &Rect| !t.intersects(r)));
            assert!(VIEW.contains_rect(r));
            taken.push(r);
        }
        assert!(taken[0].right() < 300.0, "beside the label");
    }

    #[test]
    fn a_number_stays_in_view_when_its_label_runs_out() {
        let corners = [
            (-300.0, 210.0),
            (340.0, 210.0),
            (340.0, 100.0),
            (-300.0, 100.0),
        ]
        .map(|(x, y)| egui::pos2(x, y));
        assert!(VIEW.contains_rect(place(&corners, egui::vec2(20.0, 19.0), VIEW, &[])));
    }
}
