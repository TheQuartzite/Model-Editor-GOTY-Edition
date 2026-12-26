//! The apps' embellishments: which animations play, and the widgets that play them.
//!
//! An app hands its [`Motion`] to [`set_motion`] every frame. An app that never
//! does keeps the first Blueprint look (slanted fills and panel sweeps).

use egui::{
    Color32, Id, Mesh, Pos2, Rect, Response, RichText, Shape, Stroke, StrokeKind, Ui, Vec2,
};

use crate::{p, semibold, RADIUS};

/// A switch for every embellishment. None of them changes what the app does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Motion {
    /// Triangles cross a button when it is pointed at or clicked.
    pub button_sweep: bool,
    /// The first Blueprint buttons: slanted fill, moving stripes, corner marks.
    pub button_slant: bool,
    /// Drop-down lists and menus roll down as they open.
    pub list_roll: bool,
    /// The highlight in an open list or menu travels between rows like a lift.
    pub list_lift: bool,
    /// The box of a drop-down rolls past the choices on the way to the new one.
    pub list_value: bool,
    /// The highlight in lists moves to the row you pick.
    pub selection: bool,
    /// A panel's title lights up and its lines fade in one after another.
    pub panel_land: bool,
    /// A striped band crosses a panel when its content changes.
    pub panel_sweep: bool,
    /// The STATUS tag slides in with each new message.
    pub status_tag: bool,
    /// Results stamp on when a validation finishes.
    pub stamp: bool,
    /// The name plate in the 3D preview.
    pub name_plate: bool,
    /// A ring passes behind a model once it has loaded.
    pub ring: bool,
    /// Rings of light round the model when Validate is pressed.
    pub flare: bool,
    /// Light over the piece when the Model Splicer has cut, pasted or moved it.
    pub splice: bool,
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            button_sweep: true,
            button_slant: false,
            list_roll: true,
            list_lift: true,
            list_value: true,
            selection: true,
            panel_land: true,
            panel_sweep: false,
            status_tag: true,
            stamp: true,
            name_plate: true,
            ring: false,
            flare: true,
            splice: true,
        }
    }
}

impl Motion {
    /// Everything off.
    pub const NONE: Motion = Motion {
        button_sweep: false,
        button_slant: false,
        list_roll: false,
        list_lift: false,
        list_value: false,
        selection: false,
        panel_land: false,
        panel_sweep: false,
        status_tag: false,
        stamp: false,
        name_plate: false,
        ring: false,
        flare: false,
        splice: false,
    };
}

fn motion_id() -> Id {
    Id::unique("blueprint-motion")
}

/// Use these embellishments from now on.
pub fn set_motion(ctx: &egui::Context, m: Motion) {
    ctx.data_mut(|d| d.insert_temp(motion_id(), m));
}

/// The embellishments in use, or None if the app never chose any.
pub fn motion(ctx: &egui::Context) -> Option<Motion> {
    ctx.data(|d| d.get_temp(motion_id()))
}

/// Runs `f` with the current look, also in an app that never chose any embellishments.
pub(crate) fn with_motion<R>(ctx: &egui::Context, f: impl FnOnce() -> R) -> R {
    let chosen = motion(ctx).is_some();
    if !chosen {
        set_motion(ctx, Motion::default());
    }
    let r = f();
    if !chosen {
        ctx.data_mut(|d| d.remove::<Motion>(motion_id()));
    }
    r
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

/// Seconds since `key` last changed. A key seen for the first time counts as a
/// change only if `at_first`; otherwise the answer is a long time ago.
pub fn since_change(ctx: &egui::Context, id: Id, key: u64, at_first: bool) -> f32 {
    let now = ctx.input(|i| i.time);
    let long_ago = f64::NEG_INFINITY;
    let old = ctx.data(|d| d.get_temp::<(u64, f64)>(id));
    let start = match old {
        Some((k, t)) if k == key => t,
        None if !at_first => long_ago,
        _ => now,
    };
    if old != Some((key, start)) {
        ctx.data_mut(|d| d.insert_temp(id, (key, start)));
    }
    (now - start) as f32
}

/// Fill of something lit up: a hovered button, the picked row.
pub(crate) const LIT: Color32 = Color32::from_rgb(0x17, 0x40, 0x5F);

/// A rectangle fading from `a` on the left to `b` on the right.
fn fade_right(r: Rect, a: Color32, b: Color32) -> Mesh {
    let mut m = Mesh::default();
    m.colored_vertex(r.left_top(), a);
    m.colored_vertex(r.right_top(), b);
    m.colored_vertex(r.right_bottom(), b);
    m.colored_vertex(r.left_bottom(), a);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    m
}

#[derive(Clone, Copy)]
struct Plate {
    key: u64,
    top: f32,
    /// The pass it was last drawn in.
    pass: u64,
    moved_at: f64,
    /// How far above or below its row the highlight set off from.
    from: f32,
}

/// Call before the rows of a list that uses [`list_row`], so its highlight is
/// drawn behind every row it passes.
pub fn list_begin(ui: &Ui, list: &str) {
    let idx = ui.painter().add(Shape::Noop);
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx()
        .data_mut(|d| d.insert_temp(Id::unique(("list-slot", list)), (pass, idx)));
}

/// A row of a list: the picked one sits on a lit plate that moves to it from the
/// row picked before. `key` tells rows apart.
pub fn list_row(
    ui: &mut Ui,
    list: &str,
    key: u64,
    selected: bool,
    text: impl Into<RichText>,
) -> Response {
    let text = text.into();
    let ctx = ui.ctx().clone();
    if !selected || !motion(&ctx).is_some_and(|m| m.selection) {
        return ui.selectable_label(selected, text);
    }
    let c = p();
    let own_slot = ui.painter().add(Shape::Noop);
    // The plate is drawn behind the label, so the label's own fill stays clear.
    let widgets = ui.visuals().widgets.clone();
    let w = &mut ui.visuals_mut().widgets;
    w.hovered.weak_bg_fill = Color32::TRANSPARENT;
    w.active.weak_bg_fill = Color32::TRANSPARENT;
    let resp = ui.selectable_label(false, text.color(c.text));
    ui.visuals_mut().widgets = widgets;
    let r = resp.rect;
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let id = Id::unique(("list-plate", list));
    let mut plate = match ctx.data(|d| d.get_temp::<Plate>(id)) {
        Some(o) if o.key == key => o,
        o => Plate {
            key,
            top: r.top(),
            pass,
            moved_at: now,
            // Only from a row that was on screen just now.
            from: o
                .filter(|o| o.pass + 3 > pass)
                .map_or(0.0, |o| o.top - r.top()),
        },
    };
    plate.top = r.top();
    plate.pass = pass;
    ctx.data_mut(|d| d.insert_temp(id, plate));
    let t = (now - plate.moved_at) as f32;
    if t < 0.3 {
        ctx.request_repaint();
    }
    let at = r.translate(Vec2::new(0.0, plate.from * (1.0 - ease_out(t / 0.2))));
    let bar = Rect::from_min_size(at.min, Vec2::new(3.0, at.height()));
    // A marker in the padding after the name, spinning in.
    let e = ease_out(t / 0.3);
    let half = 3.2 + 3.0 * (1.0 - e);
    let turn = std::f32::consts::FRAC_PI_2 * (1.0 - e);
    let mid = Pos2::new(at.right() - 5.0, at.center().y);
    let gem = (0..4)
        .map(|k| mid + Vec2::angled(turn + k as f32 * std::f32::consts::FRAC_PI_2) * half)
        .collect();
    let shape = Shape::Vec(vec![
        Shape::mesh(fade_right(at, Color32::from_rgb(0x1D, 0x54, 0x75), LIT)),
        Shape::rect_filled(bar, 0.0, c.accent),
        Shape::convex_polygon(gem, Color32::WHITE.lerp_to_gamma(c.accent, e), Stroke::NONE),
    ]);
    let slot = ctx
        .data(|d| d.get_temp::<(u64, egui::layers::ShapeIdx)>(Id::unique(("list-slot", list))))
        .filter(|(at_pass, _)| *at_pass == pass)
        .map_or(own_slot, |(_, idx)| idx);
    ui.painter().set(slot, shape);
    resp
}

/// A panel's title on a lit band. It lights up when `key` changes.
pub fn title_band(ui: &mut Ui, salt: &str, key: u64, text: &str) -> Response {
    let c = p();
    let ctx = ui.ctx().clone();
    let on = motion(&ctx).is_some_and(|m| m.panel_land);
    let t = since_change(&ctx, Id::unique(("title-band", salt)), key, true);
    let slot = ui.painter().add(Shape::Noop);
    let resp = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .family(semibold())
                        .size(17.0)
                        .color(c.text),
                )
                .truncate(),
            )
        })
        .response;
    let r = resp.rect;
    let mut shapes = vec![Shape::mesh(fade_right(
        r,
        LIT.gamma_multiply(0.8),
        Color32::TRANSPARENT,
    ))];
    if on && t < 0.25 {
        ctx.request_repaint();
        let a = 0.4 * (1.0 - t / 0.25);
        shapes.push(Shape::rect_filled(
            r,
            0.0,
            Color32::from_rgb(0xBD, 0xEB, 0xFA).gamma_multiply(a),
        ));
    }
    ui.painter().set(slot, Shape::Vec(shapes));
    resp
}

/// Fades a panel's lines in one after another when its content changes.
#[derive(Clone, Copy)]
pub struct Landing {
    since: f32,
    base: f32,
}

pub fn landing(ui: &Ui, salt: &str, key: u64) -> Landing {
    let ctx = ui.ctx();
    let since = since_change(ctx, Id::unique(("landing", salt)), key, true);
    let on = motion(ctx).is_some_and(|m| m.panel_land);
    Landing {
        since: if on { since } else { f32::INFINITY },
        base: ui.opacity(),
    }
}

impl Landing {
    /// Set how visible the lines that follow are; `i` counts lines from the top.
    pub fn line(&self, ui: &mut Ui, i: usize) {
        // However long the list, the last line isn't kept waiting.
        let t = (self.since - 0.025 * i.min(8) as f32) / 0.2;
        if t < 1.0 {
            ui.ctx().request_repaint();
        }
        ui.set_opacity(self.base * (0.35 + 0.65 * ease_out(t)));
    }
}

/// When `key` changes, snap an outline in around `rect` (a result that has just
/// been decided). Quiet the first time it is drawn.
pub fn stamp(ui: &Ui, salt: &str, key: u64, rect: Rect, col: Color32) {
    let ctx = ui.ctx();
    let t = since_change(ctx, Id::unique(("stamp", salt)), key, false) / 0.3;
    if t >= 1.0 || !motion(ctx).is_some_and(|m| m.stamp) {
        return;
    }
    ctx.request_repaint();
    let e = ease_out(t);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        RADIUS,
        Color32::from_white_alpha((150.0 * (1.0 - e)) as u8),
    );
    painter.rect_stroke(
        rect.expand(9.0 * (1.0 - e)),
        RADIUS,
        Stroke::new(1.5, col.gamma_multiply(1.0 - t)),
        StrokeKind::Outside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_and_first_look_start_off() {
        let m = Motion::default();
        assert!(!m.ring && !m.button_slant && !m.panel_sweep);
        assert!(m.name_plate && m.selection && m.button_sweep && m.list_lift);
    }

    #[test]
    fn settings_from_older_versions_get_the_defaults() {
        let m: Motion = serde_json::from_str(r#"{"ring":true}"#).unwrap();
        assert_eq!(
            m,
            Motion {
                ring: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_change_is_timed_from_when_it_was_seen() {
        let ctx = egui::Context::default();
        let id = Id::unique("x");
        assert!(since_change(&ctx, id, 1, false).is_infinite());
        assert_eq!(since_change(&ctx, id, 2, false), 0.0);
        assert_eq!(since_change(&ctx, Id::unique("y"), 1, true), 0.0);
    }
}
