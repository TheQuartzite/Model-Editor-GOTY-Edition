//! Placing things in the 3D view: marks that can be clicked, handles to slide, turn
//! and stretch the chosen ones, and clicks that put down something new.
//!
//! A tool puts a [`Placer`] on the viewport while its panel is open, fills in the
//! marks and handles each frame, and acts on the [`Event`]s. What the marks stand
//! for (seats, labels, lights) is the tool's business alone.

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke};

use crate::theme::{self, touch::reach};

pub type Point = [f64; 3];

/// Something in the model, drawn as lines over the 3D view.
#[derive(Default, Clone)]
pub struct Mark {
    /// The middle of it: boxes drawn with Shift take it if this is inside.
    pub at: Point,
    pub lines: Vec<[Point; 2]>,
    /// Its outline, to click and drag it by, filled in while it's chosen.
    pub face: Vec<Point>,
    /// Which way it faces: drawn faintly when that is away from the eye.
    pub faces: Option<Point>,
    pub colour: Color32,
    pub chosen: bool,
    /// Drawn beside it.
    pub name: String,
    /// Shown while the mouse is on it.
    pub hint: String,
}

/// The handles of what is chosen.
#[derive(Default, Clone)]
pub struct Handles {
    pub at: Point,
    /// Arrows to slide it along (unit vectors), and their length in metres.
    pub ways: Vec<Point>,
    pub reach: f64,
    /// A ring to turn it by, about this axis.
    pub turn: Option<Point>,
    /// Squares that can be dragged about in the plane facing `corner_plane`.
    pub corners: Vec<Point>,
    pub corner_plane: Point,
}

/// Where the mouse meets the model or the level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub point: Point,
    /// Which way the surface faces there.
    pub normal: Point,
    /// The part of the scene that was hit; none on a level.
    pub part: Option<usize>,
}

/// What dragging a mark, or clicking to add one, follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground {
    /// The model's surface.
    Surface,
    /// A level this high.
    Level(f64),
    /// The model's surface where there is one, else the level.
    Either(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A mark was clicked, or nothing. With `add`, it joins or leaves the others.
    Choose {
        mark: Option<usize>,
        add: bool,
    },
    /// A box was drawn round these, to add to the others.
    Box(Vec<usize>),
    /// Something new goes here.
    Put(Spot),
    /// A drag begins. Everything until `Drop` is measured from how things are now.
    Grab,
    /// Moved by this much since `Grab`.
    Slide(Point),
    /// Dragged over the surface to here.
    Over(Spot),
    /// Turned by this angle (radians) since `Grab`.
    Turn(f64),
    /// That corner was dragged to here.
    Corner(usize, Point),
    Drop,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hold {
    Way(usize),
    Turn,
    Corner(usize),
    /// A mark, held this far (on screen) from its middle.
    Mark(usize, egui::Vec2),
    Box,
}

struct Drag {
    hold: Hold,
    /// The handles as they were, since the tool moves them along.
    handles: Handles,
    /// Where along or round it was taken hold of, or on the level.
    from: f64,
    from_level: Point,
    pressed: Pos2,
}

pub struct Placer {
    pub marks: Vec<Mark>,
    pub handles: Option<Handles>,
    /// What is about to be added, drawn faintly where the mouse is.
    pub ghost: Vec<Mark>,
    /// Clicks add something, rather than choose.
    pub adding: bool,
    /// The same for all: where new things land and marks are dragged.
    pub ground: Ground,
    /// Hide the model above this height, to see and click what's inside.
    pub cut: Option<f64>,
    /// Where the mouse is on the model, kept up to date while adding.
    pub hover: Option<Spot>,
    pub events: Vec<Event>,
    drag: Option<Drag>,
    under: Option<usize>,
}

impl Default for Placer {
    fn default() -> Self {
        Placer {
            marks: Vec::new(),
            handles: None,
            ghost: Vec::new(),
            adding: false,
            ground: Ground::Surface,
            cut: None,
            hover: None,
            events: Vec::new(),
            drag: None,
            under: None,
        }
    }
}

/// How the view shows the model, for finding what's under the mouse.
pub struct Eye<'a> {
    pub view_proj: &'a [f32; 16],
    pub rect: Rect,
    pub eye: Point,
    /// The model's surface on the ray from the eye through a place on screen.
    pub surface: &'a dyn Fn(Pos2) -> Option<Spot>,
}

/// Pixels round a handle that count as on it.
const NEAR: f32 = 13.0;
const RING: usize = 40;

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn along(a: Point, d: Point, t: f64) -> Point {
    [0, 1, 2].map(|k| a[k] + d[k] * t)
}

fn less(a: Point, b: Point) -> Point {
    [0, 1, 2].map(|k| a[k] - b[k])
}

impl Eye<'_> {
    /// Where a point lands on screen, also past the edges of the view.
    pub fn spot(&self, p: Point) -> Option<Pos2> {
        let (m, p) = (self.view_proj, p.map(|v| v as f32));
        let c: [f32; 4] =
            std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
        (c[3] > 1e-3).then(|| {
            egui::pos2(
                self.rect.left() + (c[0] / c[3] * 0.5 + 0.5) * self.rect.width(),
                self.rect.top() + (0.5 - c[1] / c[3] * 0.5) * self.rect.height(),
            )
        })
    }

    fn ray(&self, pos: Pos2) -> Option<(Point, Point)> {
        crate::viewport::ray(self.view_proj, self.rect, pos)
    }

    /// Where the ray through `pos` meets the plane through `at` that faces `normal`.
    fn on_plane(&self, pos: Pos2, at: Point, normal: Point) -> Option<Point> {
        let (from, dir) = self.ray(pos)?;
        let d = dot(dir, normal);
        let t = dot(less(at, from), normal) / d;
        (d.abs() > 1e-3 && t.is_finite() && t > 0.0).then(|| along(from, dir, t))
    }

    fn on(&self, ground: Ground, pos: Pos2) -> Option<Spot> {
        let level = |z: f64| {
            let up = [0.0, 0.0, 1.0];
            let point = self.on_plane(pos, [0.0, 0.0, z], up)?;
            Some(Spot {
                point,
                normal: up,
                part: None,
            })
        };
        match ground {
            Ground::Surface => (self.surface)(pos),
            Ground::Level(z) => level(z),
            Ground::Either(z) => (self.surface)(pos).or_else(|| level(z)),
        }
    }
}

/// The two directions of a plane, to measure angles in.
fn across(axis: Point) -> (Point, Point) {
    let other = if axis[0].abs() < 0.7 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = cross(axis, other);
    let l = dot(u, u).sqrt().max(1e-9);
    let u = u.map(|v| v / l);
    (u, cross(axis, u))
}

impl Handles {
    fn ring(&self) -> Vec<Point> {
        let Some(axis) = self.turn else {
            return Vec::new();
        };
        let (u, v) = across(axis);
        (0..=RING)
            .map(|i| {
                let (s, c) = (i as f64 / RING as f64 * std::f64::consts::TAU).sin_cos();
                let r = self.reach * 0.62;
                [0, 1, 2].map(|k| self.at[k] + (u[k] * c + v[k] * s) * r)
            })
            .collect()
    }

    /// How far round the ring the mouse is.
    fn angle(&self, e: &Eye, pos: Pos2) -> Option<f64> {
        let axis = self.turn?;
        let p = less(e.on_plane(pos, self.at, axis)?, self.at);
        let (u, v) = across(axis);
        Some(dot(p, v).atan2(dot(p, u)))
    }

    fn way(&self, e: &Eye, i: usize, pos: Pos2) -> Option<f64> {
        let (from, dir) = e.ray(pos)?;
        crate::viewport::along_line(self.at, *self.ways.get(i)?, from, dir)
    }

    fn tip(&self, i: usize) -> Point {
        along(self.at, self.ways[i], self.reach)
    }

    fn under(&self, e: &Eye, pos: Pos2) -> Option<Hold> {
        let near = |p: Point| {
            e.spot(p)
                .map(|s| s.distance(pos))
                .filter(|d| *d < reach(NEAR))
        };
        let corners = self
            .corners
            .iter()
            .enumerate()
            .filter_map(|(i, c)| Some((Hold::Corner(i), near(*c)?)));
        let ways = (0..self.ways.len()).filter_map(|i| {
            // The whole shaft can be held, but not where all of them start.
            let (a, b) = (
                e.spot(along(self.at, self.ways[i], self.reach * 0.35))?,
                e.spot(self.tip(i))?,
            );
            let d = to_line(pos, a, b);
            (d < reach(9.0) || b.distance(pos) < reach(NEAR)).then_some((Hold::Way(i), d))
        });
        let best = corners.chain(ways).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((h, _)) = best {
            return Some(h);
        }
        let ring: Vec<Pos2> = self.ring().into_iter().filter_map(|p| e.spot(p)).collect();
        ring.windows(2)
            .any(|w| to_line(pos, w[0], w[1]) < reach(7.0))
            .then_some(Hold::Turn)
    }
}

fn to_line(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let (ab, ap) = (b - a, p - a);
    let t = (ap.dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

fn inside(p: Pos2, poly: &[Pos2]) -> bool {
    let mut hit = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            hit = !hit;
        }
        j = i;
    }
    hit
}

impl Placer {
    /// A drag is under way.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn mark_under(&self, e: &Eye, pos: Pos2) -> Option<usize> {
        let hits = self.marks.iter().enumerate().filter_map(|(i, m)| {
            let face: Vec<Pos2> = m.face.iter().filter_map(|p| e.spot(*p)).collect();
            let near = e.spot(m.at)?.distance(pos) < reach(9.0)
                || m.lines.iter().any(|l| {
                    matches!((e.spot(l[0]), e.spot(l[1])), (Some(a), Some(b)) if to_line(pos, a, b) < reach(4.0))
                });
            if !near && !(face.len() == m.face.len() && inside(pos, &face)) {
                return None;
            }
            let away = m.faces.is_some_and(|n| dot(n, less(e.eye, m.at)) < 0.0);
            let d = less(m.at, e.eye);
            // What is chosen already comes first, so that it can be dragged.
            Some((i, (away, !m.chosen), dot(d, d)))
        });
        hits.min_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)))
            .map(|(i, ..)| i)
    }

    /// Take the mouse if it's on something. Returns true while it has it, so that
    /// the view doesn't turn as well.
    pub fn mouse(&mut self, ui: &egui::Ui, response: &egui::Response, e: &Eye) -> bool {
        let primary = egui::PointerButton::Primary;
        let shift = ui.input(|i| i.modifiers.shift);
        let hover = response.hover_pos();
        self.hover = None;
        if self.drag.is_none() {
            self.under = None;
        }
        if response.drag_started_by(primary) && !(self.adding && !shift) {
            if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
                self.take_hold(e, pos, shift);
            }
        }
        if let Some(d) = &self.drag {
            let ended = response.drag_stopped() || !response.dragged();
            if let Some(pos) = response.interact_pointer_pos() {
                let ev = self.dragged(e, d, pos, ended);
                self.events.extend(ev);
            }
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if ended {
                self.drag = None;
                self.events.push(Event::Drop);
            }
            ui.ctx().request_repaint();
            return true;
        }
        let Some(pos) = hover else { return false };
        if self.adding {
            self.hover = e.on(self.ground, pos);
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            if let Some(s) = self.hover.filter(|_| response.clicked()) {
                self.events.push(Event::Put(s));
            }
            // The panel is drawn before the view, so it sees this next time.
            if response.clicked() || ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                ui.ctx().request_repaint();
            }
            return false;
        }
        let handle = self.handles.as_ref().and_then(|h| h.under(e, pos));
        self.under = match handle {
            Some(_) => None,
            None => self.mark_under(e, pos),
        };
        if handle.is_some() || self.under.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if response.clicked() && handle.is_none() {
            self.events.push(Event::Choose {
                mark: self.under,
                add: shift,
            });
            ui.ctx().request_repaint();
        }
        false
    }

    fn take_hold(&mut self, e: &Eye, pos: Pos2, shift: bool) {
        let handles = self.handles.clone().unwrap_or_default();
        let hold = match self.handles.as_ref().and_then(|h| h.under(e, pos)) {
            Some(h) => h,
            None => match self.mark_under(e, pos) {
                Some(i) if !shift => {
                    if !self.marks[i].chosen {
                        self.events.push(Event::Choose {
                            mark: Some(i),
                            add: false,
                        });
                    }
                    let mid = e.spot(self.marks[i].at).unwrap_or(pos);
                    Hold::Mark(i, mid - pos)
                }
                _ if shift => Hold::Box,
                _ => return,
            },
        };
        let from = match hold {
            Hold::Way(i) => handles.way(e, i, pos),
            Hold::Turn => handles.angle(e, pos),
            _ => Some(0.0),
        };
        let Some(from) = from else { return };
        let mut from_level = [0.0; 3];
        if let Hold::Mark(i, off) = hold {
            // On a level, it moves as far as the mouse does at its own height.
            let at = self.marks[i].at;
            from_level = e.on_plane(pos + off, at, [0.0, 0.0, 1.0]).unwrap_or(at);
            from_level[2] = at[2];
        }
        if hold != Hold::Box {
            self.events.push(Event::Grab);
        }
        self.drag = Some(Drag {
            hold,
            handles,
            from,
            from_level,
            pressed: pos,
        });
    }

    fn dragged(&self, e: &Eye, d: &Drag, pos: Pos2, ended: bool) -> Option<Event> {
        // Far off, where the way runs at the eye, a pixel is a kilometre.
        let sane = |v: f64| v.is_finite() && v.abs() < 500.0;
        match d.hold {
            Hold::Way(i) => {
                let t = d.handles.way(e, i, pos)? - d.from;
                sane(t).then(|| Event::Slide(d.handles.ways[i].map(|v| v * t)))
            }
            Hold::Turn => Some(Event::Turn(d.handles.angle(e, pos)? - d.from)),
            Hold::Corner(i) => {
                let at = *d.handles.corners.get(i)?;
                let p = e.on_plane(pos, at, d.handles.corner_plane)?;
                p.iter().all(|v| sane(*v)).then_some(Event::Corner(i, p))
            }
            Hold::Mark(_, off) => match self.ground {
                Ground::Surface => (e.surface)(pos + off).map(Event::Over),
                Ground::Level(_) | Ground::Either(_) => {
                    let p = e.on_plane(pos + off, d.from_level, [0.0, 0.0, 1.0])?;
                    let by = less(p, d.from_level);
                    by.iter().all(|v| sane(*v)).then_some(Event::Slide(by))
                }
            },
            Hold::Box => ended.then(|| {
                let r = Rect::from_two_pos(d.pressed, pos);
                let of = |m: &Mark| e.spot(m.at).is_some_and(|p| r.contains(p));
                let all = self.marks.iter().enumerate();
                Event::Box(all.filter(|(_, m)| of(m)).map(|(i, _)| i).collect())
            }),
        }
    }

    pub fn paint(&self, ui: &egui::Ui, e: &Eye) {
        let painter = ui.painter_at(e.rect);
        let p = theme::p();
        let hold = self.drag.as_ref().map(|d| d.hold);
        // Farthest first, and what is chosen over the rest.
        let far = |m: &Mark| {
            let d = less(m.at, e.eye);
            dot(d, d)
        };
        let mut order: Vec<usize> = (0..self.marks.len()).collect();
        order.sort_by(|a, b| {
            let (a, b) = (&self.marks[*a], &self.marks[*b]);
            a.chosen.cmp(&b.chosen).then(far(b).total_cmp(&far(a)))
        });
        let font = egui::FontId::new(12.0, theme::semibold());
        let draw = |m: &Mark, hot: bool, faint: bool| {
            let away = m.faces.is_some_and(|n| dot(n, less(e.eye, m.at)) < 0.0);
            let strength = match (m.chosen || hot, away || faint) {
                (true, false) => 1.0,
                (true, true) => 0.7,
                (false, false) => 0.85,
                (false, true) => 0.35,
            };
            let ink = if m.chosen { p.accent } else { m.colour };
            let face: Vec<Pos2> = m.face.iter().filter_map(|q| e.spot(*q)).collect();
            let whole = face.len() == m.face.len() && face.len() > 2;
            // Something flat has a text or a picture on it: its name stays off that.
            let beside = (whole && m.faces.is_some()).then(|| {
                let b = Rect::from_points(&face);
                b.left_center()
            });
            if (m.chosen || hot) && whole {
                let fill = if m.faces.is_some() { 0.12 } else { 0.25 };
                painter.add(egui::Shape::convex_polygon(
                    face,
                    ink.gamma_multiply(fill),
                    Stroke::NONE,
                ));
            }
            let segs: Vec<[Pos2; 2]> = m
                .lines
                .iter()
                .filter_map(|l| Some([e.spot(l[0])?, e.spot(l[1])?]))
                .collect();
            let wide = if m.chosen || hot { 2.2 } else { 1.4 };
            // A dark edge keeps it visible on a livery of the same colour.
            for s in &segs {
                let dark = p.viewport.gamma_multiply(strength * 0.8);
                painter.line_segment(*s, Stroke::new(wide + 2.0, dark));
            }
            for s in &segs {
                painter.line_segment(*s, Stroke::new(wide, ink.gamma_multiply(strength)));
            }
            if m.name.is_empty() || !(hot || m.chosen || !faint && !away) {
                return;
            }
            if let Some(at) = e.spot(m.at) {
                let g = painter.layout_no_wrap(m.name.clone(), font.clone(), ink);
                let size = g.size() + egui::vec2(8.0, 2.0);
                let at = beside.map_or(at, |b| b - egui::vec2(size.x / 2.0 + 7.0, 0.0));
                let r = Rect::from_center_size(at, size);
                painter.rect_filled(r, 2.0, p.viewport.gamma_multiply(0.75 * strength));
                painter.galley(r.min + egui::vec2(4.0, 1.0), g, ink);
            }
        };
        for i in order {
            draw(&self.marks[i], self.under == Some(i), false);
        }
        for g in &self.ghost {
            draw(g, false, true);
        }
        if let Some(m) = self.under.and_then(|i| self.marks.get(i)) {
            if let (Some(at), false) = (ui.input(|i| i.pointer.hover_pos()), m.hint.is_empty()) {
                let g = painter.layout_no_wrap(
                    m.hint.clone(),
                    egui::FontId::proportional(12.5),
                    p.text,
                );
                let r = Rect::from_min_size(
                    at + egui::vec2(16.0, 14.0),
                    g.size() + egui::vec2(12.0, 8.0),
                );
                painter.rect_filled(r, 3.0, p.viewport.gamma_multiply(0.92));
                painter.galley(r.min + egui::vec2(6.0, 4.0), g, p.text);
            }
        }
        if hold == Some(Hold::Box) {
            if let (Some(d), Some(at)) = (&self.drag, ui.input(|i| i.pointer.hover_pos())) {
                let r = Rect::from_two_pos(d.pressed, at);
                painter.rect(
                    r,
                    0.0,
                    p.accent.gamma_multiply(0.12),
                    Stroke::new(1.0, p.accent),
                    egui::StrokeKind::Inside,
                );
            }
            return;
        }
        if let Some(h) = self.handles.as_ref().filter(|_| !self.adding) {
            self.paint_handles(ui, e, h, hold);
        }
    }

    fn paint_handles(&self, ui: &egui::Ui, e: &Eye, h: &Handles, hold: Option<Hold>) {
        let painter = ui.painter_at(e.rect);
        let p = theme::p();
        let hot = hold.or_else(|| h.under(e, ui.input(|i| i.pointer.hover_pos())?));
        let edge = Stroke::new(1.0, p.viewport);
        let ink = |on: bool, c: Color32| if on { p.text } else { c };
        let ring: Vec<Pos2> = h.ring().into_iter().filter_map(|q| e.spot(q)).collect();
        let on = hot == Some(Hold::Turn);
        if ring.len() > 2 {
            painter.add(egui::Shape::line(
                ring.clone(),
                Stroke::new(5.0, p.viewport.gamma_multiply(0.7)),
            ));
            let c = ink(on, p.warn);
            painter.add(egui::Shape::line(
                ring,
                Stroke::new(if on { 3.5 } else { 2.2 }, c),
            ));
        }
        for (i, way) in h.ways.iter().enumerate() {
            let on = hot == Some(Hold::Way(i));
            // The usual colours: red along, green across, blue up.
            let k = (0..3)
                .max_by(|a, b| way[*a].abs().total_cmp(&way[*b].abs()))
                .unwrap_or(0);
            let c = [
                Color32::from_rgb(255, 92, 92),
                Color32::from_rgb(110, 220, 110),
                Color32::from_rgb(110, 165, 255),
            ][k];
            let c = ink(on, c);
            let (Some(a), Some(b)) = (e.spot(h.at), e.spot(h.tip(i))) else {
                continue;
            };
            let d = b - a;
            if d.length() < 6.0 {
                // Pointing at the eye there is no way on screen.
                continue;
            }
            painter.line_segment([a, b], Stroke::new(5.5, p.viewport.gamma_multiply(0.7)));
            painter.line_segment([a, b], Stroke::new(if on { 3.5 } else { 2.5 }, c));
            let (way, long) = (d.normalized(), if on { 17.0 } else { 14.0 });
            let side = way.rot90();
            painter.add(egui::Shape::convex_polygon(
                vec![
                    b + way * long * 0.7,
                    b - way * long * 0.3 + side * long * 0.45,
                    b - way * long * 0.3 - side * long * 0.45,
                ],
                c,
                edge,
            ));
        }
        for (i, c) in h.corners.iter().enumerate() {
            let Some(at) = e.spot(*c) else { continue };
            let on = hot == Some(Hold::Corner(i));
            let r = Rect::from_center_size(at, egui::Vec2::splat(if on { 12.0 } else { 9.0 }));
            painter.rect_filled(r, 1.0, ink(on, p.accent));
            painter.rect_stroke(r, 1.0, edge, egui::StrokeKind::Outside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Rect = Rect {
        min: Pos2::ZERO,
        max: egui::pos2(800.0, 600.0),
    };

    fn with_eye<R>(eye: [f32; 3], f: impl FnOnce(&Eye) -> R) -> R {
        let vp = crate::viewport::camera_for_tests(eye, [0.0; 3], 800.0 / 600.0);
        f(&Eye {
            view_proj: &vp,
            rect: VIEW,
            eye: eye.map(f64::from),
            surface: &|_| None,
        })
    }

    fn square(at: Point, chosen: bool) -> Mark {
        let c = |x: f64, z: f64| [at[0] + x, at[1], at[2] + z];
        Mark {
            at,
            face: vec![c(-0.5, -0.5), c(0.5, -0.5), c(0.5, 0.5), c(-0.5, 0.5)],
            chosen,
            ..Default::default()
        }
    }

    #[test]
    fn the_nearer_mark_is_clicked_unless_the_other_is_chosen() {
        with_eye([0.0, -8.0, 0.0], |e| {
            let mut p = Placer {
                marks: vec![
                    square([0.0, 1.0, 0.0], false),
                    square([0.0, -1.0, 0.0], false),
                ],
                ..Default::default()
            };
            let mid = VIEW.center() + egui::vec2(15.0, 15.0);
            assert_eq!(p.mark_under(e, mid), Some(1));
            p.marks[0].chosen = true;
            assert_eq!(p.mark_under(e, mid), Some(0));
            assert_eq!(p.mark_under(e, egui::pos2(5.0, 5.0)), None);
        });
    }

    #[test]
    fn an_arrow_slides_and_the_ring_turns() {
        with_eye([3.0, -8.0, 5.0], |e| {
            let h = Handles {
                ways: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                reach: 1.0,
                turn: Some([0.0, 0.0, 1.0]),
                ..Default::default()
            };
            let mut p = Placer {
                handles: Some(h.clone()),
                ..Default::default()
            };
            let at = e.spot([0.9, 0.0, 0.0]).unwrap();
            p.take_hold(e, at, false);
            assert_eq!(p.events, [Event::Grab]);
            let d = p.drag.as_ref().unwrap();
            assert_eq!(d.hold, Hold::Way(0));
            let to = e.spot([2.4, 0.0, 0.0]).unwrap();
            let Some(Event::Slide(by)) = p.dragged(e, d, to, false) else {
                panic!()
            };
            assert!((by[0] - 1.5).abs() < 0.01 && by[1] == 0.0);

            let round = |deg: f64| {
                let (s, c) = deg.to_radians().sin_cos();
                e.spot([0.62 * c, 0.62 * s, 0.0]).unwrap()
            };
            p.take_hold(e, round(210.0), false);
            let d = p.drag.as_ref().unwrap();
            assert_eq!(d.hold, Hold::Turn);
            let Some(Event::Turn(a)) = p.dragged(e, d, round(240.0), false) else {
                panic!()
            };
            assert!((a.to_degrees() - 30.0).abs() < 0.5, "{a}");
        });
    }

    #[test]
    fn dragged_on_a_level_it_keeps_its_height() {
        with_eye([0.0, -8.0, 6.0], |e| {
            let mut p = Placer {
                marks: vec![square([0.0, 0.0, 0.5], true)],
                ground: Ground::Level(0.0),
                ..Default::default()
            };
            p.take_hold(e, e.spot([0.2, 0.0, 0.5]).unwrap(), false);
            let d = p.drag.as_ref().unwrap();
            let to = e.spot([1.2, 0.0, 0.5]).unwrap();
            let Some(Event::Slide(by)) = p.dragged(e, d, to, false) else {
                panic!()
            };
            assert!((by[0] - 1.0).abs() < 0.02 && by[2].abs() < 1e-6, "{by:?}");
        });
    }
}
