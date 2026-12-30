//! The Text tool on the canvas: click and type, then move, turn, resize and
//! restyle the text until you finish it (Esc, or click somewhere else). From
//! then on it is ordinary pixels, like in Paint.NET.

use eframe::egui::{self, Color32, Event, Key, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::app::MalenApp;
use crate::canvas::{
    Drag, draw_frame, draw_square_handle, frame_point, resize_cursor, rotate_handle,
};
use crate::doc::Doc;
use crate::paint::Ink;
use crate::shapes::{Grab, Preview, ShapeBox};
use crate::text::{self, Editor, Layout, MAX_SIZE, MIN_SIZE, Placement, TextStyle};
use blueprint::touch::reach;

/// Text on the canvas that hasn't been finished yet.
pub struct PendingText {
    pub preview: Preview,
    pub edit: Editor,
    pub place: Placement,
    /// Use the secondary colour (started with a right-click).
    swap: bool,
    layout: Layout,
    /// What `layout` was made from.
    laid_out: (String, TextStyle),
    /// What was last drawn, so any change redraws.
    drawn: Option<(Placement, bool, Ink)>,
    /// The column up and down arrows aim for.
    column: Option<f32>,
    /// When the caret last moved, so it doesn't blink while you type.
    awake: f64,
}

/// What a press on the waiting text takes hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextGrab {
    Frame(Grab),
    /// Inside the text: put the caret there, drag to select.
    Caret,
}

/// Where a drag on the text started from.
#[derive(Clone, Copy)]
pub struct TextOrigin {
    start: (f32, f32),
    place: Placement,
    size: f32,
    frame: ShapeBox,
}

const CORNERS: [(i8, i8); 4] = [(-1, -1), (1, -1), (1, 1), (-1, 1)];

impl PendingText {
    fn frame(&self) -> ShapeBox {
        self.place.frame(&self.layout)
    }
}

impl MalenApp {
    /// A press on the canvas with the Text tool.
    pub fn text_press(
        &mut self,
        idx: usize,
        secondary: bool,
        p: Pos2,
        rect: Rect,
        shift: bool,
        ctx: &egui::Context,
    ) {
        let ip = self.docs[idx].screen_to_image(rect.min, p);
        if let Some(grab) = self.text_hit(rect, p) {
            let size = self.settings.tools.text.size;
            let pt = self.text.as_mut().unwrap();
            if grab == TextGrab::Caret {
                let at = pt.layout.hit(pt.place.to_text(ip));
                pt.edit.go(at, shift);
                pt.column = None;
                pt.awake = ctx.input(|i| i.time);
            }
            let from = TextOrigin {
                start: ip,
                place: pt.place,
                size,
                frame: pt.frame(),
            };
            self.drag = Some(Drag::TextEdit {
                doc: idx,
                grab,
                from,
            });
            return;
        }
        // Clicking anywhere else finishes the current text and starts anew.
        self.commit_text();
        let doc = &self.docs[idx];
        if !doc.state.active_layer().visible {
            self.notify("The active layer is hidden");
            return;
        }
        let style = self.settings.tools.text.clone();
        let layout = Layout::new("", &style);
        // The first line is centred on the pointer, like the I-beam shows.
        let at = (ip.0, ip.1 - layout.line_height() / 2.0);
        self.text = Some(PendingText {
            preview: Preview::new(idx, doc),
            edit: Editor::default(),
            place: Placement { at, angle: 0.0 }.snapped(),
            swap: secondary,
            layout,
            laid_out: (String::new(), style),
            drawn: None,
            column: None,
            awake: ctx.input(|i| i.time),
        });
    }

    pub fn text_drag(&mut self, grab: TextGrab, from: TextOrigin, ip: (f32, f32), shift: bool) {
        let Some(pt) = &mut self.text else { return };
        match grab {
            TextGrab::Caret => {
                let at = pt.layout.hit(pt.place.to_text(ip));
                if at != pt.edit.caret() {
                    pt.edit.go(at, true);
                }
            }
            TextGrab::Frame(Grab::Move) => {
                let d = (ip.0 - from.start.0, ip.1 - from.start.1);
                pt.place = Placement {
                    at: (from.place.at.0 + d.0, from.place.at.1 + d.1),
                    ..from.place
                }
                .snapped();
            }
            TextGrab::Frame(Grab::Rotate) => {
                let c = from.frame.c;
                let turn =
                    (ip.1 - c.1).atan2(ip.0 - c.0) - (from.start.1 - c.1).atan2(from.start.0 - c.0);
                let mut angle = from.place.angle + turn;
                if shift {
                    let step = 15f32.to_radians();
                    angle = (angle / step).round() * step;
                }
                // Turn around the middle of the text, not the clicked point.
                let mid = from.place.to_text(c);
                let turned = Placement {
                    at: (0.0, 0.0),
                    angle,
                };
                let r = turned.rot(mid);
                pt.place = Placement {
                    at: (c.0 - r.0, c.1 - r.1),
                    angle,
                }
                .snapped();
            }
            TextGrab::Frame(Grab::Handle(hx, hy)) => {
                // Scale from the opposite corner, in whole pixel sizes.
                let fixed = from.frame.at((-hx as f32, -hy as f32));
                let corner = from.frame.at((hx as f32, hy as f32));
                let d = (corner.0 - fixed.0, corner.1 - fixed.1);
                let v = (ip.0 - fixed.0, ip.1 - fixed.1);
                let ratio = (v.0 * d.0 + v.1 * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-3);
                let size = (from.size * ratio).round().clamp(MIN_SIZE, MAX_SIZE);
                let k = size / from.size;
                let f = from.place.to_text(fixed);
                let r = from.place.rot((f.0 * k, f.1 * k));
                pt.place = Placement {
                    at: (fixed.0 - r.0, fixed.1 - r.1),
                    ..from.place
                }
                .snapped();
                self.settings.tools.text.size = size;
            }
        }
    }

    pub fn text_select_word(&mut self, rect: Rect, p: Pos2) {
        if self.text_hit(rect, p) != Some(TextGrab::Caret) {
            return;
        }
        let Some(pt) = &mut self.text else { return };
        let ip = self.docs[pt.preview.doc].screen_to_image(rect.min, p);
        let at = pt.layout.hit(pt.place.to_text(ip));
        pt.edit.select_word(at);
    }

    /// What a press at screen point `p` would take hold of.
    pub fn text_hit(&self, rect: Rect, p: Pos2) -> Option<TextGrab> {
        let pt = self
            .text
            .as_ref()
            .filter(|t| t.preview.doc == self.current)?;
        let doc = self.docs.get(self.current)?;
        let b = pt.frame();
        if move_handle(doc, rect, &b).distance(p) <= reach(12.0) {
            return Some(TextGrab::Frame(Grab::Move));
        }
        if !pt.edit.text().is_empty() {
            if rotate_handle(doc, rect, &b).distance(p) <= reach(8.0) {
                return Some(TextGrab::Frame(Grab::Rotate));
            }
            for (hx, hy) in CORNERS {
                if frame_point(doc, rect, &b, (hx as f32, hy as f32)).distance(p) <= reach(8.0) {
                    return Some(TextGrab::Frame(Grab::Handle(hx, hy)));
                }
            }
        }
        let l = b.local(doc.screen_to_image(rect.min, p));
        let out = (l.0.abs() - b.hw).max(l.1.abs() - b.hh) * doc.view.zoom;
        if out <= 0.0 {
            Some(TextGrab::Caret)
        } else if out <= reach(9.0) {
            Some(TextGrab::Frame(Grab::Move))
        } else {
            None
        }
    }

    /// Lay the text out again if it or its style changed.
    fn lay_out_text(&mut self) {
        let Some(pt) = &mut self.text else { return };
        let style = &self.settings.tools.text;
        if pt.laid_out.0 == pt.edit.text() && pt.laid_out.1 == *style {
            return;
        }
        let old = (pt.layout.x0, pt.layout.x1);
        pt.layout = Layout::new(pt.edit.text(), style);
        if pt.laid_out.1.align != style.align {
            // Changing alignment shifts lines inside the frame, not the frame.
            let r = pt.place.rot((style.align.edge(old.0, old.1), 0.0));
            pt.place.at = (pt.place.at.0 + r.0, pt.place.at.1 + r.1);
            pt.place = pt.place.snapped();
        }
        pt.laid_out = (pt.edit.text().to_string(), style.clone());
        pt.drawn = None;
    }

    /// Draw the waiting text onto its layer if anything about it changed.
    pub fn draw_pending_text(&mut self) {
        self.lay_out_text();
        let Some(pt) = &self.text else { return };
        let Some(doc) = self.docs.get(pt.preview.doc) else {
            return;
        };
        let ink = self.paint_ink(self.ink_color(pt.swap), doc.channel_view.channel());
        let now = (pt.place, self.settings.tools.antialias, ink);
        let pt = self.text.as_mut().unwrap();
        if pt.drawn == Some(now) {
            return;
        }
        let (place, aa, ink) = now;
        let layout = &pt.layout;
        pt.preview
            .draw(&mut self.docs[pt.preview.doc], |before, layer, sel, old| {
                text::render(before, layer, sel, layout, place, aa, ink, old)
            });
        pt.drawn = Some(now);
    }

    /// Finish the waiting text (one undo step). Blank text leaves no trace.
    pub fn commit_text(&mut self) {
        if self
            .text
            .as_ref()
            .is_some_and(|t| t.edit.text().trim().is_empty())
        {
            self.cancel_text();
            return;
        }
        self.draw_pending_text();
        if let Some(pt) = self.text.take() {
            self.drop_text_drag();
            pt.preview.place(&mut self.docs, "Text");
        }
    }

    /// Throw the waiting text away.
    pub fn cancel_text(&mut self) {
        if let Some(pt) = self.text.take() {
            self.drop_text_drag();
            pt.preview.discard(&mut self.docs);
        }
    }

    fn drop_text_drag(&mut self) {
        if matches!(self.drag, Some(Drag::TextEdit { .. })) {
            self.drag = None;
        }
    }

    /// Undo while typing takes back typing first, then the text itself.
    pub fn undo_text(&mut self) {
        if self.text.as_mut().is_some_and(|t| !t.edit.undo()) {
            self.cancel_text();
        }
    }

    /// Typing goes to the waiting text unless a box in a panel has it. Takes
    /// the events it uses; the rest stay for the ordinary shortcuts.
    pub fn text_keys(&mut self, ctx: &egui::Context) {
        if self.text.is_none() {
            return;
        }
        let focus = ctx.memory(|m| m.focused());
        if focus.is_some() && focus != self.canvas_id {
            return;
        }
        let (events, time) = ctx.input_mut(|i| (std::mem::take(&mut i.events), i.time));
        let mut rest = Vec::new();
        for ev in events {
            if self.text.is_none() || !self.text_event(&ev, ctx) {
                rest.push(ev);
            } else if let Some(pt) = &mut self.text {
                pt.awake = time;
            }
        }
        ctx.input_mut(|i| i.events = rest);
    }

    /// Handle one event; false if it isn't for the text.
    fn text_event(&mut self, ev: &Event, ctx: &egui::Context) -> bool {
        if matches!(
            ev,
            Event::Key {
                key: Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End,
                pressed: true,
                ..
            }
        ) {
            // These depend on where lines are, which typing may have changed.
            self.lay_out_text();
        }
        let style = &mut self.settings.tools.text;
        let Some(pt) = &mut self.text else {
            return false;
        };
        let e = &mut pt.edit;
        let column = pt.column.take();
        match ev {
            Event::Text(s) | Event::Paste(s) => e.insert(s),
            Event::Copy | Event::Cut => {
                if !e.selected().is_empty() {
                    ctx.copy_text(e.selected().to_string());
                    if *ev == Event::Cut {
                        e.delete(false, false);
                    }
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } => {
                let (ctrl, shift) = (m.command, m.shift);
                match key {
                    Key::Escape => self.commit_text(),
                    Key::Enter if ctrl => self.commit_text(),
                    Key::Enter => e.insert("\n"),
                    Key::Tab if !ctrl => e.insert("\t"),
                    Key::Backspace => e.delete(false, ctrl),
                    Key::Delete => e.delete(true, ctrl),
                    Key::ArrowLeft => e.step(false, ctrl, shift),
                    Key::ArrowRight => e.step(true, ctrl, shift),
                    Key::ArrowUp | Key::ArrowDown => {
                        let x = column.unwrap_or_else(|| pt.layout.caret(e.caret()).0);
                        let to = pt.layout.vertical(e.caret(), x, *key == Key::ArrowDown);
                        e.go(to, shift);
                        pt.column = Some(x);
                    }
                    Key::Home if ctrl => e.go(0, shift),
                    Key::End if ctrl => e.go(usize::MAX, shift),
                    Key::Home => e.go(pt.layout.line_ends(e.caret()).start, shift),
                    Key::End => e.go(pt.layout.line_ends(e.caret()).end, shift),
                    Key::A if ctrl && !shift => e.select_all(),
                    Key::Z if ctrl && shift => {
                        e.redo();
                    }
                    Key::Y if ctrl => {
                        e.redo();
                    }
                    Key::Z if ctrl => self.undo_text(),
                    Key::B if ctrl && !shift => style.bold ^= true,
                    Key::I if ctrl && !shift => style.italic ^= true,
                    Key::U if ctrl && !shift => style.underline ^= true,
                    _ => {
                        pt.column = column;
                        return false;
                    }
                }
            }
            _ => {
                pt.column = column;
                return false;
            }
        }
        true
    }

    /// Finish the text once you leave it: another tool, another image,
    /// another layer, or a dialog.
    pub fn text_upkeep(&mut self) {
        if self.settings.tool == crate::settings::Tool::Text {
            text::preload();
        }
        let Some(pt) = &self.text else { return };
        if pt.preview.is_stale(&self.docs, self.current)
            || self.settings.tool != crate::settings::Tool::Text
            || self.dialog.is_some()
        {
            self.commit_text();
        }
    }

    /// While there is text to type into, the canvas holds the keyboard
    /// whenever nothing else wants it, so letters aren't shortcuts.
    pub fn focus_text(&mut self, ui: &egui::Ui, id: egui::Id) {
        self.canvas_id = Some(id);
        let ctx = ui.ctx();
        if self.text.is_none() {
            ctx.memory_mut(|m| m.surrender_focus(id));
            return;
        }
        ctx.memory_mut(|m| {
            if m.focused().is_none() {
                m.request_focus(id);
            }
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    /// The frame, handles, selection and caret.
    pub fn draw_text_overlay(&self, ui: &egui::Ui, painter: &egui::Painter, rect: Rect) {
        let Some(pt) = &self.text else { return };
        let Some(doc) = self.docs.get(pt.preview.doc) else {
            return;
        };
        let b = pt.frame();
        let at = |p: (f32, f32)| doc.image_to_screen(rect.min, pt.place.to_image(p));
        let accent = blueprint::p().accent;
        for (x0, y0, x1, y1) in pt.layout.highlight(&pt.edit.selection()) {
            painter.add(Shape::convex_polygon(
                vec![at((x0, y0)), at((x1, y0)), at((x1, y1)), at((x0, y1))],
                accent.gamma_multiply(0.35),
                Stroke::NONE,
            ));
        }
        if !pt.edit.text().is_empty() {
            draw_frame(painter, doc, rect, &b);
            for (hx, hy) in CORNERS {
                draw_square_handle(painter, frame_point(doc, rect, &b, (hx as f32, hy as f32)));
            }
        }
        draw_move_handle(painter, move_handle(doc, rect, &b));

        const BLINK: f64 = 0.5;
        let ctx = ui.ctx();
        let focused = ctx.memory(|m| m.focused()) == self.canvas_id;
        let since = ctx.input(|i| i.time) - pt.awake;
        if focused && (since / BLINK) as i64 % 2 == 0 {
            let (x, y) = pt.layout.caret(pt.edit.caret());
            let ends = [at((x, y)), at((x, y + pt.layout.line_height()))];
            painter.line_segment(ends, Stroke::new(3.5, Color32::from_black_alpha(200)));
            painter.line_segment(ends, Stroke::new(1.5, Color32::WHITE));
        }
        if focused {
            let left = BLINK - since.rem_euclid(BLINK);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
        }
    }

    pub fn text_cursor(&self, rect: Rect, p: Pos2) -> egui::CursorIcon {
        let grab = match &self.drag {
            Some(Drag::TextEdit { grab, .. }) => Some(*grab),
            _ => self.text_hit(rect, p),
        };
        match (grab, &self.text) {
            (Some(TextGrab::Frame(Grab::Move)), _) => egui::CursorIcon::Move,
            (Some(TextGrab::Frame(Grab::Rotate)), _) => egui::CursorIcon::Alias,
            (Some(TextGrab::Frame(Grab::Handle(hx, hy))), Some(pt)) => {
                resize_cursor(&self.docs[self.current], rect, &pt.frame(), (hx, hy))
            }
            _ => egui::CursorIcon::Text,
        }
    }
}

/// The round four-arrow handle below and right of the text.
fn move_handle(doc: &Doc, rect: Rect, b: &ShapeBox) -> Pos2 {
    let o = b.rot((17.0, 17.0));
    frame_point(doc, rect, b, (1.0, 1.0)) + vec2(o.0, o.1)
}

fn draw_move_handle(painter: &egui::Painter, c: Pos2) {
    let white = Stroke::new(1.5, Color32::WHITE);
    painter.circle(c, 10.0, blueprint::p().accent, white);
    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        let tip = pos2(c.x + dx * 6.5, c.y + dy * 6.5);
        painter.line_segment([c, tip], white);
        for side in [-1.0, 1.0] {
            let barb = vec2(-dx + dy * side, -dy + dx * side) * 2.2;
            painter.line_segment([tip, tip + barb], white);
        }
    }
}
