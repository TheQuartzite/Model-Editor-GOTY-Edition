//! Buttons that join into strips, and the lists and menus that roll down like a
//! destination blind.

use std::{fmt::Debug, hash::Hash, sync::Arc};

use egui::{
    containers::menu::{menu_style, MenuButton, MenuConfig, MenuState, SubMenu},
    pos2, vec2, Align, Color32, CursorIcon, Galley, Id, Popup, PopupCloseBehavior, Rect, Response,
    RichText, Role, ScrollArea, Sense, Shape, Stroke, Style, TextStyle, TextWrapMode, Ui,
    UiBuilder, Vec2, WidgetInfo, WidgetText,
};

use crate::{
    button, button_ex, ease_out, motion, motion::LIT, p, parallelogram, semibold, slant_button,
    Kind, Motion,
};

const STRIP: Color32 = Color32::from_rgb(0x19, 0x2B, 0x47);
const DIVIDER: Color32 = Color32::from_rgb(0x35, 0x50, 0x6F);
const CORNER: u8 = 2;

/// Colours of a button that is pointed at: the highlight, and the triangles
/// that open ahead of it.
fn sweep_colours(kind: Kind) -> (Color32, Color32) {
    match kind {
        Kind::Normal => (
            Color32::from_rgb(0x2D, 0x4A, 0x72),
            Color32::from_rgb(0x4D, 0x7F, 0xB3),
        ),
        Kind::Primary => (
            Color32::from_rgb(0x8A, 0xDC, 0xF5),
            Color32::from_rgb(0xC4, 0xEE, 0xFB),
        ),
    }
}

/// How long the triangles take to cross a button, in seconds.
const SWEEP: f32 = 0.44;
/// How long the highlight takes to fade once the pointer has left.
const FADE: f32 = 0.11;

#[derive(Clone, Copy, PartialEq)]
enum Size {
    Normal,
    Small,
    /// As wide as the space it is in.
    Wide,
    /// Of a width set by the row it is in.
    Cell(f32),
}

/// The buttons drawn so far in the strip being laid out.
#[derive(Clone, Default)]
struct Strip(Vec<(Rect, Kind, bool)>);

fn strip_id() -> Id {
    Id::unique("blueprint-button-strip")
}

/// Buttons of one size in `per_row` columns that fill the width, or in fewer
/// columns where the names wouldn't fit. Each is its name and what it says when
/// pointed at. Returns the one that was clicked.
pub fn button_grid(ui: &mut Ui, per_row: usize, buttons: &[(&str, &str)]) -> Option<usize> {
    let font = TextStyle::Button.resolve(ui.style());
    let widest = buttons
        .iter()
        .map(|(name, _)| text_width(ui, name, &font))
        .fold(0.0, f32::max);
    let width = ui.available_width();
    let fit = (width / (widest + 16.0)).floor() as usize;
    let columns = fit.clamp(1, per_row.max(1));
    let cell = (width / columns as f32).floor();
    let mut clicked = None;
    let gap = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 4.0;
    for (row, chunk) in buttons.chunks(columns).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            button_group(ui, |ui| {
                for (i, (name, about)) in chunk.iter().enumerate() {
                    let text = RichText::new(*name);
                    let r = match motion(ui.ctx()) {
                        Some(m) if !m.button_slant => {
                            strip_button(ui, text, Kind::Normal, true, Size::Cell(cell))
                        }
                        _ => slant_button(ui, text, Kind::Normal, true, Some(cell)),
                    };
                    if r.on_hover_text(*about).clicked() {
                        clicked = Some(row * columns + i);
                    }
                }
            });
        });
    }
    ui.spacing_mut().item_spacing = gap;
    clicked
}

/// How wide `text` is on one line.
pub fn text_width(ui: &Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
}

/// `text` with its middle left out, so that it fits in `width`. Names of files
/// often differ only at the end, which a cut there would hide.
pub fn shorten(ui: &Ui, text: &str, font: &egui::FontId, width: f32) -> String {
    shorten_by(text, |t| text_width(ui, t, font) <= width)
}

fn shorten_by(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if text.is_empty() || fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| -> String {
        let end = keep / 2;
        let start = keep - end;
        chars[..start]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(&chars[chars.len() - end..])
            .collect()
    };
    // The most characters that still fit.
    let (mut fit, mut over) = (0, chars.len());
    while over - fit > 1 {
        let mid = (fit + over) / 2;
        if fits(&cut(mid)) {
            fit = mid;
        } else {
            over = mid;
        }
    }
    cut(fit)
}

/// A line of text shortened in the middle if it is too long for the space. When
/// pointed at it says the `full` text, if that isn't what the line shows.
pub fn short_label(
    ui: &mut Ui,
    text: &str,
    full: &str,
    font: egui::FontId,
    colour: Color32,
) -> Response {
    let shown = shorten(ui, text, &font, ui.available_width());
    let cut = shown != full;
    let r = ui.add(
        egui::Label::new(RichText::new(shown).font(font).color(colour))
            .wrap_mode(TextWrapMode::Extend),
    );
    if cut {
        r.on_hover_text(full)
    } else {
        r
    }
}

/// Joins the buttons that `add` draws into one strip.
pub fn button_group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if motion(ui.ctx()).is_none_or(|m| m.button_slant) {
        return add(ui);
    }
    let slot = ui.painter().add(Shape::Noop);
    let gap = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let outer = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Strip>(strip_id()).unwrap_or_default());
    ui.ctx()
        .data_mut(|d| d.insert_temp(strip_id(), Strip(Vec::new())));
    let r = add(ui);
    let strip = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<Strip>(strip_id()).unwrap_or_default());
    if !outer.0.is_empty() {
        ui.ctx().data_mut(|d| d.insert_temp(strip_id(), outer));
    }
    ui.spacing_mut().item_spacing.x = gap;
    if !strip.0.is_empty() {
        ui.add_space(gap);
        ui.painter().set(slot, strip_shape(strip.0));
    }
    r
}

/// The back of a strip and the lines between its buttons. A strip that wraps is
/// drawn as one piece per row.
fn strip_shape(mut buttons: Vec<(Rect, Kind, bool)>) -> Shape {
    buttons.sort_by(|a, b| {
        (a.0.top(), a.0.left())
            .partial_cmp(&(b.0.top(), b.0.left()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut backs: Vec<Rect> = Vec::new();
    let mut over = Vec::new();
    for (r, kind, enabled) in buttons {
        match backs.last_mut() {
            Some(b) if (b.top() - r.top()).abs() < 1.0 && (b.right() - r.left()).abs() < 1.5 => {
                over.push(Shape::line_segment(
                    [
                        pos2(r.left(), r.top() + 7.0),
                        pos2(r.left(), r.bottom() - 7.0),
                    ],
                    Stroke::new(1.0, DIVIDER),
                ));
                *b = b.union(r);
            }
            _ => backs.push(r),
        }
        if kind == Kind::Primary {
            let col = p().accent.gamma_multiply(if enabled { 1.0 } else { 0.5 });
            over.push(Shape::rect_filled(r, CORNER, col));
        }
    }
    let mut shapes: Vec<Shape> = backs
        .into_iter()
        .map(|b| Shape::rect_filled(b, CORNER, STRIP))
        .collect();
    shapes.append(&mut over);
    Shape::Vec(shapes)
}

#[derive(Clone, Copy)]
struct Sweep {
    start: f64,
    /// It came in from the right.
    mirrored: bool,
    hovered: bool,
}

/// A button from the app's own set; see [`button`].
pub(crate) fn joined_button(ui: &mut Ui, text: RichText, kind: Kind, enabled: bool) -> Response {
    strip_button(ui, text, kind, enabled, Size::Normal)
}

fn strip_button(ui: &mut Ui, text: RichText, kind: Kind, enabled: bool, size: Size) -> Response {
    let c = p();
    let label = text.text().to_owned();
    let text: WidgetText = match kind {
        Kind::Primary => text.family(semibold()).into(),
        Kind::Normal => text.into(),
    };
    let galley = text.into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let want = match size {
        Size::Normal => vec2(
            galley.size().x + 28.0,
            (galley.size().y + 8.0).max(ui.spacing().interact_size.y + 2.0),
        ),
        Size::Small if crate::touch::active() => galley.size() + vec2(24.0, 14.0),
        Size::Small => galley.size() + vec2(16.0, 2.0),
        Size::Wide => vec2(
            ui.available_width().max(galley.size().x + 28.0),
            (galley.size().y + 8.0).max(ui.spacing().interact_size.y + 8.0),
        ),
        Size::Cell(w) => vec2(
            w,
            (galley.size().y + 8.0).max(ui.spacing().interact_size.y + 2.0),
        ),
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(want, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &label));
    let ctx = ui.ctx().clone();
    let joined = ctx.data_mut(|d| {
        let strip = d.get_temp::<Strip>(strip_id());
        let joined = strip.is_some();
        if let Some(mut s) = strip {
            s.0.push((rect, kind, enabled));
            d.insert_temp(strip_id(), s);
        }
        joined
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    if !joined {
        ui.painter().add(strip_shape(vec![(rect, kind, enabled)]));
    }

    // Keyboard focus shows the same as the pointer.
    let hovered = enabled && (resp.hovered() || resp.has_focus());
    let lit = sweep(ui, rect, &resp, hovered, kind);
    let col = match kind {
        Kind::Primary => c.on_accent,
        Kind::Normal if !enabled => c.muted.gamma_multiply(0.7),
        Kind::Normal => c.text_dim.lerp_to_gamma(Color32::WHITE, lit),
    };
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, col);
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Lights up something that can be clicked: triangles cross it when the pointer
/// arrives or it is clicked. Returns how lit it is (0..1), for its text.
pub(crate) fn sweep(ui: &Ui, rect: Rect, resp: &Response, hovered: bool, kind: Kind) -> f32 {
    let ctx = ui.ctx().clone();
    let m = motion(&ctx).unwrap_or(Motion::NONE);
    let now = ctx.input(|i| i.time);
    let id = resp.id.with("sweep");
    let old = ctx.data(|d| d.get_temp::<Sweep>(id));
    let arrived = hovered && !old.is_some_and(|s| s.hovered);
    let start = match old {
        Some(s) if !arrived && !resp.clicked() => s.start,
        _ if arrived || resp.clicked() => now,
        _ => f64::NEG_INFINITY,
    };
    let sweep = Sweep {
        start,
        mirrored: match old {
            Some(s) if !arrived => s.mirrored,
            _ => ctx
                .pointer_hover_pos()
                .is_some_and(|at| rect.contains(at) && at.x > rect.center().x),
        },
        hovered,
    };
    ctx.data_mut(|d| d.insert_temp(id, sweep));
    let t = ((now - sweep.start) as f32 / SWEEP).min(1.0);
    let t = if m.button_sweep { t } else { 1.0 };
    // A sweep that has begun finishes, even if the pointer has already gone.
    let running = t < 1.0;
    let lit = if m.button_sweep {
        ctx.animate_bool_with_time(
            id.with("lit"),
            hovered || running,
            if hovered || running { 0.0 } else { FADE },
        )
    } else {
        hovered as u8 as f32
    };
    let (highlight, ahead) = sweep_colours(kind);
    if running {
        ctx.request_repaint();
        triangles(ui, rect, t, sweep.mirrored, highlight, ahead);
    } else if lit > 0.0 {
        ui.painter()
            .rect_filled(rect, CORNER, highlight.gamma_multiply(lit));
    }
    lit
}

/// Where a triangle's size is in its life: 0 closed, 1 fully open. `front` is
/// how far the sweep has got and `mid` the middle of the triangle.
fn opened(front: f32, mid: f32) -> f32 {
    ((front - mid) / 46.0).clamp(0.0, 1.0)
}

/// Small triangles open one after another and close up into the highlight.
fn triangles(ui: &Ui, r: Rect, t: f32, mirrored: bool, highlight: Color32, ahead: Color32) {
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let (w, h) = (r.width(), r.height());
    let x = |x: f32| {
        if mirrored {
            r.right() - x
        } else {
            r.left() + x
        }
    };
    let eased = if t < 0.5 {
        4.0 * t.powi(3)
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) / 2.0
    };
    let done = eased * (w + 60.0) - 60.0;
    if done > 0.0 {
        painter.rect_filled(
            Rect::from_two_pos(pos2(x(0.0), r.top()), pos2(x(done.min(w)), r.bottom())),
            0,
            highlight,
        );
    }
    // Buttons fit two rows; taller things get more of the same size.
    let rows = ((h / 16.0).round() as usize).max(2);
    let side = h / rows as f32;
    let front = t * (w + 90.0);
    for (col, passing) in [(highlight, false), (ahead, true)] {
        for row in 0..rows {
            for i in 0..=((w + side) / (side / 2.0)) as usize {
                let mid = i as f32 * side / 2.0;
                let z = opened(front, mid);
                let size = if passing {
                    (z * std::f32::consts::PI).sin() * 0.92
                } else {
                    z
                };
                if size < 0.04 {
                    continue;
                }
                let up = if (i + row) % 2 == 0 { 1.0 } else { -1.0 };
                let cy = r.top() + (row as f32 + 0.5) * side;
                let half = side / 2.0 * size;
                painter.add(Shape::convex_polygon(
                    vec![
                        pos2(x(mid - half), cy + up * half),
                        pos2(x(mid + half), cy + up * half),
                        pos2(x(mid), cy - up * half),
                    ],
                    col,
                    Stroke::NONE,
                ));
            }
        }
    }
}

/// A small button. An app that sets no [`Motion`] gets egui's own.
pub fn small_button(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    small_button_ex(ui, text, true)
}

pub fn small_button_ex(ui: &mut Ui, text: impl Into<RichText>, enabled: bool) -> Response {
    let text = text.into();
    match motion(ui.ctx()) {
        Some(m) if !m.button_slant => strip_button(ui, text, Kind::Normal, enabled, Size::Small),
        // Too small for a finger.
        _ if crate::touch::active() => ui.add_enabled(enabled, egui::Button::new(text)),
        _ => ui.add_enabled(enabled, egui::Button::new(text).small()),
    }
}

/// [`button`], except that an app that sets no [`Motion`] gets egui's own.
pub fn plain_button(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    if motion(ui.ctx()).is_some() {
        button(ui, text)
    } else {
        ui.button(text.into())
    }
}

/// The one main action of a panel, across its whole width.
pub fn wide_primary(ui: &mut Ui, text: impl Into<RichText>, enabled: bool) -> Response {
    match motion(ui.ctx()) {
        Some(m) if !m.button_slant => {
            strip_button(ui, text.into(), Kind::Primary, enabled, Size::Wide)
        }
        _ => button_ex(ui, text, Kind::Primary, enabled),
    }
}

/// A choice between a few options side by side, filling the width. Returns a new
/// choice.
pub fn segments(
    ui: &mut Ui,
    salt: impl Hash + Debug,
    options: &[&str],
    current: usize,
) -> Option<usize> {
    let c = p();
    let n = options.len().max(1) as f32;
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y + 4.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.make_persistent_id(("segments", salt));
    let slides = motion(ui.ctx()).is_none_or(|m| m.list_lift);
    let secs = if slides { 0.14 } else { 0.0 };
    let at = ui
        .ctx()
        .animate_value_with_time(id.with("at"), current as f32, secs);
    let cell = |i: f32| {
        Rect::from_min_size(
            pos2(rect.left() + rect.width() / n * i, rect.top()),
            vec2(rect.width() / n, rect.height()),
        )
    };
    ui.painter().rect_filled(rect, CORNER, BLIND);
    // With an index past the last, none of them is the choice.
    if current < options.len() {
        ui.painter().rect_filled(cell(at).shrink(2.0), CORNER, LIT);
    }
    let mut picked = None;
    for (i, name) in options.iter().enumerate() {
        let r = cell(i as f32);
        let resp = ui
            .interact(r, id.with(i), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let on = i == current;
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
        let col = if on || resp.hovered() || resp.has_focus() {
            Color32::WHITE
        } else {
            c.text_dim
        };
        let size = TextStyle::Button.resolve(ui.style()).size;
        let font = if on {
            egui::FontId::new(size, semibold())
        } else {
            TextStyle::Button.resolve(ui.style())
        };
        ui.painter()
            .text(r.center(), egui::Align2::CENTER_CENTER, name, font, col);
        if resp.clicked() && !on {
            picked = Some(i);
        }
    }
    picked
}

/// A count chip that picks what a list shows: filled with `col` while it is the
/// choice, and `dim` while another one is.
pub fn pill_choice(ui: &mut Ui, text: &str, col: Color32, chosen: bool, dim: bool) -> Response {
    let font = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    // As tall as a `pill` in the same row.
    let tall = galley.size().y.max(ui.spacing().interact_size.y);
    let size = vec2(galley.size().x + 14.0, tall);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, text));
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.has_focus();
        let (fg, bg) = match (chosen, hot) {
            (true, _) => (p().chrome, col),
            (false, true) => (col, col.gamma_multiply(0.32)),
            (false, false) if dim => (col.gamma_multiply(0.6), col.gamma_multiply(0.08)),
            (false, false) => (col, col.gamma_multiply(0.16)),
        };
        ui.painter().rect_filled(rect, CORNER, bg);
        if hot {
            let edge = Stroke::new(1.0, if chosen { p().text } else { col });
            ui.painter()
                .rect_stroke(rect, CORNER, edge, egui::StrokeKind::Inside);
        }
        ui.painter()
            .galley(rect.center() - galley.size() / 2.0, galley, fg);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of a list in a panel: `text` on the left, `side` muted on the right,
/// lit while it is the choice.
pub fn noted_row(ui: &mut Ui, text: &str, side: &str, chosen: bool) -> Response {
    let c = p();
    let (rect, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), row_height()), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, text));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hot = resp.hovered() || resp.has_focus();
    if chosen || hot {
        let a = if chosen { 1.0 } else { 0.5 };
        ui.painter()
            .rect_filled(rect, CORNER, LIT.gamma_multiply(a));
    }
    let font = TextStyle::Button.resolve(ui.style());
    let lay = |text: &str, font, col, room: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, col);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        ui.painter().layout_job(job)
    };
    let small = egui::FontId::new(font.size - 2.0, font.family.clone());
    let side = lay(side, small, c.muted, rect.width() * 0.45);
    let room = rect.width() - side.size().x - 30.0;
    let col = if chosen || hot {
        Color32::WHITE
    } else {
        c.text
    };
    let name = lay(text, font, col, room);
    let y = |g: &Galley| rect.center().y - g.size().y / 2.0;
    ui.painter()
        .galley(pos2(rect.left() + 10.0, y(&name)), name.clone(), col);
    ui.painter().galley(
        pos2(rect.right() - 10.0 - side.size().x, y(&side)),
        side.clone(),
        c.muted,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

// ----- Lists and menus -----

const BLIND: Color32 = Color32::from_rgb(0x05, 0x09, 0x12);
const LIFT: Color32 = Color32::from_rgb(0x1D, 0x33, 0x52);
const ON_LIFT: Color32 = Color32::WHITE;
/// How tall a row of a list or menu is.
fn row_height() -> f32 {
    if crate::touch::active() {
        36.0
    } else {
        28.0
    }
}
/// Above the first row of a list and below the last.
const EDGE: f32 = 6.0;
/// The two halves of an explained menu: its list, and the panel beside it.
const LIST_WIDTH: f32 = 206.0;
const CARD_WIDTH: f32 = 254.0;
const CARD_HEIGHT: f32 = 206.0;
/// Its least height while a command in the menu is marked as new.
const NEWS_HEIGHT: f32 = 344.0;
/// How long a list takes to roll down, in seconds.
const ROLL: f32 = 0.2;
/// How hard the lift is pulled to its floor, per second.
const PULL: f32 = 28.0;

/// The highlight of an open list. It travels between rows, and keeps its speed
/// when it is sent somewhere else on the way.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lift {
    y: f32,
    speed: f32,
}

impl Lift {
    fn at(y: f32) -> Self {
        Lift { y, speed: 0.0 }
    }

    /// Travel towards `to` for `dt` seconds: it slows into its stop and never
    /// runs past it from a standstill.
    fn step(self, to: f32, dt: f32) -> Self {
        let off = self.y - to;
        let pull = (self.speed + PULL * off) * dt;
        let fade = (-PULL * dt).exp();
        let next = Lift {
            y: to + (off + pull) * fade,
            speed: (self.speed - PULL * pull) * fade,
        };
        if (next.y - to).abs() < 0.1 && next.speed.abs() < 2.0 {
            Lift::at(to)
        } else {
            next
        }
    }
}

/// What is remembered of an open list between frames.
#[derive(Clone, Copy)]
struct Blind {
    pass: u64,
    opened: f64,
    height: f32,
    lift: Option<Lift>,
    /// The row the lift is wanted at: its top (within the list) and height.
    floor: Option<(f32, f32)>,
}

/// The list being laid out, for its rows.
#[derive(Clone, Copy)]
struct Here {
    top: f32,
    lift: Option<Rect>,
    /// The row pointed at, and the row of the current choice.
    hot: Option<(f32, f32)>,
    home: Option<(f32, f32)>,
    /// Where the rows of an explained menu leave the [`Card`] of its panel.
    card: Option<Id>,
}

/// What the panel of an explained menu shows: the last command pointed at, or
/// the first in the list.
#[derive(Clone)]
struct Card {
    pass: u64,
    entry: Entry,
}

fn here_id() -> Id {
    Id::unique("blueprint-blind-here")
}

/// Lays out an open list. `up` is for a list that opens above its box.
fn blind<R>(ui: &mut Ui, up: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    blind_ex(ui, up, None, add)
}

/// [`blind`]; with `card`, it is the list half of an explained menu.
fn blind_ex<R>(ui: &mut Ui, up: bool, card: Option<Id>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let m = motion(&ctx).unwrap_or(Motion::NONE);
    let id = ui.scope_id().with("blind");
    let (now, dt) = ctx.input(|i| (i.time, i.stable_dt.min(0.034)));
    let pass = ctx.cumulative_pass_nr();
    let mut b = ctx
        .data(|d| d.get_temp::<Blind>(id))
        .filter(|b| b.pass + 2 >= pass)
        .unwrap_or(Blind {
            pass,
            opened: now,
            height: 0.0,
            lift: None,
            floor: None,
        });
    b.pass = pass;
    b.lift = match (b.lift, b.floor) {
        (Some(l), Some((y, _))) if m.list_lift => Some(l.step(y, dt)),
        (_, floor) => floor.map(|(y, _)| Lift::at(y)),
    };

    let t = (now - b.opened) as f32 / ROLL;
    let rolled = if m.list_roll { ease_out(t) } else { 1.0 };
    let space = ui.available_rect_before_wrap();
    let hidden = b.height * (1.0 - rolled) * if up { 1.0 } else { -1.0 };
    let top = space.top();
    // The list comes out from behind its box.
    let mut clip = ui.clip_rect();
    if up {
        clip.max.y = clip.max.y.min(space.top() + b.height.max(1.0));
    } else {
        clip.min.y = clip.min.y.max(space.top());
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(space.left(), top + hidden),
                pos2(space.right(), space.bottom().max(top) + hidden),
            ))
            .layout(egui::Layout::top_down_justified(Align::Min)),
    );
    child.set_clip_rect(clip);
    child.spacing_mut().item_spacing.y = 0.0;
    let back = child.painter().add(Shape::Noop);
    let origin = child.max_rect().top();
    let outer = ctx.data(|d| d.get_temp::<Here>(here_id()));
    let row_width = if card.is_some() {
        LIST_WIDTH
    } else {
        space.width()
    };
    let lift = b.lift.zip(b.floor).map(|(l, (_, h))| {
        Rect::from_min_size(pos2(space.left(), origin + l.y), vec2(row_width, h))
    });
    ctx.data_mut(|d| {
        d.insert_temp(
            here_id(),
            Here {
                top: origin,
                lift,
                hot: None,
                home: None,
                card,
            },
        )
    });
    child.add_space(EDGE);
    let r = add(&mut child);
    if card.is_none() {
        child.add_space(EDGE);
    }
    let here = ctx.data_mut(|d| {
        let here = d.get_temp::<Here>(here_id());
        match outer {
            Some(o) => {
                d.insert_temp(here_id(), o);
            }
            None => d.remove::<Here>(here_id()),
        }
        here
    });
    let floor = here.and_then(|h| h.hot.or(h.home));
    let body = child.min_rect();
    let mut shapes = vec![Shape::rect_filled(body, 0, BLIND)];
    if let Some(l) = lift {
        shapes.push(Shape::rect_filled(l.intersect(body), 0, LIFT));
    }
    child.painter().set(back, Shape::Vec(shapes));
    let size = body.size();
    ui.allocate_rect(Rect::from_min_size(space.min, size), Sense::hover());

    let settled = b.lift.zip(floor).map(|(l, (y, _))| l == Lift::at(y));
    if rolled < 1.0 || b.floor != floor || settled == Some(false) {
        ctx.request_repaint();
    }
    b.floor = floor;
    b.height = size.y;
    ctx.data_mut(|d| d.insert_temp(id, b));
    r
}

/// The popup itself draws nothing: [`blind`] does.
fn blind_style(s: &mut Style) {
    menu_style(s);
    s.spacing.menu_margin = egui::Margin::ZERO;
    s.visuals.window_fill = Color32::TRANSPARENT;
    s.visuals.window_stroke = Stroke::NONE;
    s.visuals.popup_shadow = egui::Shadow::NONE;
}

fn blind_config() -> MenuConfig {
    MenuConfig::new().style(blind_style)
}

/// Draws a small picture into a square, in one colour.
pub type PaintIcon = Arc<dyn Fn(&egui::Painter, Rect, Color32) + Send + Sync>;

/// A command in an [`explained_menu`].
#[derive(Clone)]
pub struct Entry {
    pub icon: PaintIcon,
    pub name: String,
    pub shortcut: String,
    /// What it does, in a sentence.
    pub about: String,
    /// Set while the command is marked as new.
    pub news: Option<News>,
}

/// What is new about a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct News {
    /// Such as "Added in 0.5.40".
    pub when: String,
    pub text: String,
}

const NEW: &str = "New";

fn tag_text(painter: &egui::Painter, text: &str) -> Arc<Galley> {
    let font = egui::FontId::monospace(10.5);
    painter.layout_no_wrap(text.to_owned(), font, p().on_accent)
}

/// The room a tag has beside its text, and its height.
const TAG: Vec2 = vec2(16.0, 16.0);

/// Draws a slanted tag; `left` is the middle of its left side.
fn paint_tag(painter: &egui::Painter, left: egui::Pos2, text: Arc<Galley>, col: Color32) {
    let size = text.size();
    let top = left.y - TAG.y / 2.0;
    parallelogram(painter, left.x, top, size.x + TAG.x - 4.0, TAG.y, 4.0, col);
    let at = pos2(left.x + TAG.x / 2.0, left.y - size.y / 2.0);
    painter.galley(at, text, p().on_accent);
}

/// A slanted tag that doesn't move, unlike [`crate::tag`].
pub fn still_tag(ui: &mut Ui, text: &str, col: Color32) -> Response {
    let text = tag_text(ui.painter(), text);
    let size = vec2(text.size().x + TAG.x, TAG.y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    paint_tag(ui.painter(), rect.left_center(), text, col);
    resp
}

/// The New tag, beside a control that is marked.
pub fn new_tag(ui: &mut Ui) -> Response {
    still_tag(ui, NEW, p().accent)
}

/// The small mark of something new where the New tag has no room.
pub fn news_mark(painter: &egui::Painter, centre: egui::Pos2) {
    let at = centre - vec2(4.5, 4.0);
    parallelogram(painter, at.x, at.y, 7.0, 8.0, 2.0, p().accent);
}

/// What is new about a tool, for its tooltip.
pub fn news_note(ui: &mut Ui, news: &News) {
    ui.separator();
    ui.horizontal(|ui| {
        new_tag(ui);
        ui.label(RichText::new(&news.when).family(semibold()).color(p().text));
    });
    ui.label(&news.text);
}

#[derive(Clone, Copy, Default)]
struct RowLook<'a> {
    /// The command, in an explained menu. Its picture goes before the text and
    /// its shortcut into the panel.
    entry: Option<&'a Entry>,
    /// The current choice, where the highlight rests.
    home: bool,
    /// Opens another menu to the side.
    arrow: bool,
    /// Lit whether or not it is pointed at.
    lit: bool,
}

fn row(ui: &mut Ui, text: &str, shortcut: &str, look: RowLook<'_>) -> Response {
    let font = if look.home {
        egui::FontId::new(TextStyle::Button.resolve(ui.style()).size, semibold())
    } else {
        TextStyle::Button.resolve(ui.style())
    };
    let lay = |s: &str, font| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font, Color32::PLACEHOLDER)
    };
    let name = lay(text, font);
    let keys = lay(shortcut, TextStyle::Button.resolve(ui.style()));
    let indent = if look.entry.is_some() { 27.0 } else { 0.0 };
    let mut need = name.size().x + 24.0 + indent;
    if !shortcut.is_empty() {
        need += keys.size().x + 26.0;
    }
    if look.arrow {
        need += 22.0;
    }
    let width = if ui.is_sizing_pass() {
        need
    } else {
        need.max(ui.available_width())
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, row_height()), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let hot = resp.hovered() || resp.has_focus() || look.lit;
    let here = ui.ctx().data_mut(|d| {
        let mut h = d.get_temp::<Here>(here_id())?;
        let at = Some((rect.top() - h.top, rect.height()));
        if hot {
            h.hot = at;
        }
        if look.home && ui.clip_rect().contains(rect.center()) {
            h.home = at;
        }
        if let (Some(id), Some(e)) = (h.card, look.entry) {
            let shown = d.get_temp::<Card>(id);
            if hot || shown.as_ref().is_none_or(|c| c.entry.name == e.name) {
                h.home = at;
                let (pass, entry) = (0, e.clone());
                d.insert_temp(id, Card { pass, entry });
            }
        }
        d.insert_temp(here_id(), h);
        Some(h)
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let c = p();
    if look.entry.is_some_and(|e| e.news.is_some()) {
        mark_menu(ui.ctx());
    }
    let draw = |painter: &egui::Painter, name_col: Color32, keys_col: Color32| {
        let y = |g: &Galley| rect.center().y - g.size().y / 2.0;
        if let Some(e) = look.entry {
            let mid = pos2(rect.left() + 20.0, rect.center().y);
            (e.icon)(
                painter,
                Rect::from_center_size(mid, vec2(17.0, 17.0)),
                name_col,
            );
        }
        let x = rect.left() + 12.0 + indent;
        painter.galley(pos2(x, y(&name)), name.clone(), name_col);
        painter.galley(
            pos2(rect.right() - 12.0 - keys.size().x, y(&keys)),
            keys.clone(),
            keys_col,
        );
        if look.arrow {
            let m = pos2(rect.right() - 14.0, rect.center().y);
            painter.add(Shape::convex_polygon(
                vec![
                    m + vec2(-3.0, -4.0),
                    m + vec2(3.0, 0.0),
                    m + vec2(-3.0, 4.0),
                ],
                name_col,
                Stroke::NONE,
            ));
        }
        if look.entry.is_some_and(|e| e.news.is_some()) {
            let tag = tag_text(painter, NEW);
            let left = rect.right() - 8.0 - tag.size().x - TAG.x;
            if x + name.size().x + 6.0 < left {
                paint_tag(painter, pos2(left, rect.center().y), tag, c.accent);
            } else {
                news_mark(painter, pos2(rect.right() - 12.0, rect.center().y));
            }
        }
    };
    let name_col = if look.home { c.accent } else { c.text_dim };
    draw(ui.painter(), name_col, c.muted);
    // The text turns dark where the highlight is behind it.
    if let Some(over) = here.and_then(|h| h.lift).map(|l| l.intersect(rect)) {
        if over.is_positive() {
            let clip = over.intersect(ui.clip_rect());
            let painter = ui.painter().with_clip_rect(clip);
            painter.rect_filled(over, 0, LIFT);
            draw(&painter, ON_LIFT, ON_LIFT);
        }
    }
    resp
}

/// Set while an [`explained_menu`] with a marked command is laid out, so that its
/// panel leaves room for what is new.
fn menu_marked() -> Id {
    Id::unique("blueprint-menu-marked")
}

fn mark_menu(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(menu_marked(), true));
}

/// A command in a menu, with its shortcut on the right.
pub fn menu_item(ui: &mut Ui, text: &str, shortcut: &str) -> Response {
    row(ui, text, shortcut, RowLook::default())
}

/// A command in an [`explained_menu`].
pub fn menu_entry(ui: &mut Ui, entry: &Entry) -> Response {
    let look = RowLook {
        entry: Some(entry),
        ..Default::default()
    };
    row(ui, &entry.name, "", look)
}

/// The space between two groups of commands in a menu.
pub fn menu_gap(ui: &mut Ui) {
    ui.add_space(9.0);
}

/// A line of text in a menu that can't be picked.
pub fn menu_note(ui: &mut Ui, text: impl Into<RichText>) -> Response {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 5))
        .show(ui, |ui| ui.label(text.into().color(p().muted)))
        .inner
}

/// A menu that opens from the menu bar.
pub fn menu(ui: &mut Ui, text: &str, content: impl FnOnce(&mut Ui)) {
    MenuButton::new(text)
        .config(blind_config())
        .ui(ui, |ui| blind(ui, false, content));
}

/// A menu that opens from the menu bar, with a panel beside its list that says
/// what the command pointed at does. Fill it with [`menu_entry`]. `marked` puts
/// the mark of something new on its name.
pub fn explained_menu(ui: &mut Ui, text: &str, marked: bool, content: impl FnOnce(&mut Ui)) {
    let (resp, _) = MenuButton::new(text).config(blind_config()).ui(ui, |ui| {
        let ctx = ui.ctx().clone();
        let id = ui.scope_id().with("card");
        let pass = ctx.cumulative_pass_nr();
        // Each time the menu opens it starts at the first command again.
        if ctx.data(|d| d.get_temp::<Card>(id).is_some_and(|c| c.pass + 2 < pass)) {
            ctx.data_mut(|d| d.remove::<Card>(id));
        }
        blind_ex(ui, false, Some(id), |ui| {
            let top = ui.max_rect().left_top();
            let list = Rect::from_min_size(ui.cursor().min, vec2(LIST_WIDTH, 0.0));
            let list = ui
                .scope_builder(UiBuilder::new().max_rect(list), |ui| {
                    content(ui);
                    ui.min_rect()
                })
                .inner;
            let news = ctx
                .data_mut(|d| d.remove_temp::<bool>(menu_marked()))
                .is_some();
            let least = if news { NEWS_HEIGHT } else { CARD_HEIGHT };
            let height = (list.bottom() + EDGE - top.y).max(least);
            let panel = Rect::from_min_size(top + vec2(LIST_WIDTH, 0.0), vec2(CARD_WIDTH, height));
            ui.allocate_rect(panel, Sense::hover());
            if let Some(mut card) = ctx.data(|d| d.get_temp::<Card>(id)) {
                paint_card(ui, panel, &card.entry);
                card.pass = pass;
                ctx.data_mut(|d| d.insert_temp(id, card));
            }
        });
    });
    if marked {
        news_mark(ui.painter(), resp.rect.right_top() + vec2(-1.0, 6.0));
    }
}

fn paint_card(ui: &Ui, rect: Rect, e: &Entry) {
    let c = p();
    let painter = ui.painter();
    painter.rect_filled(rect, 0, LIFT);
    let inner = rect.shrink(20.0);
    (e.icon)(
        painter,
        Rect::from_min_size(inner.min, vec2(52.0, 52.0)),
        c.accent,
    );
    let body = TextStyle::Body.resolve(ui.style());
    let mut y = inner.top() + 66.0;
    let name = e.name.trim_end_matches('…').to_owned();
    for (text, font, colour) in [
        (name, egui::FontId::new(18.0, semibold()), c.text),
        (e.about.clone(), body.clone(), c.text_dim),
    ] {
        let g = painter.layout(text, font, colour, inner.width());
        let high = g.size().y;
        painter.galley(pos2(inner.left(), y), g, colour);
        y += high + 6.0;
    }
    if let Some(n) = &e.news {
        y += 8.0;
        painter.hline(inner.x_range(), y, Stroke::new(1.0, DIVIDER));
        y += 22.0;
        let tag = tag_text(painter, NEW);
        let after = inner.left() + tag.size().x + TAG.x + 8.0;
        paint_tag(painter, pos2(inner.left(), y), tag, c.accent);
        let font = egui::FontId::new(body.size, semibold());
        painter.text(
            pos2(after, y),
            egui::Align2::LEFT_CENTER,
            &n.when,
            font,
            c.text,
        );
        y += 14.0;
        let g = painter.layout(n.text.clone(), body.clone(), c.text_dim, inner.width());
        painter.galley(pos2(inner.left(), y), g, c.text_dim);
    }
    painter.text(
        inner.left_bottom(),
        egui::Align2::LEFT_BOTTOM,
        &e.shortcut,
        body,
        c.muted,
    );
}

/// A menu that opens to the side of a row in an [`explained_menu`].
pub fn submenu(ui: &mut Ui, entry: &Entry, content: impl FnOnce(&mut Ui)) {
    let id = SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = MenuState::from_ui(ui, |s, _| s.open_item == Some(id));
    let resp = row(
        ui,
        &entry.name,
        "",
        RowLook {
            entry: Some(entry),
            arrow: true,
            lit: open,
            ..Default::default()
        },
    );
    SubMenu::new()
        .config(blind_config().submenu_gap(1.0))
        .show(ui, &resp, |ui| blind(ui, false, content));
}

/// The menu that opens when `on` is right-clicked.
pub fn context_menu(on: &Response, content: impl FnOnce(&mut Ui)) {
    Popup::context_menu(on)
        .style(blind_style)
        .show(|ui| blind(ui, false, content));
}

/// A choice that the box of a drop-down is rolling to.
#[derive(Clone, Copy)]
struct Rolling {
    from: usize,
    to: usize,
    start: f64,
}

/// Seconds the box takes to roll past `steps` choices.
fn roll_time(steps: usize) -> f32 {
    (0.12 + 0.07 * steps as f32).min(0.5)
}

/// A drop-down list. It stays open after a choice, so several can be tried;
/// clicking its box, clicking elsewhere or Esc closes it. The box shows
/// `unlisted` while `current` is None. Returns a new choice.
pub fn dropdown(
    ui: &mut Ui,
    salt: impl Hash + Debug,
    width: f32,
    options: &[impl AsRef<str>],
    current: Option<usize>,
    unlisted: &str,
) -> Option<usize> {
    let size = vec2(width, ui.spacing().interact_size.y + 2.0);
    list_box(
        ui,
        salt,
        size,
        current.is_none().then_some(unlisted),
        options,
        current,
    )
}

/// A drop-down whose box always shows `title` rather than the choice.
pub fn pick_list(
    ui: &mut Ui,
    title: &str,
    options: &[impl AsRef<str>],
    current: Option<usize>,
) -> Option<usize> {
    let font = TextStyle::Button.resolve(ui.style());
    let text = ui
        .painter()
        .layout_no_wrap(title.to_owned(), font, Color32::PLACEHOLDER);
    let size = vec2(text.size().x + 44.0, ui.spacing().interact_size.y + 2.0);
    list_box(ui, title, size, Some(title), options, current)
}

fn list_box(
    ui: &mut Ui,
    salt: impl Hash + Debug,
    size: Vec2,
    title: Option<&str>,
    options: &[impl AsRef<str>],
    current: Option<usize>,
) -> Option<usize> {
    let ctx = ui.ctx().clone();
    let id = ui.make_persistent_id(("dropdown", salt));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let shown = current.and_then(|i| options.get(i)).map(|s| s.as_ref());
    resp.widget_info(|| {
        WidgetInfo::labeled(Role::ComboBox, true, title.or(shown).unwrap_or_default())
    });

    let popup = Popup::menu(&resp)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .style(blind_style)
        .width(rect.width());
    let open = popup.is_open();
    if ui.is_rect_visible(rect) {
        paint_box(
            ui,
            rect,
            id,
            title,
            options,
            current,
            open || resp.hovered(),
        );
    }
    let up = popup.get_best_align().child.y() == Align::Max;
    let just_opened = open && resp.clicked();
    let mut picked = None;
    popup.show(|ui| {
        ui.set_min_width(rect.width());
        blind(ui, up, |ui| {
            // Half a row at the end shows that a long list goes on.
            let mut scroll = ScrollArea::vertical().max_height(row_height() * 12.5);
            if just_opened {
                let above = current.unwrap_or(0).saturating_sub(5);
                scroll = scroll.vertical_scroll_offset(above as f32 * row_height());
            }
            scroll.show(ui, |ui| {
                for (i, o) in options.iter().enumerate() {
                    let look = RowLook {
                        home: current == Some(i),
                        ..Default::default()
                    };
                    if row(ui, o.as_ref(), "", look).clicked() && current != Some(i) {
                        picked = Some(i);
                    }
                }
            });
        });
    });
    if let (Some(to), Some(from)) = (picked, current) {
        let start = ctx.input(|i| i.time);
        ctx.data_mut(|d| d.insert_temp(id.with("rolling"), Rolling { from, to, start }));
    }
    picked
}

fn paint_box(
    ui: &Ui,
    rect: Rect,
    id: Id,
    title: Option<&str>,
    options: &[impl AsRef<str>],
    current: Option<usize>,
    lit: bool,
) {
    let c = p();
    let ctx = ui.ctx();
    let col = if lit { Color32::WHITE } else { c.text };
    ui.painter().rect_filled(rect, CORNER, BLIND);
    let m = pos2(rect.right() - 15.0, rect.center().y + 0.5);
    ui.painter().add(Shape::convex_polygon(
        vec![
            m + vec2(-4.5, -2.5),
            m + vec2(4.5, -2.5),
            m + vec2(0.0, 3.0),
        ],
        if lit { c.accent } else { c.text_dim },
        Stroke::NONE,
    ));
    let inner = Rect::from_min_max(
        pos2(rect.left() + 10.0, rect.top()),
        pos2(rect.right() - 25.0, rect.bottom()),
    );
    let painter = ui.painter().with_clip_rect(inner.intersect(ui.clip_rect()));
    let font = TextStyle::Button.resolve(ui.style());
    let line = |text: &str, down: f32| {
        painter.text(
            pos2(inner.left(), inner.center().y + down),
            egui::Align2::LEFT_CENTER,
            text,
            font.clone(),
            col,
        );
    };
    if let Some(t) = title {
        line(t, 0.0);
        return;
    }
    let Some(current) = current else { return };
    let mut at = current as f32;
    let rolling = ctx
        .data(|d| d.get_temp::<Rolling>(id.with("rolling")))
        .filter(|r| r.to == current && motion(ctx).is_some_and(|m| m.list_value));
    if let Some(r) = rolling {
        let secs = (ctx.input(|i| i.time) - r.start) as f32;
        let t = (secs / roll_time(r.from.abs_diff(r.to))).clamp(0.0, 1.0);
        if t < 1.0 {
            ctx.request_repaint();
            let e = t * t * (3.0 - 2.0 * t);
            at = r.from as f32 + (current as f32 - r.from as f32) * e;
        }
    }
    for i in at.floor() as usize..=at.ceil() as usize {
        if let Some(o) = options.get(i) {
            line(o.as_ref(), (i as f32 - at) * rect.height());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_loses_its_middle() {
        let fits = |n: usize| move |t: &str| t.chars().count() <= n;
        assert_eq!(shorten_by("short.mdl", fits(9)), "short.mdl");
        assert_eq!(shorten_by("abcdefghij", fits(7)), "abc…hij");
        assert_eq!(shorten_by("ééééèèèè", fits(4)), "éé…è");
        // Never less than the dots, however little room there is.
        assert_eq!(shorten_by("abc", |_| false), "…");
        assert_eq!(shorten_by("", |_| false), "");
    }

    /// Heights of the lift over `secs`, 60 times a second.
    fn ride(mut l: Lift, to: f32, secs: f32) -> Vec<Lift> {
        (0..(secs * 60.0) as usize)
            .map(|_| {
                l = l.step(to, 1.0 / 60.0);
                l
            })
            .collect()
    }

    #[test]
    fn the_lift_arrives_without_running_past() {
        let trip = ride(Lift::at(0.0), 26.0, 0.4);
        assert!(trip.windows(2).all(|w| w[1].y >= w[0].y));
        assert!(trip.iter().all(|l| l.y <= 26.0));
        assert_eq!(trip.last(), Some(&Lift::at(26.0)));
        // One floor is most of the way there in a fifth of a second.
        assert!(trip[12].y > 0.95 * 26.0);
    }

    #[test]
    fn the_lift_keeps_its_speed_when_sent_elsewhere() {
        let l = *ride(Lift::at(0.0), 104.0, 0.05).last().unwrap();
        let on = l.step(130.0, 1.0 / 60.0);
        assert!(l.speed > 0.0 && on.y > l.y);
        // Called back, it slows before it turns: no jump.
        let back = l.step(0.0, 1.0 / 60.0);
        assert!((back.y - l.y).abs() < 26.0);
    }

    fn show(ctx: &egui::Context, add: impl FnMut(&mut Ui)) {
        ctx.run_ui(Default::default(), add).textures_delta.clear();
    }

    #[test]
    fn grouped_buttons_touch_and_what_follows_does_not() {
        let ctx = egui::Context::default();
        crate::apply(&ctx);
        crate::set_motion(&ctx, Motion::default());
        let mut rects = Vec::new();
        show(&ctx, |ui| {
            rects.clear();
            ui.horizontal(|ui| {
                button_group(ui, |ui| {
                    rects.push(button(ui, "One").rect);
                    rects.push(button(ui, "Two").rect);
                });
                rects.push(button(ui, "Three").rect);
            });
        });
        assert_eq!(rects[0].right(), rects[1].left());
        assert!(rects[2].left() - rects[1].right() >= 7.0);
    }

    #[test]
    fn a_wrapped_strip_is_drawn_in_pieces() {
        let at = |x: f32, y: f32| {
            (
                Rect::from_min_size(pos2(x, y), vec2(50.0, 26.0)),
                Kind::Normal,
                true,
            )
        };
        let Shape::Vec(s) = strip_shape(vec![at(50.0, 0.0), at(0.0, 0.0), at(0.0, 32.0)]) else {
            panic!("expected several shapes");
        };
        let backs = s.iter().filter(|s| matches!(s, Shape::Rect(_))).count();
        assert_eq!((backs, s.len()), (2, 3));
    }

    #[test]
    fn nothing_is_left_of_a_group_for_later_buttons() {
        let ctx = egui::Context::default();
        crate::apply(&ctx);
        crate::set_motion(&ctx, Motion::default());
        show(&ctx, |ui| {
            button_group(ui, |ui| button(ui, "One"));
            assert!(ui.ctx().data(|d| d.get_temp::<Strip>(strip_id())).is_none());
            button_ex(ui, "Two", Kind::Primary, false);
        });
    }
}
