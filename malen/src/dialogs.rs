//! Dialog windows: new image, resize, save options, adjustments, and so on.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use image::RgbaImage;

use crate::adjust::{self, Adjustment, CHANNEL_NAMES, ChannelOp};
use crate::app::MalenApp;
use crate::doc::Doc;
use crate::document::BlendMode;
use crate::io::dds::{DdsFormat, DdsQuality};
use crate::io::{FileKind, SaveOptions};
use crate::settings::Settings;

pub const POW2: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFill {
    White,
    Transparent,
    Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResampleFilter {
    Smooth,
    Sharp,
    Nearest,
}

impl ResampleFilter {
    fn filter(self) -> image::imageops::FilterType {
        match self {
            ResampleFilter::Smooth => image::imageops::FilterType::Triangle,
            ResampleFilter::Sharp => image::imageops::FilterType::Lanczos3,
            ResampleFilter::Nearest => image::imageops::FilterType::Nearest,
        }
    }
}

pub enum Dialog {
    Message {
        title: String,
        text: String,
    },
    Shortcuts,
    NewImage {
        w: u32,
        h: u32,
        fill: NewFill,
    },
    Resize {
        w: u32,
        h: u32,
        orig: (u32, u32),
        keep_aspect: bool,
        filter: ResampleFilter,
    },
    CanvasSize {
        w: u32,
        h: u32,
        anchor: (u8, u8),
    },
    SaveOptions {
        doc: usize,
        path: PathBuf,
        kind: FileKind,
        opts: SaveOptions,
        close_after: bool,
    },
    Adjust {
        adj: Adjustment,
        before: Arc<RgbaImage>,
        channels: [bool; 4],
        applied: Option<(Adjustment, [bool; 4])>,
    },
    LayerProps {
        name: String,
        opacity: f32,
        blend: BlendMode,
        visible: bool,
    },
    Channels {
        from: usize,
        to: usize,
        fill_ch: usize,
        fill_value: u8,
    },
    Labels {
        labels: [String; 4],
    },
    ConfirmClose {
        doc: usize,
    },
    ConfirmQuit {
        unsaved: usize,
    },
}

impl Dialog {
    pub fn new_image(s: &Settings, clip: Option<&RgbaImage>) -> Dialog {
        let (w, h) = clip
            .map(|c| c.dimensions())
            .unwrap_or((s.new_width, s.new_height));
        Dialog::NewImage {
            w,
            h,
            fill: NewFill::White,
        }
    }

    pub fn resize(d: &Doc) -> Dialog {
        let (w, h) = (d.state.width, d.state.height);
        Dialog::Resize {
            w,
            h,
            orig: (w, h),
            keep_aspect: true,
            filter: ResampleFilter::Sharp,
        }
    }

    pub fn canvas_size(d: &Doc) -> Dialog {
        Dialog::CanvasSize {
            w: d.state.width,
            h: d.state.height,
            anchor: (1, 1),
        }
    }

    pub fn layer_props(d: &Doc) -> Dialog {
        let l = d.state.active_layer();
        Dialog::LayerProps {
            name: l.name.clone(),
            opacity: l.opacity,
            blend: l.blend,
            visible: l.visible,
        }
    }
}

/// What the user chose in a dialog this frame.
enum Outcome {
    Open,
    Ok,
    Cancel,
}

/// Width/height editors with power-of-two preset buttons.
fn size_editor(ui: &mut egui::Ui, w: &mut u32, h: &mut u32) -> bool {
    let mut changed = false;
    egui::Grid::new("size")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            for (label, v) in [("Width", &mut *w), ("Height", &mut *h)] {
                ui.label(label);
                ui.horizontal(|ui| {
                    changed |= ui
                        .add(egui::DragValue::new(v).range(1..=16384).suffix(" px"))
                        .changed();
                    for p in POW2 {
                        if ui.selectable_label(*v == p, p.to_string()).clicked() {
                            *v = p;
                            changed = true;
                        }
                    }
                });
                ui.end_row();
            }
        });
    changed
}

fn ok_cancel(ui: &mut egui::Ui, ok_label: &str) -> Outcome {
    let mut out = Outcome::Open;
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button(RichText::new(ok_label).strong()).clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Enter))
        {
            out = Outcome::Ok;
        }
        if ui.button("Cancel").clicked() {
            out = Outcome::Cancel;
        }
    });
    out
}

fn window(title: &str) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
}

impl MalenApp {
    pub fn cancel_dialog(&mut self) {
        match self.dialog.take() {
            Some(Dialog::Adjust { .. }) | Some(Dialog::LayerProps { .. }) => {
                if let Some(d) = self.doc_mut() {
                    d.revert();
                }
            }
            Some(Dialog::ConfirmQuit { .. }) => self.quit_confirmed = false,
            _ => {}
        }
    }

    pub fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let outcome = self.dialog_ui(ctx, &mut dialog);
        match outcome {
            Outcome::Open => {
                // A dialog may have opened another one (e.g. Save from Confirm Close).
                if self.dialog.is_none() {
                    self.dialog = Some(dialog);
                }
            }
            Outcome::Ok => self.dialog_ok(ctx, dialog),
            Outcome::Cancel => {
                self.dialog = Some(dialog);
                self.cancel_dialog();
            }
        }
    }

    fn dialog_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> Outcome {
        let mut out = Outcome::Open;
        match dialog {
            Dialog::Message { title, text } => {
                window(title).show(ctx, |ui| {
                    ui.label(text.as_str());
                    ui.separator();
                    if ui.button("OK").clicked() {
                        out = Outcome::Cancel;
                    }
                });
            }
            Dialog::Shortcuts => {
                window("Keyboard Shortcuts").show(ctx, |ui| {
                    egui::Grid::new("keys").striped(true).show(ui, |ui| {
                        for (k, v) in SHORTCUTS {
                            ui.label(RichText::new(*k).monospace());
                            ui.label(*v);
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    if ui.button("Close").clicked() {
                        out = Outcome::Cancel;
                    }
                });
            }
            Dialog::NewImage { w, h, fill } => {
                window("New Image").show(ctx, |ui| {
                    size_editor(ui, w, h);
                    ui.horizontal(|ui| {
                        ui.label("Background");
                        ui.selectable_value(fill, NewFill::White, "White");
                        ui.selectable_value(fill, NewFill::Transparent, "Transparent");
                        ui.selectable_value(fill, NewFill::Secondary, "Secondary colour");
                    });
                    out = ok_cancel(ui, "Create");
                });
            }
            Dialog::Resize {
                w,
                h,
                orig,
                keep_aspect,
                filter,
            } => {
                window("Resize Image").show(ctx, |ui| {
                    let (ow, oh) = (*w, *h);
                    size_editor(ui, w, h);
                    if *keep_aspect {
                        if *w != ow {
                            *h =
                                ((*w as f32 * orig.1 as f32 / orig.0 as f32).round() as u32).max(1);
                        } else if *h != oh {
                            *w =
                                ((*h as f32 * orig.0 as f32 / orig.1 as f32).round() as u32).max(1);
                        }
                    }
                    ui.checkbox(keep_aspect, "Keep aspect ratio");
                    ui.horizontal(|ui| {
                        ui.label("Resampling");
                        ui.selectable_value(filter, ResampleFilter::Sharp, "Best quality");
                        ui.selectable_value(filter, ResampleFilter::Smooth, "Smooth");
                        ui.selectable_value(filter, ResampleFilter::Nearest, "Nearest (pixel art)");
                    });
                    ui.label(RichText::new(format!("Currently {} × {}", orig.0, orig.1)).weak());
                    out = ok_cancel(ui, "Resize");
                });
            }
            Dialog::CanvasSize { w, h, anchor } => {
                window("Canvas Size").show(ctx, |ui| {
                    size_editor(ui, w, h);
                    ui.label("Anchor");
                    egui::Grid::new("anchor").show(ui, |ui| {
                        for y in 0..3u8 {
                            for x in 0..3u8 {
                                let sel = *anchor == (x, y);
                                if ui
                                    .add(
                                        egui::Button::selectable(sel, "")
                                            .min_size(egui::vec2(28.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    *anchor = (x, y);
                                }
                            }
                            ui.end_row();
                        }
                    });
                    out = ok_cancel(ui, "Apply");
                });
            }
            Dialog::SaveOptions {
                kind, opts, path, ..
            } => {
                window(&format!("Save as {}", kind.name())).show(ctx, |ui| {
                    ui.label(RichText::new(path.display().to_string()).weak());
                    ui.add_space(4.0);
                    match kind {
                        FileKind::Dds => {
                            let d = &mut opts.dds;
                            egui::Grid::new("ddsopts").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                ui.label("Compression");
                                egui::ComboBox::from_id_salt("ddsfmt").selected_text(d.format.name()).width(260.0).show_ui(ui, |ui| {
                                    for f in DdsFormat::ALL {
                                        ui.selectable_value(&mut d.format, f, f.name());
                                    }
                                });
                                ui.end_row();
                                ui.label("Quality");
                                ui.horizontal(|ui| {
                                    for q in DdsQuality::ALL {
                                        ui.selectable_value(&mut d.quality, q, q.name());
                                    }
                                });
                                ui.end_row();
                                ui.label("Mipmaps");
                                ui.checkbox(&mut d.mipmaps, "Generate mipmaps")
                                    .on_hover_text("Transport Fever 3 reports an error for a texture without them. This is ticked again for the next image.");
                                ui.end_row();
                                ui.label("Header");
                                ui.add_enabled_ui(matches!(d.format, DdsFormat::Bc1 | DdsFormat::Bc3 | DdsFormat::Rgba8 | DdsFormat::Bgra8), |ui| {
                                    ui.checkbox(&mut d.legacy_header, "Old-style (DX9) header")
                                        .on_hover_text("Older game engines only read the old header. BC5 and BC7 always use the newer DX10 header.");
                                });
                                ui.end_row();
                            });
                            ui.label(
                                RichText::new("Which of these Transport Fever 3 accepts is still being tested.\nBC3 with mipmaps is the usual safe choice.")
                                    .weak()
                                    .small(),
                            );
                        }
                        FileKind::Tga => {
                            ui.checkbox(&mut opts.tga.rle, "RLE compression");
                            ui.label(RichText::new("32-bit with alpha. Uncompressed is the safest for games.").weak().small());
                        }
                        FileKind::Jpg => {
                            ui.add(egui::Slider::new(&mut opts.jpg.quality, 1..=100).text("Quality"));
                            ui.label(RichText::new("JPEG has no alpha channel.").weak().small());
                        }
                        _ => {}
                    }
                    ui.label(RichText::new("These options are remembered for next time.").weak().small());
                    out = ok_cancel(ui, "Save");
                });
            }
            Dialog::Adjust {
                adj,
                before,
                channels,
                applied,
            } => {
                let per_channel = adj.per_channel();
                window(adj.name()).show(ctx, |ui| {
                    match adj {
                        Adjustment::HueSaturation {
                            hue,
                            saturation,
                            lightness,
                        } => {
                            ui.add(egui::Slider::new(hue, -180.0..=180.0).text("Hue"));
                            ui.add(egui::Slider::new(saturation, 0.0..=200.0).text("Saturation"));
                            ui.add(egui::Slider::new(lightness, -100.0..=100.0).text("Lightness"));
                        }
                        Adjustment::BrightnessContrast {
                            brightness,
                            contrast,
                        } => {
                            ui.add(
                                egui::Slider::new(brightness, -100.0..=100.0).text("Brightness"),
                            );
                            ui.add(egui::Slider::new(contrast, -100.0..=100.0).text("Contrast"));
                        }
                        Adjustment::Levels {
                            in_black,
                            in_white,
                            gamma,
                            out_black,
                            out_white,
                        } => {
                            ui.label(RichText::new("Input").strong());
                            ui.add(egui::Slider::new(in_black, 0..=254).text("Black point"));
                            ui.add(egui::Slider::new(in_white, 1..=255).text("White point"));
                            ui.add(
                                egui::Slider::new(gamma, 0.1..=5.0)
                                    .logarithmic(true)
                                    .text("Gamma"),
                            );
                            ui.label(RichText::new("Output").strong());
                            ui.add(egui::Slider::new(out_black, 0..=255).text("Black"));
                            ui.add(egui::Slider::new(out_white, 0..=255).text("White"));
                            if *in_white <= *in_black {
                                *in_white = *in_black + 1;
                            }
                        }
                        _ => {}
                    }
                    if per_channel {
                        ui.horizontal(|ui| {
                            ui.label("Channels");
                            for (c, name) in ["R", "G", "B", "A"].iter().enumerate() {
                                ui.checkbox(&mut channels[c], *name);
                            }
                        });
                    }
                    if ui.button("Reset").clicked() {
                        *adj = match *adj {
                            Adjustment::HueSaturation { .. } => Adjustment::default_hue_sat(),
                            Adjustment::BrightnessContrast { .. } => Adjustment::default_bc(),
                            Adjustment::Levels { .. } => Adjustment::default_levels(),
                            other => other,
                        };
                    }
                    out = ok_cancel(ui, "OK");
                });
                // Live preview on the canvas.
                if *applied != Some((*adj, *channels)) {
                    *applied = Some((*adj, *channels));
                    if let Some(doc) = self.doc_mut() {
                        let sel = doc.state.selection.clone();
                        adjust::apply(
                            adj,
                            before,
                            doc.state.active_pixels_mut(),
                            sel.as_deref(),
                            *channels,
                        );
                        doc.redraw_all();
                    }
                }
            }
            Dialog::LayerProps {
                name,
                opacity,
                blend,
                visible,
            } => {
                window("Layer Properties").show(ctx, |ui| {
                    egui::Grid::new("lp")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Name");
                            ui.text_edit_singleline(name);
                            ui.end_row();
                            ui.label("Visible");
                            ui.checkbox(visible, "");
                            ui.end_row();
                            ui.label("Blend mode");
                            egui::ComboBox::from_id_salt("lpblend")
                                .selected_text(blend.name())
                                .show_ui(ui, |ui| {
                                    for m in BlendMode::ALL {
                                        ui.selectable_value(blend, m, m.name());
                                    }
                                });
                            ui.end_row();
                            ui.label("Opacity");
                            let mut op = (*opacity * 255.0).round();
                            if ui
                                .add(egui::Slider::new(&mut op, 0.0..=255.0).integer())
                                .changed()
                            {
                                *opacity = op / 255.0;
                            }
                            ui.end_row();
                        });
                    out = ok_cancel(ui, "OK");
                });
                let (n, o, b, v) = (name.clone(), *opacity, *blend, *visible);
                if let Some(doc) = self.doc_mut() {
                    let l = doc.state.active_layer_mut();
                    if l.opacity != o || l.blend != b || l.visible != v {
                        l.opacity = o;
                        l.blend = b;
                        l.visible = v;
                        doc.redraw_all();
                    }
                    doc.state.active_layer_mut().name = n;
                }
            }
            Dialog::Channels {
                from,
                to,
                fill_ch,
                fill_value,
            } => {
                let labels = self.doc().map(|d| d.labels.clone()).unwrap_or_default();
                let name = |c: usize| {
                    if labels[c].is_empty() {
                        CHANNEL_NAMES[c].to_string()
                    } else {
                        format!("{} ({})", CHANNEL_NAMES[c], labels[c])
                    }
                };
                let mut op = None;
                window("Channels").show(ctx, |ui| {
                    ui.label(
                        RichText::new(
                            "Changes the active layer, inside the selection if there is one.",
                        )
                        .weak(),
                    );
                    ui.horizontal(|ui| {
                        channel_combo(ui, "cfrom", from, &name);
                        ui.label("into");
                        channel_combo(ui, "cto", to, &name);
                        if ui.button("Copy").clicked() && from != to {
                            op = Some(ChannelOp::Copy {
                                from: *from,
                                to: *to,
                            });
                        }
                        if ui.button("Swap").clicked() && from != to {
                            op = Some(ChannelOp::Swap { a: *from, b: *to });
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Fill");
                        channel_combo(ui, "cfill", fill_ch, &name);
                        ui.label("with");
                        ui.add(egui::DragValue::new(fill_value).range(0..=255));
                        if ui.button("Fill").clicked() {
                            op = Some(ChannelOp::Fill {
                                ch: *fill_ch,
                                value: *fill_value,
                            });
                        }
                    });
                    ui.separator();
                    if ui.button("Close").clicked() {
                        out = Outcome::Cancel;
                    }
                });
                if let Some(op) = op {
                    self.channel_op(op);
                }
            }
            Dialog::Labels { labels } => {
                window("Channel Labels").show(ctx, |ui| {
                    ui.label("Name what each channel holds in this texture, e.g. A = gloss.\nSaved with .ora files and shown in the channel views.");
                    egui::Grid::new("labels").num_columns(2).show(ui, |ui| {
                        for (c, l) in labels.iter_mut().enumerate() {
                            ui.label(CHANNEL_NAMES[c]);
                            ui.text_edit_singleline(l);
                            ui.end_row();
                        }
                    });
                    out = ok_cancel(ui, "OK");
                });
            }
            Dialog::ConfirmClose { doc } => {
                let name = self
                    .docs
                    .get(*doc)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                let idx = *doc;
                window("Unsaved changes").show(ctx, |ui| {
                    ui.label(format!("Save changes to {name} before closing?"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Save").strong()).clicked() {
                            self.save(idx, false, true);
                            out = Outcome::Open;
                            if self.dialog.is_none() {
                                // Save finished (or was cancelled in the file picker).
                                out = Outcome::Cancel;
                            }
                        }
                        if ui.button("Don't save").clicked() {
                            out = Outcome::Ok;
                        }
                        if ui.button("Cancel").clicked() {
                            out = Outcome::Cancel;
                        }
                    });
                });
            }
            Dialog::ConfirmQuit { unsaved } => {
                window("Quit Malen.org?").show(ctx, |ui| {
                    ui.label(format!(
                        "{unsaved} image{} unsaved changes. Quit anyway and lose them?",
                        if *unsaved == 1 { " has" } else { "s have" }
                    ));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Quit without saving").clicked() {
                            out = Outcome::Ok;
                        }
                        if ui.button(RichText::new("Cancel").strong()).clicked() {
                            out = Outcome::Cancel;
                        }
                    });
                });
            }
        }
        out
    }

    fn dialog_ok(&mut self, ctx: &egui::Context, dialog: Dialog) {
        match dialog {
            Dialog::NewImage { w, h, fill } => {
                let c = match fill {
                    NewFill::White => [255, 255, 255, 255],
                    NewFill::Transparent => [0, 0, 0, 0],
                    NewFill::Secondary => self.settings.secondary,
                };
                self.settings.new_width = w;
                self.settings.new_height = h;
                self.new_image(w, h, c);
            }
            Dialog::Resize {
                w, h, filter, orig, ..
            } => {
                if (w, h) != orig {
                    self.transform_image("Resize Image", |img| {
                        image::imageops::resize(img, w, h, filter.filter())
                    });
                }
            }
            Dialog::CanvasSize { w, h, anchor } => {
                let Some(doc) = self.doc() else { return };
                let (ow, oh) = (doc.state.width as i64, doc.state.height as i64);
                let ox = (w as i64 - ow) * anchor.0 as i64 / 2;
                let oy = (h as i64 - oh) * anchor.1 as i64 / 2;
                self.transform_image("Canvas Size", |img| {
                    let mut out = RgbaImage::new(w, h);
                    image::imageops::replace(&mut out, img, ox, oy);
                    out
                });
            }
            Dialog::SaveOptions {
                doc,
                path,
                kind,
                opts,
                close_after,
            } => {
                self.write_file(doc, &path, kind, opts, close_after);
            }
            Dialog::Adjust { adj, .. } => {
                if let Some(d) = self.doc_mut() {
                    d.commit(adj.name());
                }
            }
            Dialog::LayerProps { .. } => {
                if let Some(d) = self.doc_mut() {
                    d.commit("Layer Properties");
                }
            }
            Dialog::Labels { labels } => {
                if let Some(d) = self.doc_mut() {
                    d.labels = labels;
                }
            }
            Dialog::ConfirmClose { doc } => self.close_doc(doc, true),
            Dialog::ConfirmQuit { .. } => {
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

fn channel_combo(ui: &mut egui::Ui, id: &str, v: &mut usize, name: &dyn Fn(usize) -> String) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(name(*v))
        .show_ui(ui, |ui| {
            for c in 0..4 {
                ui.selectable_value(v, c, name(c));
            }
        });
}

const SHORTCUTS: &[(&str, &str)] = &[
    ("S", "Selection tools (press again to cycle)"),
    ("M", "Move, resize and rotate selected pixels / move selection"),
    ("B  P  E", "Paintbrush, pencil, eraser"),
    ("F  G  K", "Paint bucket, gradient, colour picker"),
    ("O  T", "Shapes, text"),
    ("Enter / Esc", "Place / cancel the shape you're editing"),
    (
        "Shift (shapes)",
        "Square or circle, 45° lines, 15° rotation steps",
    ),
    (
        "Shift (pixels)",
        "Keep proportions the other way around, 15° rotation steps",
    ),
    ("Esc (text)", "Finish the text you're typing"),
    ("Ctrl+B  I  U (text)", "Bold, italic, underline"),
    ("Z  H", "Zoom, pan"),
    ("[  ]", "Smaller / bigger brush"),
    ("X  D", "Swap colours / reset to black and white"),
    ("A", "Toggle alpha view (paint alpha directly)"),
    ("Alt+1…6", "View RGBA, RGB, R, G, B, A"),
    ("Ctrl+wheel", "Zoom at the cursor"),
    ("Middle / Space+drag", "Pan with any tool"),
    ("Ctrl+N  O  S", "New, open, save"),
    ("Ctrl+Shift+S", "Save as (choose format and DDS options)"),
    ("Ctrl+Shift+M", "Show / hide the Mods list"),
    ("Ctrl+Shift+W", "Show / hide the wrapped view"),
    ("Ctrl+Z  Y", "Undo, redo"),
    ("Ctrl+A  D  I", "Select all, deselect, invert selection"),
    ("Delete  Backspace", "Erase selection, fill selection"),
    ("Ctrl+C  X  V", "Copy, cut, paste into new layer"),
    ("Ctrl+R  Shift+R", "Resize image, canvas size"),
    ("Ctrl+B  0", "Zoom to window, actual size"),
    ("Ctrl+Shift+N  D", "New layer, duplicate layer"),
    ("Ctrl+M", "Merge layer down"),
    ("Ctrl+L", "Levels"),
    (
        "Ctrl+Shift+U  G  I",
        "Hue/saturation, black and white, invert",
    ),
];
