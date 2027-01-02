//! The canvas: drawing the image, zoom and pan, and what each tool does
//! with the mouse.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2,
};
use image::RgbaImage;

use blueprint::touch;

use crate::adjust;
use crate::app::MalenApp;
use crate::doc::Doc;
use crate::lift::{self, LiftEdit};
use crate::paint::{self, BrushShape, GradientInk, Ink, Stroke as PaintStroke};
use crate::selection::{self, Mask, SelectMode};
use crate::settings::{GradientMode, PaintMode, SampleFrom, Tool};
use crate::shapes::{self, Grab, PendingShape, Preview, ShapeBox, ShapeLook};
use crate::text_tool::{TextGrab, TextOrigin};

pub enum Drag {
    Stroke {
        doc: usize,
        stroke: PaintStroke,
    },
    Shape {
        doc: usize,
        tool: Tool,
        start: (f32, f32),
        cur: (f32, f32),
        mode: SelectMode,
    },
    Lasso {
        doc: usize,
        pts: Vec<(f32, f32)>,
        mode: SelectMode,
    },
    Gradient {
        doc: usize,
        before: Arc<RgbaImage>,
        start: (f32, f32),
        cur: (f32, f32),
        ink: GradientInk,
    },
    /// Moving, resizing or turning pixels (`app.lift_edit`).
    Lift {
        doc: usize,
        grab: Grab,
        start: (f32, f32),
        orig: ShapeBox,
    },
    MoveSelection {
        doc: usize,
        sel: Arc<Mask>,
        start: (f32, f32),
        last: (i64, i64),
    },
    /// Drawing a new shape, or reshaping the one waiting to be placed.
    ShapeEdit {
        doc: usize,
        grab: Grab,
        start: (f32, f32),
        orig: ShapeBox,
        /// This drag created the shape: a click without dragging drops it.
        created: bool,
    },
    /// Moving, turning, resizing or selecting in the text being typed.
    TextEdit {
        doc: usize,
        grab: TextGrab,
        from: TextOrigin,
    },
    Pan {
        last: Pos2,
    },
}

impl Drag {
    fn doc(&self) -> Option<usize> {
        match self {
            Drag::Stroke { doc, .. }
            | Drag::Shape { doc, .. }
            | Drag::Lasso { doc, .. }
            | Drag::Gradient { doc, .. }
            | Drag::Lift { doc, .. }
            | Drag::MoveSelection { doc, .. }
            | Drag::ShapeEdit { doc, .. }
            | Drag::TextEdit { doc, .. } => Some(*doc),
            Drag::Pan { .. } => None,
        }
    }
}

/// How long a second finger has to come down, in seconds.
const FINGER_WAIT: f64 = 0.12;

impl MalenApp {
    pub fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        let idx = self.current;
        if self
            .drag
            .as_ref()
            .and_then(Drag::doc)
            .is_some_and(|d| d != idx)
        {
            self.drag = None;
        }
        let Some(doc) = self.docs.get_mut(idx) else {
            return;
        };
        if doc.view.needs_fit > 0 {
            doc.fit(rect.size());
            ctx.request_repaint();
        }

        // ---- zoom and scroll
        if resp.hovered() {
            let (scroll, zoom_delta, modifiers, hover) = ctx.input(|i| {
                (
                    i.smooth_scroll_delta,
                    i.zoom_delta(),
                    i.modifiers,
                    i.pointer.hover_pos(),
                )
            });
            if let Some(hp) = hover {
                let anchor = hp - rect.min;
                if zoom_delta != 1.0 {
                    // Ctrl+wheel and pinch arrive here.
                    let z = doc.view.zoom * zoom_delta;
                    doc.zoom_to(z, anchor);
                } else if scroll != Vec2::ZERO {
                    let s = if modifiers.shift && scroll.x == 0.0 {
                        vec2(scroll.y, 0.0)
                    } else {
                        scroll
                    };
                    doc.view.offset += s;
                }
            }
        }

        // Two fingers, and the touch bar.
        if let Some(v) = touch::view(ui, rect, true) {
            doc.view.offset += v.pan;
            if v.zoom != 1.0 {
                doc.zoom_to(doc.view.zoom * v.zoom, v.at - rect.min);
            }
            ctx.request_repaint();
        }

        // ---- draw
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        let img_rect = Rect::from_min_size(
            rect.min + doc.view.offset,
            vec2(doc.state.width as f32, doc.state.height as f32) * doc.view.zoom,
        );
        let checker = self.checker.get_or_insert_with(|| {
            let light = Color32::from_gray(204);
            let dark = Color32::from_gray(153);
            ctx.load_texture(
                "checker",
                egui::ColorImage::new([2, 2], vec![light, dark, dark, light]),
                egui::TextureOptions::NEAREST_REPEAT,
            )
        });
        painter.image(
            checker.id(),
            img_rect,
            Rect::from_min_max(
                Pos2::ZERO,
                pos2(img_rect.width() / 16.0, img_rect.height() / 16.0),
            ),
            Color32::WHITE,
        );
        let tex = doc.texture(&ctx, self.mixer.as_ref());
        painter.image(
            tex,
            img_rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.rect_stroke(
            img_rect,
            0.0,
            Stroke::new(1.0, Color32::from_black_alpha(160)),
            egui::StrokeKind::Outside,
        );
        if doc.view.zoom >= 12.0 {
            draw_pixel_grid(&painter, rect, img_rect, doc.view.zoom);
        }
        // Where the cursor over the wrapped view lands on this image.
        if let Some(m) = self.wrap.mark.filter(|_| self.wrap.open) {
            let p = doc.image_to_screen(rect.min, m.px);
            let accent = blueprint::p().accent;
            let dark = Stroke::new(3.0, Color32::from_black_alpha(170));
            let line = Stroke::new(1.5, accent);
            for s in [dark, line] {
                painter.line_segment(
                    [pos2(rect.left(), p.y), pos2(rect.right(), p.y)],
                    Stroke::new(s.width * 0.5, s.color.gamma_multiply(0.6)),
                );
                painter.line_segment(
                    [pos2(p.x, rect.top()), pos2(p.x, rect.bottom())],
                    Stroke::new(s.width * 0.5, s.color.gamma_multiply(0.6)),
                );
                painter.circle_stroke(p, 9.0, s);
            }
        }

        // ---- input
        // Replay pointer events in order, so fast strokes keep every point
        // and a quick click-drag-release inside one frame still works.
        let (events, pointer, down, space, shift) = ctx.input(|i| {
            let ev: Vec<egui::Event> = i
                .events
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }
                    )
                })
                .cloned()
                .collect();
            (
                ev,
                i.pointer.latest_pos(),
                i.pointer.any_down(),
                i.key_down(egui::Key::Space),
                i.modifiers.shift,
            )
        });
        self.shift = shift;
        let events = self.finger_waits(&ctx, rect, events);
        let Some(doc) = self.docs.get(idx) else {
            return;
        };
        let pan_held = touch::held(&ctx).pan;
        let tool = self.settings.tool;
        if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
            let ip = doc.screen_to_image(rect.min, p);
            self.cursor_px = Some((ip.0.floor() as i64, ip.1.floor() as i64));
        } else {
            self.cursor_px = None;
        }
        let blocked = self.dialog.is_some();
        let my_layer = ui.layer_id();
        // Strokes need every point. The other tools only care where the mouse
        // ended up, and going through a big image for each point on the way there
        // is what makes them lag.
        let last_move = |i: usize| !matches!(events.get(i + 1), Some(egui::Event::PointerMoved(_)));
        for (i, ev) in events.iter().cloned().enumerate() {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: m,
                    ..
                } => {
                    let over_canvas =
                        rect.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l == my_layer);
                    if over_canvas && !blocked {
                        // Clicking the image leaves any text box, so Enter,
                        // Esc and tool keys reach the canvas again.
                        ctx.memory_mut(|m| {
                            if let Some(id) = m.focused() {
                                m.surrender_focus(id);
                            }
                        });
                    }
                    if over_canvas && !blocked && self.drag.is_none() {
                        let pan = button == PointerButton::Middle
                            || space
                            || pan_held
                            || tool == Tool::Pan;
                        if pan {
                            self.drag = Some(Drag::Pan { last: pos });
                        } else if tool == Tool::Text {
                            // A click that closes the font list isn't for the image.
                            if !egui::Popup::is_any_open(&ctx) {
                                let right = button == PointerButton::Secondary;
                                self.text_press(idx, right, pos, rect, m.shift, &ctx);
                            }
                        } else if button != PointerButton::Middle {
                            self.begin(idx, tool, button == PointerButton::Secondary, pos, rect, m);
                        }
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    pressed: false,
                    ..
                } => {
                    if self.drag.is_some() {
                        self.continue_drag(pos, rect);
                        self.finish_drag();
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    let every = matches!(
                        self.drag,
                        Some(Drag::Stroke { .. } | Drag::Lasso { .. } | Drag::Pan { .. })
                    );
                    if self.drag.is_some() && (every || last_move(i)) {
                        self.continue_drag(pos, rect);
                    }
                }
                _ => {}
            }
        }
        // Safety net: the button went up somewhere we never heard about.
        if self.drag.is_some() && !down && self.finger.is_none() {
            self.finish_drag();
        }

        if resp.double_clicked() && tool == Tool::Text {
            if let Some(p) = resp.interact_pointer_pos() {
                self.text_select_word(rect, p);
            }
        }

        self.draw_pending_shape();
        self.draw_pending_text();
        self.draw_lift();
        self.focus_text(ui, resp.id);

        // ---- overlays
        let Some(doc) = self.docs.get_mut(idx) else {
            return;
        };
        // While pixels move, the box around them shows where they are.
        let lifting = self.lift_edit.as_ref().filter(|e| e.doc == idx);
        if lifting.is_none_or(|e| e.lift.bx == e.start_box()) {
            draw_selection(&painter, doc, rect);
        }
        let lift_box = match lifting {
            Some(e) => Some(e.lift.bx),
            None if tool == Tool::MoveSelected => doc.lift_box(),
            None => None,
        };
        if let Some(b) = &lift_box {
            draw_shape_handles(&painter, doc, rect, b, false);
        }
        if let Some(d) = &self.drag {
            draw_drag_preview(&painter, doc, rect, d);
        }
        if let Some(ps) = self.shape.as_ref().filter(|s| s.preview.doc == idx) {
            draw_shape_handles(
                &painter,
                doc,
                rect,
                &ps.bx,
                self.settings.tools.shape.is_line(),
            );
        }
        self.draw_text_overlay(ui, &painter, rect);
        let doc = &self.docs[idx];
        if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
            match tool {
                Tool::Text => ctx.set_cursor_icon(self.text_cursor(rect, p)),
                Tool::Shapes => {
                    let grab = match &self.drag {
                        Some(Drag::ShapeEdit { grab, .. }) => Some(*grab),
                        _ => self.shape_hit(rect, p),
                    };
                    let doc = &self.docs[idx];
                    ctx.set_cursor_icon(match (grab, &self.shape) {
                        (Some(Grab::Move), _) => egui::CursorIcon::Move,
                        (Some(Grab::Rotate), _) => egui::CursorIcon::Alias,
                        (Some(Grab::Handle(hx, hy)), Some(ps)) => {
                            resize_cursor(doc, rect, &ps.bx, (hx, hy))
                        }
                        _ => egui::CursorIcon::Crosshair,
                    });
                }
                Tool::Brush | Tool::Eraser => {
                    let r = self.settings.tools.brush_size / 2.0 * doc.view.zoom;
                    painter.circle_stroke(p, r.max(1.5), Stroke::new(1.0, Color32::BLACK));
                    painter.circle_stroke(p, (r - 1.0).max(0.5), Stroke::new(1.0, Color32::WHITE));
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                Tool::Pan => ctx.set_cursor_icon(if self.drag.is_some() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                }),
                Tool::Zoom => ctx.set_cursor_icon(egui::CursorIcon::ZoomIn),
                Tool::MoveSelected => {
                    let grab = match (&self.drag, &lift_box) {
                        (Some(Drag::Lift { grab, .. }), _) => Some(*grab),
                        (_, Some(b)) => lift_hit(doc, rect, b, p),
                        _ => None,
                    };
                    ctx.set_cursor_icon(match (grab, &lift_box) {
                        (Some(Grab::Rotate), _) => egui::CursorIcon::Alias,
                        (Some(Grab::Handle(hx, hy)), Some(b)) => {
                            resize_cursor(doc, rect, b, (hx, hy))
                        }
                        _ => egui::CursorIcon::Move,
                    });
                }
                Tool::MoveSelection => ctx.set_cursor_icon(egui::CursorIcon::Move),
                _ => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
            }
        }
    }

    /// Holds back what a finger does to the image until it's clear that it is alone.
    /// Otherwise a pinch would begin with a dab of paint, or a fill.
    fn finger_waits(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        mut events: Vec<egui::Event>,
    ) -> Vec<egui::Event> {
        if touch::gesturing(ctx) {
            self.finger = None;
            self.cancel_drag();
            return Vec::new();
        }
        let now = ctx.input(|i| i.time);
        if self.finger.is_none() {
            let press = events.iter().position(|e| {
                matches!(e, egui::Event::PointerButton { pos, pressed: true, .. }
                    if rect.contains(*pos))
            });
            match press.filter(|_| touch::by_finger(ctx)) {
                Some(at) => self.finger = Some((now, events.split_off(at))),
                None => return events,
            }
        } else if let Some((_, held)) = &mut self.finger {
            held.append(&mut events);
        }
        let Some((since, held)) = &self.finger else {
            return events;
        };
        let from = held.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, .. } => Some(*pos),
            _ => None,
        });
        let alone = now - since > FINGER_WAIT
            || held.iter().any(|e| match e {
                egui::Event::PointerButton { pressed, .. } => !pressed,
                egui::Event::PointerMoved(p) => from.is_some_and(|f| f.distance(*p) > 16.0),
                _ => false,
            });
        let left = FINGER_WAIT - (now - since);
        if alone {
            events.extend(self.finger.take().into_iter().flat_map(|(_, held)| held));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.001)));
        }
        events
    }

    /// Undo what the drag did so far, for a second finger that came down after all.
    fn cancel_drag(&mut self) {
        match &self.drag {
            None => {}
            Some(Drag::Lift { .. }) => self.cancel_lift(),
            Some(Drag::ShapeEdit { created: true, .. }) => self.cancel_shape(),
            // Changed so far, and one more drag puts them back.
            Some(Drag::ShapeEdit { .. } | Drag::TextEdit { .. } | Drag::Pan { .. }) => {
                self.drag = None;
            }
            Some(Drag::MoveSelection { .. } | Drag::Stroke { .. } | Drag::Gradient { .. }) => {
                let doc = self.drag.take().and_then(|d| d.doc());
                if let Some(doc) = doc.and_then(|i| self.docs.get_mut(i)) {
                    doc.revert();
                }
            }
            Some(Drag::Shape { .. } | Drag::Lasso { .. }) => self.drag = None,
        }
    }

    fn select_mode(&self, modifiers: egui::Modifiers, secondary: bool) -> SelectMode {
        // Ctrl adds, Alt or right-click subtracts, otherwise the toolbar mode.
        if modifiers.command {
            SelectMode::Add
        } else if modifiers.alt || secondary {
            SelectMode::Subtract
        } else {
            self.settings.tools.select_mode
        }
    }

    fn begin(
        &mut self,
        idx: usize,
        tool: Tool,
        secondary: bool,
        p: Pos2,
        rect: Rect,
        modifiers: egui::Modifiers,
    ) {
        let ts = self.settings.tools.clone();
        let color = self.ink_color(secondary);
        let mode = self.select_mode(modifiers, secondary);
        let doc = &mut self.docs[idx];
        let ip = doc.screen_to_image(rect.min, p);
        let channel = doc.channel_view.channel();
        let inside = ip.0 >= 0.0
            && ip.1 >= 0.0
            && ip.0 < doc.state.width as f32
            && ip.1 < doc.state.height as f32;
        match tool {
            Tool::Brush | Tool::Pencil | Tool::Eraser => {
                if !doc.state.active_layer().visible {
                    self.notify("The active layer is hidden");
                    return;
                }
                let ink = match (tool, channel) {
                    (Tool::Eraser, Some(ch)) => Ink::Channel { ch, value: 0 },
                    (Tool::Eraser, None) => Ink::Erase,
                    (_, Some(ch)) => Ink::Channel {
                        ch,
                        value: adjust::luma(color),
                    },
                    (_, None) if ts.paint_mode == PaintMode::Overwrite || tool == Tool::Pencil => {
                        Ink::Overwrite(color)
                    }
                    _ => Ink::Color(color),
                };
                let shape = BrushShape {
                    size: if tool == Tool::Pencil {
                        1.0
                    } else {
                        ts.brush_size
                    },
                    hardness: if tool == Tool::Pencil {
                        1.0
                    } else {
                        ts.hardness
                    },
                    antialias: ts.antialias,
                };
                let before = doc.history.current().layers[doc.state.active]
                    .pixels
                    .clone();
                let mut stroke = PaintStroke::new(before, ink, shape, tool == Tool::Pencil);
                let sel = doc.state.selection.clone();
                stroke.to(doc.state.active_pixels_mut(), sel.as_deref(), ip.0, ip.1);
                if let Some(r) = stroke.take_dirty() {
                    doc.redraw(r);
                }
                self.drag = Some(Drag::Stroke { doc: idx, stroke });
            }
            Tool::RectSelect | Tool::EllipseSelect => {
                self.drag = Some(Drag::Shape {
                    doc: idx,
                    tool,
                    start: ip,
                    cur: ip,
                    mode,
                });
            }
            Tool::Lasso => {
                self.drag = Some(Drag::Lasso {
                    doc: idx,
                    pts: vec![ip],
                    mode,
                })
            }
            Tool::MagicWand => {
                if !inside {
                    return;
                }
                let src = match ts.sample {
                    SampleFrom::Layer => (*doc.state.active_layer().pixels).clone(),
                    SampleFrom::Image => doc.composite().clone(),
                };
                let m = selection::color_region(
                    &src,
                    ip.0 as u32,
                    ip.1 as u32,
                    ts.tolerance,
                    ts.contiguous,
                );
                let combined = Mask::combine(doc.state.selection.as_deref(), m, mode);
                doc.state.selection = (!combined.is_empty()).then(|| Arc::new(combined));
                doc.commit("Magic Wand Select");
            }
            Tool::Bucket => {
                if !inside {
                    return;
                }
                let src = match ts.sample {
                    SampleFrom::Layer => (*doc.state.active_layer().pixels).clone(),
                    SampleFrom::Image => doc.composite().clone(),
                };
                let m = selection::color_region(
                    &src,
                    ip.0 as u32,
                    ip.1 as u32,
                    ts.tolerance,
                    ts.contiguous,
                );
                let ink = match channel {
                    Some(ch) => Ink::Channel {
                        ch,
                        value: adjust::luma(color),
                    },
                    None if ts.paint_mode == PaintMode::Overwrite => Ink::Overwrite(color),
                    None => Ink::Color(color),
                };
                let sel = doc.state.selection.clone();
                paint::fill_mask(doc.state.active_pixels_mut(), &m, sel.as_deref(), ink);
                doc.redraw_all();
                doc.commit("Paint Bucket");
            }
            Tool::Gradient => {
                let ink = match (channel, ts.gradient_mode) {
                    (Some(ch), _) => GradientInk::Channel(ch),
                    (None, GradientMode::Transparency) => GradientInk::Transparency,
                    (None, GradientMode::Color) => {
                        let (a, b) = if secondary {
                            (self.settings.secondary, self.settings.primary)
                        } else {
                            (self.settings.primary, self.settings.secondary)
                        };
                        GradientInk::Colors(a, b)
                    }
                };
                let before = doc.history.current().layers[doc.state.active]
                    .pixels
                    .clone();
                self.drag = Some(Drag::Gradient {
                    doc: idx,
                    before,
                    start: ip,
                    cur: ip,
                    ink,
                });
            }
            Tool::Picker => {
                if !inside {
                    return;
                }
                let (x, y) = (ip.0 as u32, ip.1 as u32);
                let px = match ts.sample {
                    SampleFrom::Layer => doc.state.active_layer().pixels.get_pixel(x, y).0,
                    SampleFrom::Image => doc.pixel(x, y),
                };
                if secondary {
                    self.settings.secondary = px;
                } else {
                    self.settings.primary = px;
                }
            }
            Tool::MoveSelected => {
                let Some(b) = doc.lift_box() else { return };
                // Anywhere but on a handle moves.
                let grab = lift_hit(doc, rect, &b, p).unwrap_or(Grab::Move);
                if self.begin_lift(idx) {
                    self.drag = Some(Drag::Lift {
                        doc: idx,
                        grab,
                        start: ip,
                        orig: b,
                    });
                }
            }
            Tool::MoveSelection => {
                if let Some(sel) = doc.state.selection.clone() {
                    self.drag = Some(Drag::MoveSelection {
                        doc: idx,
                        sel,
                        start: ip,
                        last: (0, 0),
                    });
                }
            }
            Tool::Shapes => {
                if let Some(grab) = self.shape_hit(rect, p) {
                    let ps = self.shape.as_ref().unwrap();
                    self.drag = Some(Drag::ShapeEdit {
                        doc: idx,
                        grab,
                        start: ip,
                        orig: ps.bx,
                        created: false,
                    });
                    return;
                }
                // Clicking anywhere else places the current shape and starts a new one.
                self.commit_shape();
                let doc = &mut self.docs[idx];
                if !doc.state.active_layer().visible {
                    self.notify("The active layer is hidden");
                    return;
                }
                let line = self.settings.tools.shape.is_line();
                let at = snap(ip, line);
                self.shape = Some(PendingShape {
                    preview: Preview::new(idx, doc),
                    bx: ShapeBox::from_corners(at, at),
                    swap: secondary,
                    drawn: None,
                });
                self.drag = Some(Drag::ShapeEdit {
                    doc: idx,
                    grab: Grab::Handle(1, 1),
                    start: ip,
                    orig: ShapeBox::from_corners(at, at),
                    created: true,
                });
            }
            Tool::Zoom => {
                let z = crate::doc::zoom_step(doc.view.zoom, !secondary);
                doc.zoom_to(z, p - rect.min);
            }
            Tool::Text => {} // `text_press` handled it.
            Tool::Pan => {}
        }
    }

    fn continue_drag(&mut self, p: Pos2, rect: Rect) {
        let Some(drag) = &mut self.drag else { return };
        if let Drag::Pan { last } = drag {
            if let Some(doc) = self.docs.get_mut(self.current) {
                doc.view.offset += p - *last;
            }
            *last = p;
            return;
        }
        let Some(doc) = drag.doc().and_then(|i| self.docs.get_mut(i)) else {
            return;
        };
        let ip = doc.screen_to_image(rect.min, p);
        if let Drag::TextEdit { grab, from, .. } = drag {
            let (grab, from) = (*grab, *from);
            self.text_drag(grab, from, ip, self.shift);
            return;
        }
        match drag {
            Drag::ShapeEdit {
                grab, start, orig, ..
            } => {
                let line = self.settings.tools.shape.is_line();
                let nb = reshape(*orig, *grab, *start, ip, self.shift, line);
                if let Some(ps) = &mut self.shape {
                    ps.bx = nb;
                }
            }
            Drag::Stroke { stroke, .. } => {
                let sel = doc.state.selection.clone();
                stroke.to(doc.state.active_pixels_mut(), sel.as_deref(), ip.0, ip.1);
                if let Some(r) = stroke.take_dirty() {
                    doc.redraw(r);
                }
            }
            Drag::Shape { cur, .. } => *cur = ip,
            Drag::Lasso { pts, .. } => {
                let last = *pts.last().unwrap();
                // Skip points closer than half a screen pixel apart.
                if ((last.0 - ip.0).powi(2) + (last.1 - ip.1).powi(2)).sqrt() * doc.view.zoom > 2.0
                {
                    pts.push(ip);
                }
            }
            Drag::Gradient {
                before,
                start,
                cur,
                ink,
                ..
            } => {
                if *cur != ip {
                    *cur = ip;
                    let sel = doc.state.selection.clone();
                    let shape = self.settings.tools.gradient_shape;
                    paint::gradient(
                        before,
                        doc.state.active_pixels_mut(),
                        sel.as_deref(),
                        *start,
                        ip,
                        shape,
                        *ink,
                    );
                    doc.redraw_all();
                }
            }
            Drag::Lift {
                grab, start, orig, ..
            } => {
                if let Some(e) = &mut self.lift_edit {
                    let keep = self.settings.tools.keep_proportions != self.shift;
                    let corner = (-1.0, -1.0);
                    let b = match *grab {
                        Grab::Handle(hx, hy) => {
                            let r = keep.then_some(e.ratio());
                            let opposite = (-hx as f32, -hy as f32);
                            lift::tidy(orig.drag_handle((hx, hy), ip, r), opposite)
                        }
                        g @ Grab::Rotate => {
                            lift::tidy(reshape(*orig, g, *start, ip, self.shift, false), corner)
                        }
                        g @ Grab::Move => reshape(*orig, g, *start, ip, false, false),
                    };
                    if b != e.start_box() {
                        e.lift.sampling = self.settings.tools.sampling;
                    }
                    e.lift.bx = b;
                }
            }
            Drag::MoveSelection {
                sel, start, last, ..
            } => {
                let off = (
                    (ip.0 - start.0).round() as i64,
                    (ip.1 - start.1).round() as i64,
                );
                if off != *last {
                    *last = off;
                    doc.state.selection = Some(Arc::new(sel.offset(off.0, off.1)));
                }
            }
            Drag::TextEdit { .. } | Drag::Pan { .. } => {}
        }
    }

    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        let Some(doc) = drag.doc().and_then(|i| self.docs.get_mut(i)) else {
            return;
        };
        let (w, h) = (doc.state.width, doc.state.height);
        match drag {
            Drag::Stroke { stroke, .. } => {
                let name = if stroke.pencil {
                    "Pencil"
                } else if matches!(stroke.ink, Ink::Erase)
                    || matches!(stroke.ink, Ink::Channel { value: 0, .. })
                        && self.settings.tool == Tool::Eraser
                {
                    "Eraser"
                } else {
                    "Paintbrush"
                };
                doc.commit(name);
            }
            Drag::Shape {
                tool,
                start,
                cur,
                mode,
                ..
            } => {
                let tiny = (start.0 - cur.0).abs() < 1.0 && (start.1 - cur.1).abs() < 1.0;
                if tiny && mode == SelectMode::Replace {
                    // A click without dragging clears the selection.
                    if doc.state.selection.is_some() {
                        doc.state.selection = None;
                        doc.commit("Deselect");
                    }
                    return;
                }
                let m = if tool == Tool::RectSelect {
                    Mask::rect(
                        w,
                        h,
                        start.0.round() as i64,
                        start.1.round() as i64,
                        cur.0.round() as i64,
                        cur.1.round() as i64,
                    )
                } else {
                    Mask::ellipse(w, h, start.0, start.1, cur.0, cur.1)
                };
                let combined = Mask::combine(doc.state.selection.as_deref(), m, mode);
                doc.state.selection = (!combined.is_empty()).then(|| Arc::new(combined));
                doc.commit(tool.name());
            }
            Drag::Lasso { pts, mode, .. } => {
                if pts.len() < 3 {
                    return;
                }
                let m = Mask::polygon(w, h, &pts);
                let combined = Mask::combine(doc.state.selection.as_deref(), m, mode);
                doc.state.selection = (!combined.is_empty()).then(|| Arc::new(combined));
                doc.commit("Lasso Select");
            }
            Drag::Gradient { start, cur, .. } => {
                if start != cur {
                    doc.commit("Gradient");
                } else {
                    doc.revert();
                }
            }
            Drag::Lift { .. } => self.finish_lift(),
            Drag::MoveSelection { last, .. } => {
                if last != (0, 0) {
                    doc.commit("Move Selection");
                }
            }
            Drag::ShapeEdit { created, .. } => {
                if created && self.shape.as_ref().is_some_and(|s| s.bx.is_tiny()) {
                    self.cancel_shape();
                }
            }
            Drag::TextEdit { .. } | Drag::Pan { .. } => {}
        }
    }

    /// Start changing the pixels the Move Selected Pixels tool works on.
    /// False when there are none.
    pub fn begin_lift(&mut self, idx: usize) -> bool {
        self.finish_lift();
        let Some(doc) = self.docs.get(idx) else {
            return false;
        };
        self.lift_edit = LiftEdit::new(idx, doc, self.settings.tools.sampling);
        self.lift_edit.is_some()
    }

    fn draw_lift(&mut self) {
        if let Some(e) = &mut self.lift_edit
            && let Some(doc) = self.docs.get_mut(e.doc)
        {
            e.draw(doc);
        }
    }

    /// Keep the change to the lifted pixels (one undo step, if any).
    pub fn finish_lift(&mut self) {
        let Some(e) = self.lift_edit.take() else {
            return;
        };
        if matches!(self.drag, Some(Drag::Lift { .. })) {
            self.drag = None;
        }
        if let Some(doc) = self.docs.get_mut(e.doc) {
            e.finish(doc);
        }
    }

    /// Put the lifted pixels back how they were before this change.
    pub fn cancel_lift(&mut self) {
        let Some(e) = self.lift_edit.take() else {
            return;
        };
        if matches!(self.drag, Some(Drag::Lift { .. })) {
            self.drag = None;
        }
        if let Some(doc) = self.docs.get_mut(e.doc) {
            e.cancel(doc);
        }
    }

    /// What a press at screen point `p` would grab on the waiting shape.
    fn shape_hit(&self, rect: Rect, p: Pos2) -> Option<Grab> {
        let ps = self
            .shape
            .as_ref()
            .filter(|s| s.preview.doc == self.current)?;
        let doc = self.docs.get(ps.preview.doc)?;
        let line = self.settings.tools.shape.is_line();
        if let Some(h) = handle_at(doc, rect, &ps.bx, line, p) {
            return Some(h);
        }
        let ip = doc.screen_to_image(rect.min, p);
        let slack = 4.0 / doc.view.zoom;
        if line {
            let a = ps.bx.at((-1.0, -1.0));
            let b = ps.bx.at((1.0, 1.0));
            let d = seg_dist(ip, a, b);
            let reach = (self.settings.tools.shape_width / 2.0).max(0.0) + slack;
            return (d <= reach).then_some(Grab::Move);
        }
        let l = ps.bx.local(ip);
        (l.0.abs() <= ps.bx.hw.abs() + slack && l.1.abs() <= ps.bx.hh.abs() + slack)
            .then_some(Grab::Move)
    }

    /// How shapes and text put `c` on the layer, or on the one channel shown.
    pub fn paint_ink(&self, c: [u8; 4], channel: Option<usize>) -> Ink {
        match channel {
            Some(ch) => Ink::Channel {
                ch,
                value: adjust::luma(c),
            },
            None if self.settings.tools.paint_mode == PaintMode::Overwrite => Ink::Overwrite(c),
            None => Ink::Color(c),
        }
    }

    pub fn shape_look(&self, swap: bool, channel: Option<usize>) -> ShapeLook {
        let ts = &self.settings.tools;
        ShapeLook {
            kind: ts.shape,
            style: ts.shape_style,
            width: ts.shape_width,
            radius: ts.shape_radius,
            antialias: ts.antialias,
            line_ink: self.paint_ink(self.ink_color(swap), channel),
            fill_ink: self.paint_ink(self.ink_color(!swap), channel),
        }
    }

    /// Draw the waiting shape onto its layer if it or its options changed.
    fn draw_pending_shape(&mut self) {
        let Some(ps) = &self.shape else { return };
        let Some(doc) = self.docs.get(ps.preview.doc) else {
            return;
        };
        let look = self.shape_look(ps.swap, doc.channel_view.channel());
        let ps = self.shape.as_mut().unwrap();
        if ps.drawn == Some((ps.bx, look)) {
            return;
        }
        let bx = ps.bx;
        ps.preview
            .draw(&mut self.docs[ps.preview.doc], |before, layer, sel, old| {
                shapes::render(before, layer, sel, &bx, &look, old)
            });
        ps.drawn = Some((ps.bx, look));
    }

    /// Place the waiting shape for good (one undo step).
    pub fn commit_shape(&mut self) {
        self.draw_pending_shape();
        let Some(ps) = self.shape.take() else { return };
        if matches!(self.drag, Some(Drag::ShapeEdit { .. })) {
            self.drag = None;
        }
        let name = self.settings.tools.shape.name();
        ps.preview.place(&mut self.docs, name);
    }

    /// Throw the waiting shape away.
    pub fn cancel_shape(&mut self) {
        let Some(ps) = self.shape.take() else { return };
        if matches!(self.drag, Some(Drag::ShapeEdit { .. })) {
            self.drag = None;
        }
        ps.preview.discard(&mut self.docs);
    }

    /// Place the waiting shape once you leave it: another tool, another
    /// image, another layer, or a dialog.
    pub fn shape_upkeep(&mut self) {
        let Some(ps) = &self.shape else { return };
        let gone = ps.preview.is_stale(&self.docs, self.current);
        if gone || self.settings.tool != Tool::Shapes || self.dialog.is_some() {
            self.commit_shape();
        }
    }
}

/// The handle a press at screen point `p` would grab around pixels to move.
fn lift_hit(doc: &Doc, rect: Rect, b: &ShapeBox, p: Pos2) -> Option<Grab> {
    handle_at(doc, rect, b, false, p)
}

/// The nearest handle of `b` that a press at `p` takes hold of.
fn handle_at(doc: &Doc, rect: Rect, b: &ShapeBox, line: bool, p: Pos2) -> Option<Grab> {
    let middle = doc.image_to_screen(rect.min, b.c);
    handle_points(doc, rect, b, line)
        .into_iter()
        .filter(|(_, hp)| touch::grabs(p, *hp, 8.0, middle))
        .min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)))
        .map(|(g, _)| g)
}

/// Snap a point to whole pixels (boxes) or pixel centres (lines), so
/// shapes come out crisp.
fn snap(p: (f32, f32), line: bool) -> (f32, f32) {
    if line {
        (p.0.floor() + 0.5, p.1.floor() + 0.5)
    } else {
        (p.0.round(), p.1.round())
    }
}

/// The box after dragging `grab` from `start` to `p`.
fn reshape(
    orig: ShapeBox,
    grab: Grab,
    start: (f32, f32),
    p: (f32, f32),
    shift: bool,
    line: bool,
) -> ShapeBox {
    match grab {
        Grab::Move => {
            let d = ((p.0 - start.0).round(), (p.1 - start.1).round());
            ShapeBox {
                c: (orig.c.0 + d.0, orig.c.1 + d.1),
                ..orig
            }
        }
        Grab::Rotate => {
            let a0 = (start.1 - orig.c.1).atan2(start.0 - orig.c.0);
            let a1 = (p.1 - orig.c.1).atan2(p.0 - orig.c.0);
            let mut angle = orig.angle + a1 - a0;
            if shift {
                let step = 15f32.to_radians();
                angle = (angle / step).round() * step;
            }
            ShapeBox { angle, ..orig }
        }
        Grab::Handle(hx, hy) if line => {
            // Lines never rotate; the grabbed end follows the pointer.
            let fixed = orig.at((-hx as f32, -hy as f32));
            let mut q = snap(p, true);
            if shift {
                // Snap to 45 degree steps around the other end.
                let (dx, dy) = (q.0 - fixed.0, q.1 - fixed.1);
                let len = (dx * dx + dy * dy).sqrt();
                let step = std::f32::consts::FRAC_PI_4;
                let a = (dy.atan2(dx) / step).round() * step;
                q = (fixed.0 + len * a.cos(), fixed.1 + len * a.sin());
            }
            if (hx, hy) == (1, 1) {
                ShapeBox::from_corners(fixed, q)
            } else {
                ShapeBox::from_corners(q, fixed)
            }
        }
        Grab::Handle(hx, hy) => {
            let q = if orig.angle == 0.0 { snap(p, false) } else { p };
            orig.drag_handle((hx, hy), q, shift.then_some(1.0))
        }
    }
}

fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-6 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// Screen positions of the waiting shape's handles, rotate handle first.
fn handle_points(doc: &Doc, rect: Rect, b: &ShapeBox, line: bool) -> Vec<(Grab, Pos2)> {
    let s = |u: (f32, f32)| frame_point(doc, rect, b, u);
    if line {
        let s = |u: (f32, f32)| doc.image_to_screen(rect.min, b.at(u));
        return vec![
            (Grab::Handle(1, 1), s((1.0, 1.0))),
            (Grab::Handle(-1, -1), s((-1.0, -1.0))),
        ];
    }
    let mut out = vec![(Grab::Rotate, rotate_handle(doc, rect, b))];
    for (hx, hy) in [
        (-1, -1),
        (1, -1),
        (1, 1),
        (-1, 1),
        (0, -1),
        (1, 0),
        (0, 1),
        (-1, 0),
    ] {
        out.push((Grab::Handle(hx, hy), s((hx as f32, hy as f32))));
    }
    out
}

/// Screen point `u` of the box, pushed a few pixels outwards so the
/// frame and handles don't hide a thin outline.
pub fn frame_point(doc: &Doc, rect: Rect, b: &ShapeBox, u: (f32, f32)) -> Pos2 {
    const PAD: f32 = 5.0;
    let p = doc.image_to_screen(rect.min, b.at(u));
    let sx = if b.hw < 0.0 { -1.0 } else { 1.0 };
    let sy = if b.hh < 0.0 { -1.0 } else { 1.0 };
    let o = b.rot((u.0 * sx * PAD, u.1 * sy * PAD));
    p + vec2(o.0, o.1)
}

/// The round handle sticking out above the shape's top edge.
pub fn rotate_handle(doc: &Doc, rect: Rect, b: &ShapeBox) -> Pos2 {
    let top = frame_point(doc, rect, b, (0.0, -1.0));
    let c = doc.image_to_screen(rect.min, b.c);
    let up = b.rot((0.0, -1.0));
    let dir = if (top - c).length() > 1.0 {
        (top - c).normalized()
    } else {
        vec2(up.0, up.1).normalized()
    };
    top + dir * 24.0
}

pub fn resize_cursor(doc: &Doc, rect: Rect, b: &ShapeBox, h: (i8, i8)) -> egui::CursorIcon {
    let hp = frame_point(doc, rect, b, (h.0 as f32, h.1 as f32));
    let c = doc.image_to_screen(rect.min, b.c);
    let d = hp - c;
    // Which of four directions the handle points along.
    let a = d.y.atan2(d.x).to_degrees().rem_euclid(180.0);
    if !(22.5..157.5).contains(&a) {
        egui::CursorIcon::ResizeHorizontal
    } else if a < 67.5 {
        egui::CursorIcon::ResizeNwSe
    } else if a < 112.5 {
        egui::CursorIcon::ResizeVertical
    } else {
        egui::CursorIcon::ResizeNeSw
    }
}

/// The dashed box around a shape or text, with the stalk of its rotate handle.
pub fn draw_frame(painter: &egui::Painter, doc: &Doc, rect: Rect, b: &ShapeBox) {
    let k = Stroke::new(2.0, Color32::from_black_alpha(200));
    let w = Stroke::new(1.0, Color32::WHITE);
    let corners: Vec<Pos2> = [
        (-1.0, -1.0),
        (1.0, -1.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ]
    .iter()
    .map(|u| doc.image_to_screen(rect.min, b.at(*u)))
    .collect();
    painter.add(Shape::line(corners.clone(), k));
    painter.extend(Shape::dashed_line(&corners, w, 5.0, 4.0));
    let top = doc.image_to_screen(rect.min, b.at((0.0, -1.0)));
    let rot = rotate_handle(doc, rect, b);
    painter.line_segment([top, rot], k);
    painter.line_segment([top, rot], w);
    painter.circle(
        rot,
        5.5,
        blueprint::p().accent,
        Stroke::new(1.5, Color32::WHITE),
    );
}

pub fn draw_square_handle(painter: &egui::Painter, hp: Pos2) {
    let accent = blueprint::p().accent;
    let r = Rect::from_center_size(hp, vec2(9.0, 9.0));
    painter.rect_filled(r.expand(1.0), 1.5, Color32::from_black_alpha(200));
    painter.rect(
        r,
        1.0,
        Color32::WHITE,
        Stroke::new(1.5, accent),
        egui::StrokeKind::Inside,
    );
}

fn draw_shape_handles(painter: &egui::Painter, doc: &Doc, rect: Rect, b: &ShapeBox, line: bool) {
    if !line {
        draw_frame(painter, doc, rect, b);
    }
    for (g, hp) in handle_points(doc, rect, b, line) {
        match g {
            Grab::Rotate => {} // Drawn with the frame.
            _ => {
                draw_square_handle(painter, hp);
            }
        }
    }
}

fn draw_pixel_grid(painter: &egui::Painter, clip: Rect, img: Rect, zoom: f32) {
    let vis = clip.intersect(img);
    let stroke = Stroke::new(1.0, Color32::from_black_alpha(40));
    let first_x = ((vis.min.x - img.min.x) / zoom).floor();
    let mut x = img.min.x + first_x * zoom;
    while x <= vis.max.x {
        painter.line_segment([pos2(x, vis.min.y), pos2(x, vis.max.y)], stroke);
        x += zoom;
    }
    let first_y = ((vis.min.y - img.min.y) / zoom).floor();
    let mut y = img.min.y + first_y * zoom;
    while y <= vis.max.y {
        painter.line_segment([pos2(vis.min.x, y), pos2(vis.max.x, y)], stroke);
        y += zoom;
    }
}

/// What the selection's lines on the screen were worked out for.
pub struct OutlineAt {
    segs: Arc<Vec<[(f32, f32); 2]>>,
    rect: Rect,
    zoom: f32,
    offset: Vec2,
}

fn draw_selection(painter: &egui::Painter, doc: &mut Doc, rect: Rect) {
    let segs = doc.outline();
    if segs.is_empty() {
        return;
    }
    // A magic wand selection can have hundreds of thousands of edges, so the
    // lines are only worked out again when they move on the screen.
    let (zoom, offset) = (doc.view.zoom, doc.view.offset);
    let still = |a: &OutlineAt| {
        Arc::ptr_eq(&a.segs, &segs) && a.rect == rect && a.zoom == zoom && a.offset == offset
    };
    if !doc.outline_mesh.as_ref().is_some_and(|(a, _)| still(a)) {
        let lines: Vec<[Pos2; 2]> = segs
            .iter()
            .map(|s| s.map(|p| doc.image_to_screen(rect.min, p)))
            .filter(|[a, b]| rect.expand(2.0).intersects(Rect::from_two_pos(*a, *b)))
            .collect();
        let mut mesh = egui::Mesh::default();
        mesh.reserve_vertices(lines.len() * 8);
        mesh.reserve_triangles(lines.len() * 4);
        for (width, colour) in [(2.0, Color32::from_black_alpha(200)), (1.0, Color32::WHITE)] {
            for [a, b] in &lines {
                // Every edge runs straight across or straight down.
                let half = if a.y == b.y {
                    vec2(0.0, width / 2.0)
                } else {
                    vec2(width / 2.0, 0.0)
                };
                mesh.add_colored_rect(Rect::from_two_pos(*a - half, *b + half), colour);
            }
        }
        let at = OutlineAt {
            segs,
            rect,
            zoom,
            offset,
        };
        doc.outline_mesh = Some((at, Arc::new(mesh)));
    }
    if let Some((_, mesh)) = &doc.outline_mesh {
        painter.add(Shape::Mesh(mesh.clone()));
    }
}

fn draw_drag_preview(painter: &egui::Painter, doc: &Doc, rect: Rect, d: &Drag) {
    let s = Stroke::new(1.0, Color32::WHITE);
    let k = Stroke::new(2.0, Color32::from_black_alpha(200));
    match d {
        Drag::Shape {
            tool, start, cur, ..
        } => {
            let r = Rect::from_two_pos(
                doc.image_to_screen(rect.min, *start),
                doc.image_to_screen(rect.min, *cur),
            );
            if *tool == Tool::RectSelect {
                painter.rect_stroke(r, 0.0, k, egui::StrokeKind::Middle);
                painter.rect_stroke(r, 0.0, s, egui::StrokeKind::Middle);
            } else {
                let pts: Vec<Pos2> = (0..=64)
                    .map(|i| {
                        let t = i as f32 / 64.0 * std::f32::consts::TAU;
                        r.center() + vec2(r.width() / 2.0 * t.cos(), r.height() / 2.0 * t.sin())
                    })
                    .collect();
                painter.add(Shape::line(pts.clone(), k));
                painter.add(Shape::line(pts, s));
            }
        }
        Drag::Lasso { pts, .. } => {
            let mut sp: Vec<Pos2> = pts
                .iter()
                .map(|p| doc.image_to_screen(rect.min, *p))
                .collect();
            if let Some(first) = sp.first().copied() {
                sp.push(first);
            }
            painter.add(Shape::line(sp.clone(), k));
            painter.add(Shape::line(sp, s));
        }
        Drag::Gradient { start, cur, .. } => {
            let a = doc.image_to_screen(rect.min, *start);
            let b = doc.image_to_screen(rect.min, *cur);
            painter.line_segment([a, b], k);
            painter.line_segment([a, b], s);
            for p in [a, b] {
                painter.circle(p, 4.0, Color32::WHITE, Stroke::new(1.0, Color32::BLACK));
            }
        }
        _ => {}
    }
}
