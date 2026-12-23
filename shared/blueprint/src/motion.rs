//! The apps' embellishments: which animations play, and the widgets that play them.
//!
//! An app hands its [`Motion`] to [`set_motion`] every frame. An app that never
//! does keeps the first Blueprint look (slanted fills and panel sweeps).

use egui::{
    Color32, CornerRadius, Id, Mesh, Pos2, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind, TextStyle, Ui, Vec2, WidgetText,
};

use crate::{p, parallelogram, semibold, Kind, RADIUS};

/// A switch for every embellishment. None of them changes what the app does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Motion {
    /// A glint crosses a button once when the pointer reaches it.
    pub button_glint: bool,
    /// A button presses in and sends out a white outline when clicked.
    pub button_click: bool,
    /// The first Blueprint buttons: slanted fill, moving stripes, corner marks.
    pub button_slant: bool,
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
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            button_glint: true,
            button_click: true,
            button_slant: false,
            selection: true,
            panel_land: true,
            panel_sweep: false,
            status_tag: true,
            stamp: true,
            name_plate: true,
            ring: false,
        }
    }
}

impl Motion {
    /// Everything off.
    pub const NONE: Motion = Motion {
        button_glint: false,
        button_click: false,
        button_slant: false,
        selection: false,
        panel_land: false,
        panel_sweep: false,
        status_tag: false,
        stamp: false,
        name_plate: false,
        ring: false,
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

const GLINT: f32 = 0.34;
const CLICK: f32 = 0.26;

/// A button that is still unless touched: one glint on hover, an outline that
/// snaps outwards on click.
pub(crate) fn punch_button(
    ui: &mut Ui,
    text: RichText,
    kind: Kind,
    enabled: bool,
    m: Motion,
) -> Response {
    let c = p();
    let pad = Vec2::new(14.0, 4.0);
    let text: WidgetText = match kind {
        Kind::Primary => text.family(semibold()).into(),
        Kind::Normal => text.into(),
    };
    let galley = text.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let size = Vec2::new(
        galley.size().x + pad.x * 2.0,
        (galley.size().y + pad.y * 2.0).max(ui.spacing().interact_size.y + 2.0),
    );
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let ctx = ui.ctx().clone();
    let id = resp.id;
    // Keyboard focus shows the same as the pointer.
    let hovered = enabled && (resp.hovered() || resp.has_focus());
    let down = enabled && resp.is_pointer_button_down_on();
    let quick = |on: f32| {
        if m.button_glint || m.button_click {
            on
        } else {
            0.0
        }
    };
    let h = ctx.animate_bool_with_time(id.with("hover"), hovered, quick(0.12));
    let d = if m.button_click {
        ctx.animate_bool_with_time(id.with("press"), down, 0.05)
    } else {
        0.0
    };
    let glint = since_change(&ctx, id.with("glint"), hovered as u64, false) / GLINT;
    let glint = (m.button_glint && hovered && glint < 1.0).then_some(glint);
    let now = ctx.input(|i| i.time);
    if resp.clicked() && m.button_click {
        ctx.data_mut(|x| x.insert_temp(id.with("click"), now));
    }
    let click = ctx
        .data(|x| x.get_temp::<f64>(id.with("click")))
        .map(|t| (now - t) as f32 / CLICK)
        .filter(|t| m.button_click && *t < 1.0);
    if glint.is_some() || click.is_some() {
        ctx.request_repaint();
    }

    let r = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.035 * d));
    let radius = CornerRadius::same(RADIUS);
    let (fill, stroke, bar, text_col) = match kind {
        Kind::Normal => (
            c.raised.lerp_to_gamma(LIT, h),
            c.line_strong.lerp_to_gamma(c.accent, h),
            c.line_strong.lerp_to_gamma(c.accent, h),
            if enabled { c.text } else { c.muted },
        ),
        Kind::Primary => (
            c.accent
                .lerp_to_gamma(Color32::from_rgb(0x8A, 0xDD, 0xF5), h),
            c.accent,
            c.accent,
            c.on_accent,
        ),
    };
    let dim = if enabled { 1.0 } else { 0.6 };
    let painter = ui.painter();
    painter.rect_filled(r, radius, fill.gamma_multiply(dim));
    if let Some(t) = glint {
        let e = ease_out(t);
        let w = 16.0;
        let lean = r.height() * 0.3;
        let x = r.left() - w - lean + (r.width() + w * 2.0 + lean) * e;
        let inner = painter.with_clip_rect(r.intersect(ui.clip_rect()));
        parallelogram(
            &inner,
            x,
            r.top(),
            w,
            r.height(),
            lean,
            Color32::from_white_alpha((70.0 * (1.0 - t * t)) as u8),
        );
    }
    painter.rect_filled(
        Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
        radius,
        bar.gamma_multiply(dim),
    );
    painter.rect_stroke(
        r,
        radius,
        Stroke::new(1.0, stroke.gamma_multiply(dim)),
        StrokeKind::Inside,
    );
    if let Some(t) = click {
        painter.rect_stroke(
            rect.expand(6.0 * ease_out(t)),
            radius,
            Stroke::new(1.5, Color32::from_white_alpha((200.0 * (1.0 - t)) as u8)),
            StrokeKind::Outside,
        );
    }
    painter.galley(r.center() - galley.size() / 2.0, galley, text_col);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Fill of something lit up: a hovered button, the picked row.
const LIT: Color32 = Color32::from_rgb(0x17, 0x40, 0x5F);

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
        assert!(m.name_plate && m.selection && m.button_glint);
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
