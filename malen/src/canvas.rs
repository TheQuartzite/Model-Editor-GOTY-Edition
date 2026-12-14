//! The canvas: drawing the image, zoom and pan, and what each tool does
//! with the mouse.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2,
};
use image::RgbaImage;

use crate::adjust;
use crate::app::MalenApp;
use crate::doc::Doc;
use crate::paint::{self, BrushShape, GradientInk, Ink, Stroke as PaintStroke};
use crate::selection::{self, Mask, SelectMode};
use crate::settings::{GradientMode, PaintMode, SampleFrom, Tool};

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
    MovePixels {
        doc: usize,
        before: Arc<RgbaImage>,
        sel: Option<Arc<Mask>>,
        start: (f32, f32),
        last: (i64, i64),
    },
    MoveSelection {
        doc: usize,
        sel: Arc<Mask>,
        start: (f32, f32),
        last: (i64, i64),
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
            | Drag::MovePixels { doc, .. }
            | Drag::MoveSelection { doc, .. } => Some(*doc),
            Drag::Pan { .. } => None,
        }
    }
}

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
        let tex = doc.texture(&ctx).id();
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
        let (events, pointer, down, space) = ctx.input(|i| {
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
            )
        });
        let tool = self.settings.tool;
        if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
            let ip = doc.screen_to_image(rect.min, p);
            self.cursor_px = Some((ip.0.floor() as i64, ip.1.floor() as i64));
        } else {
            self.cursor_px = None;
        }
        let blocked = self.dialog.is_some();
        let my_layer = ui.layer_id();
        for ev in events {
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
                    if over_canvas && !blocked && self.drag.is_none() {
                        let pan = button == PointerButton::Middle || space || tool == Tool::Pan;
                        if pan {
                            self.drag = Some(Drag::Pan { last: pos });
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
                    if self.drag.is_some() {
                        self.continue_drag(pos, rect);
                    }
                }
                _ => {}
            }
        }
        // Safety net: the button went up somewhere we never heard about.
        if self.drag.is_some() && !down {
            self.finish_drag();
        }

        // ---- overlays
        let Some(doc) = self.docs.get_mut(idx) else {
            return;
        };
        draw_selection(&painter, doc, rect);
        if let Some(d) = &self.drag {
            draw_drag_preview(&painter, doc, rect, d);
        }
        if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
            match tool {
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
                Tool::MoveSelected | Tool::MoveSelection => {
                    ctx.set_cursor_icon(egui::CursorIcon::Move)
                }
                _ => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
            }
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
                    SampleFrom::Image => doc.composite().get_pixel(x, y).0,
                };
                if secondary {
                    self.settings.secondary = px;
                } else {
                    self.settings.primary = px;
                }
            }
            Tool::MoveSelected => {
                let before = doc.history.current().layers[doc.state.active]
                    .pixels
                    .clone();
                let sel = doc.state.selection.clone();
                self.drag = Some(Drag::MovePixels {
                    doc: idx,
                    before,
                    sel,
                    start: ip,
                    last: (0, 0),
                });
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
            Tool::Zoom => {
                let z = crate::doc::zoom_step(doc.view.zoom, !secondary);
                doc.zoom_to(z, p - rect.min);
            }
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
        match drag {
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
            Drag::MovePixels {
                before,
                sel,
                start,
                last,
                ..
            } => {
                let off = (
                    (ip.0 - start.0).round() as i64,
                    (ip.1 - start.1).round() as i64,
                );
                if off != *last {
                    *last = off;
                    let moved = paint::move_pixels(before, sel.as_deref(), off.0, off.1);
                    doc.state.layers[doc.state.active].pixels = Arc::new(moved);
                    doc.state.selection = sel.as_ref().map(|m| Arc::new(m.offset(off.0, off.1)));
                    doc.redraw_all();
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
            Drag::Pan { .. } => {}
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
            Drag::MovePixels { last, .. } => {
                if last != (0, 0) {
                    doc.commit("Move Selected Pixels");
                }
            }
            Drag::MoveSelection { last, .. } => {
                if last != (0, 0) {
                    doc.commit("Move Selection");
                }
            }
            Drag::Pan { .. } => {}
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

fn draw_selection(painter: &egui::Painter, doc: &mut Doc, rect: Rect) {
    let segs = doc.outline();
    if segs.is_empty() {
        return;
    }
    let dark = Stroke::new(2.0, Color32::from_black_alpha(200));
    let light = Stroke::new(1.0, Color32::WHITE);
    let mut shapes_dark = Vec::new();
    let mut shapes_light = Vec::new();
    for s in segs.iter() {
        let a = doc.image_to_screen(rect.min, s[0]);
        let b = doc.image_to_screen(rect.min, s[1]);
        if !rect.expand(2.0).intersects(Rect::from_two_pos(a, b)) {
            continue;
        }
        shapes_dark.push(Shape::line_segment([a, b], dark));
        shapes_light.push(Shape::line_segment([a, b], light));
    }
    painter.extend(shapes_dark);
    painter.extend(shapes_light);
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
