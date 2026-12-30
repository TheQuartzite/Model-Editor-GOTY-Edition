//! The look shared by Modular Creation Engine and Malen.org: "Blueprint", a deep navy dark theme with a cyan accent,
//! square corners and IBM Plex type. Colours live in one [`Palette`] so the rest
//! of the code never hard-codes them.
//!
//! Also holds the few custom widgets that carry the look: square [`button`]s with
//! a short hover and press animation, mono section labels and count pills.

pub mod art;
pub mod touch;
pub mod tour;
mod wall;
pub mod welcome;

mod controls;
mod motion;
pub use controls::*;
pub use motion::*;

use std::sync::Arc;

use egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Rect,
    Response, RichText, Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Vec2, WidgetText,
};

/// Every colour the editor uses.
pub struct Palette {
    /// Top bar, status bar and text boxes: the darkest layer.
    pub chrome: Color32,
    /// Side panels and windows.
    pub panel: Color32,
    /// Buttons and cards sitting on a panel.
    pub raised: Color32,
    /// Behind the 3D preview.
    pub viewport: Color32,
    /// Hairlines between panels.
    pub line: Color32,
    /// Outlines of buttons and fields.
    pub line_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Hints and secondary text. Still 4.5:1 on `panel`.
    pub muted: Color32,
    pub accent: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    /// Links and file paths.
    pub info: Color32,
}

pub const BLUEPRINT: Palette = Palette {
    chrome: Color32::from_rgb(0x07, 0x0C, 0x17),
    panel: Color32::from_rgb(0x0D, 0x16, 0x26),
    raised: Color32::from_rgb(0x13, 0x22, 0x39),
    viewport: Color32::from_rgb(0x0C, 0x14, 0x24),
    line: Color32::from_rgb(0x1B, 0x2A, 0x42),
    line_strong: Color32::from_rgb(0x28, 0x40, 0x62),
    text: Color32::from_rgb(0xDC, 0xE7, 0xF7),
    text_dim: Color32::from_rgb(0xB4, 0xC3, 0xDA),
    muted: Color32::from_rgb(0x8A, 0x9D, 0xBA),
    accent: Color32::from_rgb(0x4F, 0xC3, 0xE8),
    on_accent: Color32::from_rgb(0x04, 0x12, 0x1A),
    ok: Color32::from_rgb(0x7E, 0xE0, 0xB5),
    warn: Color32::from_rgb(0xF2, 0xC1, 0x4F),
    err: Color32::from_rgb(0xFF, 0x7A, 0x7A),
    info: Color32::from_rgb(0x9C, 0xC9, 0xF5),
};

/// The palette in use.
pub fn p() -> &'static Palette {
    &BLUEPRINT
}

/// Corner radius of buttons and fields: squared off, just enough to soften pixels.
pub const RADIUS: u8 = 1;
/// Corner radius of windows and menus.
pub const WINDOW_RADIUS: u8 = 2;

/// Font family for headings and the primary button.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Apply fonts and style to the whole app. Call once at start-up.
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    dress(ctx);
}

/// Apply the style, bigger while the window is set out for fingers.
pub(crate) fn dress(ctx: &egui::Context) {
    let big = touch::active();
    let mut s = egui::Style::default();
    style(&mut s);
    if big {
        touch::enlarge(&mut s);
    }
    ctx.set_style_of(egui::Theme::Dark, s);
    ctx.options_mut(|o| touch::input_options(&mut o.input_options, big));
}

const SANS: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf");
const MONO: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");

/// The bundled font files, for apps that draw text themselves.
pub const FONT_FILES: [&[u8]; 3] = [SANS, SEMIBOLD, MONO];

fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    let add = |f: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        f.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut f, "plex-sans", SANS);
    add(&mut f, "plex-sans-semibold", SEMIBOLD);
    add(&mut f, "plex-mono", MONO);
    // Plex goes first; egui's own fonts stay behind it for symbols and emoji.
    let fallbacks = f
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let list = |first: &str, rest: &[String]| {
        let mut v = vec![first.to_string()];
        v.extend(rest.iter().cloned());
        v
    };
    let mono_fallbacks = f
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    f.families
        .insert(FontFamily::Proportional, list("plex-sans", &fallbacks));
    f.families
        .insert(FontFamily::Monospace, list("plex-mono", &mono_fallbacks));
    f.families
        .insert(semibold(), list("plex-sans-semibold", &fallbacks));
    f
}

fn style(s: &mut egui::Style) {
    let c = p();
    s.text_styles = [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(13.5)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Monospace, FontId::monospace(12.5)),
        (TextStyle::Heading, FontId::new(17.0, semibold())),
    ]
    .into();

    let sp = &mut s.spacing;
    sp.item_spacing = Vec2::new(8.0, 6.0);
    sp.button_padding = Vec2::new(10.0, 4.0);
    sp.interact_size.y = 24.0;
    sp.window_margin = Margin::same(12);
    sp.menu_margin = Margin::same(6);
    sp.indent = 16.0;

    let v = &mut s.visuals;
    v.dark_mode = true;
    v.override_text_color = None;
    v.panel_fill = c.panel;
    v.window_fill = c.panel;
    v.window_stroke = Stroke::new(1.0, c.line_strong);
    v.window_corner_radius = CornerRadius::same(WINDOW_RADIUS);
    v.menu_corner_radius = CornerRadius::same(WINDOW_RADIUS);
    v.window_shadow = Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    v.extreme_bg_color = c.chrome;
    v.text_edit_bg_color = Some(c.chrome);
    v.faint_bg_color = Color32::from_rgb(0x10, 0x1C, 0x30);
    v.code_bg_color = c.raised;
    v.hyperlink_color = c.info;
    v.warn_fg_color = c.warn;
    v.error_fg_color = c.err;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x4F, 0xC3, 0xE8, 60);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(0xBD, 0xEB, 0xFA));
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = true;
    v.striped = false;

    let r = CornerRadius::same(RADIUS);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c.panel;
    w.noninteractive.weak_bg_fill = c.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c.text_dim);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = c.raised;
    w.inactive.weak_bg_fill = c.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, c.line_strong);
    w.inactive.fg_stroke = Stroke::new(1.0, c.text);
    w.inactive.corner_radius = r;

    let hover_fill = Color32::from_rgb(0x1A, 0x2E, 0x4B);
    w.hovered.bg_fill = hover_fill;
    w.hovered.weak_bg_fill = hover_fill;
    w.hovered.bg_stroke = Stroke::new(1.0, c.accent.gamma_multiply(0.7));
    w.hovered.fg_stroke = Stroke::new(1.0, c.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    let active_fill = Color32::from_rgb(0x16, 0x39, 0x52);
    w.active.bg_fill = active_fill;
    w.active.weak_bg_fill = active_fill;
    w.active.bg_stroke = Stroke::new(1.0, c.accent);
    w.active.fg_stroke = Stroke::new(1.0, c.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open.bg_fill = hover_fill;
    w.open.weak_bg_fill = hover_fill;
    w.open.bg_stroke = Stroke::new(1.0, c.line_strong);
    w.open.fg_stroke = Stroke::new(1.0, c.text);
    w.open.corner_radius = r;
}

/// Frame for the top bar and status bar.
pub fn chrome_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(p().chrome)
        .inner_margin(Margin::symmetric(10, 5))
}

/// Frame for side and bottom panels.
pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(p().panel)
        .inner_margin(Margin::symmetric(12, 10))
}

/// A small upper-case mono label that heads a section, like a drawing's title block.
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 11.0), Sense::hover());
        parallelogram(
            ui.painter(),
            rect.left(),
            rect.top(),
            4.0,
            rect.height(),
            4.0,
            p().accent,
        );
        ui.label(
            RichText::new(text.to_uppercase())
                .monospace()
                .size(10.5)
                .extra_letter_spacing(1.2)
                .color(p().muted),
        )
    })
    .inner
}

/// A rounded count chip, e.g. "1 error".
pub fn pill(ui: &mut Ui, text: impl Into<String>, fg: Color32, bg: Color32) -> Response {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(RADIUS))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text.into()).size(12.0).color(fg))
        })
        .response
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Outlined, on a raised fill.
    Normal,
    /// Filled with the accent: the one main action on screen.
    Primary,
}

/// A square button with the editor's motion, loosely inspired by flashy action-game
/// menus: on hover a slanted accent panel slides in behind the text, diagonal
/// stripes scroll through it, an accent bar sweeps along the bottom and corner
/// marks pop out; on click it nudges down and a bright slash zips across.
pub fn button(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    button_ex(ui, text, Kind::Normal, true)
}

/// The accent-filled main action.
pub fn primary(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    button_ex(ui, text, Kind::Primary, true)
}

/// How far the slanted shapes lean, in points across the button's height.
const SKEW: f32 = 10.0;

pub fn button_ex(ui: &mut Ui, text: impl Into<RichText>, kind: Kind, enabled: bool) -> Response {
    if motion(ui.ctx()).is_some_and(|m| !m.button_slant) {
        return joined_button(ui, text.into(), kind, enabled);
    }
    slant_button(ui, text.into(), kind, enabled, None)
}

/// The slanted look of [`button_ex`], as wide as its text or of a set `width`.
pub(crate) fn slant_button(
    ui: &mut Ui,
    text: RichText,
    kind: Kind,
    enabled: bool,
    width: Option<f32>,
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
        width.unwrap_or(galley.size().x + pad.x * 2.0),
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
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let h =
        egui::emath::easing::cubic_out(ctx.animate_bool_with_time(id.with("hover"), hovered, 0.18));
    let d = ctx.animate_bool_with_time(id.with("press"), pressed, 0.05);
    let now = ctx.input(|i| i.time);
    if resp.clicked() {
        ctx.data_mut(|m| m.insert_temp(id.with("click"), now));
    }
    // 0 → 1 over a quarter second after a click.
    let click = ctx
        .data(|m| m.get_temp::<f64>(id.with("click")))
        .map(|t| ((now - t) / 0.25) as f32)
        .filter(|t| *t < 1.0);
    if hovered || click.is_some() {
        ctx.request_repaint();
    }

    let r = rect.translate(Vec2::new(d * 0.5, d));
    let painter = ui
        .painter()
        .with_clip_rect(r.expand(6.0).intersect(ui.clip_rect()));
    let radius = CornerRadius::same(RADIUS);
    let (fill, stroke, text_col) = match kind {
        Kind::Normal => (
            c.raised,
            c.line_strong.lerp_to_gamma(c.accent, h * 0.85),
            if enabled { c.text } else { c.muted },
        ),
        Kind::Primary => (c.accent, c.accent, c.on_accent),
    };
    let fill = fill.lerp_to_gamma(Color32::BLACK, d * 0.2);
    let fill = if enabled {
        fill
    } else {
        fill.gamma_multiply(0.6)
    };
    painter.rect_filled(r, radius, fill);

    if h > 0.0 {
        let inner = painter.with_clip_rect(r.intersect(ui.clip_rect()));
        // Slanted panel sliding in from the left.
        let slant_col = match kind {
            Kind::Normal => Color32::from_rgb(0x17, 0x3A, 0x58),
            Kind::Primary => Color32::from_rgb(0x8A, 0xDD, 0xF5),
        };
        slant_fill(&inner, r, h, slant_col);
        // Diagonal stripes scrolling through it.
        let stripe = match kind {
            Kind::Normal => c.accent.gamma_multiply(0.10 * h),
            Kind::Primary => c.on_accent.gamma_multiply(0.10 * h),
        };
        hatch(&inner, r, stripe, 7.0, (now * 14.0) as f32);
        // A small slanted tick sliding in on the left, pointing at the text.
        let tick_col = match kind {
            Kind::Normal => c.accent,
            Kind::Primary => c.on_accent,
        };
        let x = r.left() + 3.0 + 3.0 * h - 6.0 * (1.0 - h);
        parallelogram(
            &inner,
            x,
            r.top() + 6.0,
            3.0,
            r.height() - 12.0,
            3.0,
            tick_col.gamma_multiply(h),
        );
        // Accent bar sweeping along the bottom.
        let bar_col = match kind {
            Kind::Normal => c.accent,
            Kind::Primary => c.on_accent.gamma_multiply(0.6),
        };
        let bar = Rect::from_min_max(
            egui::pos2(r.left(), r.bottom() - 2.0),
            egui::pos2(r.left() + r.width() * h, r.bottom()),
        );
        inner.rect_filled(bar, 0.0, bar_col);
    }
    painter.rect_stroke(r, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
    if h > 0.0 {
        corner_marks(&painter, r, h, c.accent);
    }
    if let Some(t) = click {
        let inner = painter.with_clip_rect(r.intersect(ui.clip_rect()));
        let e = egui::emath::easing::cubic_out(t);
        // A white slash zipping across, and a quick flash that fades.
        let x = r.left() - SKEW - 8.0 + (r.width() + SKEW + 16.0) * e;
        parallelogram(
            &inner,
            x,
            r.top(),
            8.0,
            r.height(),
            SKEW,
            Color32::from_white_alpha(((1.0 - t) * 150.0) as u8),
        );
        inner.rect_filled(
            r,
            radius,
            Color32::from_white_alpha(((1.0 - t) * 36.0) as u8),
        );
    }
    let shift = 3.0 * h;
    let pos = egui::pos2(
        r.center().x - galley.size().x / 2.0 + shift,
        r.center().y - galley.size().y / 2.0,
    );
    painter.galley(pos, galley, text_col);

    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// An on/off switch with a label: a block that slides across and lights up.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let c = p();
    let track = Vec2::new(40.0, 18.0);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(13.5),
        Color32::PLACEHOLDER,
    );
    let size = Vec2::new(
        track.x + 10.0 + galley.size().x,
        track.y.max(galley.size().y),
    );
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let now = *on;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), now, label)
    });
    let t = egui::emath::easing::cubic_out(ui.ctx().animate_bool_with_time(resp.id, now, 0.18));
    let painter = ui.painter();
    let slot = Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - track.y / 2.0),
        track,
    );
    let edge = if resp.hovered() || resp.has_focus() {
        c.accent
    } else {
        c.line_strong.lerp_to_gamma(c.accent, t)
    };
    painter.rect(
        slot,
        RADIUS,
        c.chrome,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let block = Rect::from_min_size(
        slot.min + Vec2::new(3.0 + (track.x - 24.0) * t, 3.0),
        Vec2::new(18.0, track.y - 6.0),
    );
    painter.rect_filled(block, 1.0, c.muted.lerp_to_gamma(c.accent, t));
    let at = egui::pos2(
        rect.left() + track.x + 10.0,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(at, galley, c.text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A leaning four-sided shape: `x` is its bottom-left corner, `lean` how far the
/// top is pushed right.
pub fn parallelogram(p: &egui::Painter, x: f32, top: f32, w: f32, h: f32, lean: f32, col: Color32) {
    if col.a() == 0 {
        return;
    }
    let b = top + h;
    p.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(x, b),
            egui::pos2(x + lean, top),
            egui::pos2(x + lean + w, top),
            egui::pos2(x + w, b),
        ],
        col,
        Stroke::NONE,
    ));
}

/// Fill `r` from the left up to `t` (0..1) with a slanted leading edge.
fn slant_fill(p: &egui::Painter, r: Rect, t: f32, col: Color32) {
    let w = (r.width() + SKEW) * t;
    parallelogram(p, r.left() - SKEW, r.top(), w, r.height(), SKEW, col);
}

/// Thin diagonal stripes across `r`, moved along by `phase` points.
fn hatch(p: &egui::Painter, r: Rect, col: Color32, gap: f32, phase: f32) {
    if col.a() == 0 {
        return;
    }
    let h = r.height();
    let mut x = r.left() - h + phase.rem_euclid(gap);
    while x < r.right() {
        p.line_segment(
            [egui::pos2(x, r.bottom()), egui::pos2(x + h, r.top())],
            Stroke::new(1.0, col),
        );
        x += gap;
    }
}

/// Little L-shaped marks that pop out from each corner as `t` goes 0 → 1.
fn corner_marks(p: &egui::Painter, r: Rect, t: f32, col: Color32) {
    let mark = 5.0 * t;
    let out = 3.0 * t;
    let s = Stroke::new(1.0, col.gamma_multiply(t));
    for (corner, dx, dy) in [
        (r.left_top(), -1.0, -1.0),
        (r.right_top(), 1.0, -1.0),
        (r.left_bottom(), -1.0, 1.0),
        (r.right_bottom(), 1.0, 1.0),
    ] {
        let o = corner + Vec2::new(dx * out, dy * out);
        p.line_segment([o, o - Vec2::new(dx * mark, 0.0)], s);
        p.line_segment([o, o - Vec2::new(0.0, dy * mark)], s);
    }
}

/// When `key` changes, sweep a striped slanted band across `rect` (about a third
/// of a second). Use it to make a panel "land" when its content changes.
pub fn change_sweep(ui: &Ui, salt: &str, key: u64, rect: Rect) {
    if motion(ui.ctx()).is_some_and(|m| !m.panel_sweep) {
        return;
    }
    let id = ui.scope_id().with(salt);
    let ctx = ui.ctx();
    let now = ctx.input(|i| i.time);
    let (old, start) = ctx
        .data(|m| m.get_temp::<(u64, f64)>(id))
        .unwrap_or((!key, now));
    let start = if old != key { now } else { start };
    ctx.data_mut(|m| m.insert_temp(id, (key, start)));
    let t = ((now - start) / 0.45) as f32;
    if !(0.0..1.0).contains(&t) {
        return;
    }
    ctx.request_repaint();
    let e = egui::emath::easing::cubic_out(t);
    let c = p();
    // A panel's max_rect can run off to infinity; keep to what is on screen.
    let rect = rect.intersect(ui.clip_rect());
    let painter = ui.painter().with_clip_rect(rect);
    let band = 46.0;
    let lean = rect.height().min(80.0);
    let x = rect.left() - band - lean + (rect.width() + band * 2.0 + lean) * e;
    let fade = 1.0 - t * t * t;
    parallelogram(
        &painter,
        x,
        rect.top(),
        band,
        rect.height(),
        lean,
        c.accent.gamma_multiply(0.30 * fade),
    );
    parallelogram(
        &painter,
        x + band + 6.0,
        rect.top(),
        4.0,
        rect.height(),
        lean,
        c.accent.gamma_multiply(0.85 * fade),
    );
    let strip = Rect::from_min_max(
        rect.left_top(),
        egui::pos2(rect.left() + rect.width() * e, rect.top() + 2.0),
    );
    painter.rect_filled(strip, 0.0, c.accent.gamma_multiply(fade));
}

/// A slanted accent tag with text, e.g. the "OK" chip in the status bar. It slides
/// in from the left whenever `key` changes.
pub fn tag(ui: &mut Ui, salt: &str, key: u64, text: &str, col: Color32) {
    let id = ui.scope_id().with(salt);
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let (old, start) = ctx
        .data(|m| m.get_temp::<(u64, f64)>(id))
        .unwrap_or((key, now));
    let start = if old != key { now } else { start };
    ctx.data_mut(|m| m.insert_temp(id, (key, start)));
    let still = motion(&ctx).is_some_and(|m| !m.status_tag);
    let t = if still {
        1.0
    } else {
        (((now - start) / 0.28) as f32).clamp(0.0, 1.0)
    };
    if t < 1.0 {
        ctx.request_repaint();
    }
    let e = egui::emath::easing::cubic_out(t);
    let galley = WidgetText::from(
        RichText::new(text)
            .monospace()
            .size(10.5)
            .extra_letter_spacing(1.0),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Monospace,
    );
    let size = Vec2::new(galley.size().x + 18.0, 16.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui
        .painter()
        .with_clip_rect(rect.expand2(Vec2::new(0.0, 2.0)));
    let off = -size.x * (1.0 - e);
    parallelogram(
        &painter,
        rect.left() + off,
        rect.top(),
        size.x - 6.0,
        size.y,
        6.0,
        col,
    );
    painter.galley(
        egui::pos2(
            rect.left() + off + 9.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        p().on_accent,
    );
}
