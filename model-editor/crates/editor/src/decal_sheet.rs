//! The window that shows a decal sheet, one image with many decals on it, for picking
//! the part of it a decal shows: click a picture, or drag a box round anything.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};
use image::RgbaImage;
use tpf3_formats::decal::art;
use tpf3_formats::decal::sheet::{join, Area, Pieces};

use crate::theme;

/// Screen pixels per sheet pixel, at most.
const CLOSEST: f32 = 32.0;

pub enum SheetEvent {
    None,
    Close,
    /// This part was picked, or all of the sheet.
    Pick(Option<Area>),
}

pub struct SheetWindow {
    pub path: PathBuf,
    pub image: RgbaImage,
    texture: Option<egui::TextureHandle>,
    pieces: Pieces,
    /// Parts this many pixels apart still count as one picture.
    gap: u32,
    found: Vec<Area>,
    /// Zoom, and the sheet pixel in the middle. `None` shows the whole sheet.
    view: Option<(f32, Vec2)>,
    /// Where the box being dragged started, on the sheet.
    from: Option<Pos2>,
}

impl SheetWindow {
    pub fn open(path: &Path) -> Result<SheetWindow, String> {
        let image = art::read(path)?;
        if image.width() == 0 || image.height() == 0 {
            return Err("the image is empty".into());
        }
        let pieces = Pieces::new(&image);
        // Enough to keep the figures of a number together on most sheets.
        let gap = image.width().max(image.height()) / 128;
        Ok(SheetWindow {
            path: path.to_path_buf(),
            texture: None,
            found: pieces.find(gap),
            pieces,
            gap,
            view: None,
            from: None,
            image,
        })
    }

    fn size(&self) -> Vec2 {
        vec2(self.image.width() as f32, self.image.height() as f32)
    }

    /// `current` is the part the decal being placed shows now; `placing` says whether
    /// there is one.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current: Option<Area>,
        placing: bool,
    ) -> SheetEvent {
        let mut open = true;
        let mut event = SheetEvent::None;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let screen = ctx.content_rect();
        egui::Window::new(format!("Decal sheet: {name}"))
            .id(egui::Id::unique("decal-sheet"))
            .open(&mut open)
            // Over the lists on the left, clear of the model.
            .default_pos(pos2(screen.left() + 8.0, screen.bottom() - 480.0))
            .default_size([360.0, 380.0])
            .min_size([280.0, 260.0])
            .collapsible(true)
            .resizable(true)
            .show(ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.label(if placing {
                    "Click another picture to change what this decal shows, or drag a box round a part."
                } else {
                    "Click a picture to put it on the model, or drag a box round a part."
                });
                egui::Panel::bottom("decal-sheet-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        if self.foot(ui) {
                            event = SheetEvent::Pick(None);
                        }
                    });
                if let Some(a) = self.canvas(ui, current) {
                    event = SheetEvent::Pick(Some(a));
                }
            });
        if open {
            event
        } else {
            SheetEvent::Close
        }
    }

    /// The controls under the sheet. True when all of it was picked.
    fn foot(&mut self, ui: &mut egui::Ui) -> bool {
        let mut whole = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Join parts within")
                .on_hover_text("Raise it if a click takes only a part of a number or logo, lower it if it takes the neighbours too.");
            let most = (self.image.width().max(self.image.height()) / 10).max(4);
            let gap = egui::DragValue::new(&mut self.gap)
                .range(0..=most)
                .speed(0.25)
                .suffix(" px");
            if ui
                .add(gap)
                .on_hover_text("Drag to change it, or click to type")
                .changed()
            {
                self.found = self.pieces.find(self.gap);
            }
            whole = theme::button(ui, "Whole sheet")
                .on_hover_text("Use all of the image")
                .clicked();
            if theme::button(ui, "Fit")
                .on_hover_text("Zoom out to the whole sheet")
                .clicked()
            {
                self.view = None;
            }
        });
        ui.weak("Shift+click adds to the picked part. Wheel or pinch to zoom, right drag or two fingers to move.");
        whole
    }

    fn canvas(&mut self, ui: &mut egui::Ui, current: Option<Area>) -> Option<Area> {
        let room = ui.available_size().max(vec2(120.0, 120.0));
        let (rect, r) = ui.allocate_exact_size(room, Sense::click_and_drag());
        let size = self.size();
        let fit = ((rect.width() - 8.0) / size.x)
            .min((rect.height() - 8.0) / size.y)
            .clamp(1e-4, CLOSEST);
        let (mut zoom, mut middle) = self.view.unwrap_or((fit, size / 2.0));

        if r.dragged_by(PointerButton::Secondary) || r.dragged_by(PointerButton::Middle) {
            middle -= r.drag_delta() / zoom;
            self.view = Some((zoom, middle));
        }
        if let Some(at) = r.hover_pos() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            let pinch = ui.input(|i| i.zoom_delta());
            let k = (wheel * 0.005).exp() * pinch;
            if k != 1.0 {
                // What's under the pointer stays there.
                let off = at - rect.center();
                let new = (zoom * k).clamp(fit.min(1.0) * 0.5, CLOSEST);
                middle += off / zoom - off / new;
                zoom = new;
                self.view = Some((zoom, middle));
            }
        }
        if let Some(v) = theme::touch::view(ui, rect, false) {
            let off = v.at - rect.center();
            let new = (zoom * v.zoom).clamp(fit.min(1.0) * 0.5, CLOSEST);
            middle += (off - v.pan) / zoom - off / new;
            zoom = new;
            self.view = Some((zoom, middle));
        }
        if self.view.is_some() {
            // Never lose sight of the sheet.
            middle = middle.clamp(Vec2::ZERO, size);
            self.view = Some((zoom, middle));
        }
        let to_screen = |p: Pos2| rect.center() + (p.to_vec2() - middle) * zoom;
        let to_sheet = |p: Pos2| (middle + (p - rect.center()) / zoom).to_pos2();
        let on_screen = |a: Area| {
            let [x, y, w, h] = a.map(|v| v as f32);
            Rect::from_min_max(to_screen(pos2(x, y)), to_screen(pos2(x + w, y + h)))
        };

        let c = theme::p();
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, c.viewport);
        let all = Rect::from_min_max(to_screen(Pos2::ZERO), to_screen(size.to_pos2()));
        checks(&painter, all.intersect(rect));
        let texture = self
            .texture
            .get_or_insert_with(|| upload(ui.ctx(), &self.image));
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.image(texture.id(), all, uv, Color32::WHITE);

        let mut picked = None;
        let pointer = r.interact_pointer_pos().or(r.hover_pos());
        let under = pointer.map(to_sheet).and_then(|p| pick(&self.found, p));
        if r.clicked() {
            picked = under.map(|a| match current {
                Some(c) if ui.input(|i| i.modifiers.shift) => join(a, c),
                _ => a,
            });
        }
        if r.drag_started_by(PointerButton::Primary) {
            // Where the button went down, not where the drag was noticed.
            self.from = ui.input(|i| i.pointer.press_origin()).map(to_sheet);
        }
        let mut dragged = None;
        if let (Some(from), Some(at)) = (self.from, pointer.map(to_sheet)) {
            dragged = boxed(from, at, self.image.dimensions());
        }
        if r.drag_stopped_by(PointerButton::Primary) {
            self.from = None;
            picked = dragged;
        } else if !r.dragged_by(PointerButton::Primary) {
            self.from = None;
        }

        // A dark line under each light one, to stand out from any sheet.
        let frame = |a: Area, width: f32, col: Color32| {
            let r = on_screen(a).expand(1.0);
            let under = Stroke::new(width + 2.0, Color32::from_black_alpha(150));
            painter.rect_stroke(r, 0.0, under, StrokeKind::Middle);
            painter.rect_stroke(r, 0.0, Stroke::new(width, col), StrokeKind::Middle);
        };
        for a in &self.found {
            if all.intersects(rect) && on_screen(*a).intersects(rect) {
                frame(*a, 1.0, c.accent.gamma_multiply(0.55));
            }
        }
        if let Some(a) = current {
            painter.rect_filled(on_screen(a), 0.0, c.accent.gamma_multiply(0.18));
            frame(a, 2.5, c.accent);
        }
        match (self.from.is_some(), dragged, under) {
            (true, Some(a), _) => {
                frame(a, 1.5, Color32::WHITE);
                painter.text(
                    on_screen(a).left_top() - vec2(0.0, 4.0),
                    Align2::LEFT_BOTTOM,
                    format!("{} × {} px", a[2], a[3]),
                    egui::FontId::proportional(12.5),
                    Color32::WHITE,
                );
            }
            (false, _, Some(a)) if r.hovered() => frame(a, 1.5, Color32::WHITE),
            _ => {}
        }
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        picked
    }
}

/// The smallest picture under a point of the sheet.
fn pick(found: &[Area], p: Pos2) -> Option<Area> {
    found
        .iter()
        .filter(|a| {
            let [x, y, w, h] = a.map(|v| v as f32);
            p.x >= x && p.x <= x + w && p.y >= y && p.y <= y + h
        })
        .min_by_key(|a| a[2] as u64 * a[3] as u64)
        .copied()
}

/// The box between two points of the sheet in whole pixels, kept on the sheet.
/// `None` if nothing is in it.
fn boxed(a: Pos2, b: Pos2, (w, h): (u32, u32)) -> Option<Area> {
    let r = Rect::from_two_pos(a, b);
    let x0 = (r.left().floor().max(0.0) as u32).min(w);
    let y0 = (r.top().floor().max(0.0) as u32).min(h);
    let x1 = (r.right().ceil().max(0.0) as u32).min(w);
    let y1 = (r.bottom().ceil().max(0.0) as u32).min(h);
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// The grey squares that stand for see-through.
fn checks(painter: &egui::Painter, area: Rect) {
    if !area.is_positive() {
        return;
    }
    painter.rect_filled(area, 0.0, Color32::from_gray(112));
    let side = 10.0;
    for j in 0..(area.height() / side).ceil() as usize {
        for i in (j % 2..(area.width() / side).ceil() as usize).step_by(2) {
            let at = area.min + vec2(i as f32, j as f32) * side;
            let square = Rect::from_min_size(at, Vec2::splat(side)).intersect(area);
            painter.rect_filled(square, 0.0, Color32::from_gray(134));
        }
    }
}

fn upload(ctx: &egui::Context, img: &RgbaImage) -> egui::TextureHandle {
    let (w, h) = img.dimensions();
    let most = ctx.input(|i| i.max_texture_side).min(8192) as u32;
    let long = w.max(h);
    let small = (long > most).then(|| {
        let side = |v: u32| ((v as u64 * most as u64 / long as u64) as u32).max(1);
        image::imageops::thumbnail(img, side(w), side(h))
    });
    let img = small.as_ref().unwrap_or(img);
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        "decal-sheet",
        egui::ColorImage::from_rgba_unmultiplied(size, img),
        egui::TextureOptions {
            magnification: egui::TextureFilter::Nearest,
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..egui::TextureOptions::LINEAR
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_takes_the_smallest_picture_there() {
        let found = [[0, 0, 100, 100], [40, 40, 10, 10]];
        assert_eq!(pick(&found, pos2(45.0, 45.0)), Some(found[1]));
        assert_eq!(pick(&found, pos2(5.0, 5.0)), Some(found[0]));
        assert_eq!(pick(&found, pos2(101.0, 5.0)), None);
    }

    #[test]
    fn a_box_stays_on_the_sheet() {
        let all = (200, 100);
        // Dragged from the bottom right past the top left corner.
        let b = boxed(pos2(20.4, 30.2), pos2(-9.0, -3.0), all);
        assert_eq!(b, Some([0, 0, 21, 31]));
        assert_eq!(boxed(pos2(210.0, 5.0), pos2(260.0, 50.0), all), None);
    }
}
