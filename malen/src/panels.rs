//! Menus, toolbars, the tool column, the right-hand panels, and the status bar.

use blueprint as theme;
use eframe::egui::{self, Color32, RichText, Sense, Vec2, vec2};

use crate::adjust::{Adjustment, CHANNEL_NAMES, ChannelOp};
use crate::app::{CHANGES, DISCORD, FIRST_START, MODS, MalenApp, REPORT, TOUCH, UPDATES, WRAPPED};
use crate::canvas::Drag;
use crate::desktop::MenuEntry;
use crate::dialogs::Dialog;
use crate::doc::ChannelView;
use crate::document::BlendMode;
use crate::icons;
use crate::lift::{self, Sampling};
use crate::paint::GradientShape;
use crate::selection::SelectMode;
use crate::settings::{GradientMode, PaintMode, SampleFrom, Tool};
use crate::shapes::{ShapeBox, ShapeKind, ShapeStyle};
use crate::text::{self, Align, MAX_SIZE, MIN_SIZE};

/// Where a control carries the mark of something new.
fn corner(r: egui::Rect) -> egui::Pos2 {
    r.right_top() + vec2(-3.0, 5.0)
}

/// Gives a control its tooltip, `tip`. When its tool is new or has changed, the
/// control is marked, and the tooltip says how as well.
fn marked(
    log: &changelog::Log,
    ui: &egui::Ui,
    r: egui::Response,
    tool: &str,
    tip: &str,
) -> egui::Response {
    let Some(news) = changelog::ui::news(log, tool) else {
        return if tip.is_empty() {
            r
        } else {
            r.on_hover_text(tip)
        };
    };
    theme::news_mark(ui.painter(), corner(r.rect));
    let mut tooltip = egui::Tooltip::for_enabled(&r);
    if tip.is_empty() {
        // A menu item: beside it, clear of the items below.
        tooltip.popup = tooltip.popup.align(egui::RectAlign::RIGHT_START).gap(12.0);
    }
    tooltip.show(|ui| {
        ui.set_max_width(320.0);
        ui.label(if tip.is_empty() { tool } else { tip });
        theme::news_note(ui, &news);
    });
    r
}

impl MalenApp {
    pub fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.doc().is_some();
        egui::MenuBar::new().ui(ui, |ui| {
            theme::tag(ui, "brand", 0, "MALEN", theme::p().accent);
            ui.label(
                RichText::new("Malen.org")
                    .family(theme::semibold())
                    .color(theme::p().text),
            );
            ui.add_space(10.0);
            let menus = ui.cursor().min;
            ui.menu_button("File", |ui| {
                if ui.add(egui::Button::new("New…").shortcut_text("Ctrl+N")).clicked() {
                    self.dialog = Some(Dialog::new_image(&self.settings, self.clipboard.get().as_deref()));
                }
                if ui.add(egui::Button::new("Open…").shortcut_text("Ctrl+O")).clicked() {
                    self.open_dialog();
                }
                ui.menu_button("Open Recent", |ui| {
                    if self.settings.recent.is_empty() {
                        ui.label("No recent files");
                    }
                    for p in self.settings.recent.clone() {
                        if ui.button(p.display().to_string()).clicked() {
                            self.open_path(&p);
                        }
                    }
                    if !self.settings.recent.is_empty() {
                        ui.separator();
                        if ui.button("Clear list").clicked() {
                            self.settings.recent.clear();
                        }
                    }
                });
                ui.separator();
                if ui.add_enabled(has_doc, egui::Button::new("Save").shortcut_text("Ctrl+S")).clicked() {
                    self.save(self.current, false, false);
                }
                if ui.add_enabled(has_doc, egui::Button::new("Save As…").shortcut_text("Ctrl+Shift+S")).clicked() {
                    self.save(self.current, true, false);
                }
                ui.separator();
                let r = ui.button("Settings…");
                let news = if self.log.news(TOUCH).is_some() { TOUCH } else { DISCORD };
                if marked(&self.log, ui, r, news, "").clicked() {
                    self.settings_open = true;
                    ui.close();
                }
                ui.separator();
                if ui.add_enabled(has_doc, egui::Button::new("Close").shortcut_text("Ctrl+W")).clicked() {
                    self.close_doc(self.current, false);
                }
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });

            ui.menu_button("Edit", |ui| {
                let (can_undo, can_redo) = self.undo_state();
                if ui.add_enabled(can_undo, egui::Button::new("Undo").shortcut_text("Ctrl+Z")).clicked() {
                    self.undo();
                }
                if ui.add_enabled(can_redo, egui::Button::new("Redo").shortcut_text("Ctrl+Y")).clicked() {
                    self.redo();
                }
                ui.separator();
                if ui.add_enabled(has_doc, egui::Button::new("Cut").shortcut_text("Ctrl+X")).clicked() && self.copy(false) {
                    self.erase_selection();
                }
                if ui.add_enabled(has_doc, egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                    self.copy(false);
                }
                if ui.add_enabled(has_doc, egui::Button::new("Copy Merged").shortcut_text("Ctrl+Shift+C")).clicked() {
                    self.copy(true);
                }
                if ui.add(egui::Button::new("Paste Into New Layer").shortcut_text("Ctrl+V")).clicked() {
                    self.paste_new_layer();
                }
                if ui.add(egui::Button::new("Paste Into New Image").shortcut_text("Ctrl+Alt+V")).clicked() {
                    self.paste_new_image();
                }
                ui.separator();
                if ui.add_enabled(has_doc, egui::Button::new("Select All").shortcut_text("Ctrl+A")).clicked() {
                    self.select_all();
                }
                if ui.add_enabled(has_doc, egui::Button::new("Deselect All").shortcut_text("Ctrl+D")).clicked() {
                    self.deselect();
                }
                if ui.add_enabled(has_doc, egui::Button::new("Invert Selection").shortcut_text("Ctrl+I")).clicked() {
                    self.invert_selection();
                }
                ui.separator();
                if ui.add_enabled(has_doc, egui::Button::new("Erase Selection").shortcut_text("Delete")).clicked() {
                    self.erase_selection();
                }
                if ui.add_enabled(has_doc, egui::Button::new("Fill Selection").shortcut_text("Backspace")).clicked() {
                    self.fill_selection();
                }
            });

            ui.menu_button("View", |ui| {
                if ui.add_enabled(has_doc, egui::Button::new("Zoom In").shortcut_text("Ctrl++")).clicked() {
                    self.zoom_step(true);
                }
                if ui.add_enabled(has_doc, egui::Button::new("Zoom Out").shortcut_text("Ctrl+-")).clicked() {
                    self.zoom_step(false);
                }
                if ui.add_enabled(has_doc, egui::Button::new("Zoom to Window").shortcut_text("Ctrl+B")).clicked() {
                    if let Some(d) = self.doc_mut() {
                        d.view.needs_fit = 3;
                    }
                }
                if ui.add_enabled(has_doc, egui::Button::new("Actual Size").shortcut_text("Ctrl+0")).clicked() {
                    if let Some(d) = self.doc_mut() {
                        let a = d.view.offset;
                        d.zoom_to(1.0, a);
                    }
                }
                ui.separator();
                if ui
                    .add(egui::Button::selectable(self.wrap.open, "Wrapped View (on the model)").shortcut_text("Ctrl+Shift+W"))
                    .clicked()
                {
                    self.toggle_wrap();
                }
                if ui
                    .add(egui::Button::selectable(self.settings.mods_open, "Mods List").shortcut_text("Ctrl+Shift+M"))
                    .clicked()
                {
                    self.settings.mods_open ^= true;
                }
                ui.separator();
                ui.label(RichText::new("Channels").weak());
                for (n, v) in ChannelView::ALL.into_iter().enumerate() {
                    let label = match v {
                        ChannelView::All => "Normal (with transparency)".to_string(),
                        ChannelView::Rgb => "Colour only (ignore alpha)".to_string(),
                        _ => {
                            let c = v.channel().unwrap();
                            let tag = self.doc().map(|d| d.labels[c].clone()).unwrap_or_default();
                            if tag.is_empty() { CHANNEL_NAMES[c].to_string() } else { format!("{} ({tag})", CHANNEL_NAMES[c]) }
                        }
                    };
                    let checked = self.doc().is_some_and(|d| d.channel_view == v);
                    let shortcut = if v == ChannelView::Alpha { format!("Alt+{} or A", n + 1) } else { format!("Alt+{}", n + 1) };
                    if ui.add_enabled(has_doc, egui::Button::selectable(checked, label).shortcut_text(shortcut)).clicked() {
                        if let Some(d) = self.doc_mut() {
                            d.set_channel_view(v);
                        }
                    }
                }
            });

            ui.menu_button("Image", |ui| {
                ui.add_enabled_ui(has_doc, |ui| {
                    if ui.add(egui::Button::new("Crop to Selection").shortcut_text("Ctrl+Shift+X")).clicked() {
                        self.crop_to_selection();
                    }
                    if ui.add(egui::Button::new("Resize…").shortcut_text("Ctrl+R")).clicked() {
                        self.dialog = self.doc().map(Dialog::resize);
                    }
                    if ui.add(egui::Button::new("Canvas Size…").shortcut_text("Ctrl+Shift+R")).clicked() {
                        self.dialog = self.doc().map(Dialog::canvas_size);
                    }
                    ui.separator();
                    if ui.button("Flip Horizontal").clicked() {
                        self.transform_image("Flip Image Horizontal", image::imageops::flip_horizontal);
                    }
                    if ui.button("Flip Vertical").clicked() {
                        self.transform_image("Flip Image Vertical", image::imageops::flip_vertical);
                    }
                    if ui.button("Rotate 90° Clockwise").clicked() {
                        self.transform_image("Rotate 90°", image::imageops::rotate90);
                    }
                    if ui.button("Rotate 90° Counter-clockwise").clicked() {
                        self.transform_image("Rotate -90°", image::imageops::rotate270);
                    }
                    if ui.button("Rotate 180°").clicked() {
                        self.transform_image("Rotate 180°", image::imageops::rotate180);
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Flatten").shortcut_text("Ctrl+Shift+F")).clicked() {
                        self.flatten();
                    }
                });
            });

            ui.menu_button("Layers", |ui| {
                ui.add_enabled_ui(has_doc, |ui| {
                    if ui.add(egui::Button::new("Add New Layer").shortcut_text("Ctrl+Shift+N")).clicked() {
                        self.add_layer();
                    }
                    if ui.button("Delete Layer").clicked() {
                        self.delete_layer();
                    }
                    if ui.add(egui::Button::new("Duplicate Layer").shortcut_text("Ctrl+Shift+D")).clicked() {
                        self.duplicate_layer();
                    }
                    if ui.add(egui::Button::new("Merge Layer Down").shortcut_text("Ctrl+M")).clicked() {
                        self.merge_down();
                    }
                    if ui.button("Import From File…").clicked() {
                        self.import_layer();
                    }
                    ui.separator();
                    if ui
                        .button("Centre Layer")
                        .on_hover_text(CENTRE_LAYER)
                        .clicked()
                    {
                        self.centre(true);
                    }
                    if ui.button("Flip Layer Horizontal").clicked() {
                        self.flip_layer(true);
                    }
                    if ui.button("Flip Layer Vertical").clicked() {
                        self.flip_layer(false);
                    }
                    if ui.button("Move Layer Up").clicked() {
                        self.move_layer(true);
                    }
                    if ui.button("Move Layer Down").clicked() {
                        self.move_layer(false);
                    }
                    ui.separator();
                    ui.menu_button("Channels", |ui| self.channel_menu(ui));
                    ui.separator();
                    if ui.button("Layer Properties…").clicked() {
                        self.dialog = self.doc().map(Dialog::layer_props);
                    }
                });
            });

            ui.menu_button("Adjustments", |ui| {
                ui.add_enabled_ui(has_doc, |ui| {
                    if ui.add(egui::Button::new("Black and White").shortcut_text("Ctrl+Shift+G")).clicked() {
                        self.quick_adjust(Adjustment::BlackAndWhite);
                    }
                    if ui.button("Brightness / Contrast…").clicked() {
                        self.open_adjust_dialog(Adjustment::default_bc());
                    }
                    if ui.add(egui::Button::new("Hue / Saturation…").shortcut_text("Ctrl+Shift+U")).clicked() {
                        self.open_adjust_dialog(Adjustment::default_hue_sat());
                    }
                    if ui.add(egui::Button::new("Invert Colors").shortcut_text("Ctrl+Shift+I")).clicked() {
                        self.quick_adjust(Adjustment::Invert);
                    }
                    if ui.add(egui::Button::new("Levels…").shortcut_text("Ctrl+L")).clicked() {
                        self.open_adjust_dialog(Adjustment::default_levels());
                    }
                    ui.separator();
                    ui.label(RichText::new("When the canvas shows one channel,\ninvert, levels and brightness/contrast\nchange only that channel.").weak().small());
                });
            });

            ui.menu_button("Effects", |ui| {
                ui.label(RichText::new("Blur, sharpen, noise and more\narrive in phase 2.").weak());
            });

            let help = ui.menu_button("Help", |ui| {
                if ui.button("Keyboard Shortcuts").clicked() {
                    self.dialog = Some(Dialog::Shortcuts);
                }
                let r = ui.button("Changes by Tool…");
                if marked(&self.log, ui, r, CHANGES, "").clicked() {
                    self.changes.open = true;
                    ui.close();
                }
                let r = ui.button("Tour of the Window");
                if marked(&self.log, ui, r, FIRST_START, "").clicked() {
                    self.show_tour();
                    ui.close();
                }
                if ui.button("First-Start Setup…").clicked() {
                    self.show_welcome();
                    ui.close();
                }
                let r = ui.button("Report a Bug…");
                if marked(&self.log, ui, r, REPORT, "").clicked() {
                    self.open_bug_report(false);
                    ui.close();
                }
                match self.menu_entry.clone() {
                    MenuEntry::NotAppImage => {}
                    MenuEntry::Missing => {
                        if ui.button("Add to App Menu").clicked() {
                            self.add_to_app_menu();
                        }
                    }
                    MenuEntry::Ours => {
                        if ui.button("Remove from App Menu").clicked() {
                            self.remove_from_app_menu();
                        }
                    }
                    MenuEntry::OtherTool(p) => {
                        ui.weak("In the app menu").on_hover_text(format!(
                            "Another tool (such as Gear Lever) added it: {}",
                            p.display()
                        ));
                    }
                }
                let r = ui.button("Check for Updates…");
                if marked(&self.log, ui, r, UPDATES, "").clicked() {
                    self.log.used(UPDATES);
                    self.updates.check_now(ui.ctx());
                    ui.close();
                }
                if ui.button("About Malen.org").clicked() {
                    self.dialog = Some(Dialog::Message {
                        title: "About Malen.org".into(),
                        text: format!(
                            "Malen.org {}\n\nA small image editor for making Transport Fever 3 textures.\n\nCrash logs are written to {}",
                            env!("CARGO_PKG_VERSION"),
                            crate::crash_log_dir().display()
                        ),
                    });
                }
            });
            if [CHANGES, FIRST_START, REPORT, UPDATES]
                .iter()
                .any(|t| self.log.news(t).is_some())
            {
                theme::news_mark(ui.painter(), corner(help.response.rect));
            }
            let end = egui::pos2(ui.cursor().left() - 8.0, ui.max_rect().bottom());
            let menus = egui::Rect::from_min_max(menus, end).expand(4.0);
            blueprint::tour::mark(ui.ctx(), "menus", menus);
        });
    }

    fn channel_menu(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Act on the active layer (and selection)")
                .weak()
                .small(),
        );
        ui.menu_button("Invert Channel", |ui| {
            for (c, name) in CHANNEL_NAMES.iter().enumerate() {
                if ui.button(*name).clicked() {
                    self.channel_op(ChannelOp::Invert(c));
                }
            }
        });
        ui.menu_button("Greyscale Into Channel", |ui| {
            for (c, name) in CHANNEL_NAMES.iter().enumerate() {
                if ui.button(*name).clicked() {
                    self.channel_op(ChannelOp::FromLuma(c));
                }
            }
        });
        if ui.button("Copy / Swap / Fill Channels…").clicked() {
            self.dialog = Some(Dialog::Channels {
                from: 3,
                to: 0,
                fill_ch: 3,
                fill_value: 255,
            });
        }
        if ui.button("Channel Labels…").clicked() {
            if let Some(d) = self.doc() {
                self.dialog = Some(Dialog::Labels {
                    labels: d.labels.clone(),
                });
            }
        }
    }

    pub fn menu_banner_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                "Add Malen.org to your app menu, with its own icon in the launcher and taskbar?",
            );
            if theme::primary(ui, "Add to app menu").clicked() {
                self.add_to_app_menu();
            }
            if theme::button(ui, "Not now")
                .on_hover_text("You can do this later from Help.")
                .clicked()
            {
                self.menu_banner = false;
                self.settings.app_menu_declined = true;
            }
        });
    }

    pub fn toolbar(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.doc().is_some();
        ui.horizontal(|ui| {
            if theme::button(ui, "New")
                .on_hover_text("New image (Ctrl+N)")
                .clicked()
            {
                self.dialog = Some(Dialog::new_image(
                    &self.settings,
                    self.clipboard.get().as_deref(),
                ));
            }
            if theme::button(ui, "Open")
                .on_hover_text("Open (Ctrl+O)")
                .clicked()
            {
                self.open_dialog();
            }
            if ui
                .scope(|ui| theme::button_ex(ui, "Save", theme::Kind::Normal, has_doc))
                .inner
                .on_hover_text("Save (Ctrl+S)")
                .clicked()
            {
                self.save(self.current, false, false);
            }
            ui.separator();
            let (u, r) = self.undo_state();
            if ui
                .scope(|ui| theme::button_ex(ui, "Undo", theme::Kind::Normal, u))
                .inner
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.undo();
            }
            if ui
                .scope(|ui| theme::button_ex(ui, "Redo", theme::Kind::Normal, r))
                .inner
                .on_hover_text("Ctrl+Y")
                .clicked()
            {
                self.redo();
            }
            ui.separator();
            if ui
                .scope(|ui| theme::button_ex(ui, "Crop to Selection", theme::Kind::Normal, has_doc))
                .inner
                .clicked()
            {
                self.crop_to_selection();
            }
            if ui
                .scope(|ui| theme::button_ex(ui, "Deselect", theme::Kind::Normal, has_doc))
                .inner
                .clicked()
            {
                self.deselect();
            }
            ui.separator();
            let kind = if self.settings.mods_open {
                theme::Kind::Primary
            } else {
                theme::Kind::Normal
            };
            let r = ui
                .scope(|ui| theme::button_ex(ui, "Mods", kind, true))
                .inner;
            let tip =
                "Switch between mods and their textures without a file browser (Ctrl+Shift+M)";
            if marked(&self.log, ui, r, MODS, tip).clicked() {
                self.settings.mods_open ^= true;
            }
            let kind = if self.wrap.open {
                theme::Kind::Primary
            } else {
                theme::Kind::Normal
            };
            let r = ui.scope(|ui| theme::button_ex(ui, "Wrapped View", kind, true));
            blueprint::tour::mark(ui.ctx(), "wrapped", r.inner.rect);
            let tip = "See the image on its model, live as you paint (Ctrl+Shift+W)";
            if marked(&self.log, ui, r.inner, WRAPPED, tip).clicked() {
                self.toggle_wrap();
            }
        });
    }

    pub fn tool_options(&mut self, ui: &mut egui::Ui) {
        let tool = self.settings.tool;
        let editing = self.shape.is_some();
        let mut shape_action = None;
        let typing = self.text.is_some();
        let mut text_action = None;
        let mut lift_change = LiftChange::default();
        let lift_box = match &self.lift_edit {
            Some(e) => Some(e.lift.bx),
            None if tool == Tool::MoveSelected => self.doc_mut().and_then(|d| d.lift_box()),
            None => None,
        };
        let ts = &mut self.settings.tools;
        ui.horizontal(|ui| {
            theme::section_label(ui, tool.name());
            ui.separator();
            match tool {
                Tool::Brush | Tool::Eraser => {
                    ui.label("Size");
                    ui.add(egui::DragValue::new(&mut ts.brush_size).range(1.0..=500.0).speed(0.5).suffix(" px"));
                    ui.add(egui::Slider::new(&mut ts.brush_size, 1.0..=200.0).logarithmic(true).show_value(false));
                    ui.label("Hardness");
                    let mut h = ts.hardness * 100.0;
                    if ui.add(egui::DragValue::new(&mut h).range(0.0..=100.0).suffix("%")).changed() {
                        ts.hardness = h / 100.0;
                    }
                    ui.checkbox(&mut ts.antialias, "Antialiasing");
                    if tool == Tool::Brush {
                        paint_mode(ui, &mut ts.paint_mode);
                    }
                    ui.label(RichText::new("[ and ] change size").weak().small());
                }
                Tool::Pencil => {
                    ui.label("1 pixel, no antialiasing, replaces pixels.");
                }
                Tool::RectSelect | Tool::EllipseSelect | Tool::Lasso | Tool::MagicWand => {
                    ui.label("Mode");
                    egui::ComboBox::from_id_salt("selmode").selected_text(ts.select_mode.name()).show_ui(ui, |ui| {
                        for m in SelectMode::ALL {
                            ui.selectable_value(&mut ts.select_mode, m, m.name());
                        }
                    });
                    if tool == Tool::MagicWand {
                        flood_options(ui, ts);
                    }
                    ui.label(RichText::new("Ctrl adds, Alt or right-click subtracts").weak().small());
                }
                Tool::Bucket => {
                    flood_options(ui, ts);
                    paint_mode(ui, &mut ts.paint_mode);
                }
                Tool::Gradient => {
                    egui::ComboBox::from_id_salt("gshape").selected_text(ts.gradient_shape.name()).show_ui(ui, |ui| {
                        for s in GradientShape::ALL {
                            ui.selectable_value(&mut ts.gradient_shape, s, s.name());
                        }
                    });
                    ui.selectable_value(&mut ts.gradient_mode, GradientMode::Color, "Colour");
                    ui.selectable_value(&mut ts.gradient_mode, GradientMode::Transparency, "Transparency");
                    ui.label(RichText::new("Right-drag swaps the colours").weak().small());
                }
                Tool::Picker => {
                    ui.label("Sample");
                    ui.selectable_value(&mut ts.sample, SampleFrom::Layer, "Layer");
                    ui.selectable_value(&mut ts.sample, SampleFrom::Image, "Image");
                    ui.label(RichText::new("Left click sets primary, right click secondary").weak().small());
                }
                Tool::MoveSelected => {
                    lift_change = lift_options(ui, ts, lift_box);
                    ui.label(RichText::new("Drag to move, handles to resize, the dot to rotate. Works on the whole layer if nothing is selected.").weak().small())
                        .on_hover_text("Shift turns Keep proportions around while you drag a corner, and rotates in steps of 15°.");
                }
                Tool::MoveSelection => {
                    ui.label("Drag to move the selection outline only.");
                }
                Tool::Shapes => {
                    egui::ComboBox::from_id_salt("shapekind").selected_text(ts.shape.name()).show_ui(ui, |ui| {
                        for k in ShapeKind::ALL {
                            ui.selectable_value(&mut ts.shape, k, k.name());
                        }
                    });
                    if !ts.shape.is_line() {
                        for st in ShapeStyle::ALL {
                            ui.selectable_value(&mut ts.shape_style, st, st.name());
                        }
                    }
                    let show_width = ts.shape.is_line() || ts.shape_style != ShapeStyle::Filled;
                    if show_width {
                        ui.label(if ts.shape.is_line() { "Width" } else { "Outline" });
                        ui.add(egui::DragValue::new(&mut ts.shape_width).range(1.0..=200.0).speed(0.25).suffix(" px"));
                    }
                    if ts.shape == ShapeKind::RoundedRectangle {
                        ui.label("Corners");
                        ui.add(egui::DragValue::new(&mut ts.shape_radius).range(0.0..=1000.0).speed(0.5).suffix(" px"));
                    }
                    ui.checkbox(&mut ts.antialias, "Antialiasing");
                    paint_mode(ui, &mut ts.paint_mode);
                    if editing {
                        ui.separator();
                        if ui.button("Place (Enter)").clicked() {
                            shape_action = Some(true);
                        }
                        if ui.button("Cancel (Esc)").clicked() {
                            shape_action = Some(false);
                        }
                        ui.label(RichText::new("Drag handles to resize, the dot to rotate, inside to move. Shift snaps.").weak().small());
                    } else {
                        let tip = if ts.shape_style == ShapeStyle::FilledOutline && !ts.shape.is_line() {
                            "Drag to draw: primary outline, secondary fill. Right-drag swaps."
                        } else {
                            "Drag to draw. Shift keeps it square. Right-drag uses the secondary colour."
                        };
                        ui.label(RichText::new(tip).weak().small());
                    }
                }
                Tool::Text => {
                    font_list(ui, &mut ts.text.font, &mut self.font_filter, &mut self.font_samples);
                    ui.label("Size");
                    ui.add(egui::DragValue::new(&mut ts.text.size).range(MIN_SIZE..=MAX_SIZE).speed(0.5).max_decimals(1).suffix(" px"));
                    let t = &mut ts.text;
                    for (on, label, tip) in [
                        (&mut t.bold, RichText::new("B").family(theme::semibold()), "Bold (Ctrl+B)"),
                        (&mut t.italic, RichText::new("I").italics(), "Italic (Ctrl+I)"),
                        (&mut t.underline, RichText::new("U").underline(), "Underline (Ctrl+U)"),
                        (&mut t.strikeout, RichText::new("S").strikethrough(), "Strikeout"),
                    ] {
                        ui.toggle_value(on, label).on_hover_text(tip);
                    }
                    ui.separator();
                    for a in Align::ALL {
                        ui.selectable_value(&mut t.align, a, a.name()).on_hover_text("Which side the lines share");
                    }
                    ui.separator();
                    ui.checkbox(&mut ts.antialias, "Antialiasing");
                    paint_mode(ui, &mut ts.paint_mode);
                    if typing {
                        ui.separator();
                        if ui.button("Finish (Esc)").clicked() {
                            text_action = Some(true);
                        }
                        if ui.button("Discard").clicked() {
                            text_action = Some(false);
                        }
                    } else {
                        ui.label(RichText::new("Click the image and type. Right-click uses the secondary colour.").weak().small());
                    }
                }
                Tool::Zoom => {
                    ui.label("Click to zoom in, right-click to zoom out. Ctrl+wheel zooms anywhere.");
                }
                Tool::Pan => {
                    ui.label("Drag to scroll. Middle-drag or Space+drag works with any tool.");
                }
            }
        });
        self.apply_lift_change(lift_change);
        match text_action {
            Some(true) => self.commit_text(),
            Some(false) => self.cancel_text(),
            None => {}
        }
        match shape_action {
            Some(true) => self.commit_shape(),
            Some(false) => self.cancel_shape(),
            None => {}
        }
    }

    /// Do what the Move Selected Pixels options ask for.
    fn apply_lift_change(&mut self, c: LiftChange) {
        if matches!(self.drag, Some(Drag::Lift { .. })) {
            return;
        }
        // Another sampling shows on pixels that were resized or turned.
        let resample = c.sampling
            && self
                .doc()
                .and_then(|d| d.state.live_lift())
                .is_some_and(|l| !l.is_plain());
        if c.size.is_some() || resample {
            // One undo step for a whole drag on a number.
            if self.lift_edit.is_none() && !self.begin_lift(self.current) {
                return;
            }
            let sampling = self.settings.tools.sampling;
            let keep = self.settings.tools.keep_proportions;
            let e = self.lift_edit.as_mut().unwrap();
            e.lift.sampling = sampling;
            if let Some((width, v)) = c.size {
                let b = e.lift.bx;
                let (mut w, mut h) = (b.hw.abs() * 2.0, b.hh.abs() * 2.0);
                if width {
                    w = v;
                    h = if keep { v * e.ratio() } else { h };
                } else {
                    h = v;
                    w = if keep { v / e.ratio() } else { w };
                }
                let corner = b.top_left();
                e.lift.bx = lift::tidy(b.resized(w, h), corner);
            }
        }
        if !c.held {
            self.finish_lift();
        }
        if c.centre {
            self.centre(false);
        }
    }

    pub fn tool_column(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let size = Vec2::splat(if theme::touch::active() { 38.0 } else { 28.0 });
        egui::Grid::new("toolgrid")
            .spacing(vec2(4.0, 4.0))
            .show(ui, |ui| {
                for (i, tool) in Tool::ALL.into_iter().enumerate() {
                    let selected = self.settings.tool == tool;
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    let c = theme::p();
                    let hover = ui.ctx().animate_bool_with_time(
                        resp.id.with("hover"),
                        resp.hovered(),
                        0.15,
                    );
                    let fg = if selected {
                        ui.painter().rect_filled(rect, theme::RADIUS, c.accent);
                        c.on_accent
                    } else {
                        ui.painter().rect_filled(
                            rect,
                            theme::RADIUS,
                            c.raised.gamma_multiply(hover),
                        );
                        if hover > 0.0 {
                            // Accent bar sweeping in along the bottom, like the buttons.
                            let bar = egui::Rect::from_min_size(
                                rect.left_bottom() - vec2(0.0, 2.0),
                                vec2(rect.width() * hover, 2.0),
                            );
                            ui.painter().rect_filled(bar, 0.0, c.accent);
                        }
                        c.text_dim.lerp_to_gamma(c.text, hover)
                    };
                    icons::tool_icon(ui.painter(), rect.shrink(4.0), tool, fg);
                    let tip = format!("{} ({})", tool.name(), tool.key());
                    let resp = marked(&self.log, ui, resp, tool.name(), &tip);
                    if resp.clicked() {
                        self.settings.tool = tool;
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        ui.add_space(10.0);
        ui.separator();
        // Primary/secondary swatches like a classic paint program.
        let (rect, _) = ui.allocate_exact_size(vec2(56.0, 50.0), Sense::hover());
        let sec = egui::Rect::from_min_size(rect.min + vec2(20.0, 18.0), vec2(30.0, 30.0));
        let pri = egui::Rect::from_min_size(rect.min + vec2(4.0, 2.0), vec2(30.0, 30.0));
        swatch(ui, sec, self.settings.secondary);
        swatch(ui, pri, self.settings.primary);
        ui.label(RichText::new("X swaps\nD resets").weak().small());
    }

    pub fn side_panels(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::CollapsingHeader::new(section_title("Layers"))
                    .default_open(true)
                    .show(ui, |ui| self.layers_panel(ui));
                egui::CollapsingHeader::new(section_title("History"))
                    .default_open(true)
                    .show(ui, |ui| self.history_panel(ui));
                egui::CollapsingHeader::new(section_title("Colors"))
                    .default_open(true)
                    .show(ui, |ui| self.colors_panel(ui));
            });
    }

    fn layers_panel(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.docs.get_mut(self.current) else {
            ui.label(RichText::new("No image open").weak());
            return;
        };
        let mut select = None;
        let mut toggle = None;
        let mut open_props = false;
        egui::ScrollArea::vertical()
            .id_salt("layers")
            .max_height(260.0)
            .show(ui, |ui| {
                for i in (0..doc.state.layers.len()).rev() {
                    let l = &doc.state.layers[i];
                    let active = i == doc.state.active;
                    ui.horizontal(|ui| {
                        let mut vis = l.visible;
                        if ui
                            .checkbox(&mut vis, "")
                            .on_hover_text("Show / hide")
                            .changed()
                        {
                            toggle = Some(i);
                        }
                        if let Some(t) = doc.layer_thumbs.get(i) {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                            ui.painter().rect_filled(r, 0.0, Color32::from_gray(180));
                            let s = t.size_vec2();
                            let fit =
                                egui::Rect::from_center_size(r.center(), s * (40.0 / s.x.max(s.y)));
                            ui.painter().image(
                                t.id(),
                                fit,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                Color32::WHITE,
                            );
                        }
                        let resp = ui.add(
                            egui::Button::selectable(active, &l.name)
                                .min_size(vec2(ui.available_width(), 40.0)),
                        );
                        if resp.clicked() {
                            select = Some(i);
                        }
                        if resp.double_clicked() {
                            select = Some(i);
                            open_props = true;
                        }
                    });
                }
            });
        if let Some(i) = select {
            doc.state.active = i;
        }
        if let Some(i) = toggle {
            doc.state.layers[i].visible = !doc.state.layers[i].visible;
            doc.redraw_all();
            doc.commit(if doc.state.layers[i].visible {
                "Show Layer"
            } else {
                "Hide Layer"
            });
        }

        // Quick opacity and blend mode for the active layer.
        let a = doc.state.active;
        ui.horizontal(|ui| {
            ui.label("Opacity");
            let mut op = (doc.state.layers[a].opacity * 255.0).round();
            let r = ui.add(egui::Slider::new(&mut op, 0.0..=255.0).integer());
            if r.changed() {
                doc.state.layers[a].opacity = op / 255.0;
                doc.redraw_all();
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                doc.commit("Layer Opacity");
            }
        });
        ui.horizontal(|ui| {
            ui.label("Blend");
            let mut blend = doc.state.layers[a].blend;
            egui::ComboBox::from_id_salt("blend")
                .selected_text(blend.name())
                .show_ui(ui, |ui| {
                    for m in BlendMode::ALL {
                        ui.selectable_value(&mut blend, m, m.name());
                    }
                });
            if blend != doc.state.layers[a].blend {
                doc.state.layers[a].blend = blend;
                doc.redraw_all();
                doc.commit("Layer Blend Mode");
            }
        });
        if open_props {
            self.dialog = self.doc().map(crate::dialogs::Dialog::layer_props);
        }
        ui.horizontal_wrapped(|ui| {
            if theme::small_button(ui, "Add")
                .on_hover_text("Add new layer")
                .clicked()
            {
                self.add_layer();
            }
            if theme::small_button(ui, "Delete").clicked() {
                self.delete_layer();
            }
            if theme::small_button(ui, "Duplicate").clicked() {
                self.duplicate_layer();
            }
            if theme::small_button(ui, "Merge down").clicked() {
                self.merge_down();
            }
            if theme::small_button(ui, "Up")
                .on_hover_text("Move layer up")
                .clicked()
            {
                self.move_layer(true);
            }
            if theme::small_button(ui, "Down")
                .on_hover_text("Move layer down")
                .clicked()
            {
                self.move_layer(false);
            }
            if theme::small_button(ui, "Centre")
                .on_hover_text(CENTRE_LAYER)
                .clicked()
            {
                self.centre(true);
            }
            if theme::small_button(ui, "Properties").clicked() {
                self.dialog = self.doc().map(Dialog::layer_props);
            }
        });
    }

    fn history_panel(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.docs.get_mut(self.current) else {
            ui.label(RichText::new("No image open").weak());
            return;
        };
        let cur = doc.history.index();
        let mut jump = None;
        egui::ScrollArea::vertical()
            .id_salt("history")
            .max_height(200.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for (i, name) in doc.history.names().enumerate() {
                    let text = if i > cur {
                        RichText::new(name).weak().italics()
                    } else {
                        RichText::new(name)
                    };
                    if ui
                        .add(
                            egui::Button::selectable(i == cur, text)
                                .min_size(vec2(ui.available_width(), 0.0)),
                        )
                        .clicked()
                    {
                        jump = Some(i);
                    }
                }
            });
        if let Some(i) = jump {
            self.drag = None;
            doc.revert();
            doc.jump(i);
        }
        ui.label(
            RichText::new(format!(
                "{} steps. Click one to go back to it.",
                doc.history.len()
            ))
            .weak()
            .small(),
        );
    }

    fn colors_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Primary");
            ui.color_edit_button_srgba_unmultiplied(&mut self.settings.primary);
            ui.label("Secondary");
            ui.color_edit_button_srgba_unmultiplied(&mut self.settings.secondary);
            if theme::small_button(ui, "Swap")
                .on_hover_text("Swap primary and secondary (X)")
                .clicked()
            {
                std::mem::swap(&mut self.settings.primary, &mut self.settings.secondary);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Hex 1").on_hover_text("Primary colour");
            hex_field(ui, "hex_primary", &mut self.settings.primary);
            ui.label("Alpha");
            ui.add(egui::DragValue::new(&mut self.settings.primary[3]).range(0..=255));
        });
        ui.horizontal(|ui| {
            ui.label("Hex 2").on_hover_text("Secondary colour");
            hex_field(ui, "hex_secondary", &mut self.settings.secondary);
            ui.label("Alpha");
            ui.add(egui::DragValue::new(&mut self.settings.secondary[3]).range(0..=255));
        });
        // A fixed starter palette; click = primary, right-click = secondary.
        const PALETTE: [[u8; 3]; 24] = [
            [0, 0, 0],
            [64, 64, 64],
            [128, 128, 128],
            [192, 192, 192],
            [255, 255, 255],
            [128, 0, 0],
            [255, 0, 0],
            [255, 128, 0],
            [255, 220, 0],
            [128, 128, 0],
            [0, 128, 0],
            [0, 200, 0],
            [0, 128, 128],
            [0, 200, 255],
            [0, 0, 128],
            [0, 64, 255],
            [128, 0, 128],
            [255, 0, 255],
            [96, 64, 32],
            [160, 112, 64],
            [240, 200, 160],
            [40, 60, 40],
            [70, 90, 110],
            [150, 30, 40],
        ];
        let (side, per_row) = if theme::touch::active() {
            (34.0, 6)
        } else {
            (18.0, 12)
        };
        egui::Grid::new("palette")
            // As wide as the squares: without it, a column is as wide as a button.
            .min_col_width(side)
            .spacing(vec2(2.0, 2.0))
            .show(ui, |ui| {
                for (i, c) in PALETTE.iter().enumerate() {
                    let col = [c[0], c[1], c[2], 255];
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                    ui.painter()
                        .rect_filled(r, 2.0, Color32::from_rgb(c[0], c[1], c[2]));
                    if resp.clicked() {
                        self.settings.primary = col;
                    }
                    if resp.secondary_clicked() {
                        self.settings.secondary = col;
                    }
                    if i % per_row == per_row - 1 {
                        ui.end_row();
                    }
                }
            });
    }

    /// What a mouse does with its other buttons and the keyboard, for one finger.
    pub fn touch_bar(&self, ui: &mut egui::Ui) {
        use theme::touch::{self, Held, Item};
        let none = Held::default();
        let tool = Item::Plain(
            "Use tool",
            "One finger uses the tool that is chosen on the left",
        );
        let right = Item::Hold(
            "Right button",
            "One finger is the right mouse button: the other colour, or taking off a selection",
            Held {
                right: true,
                ..none
            },
        );
        let pan = Item::Hold(
            "Move view",
            "One finger moves the view, whatever the tool",
            Held { pan: true, ..none },
        );
        let key = |name, about, held| Item::Hold(name, about, held);
        let shift = key(
            "Shift",
            "Holds Shift: square shapes, turning in steps",
            Held {
                shift: true,
                ..none
            },
        );
        let ctrl = key(
            "Ctrl",
            "Holds Ctrl: adds to a selection",
            Held { ctrl: true, ..none },
        );
        let enter = Item::Press("Enter", "Presses Enter: places a shape", egui::Key::Enter);
        let esc = Item::Press("Esc", "Presses Esc: drops a shape", egui::Key::Escape);
        touch::bar(
            ui,
            &[
                &[tool, right, pan],
                &[Item::Zoom],
                &[shift, ctrl],
                &[enter, esc],
            ],
        );
    }

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        let path = self.doc().and_then(|d| d.path.clone());
        let target = path.map(|p| (self.mods.save_target(&p), p));
        ui.horizontal(|ui| {
            let key = self.status.as_ref().map_or(0, |(_, t)| t.to_bits());
            theme::tag(ui, "status", key, "STATUS", theme::p().ok);
            let Some(doc) = self.docs.get_mut(self.current) else {
                ui.label("Ready");
                return;
            };
            match self.cursor_px {
                Some((x, y)) => ui.label(format!("{x}, {y}")),
                None => ui.label("-"),
            };
            ui.separator();
            if let Some((x0, y0, x1, y1)) = doc.state.selection.as_ref().and_then(|m| m.bounds()) {
                ui.label(format!("Selection {} × {}", x1 - x0, y1 - y0));
                ui.separator();
            }
            ui.label(format!("{} × {}", doc.state.width, doc.state.height));
            if !doc.state.width.is_power_of_two() || !doc.state.height.is_power_of_two() {
                ui.label(RichText::new("not power of two").color(theme::p().warn))
                    .on_hover_text("Game engines usually want sizes like 512, 1024, 2048 or 4096");
            }
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut pct = doc.view.zoom * 100.0;
                let r = ui.add(
                    egui::Slider::new(&mut pct, 2.0..=3200.0)
                        .logarithmic(true)
                        .suffix("%")
                        .max_decimals(0),
                );
                if r.changed() {
                    let anchor = doc.view.offset
                        + vec2(doc.state.width as f32, doc.state.height as f32) * doc.view.zoom
                            / 2.0;
                    doc.zoom_to(pct / 100.0, anchor);
                }
                ui.separator();
                for v in ChannelView::ALL.into_iter().rev() {
                    let text = match v.channel() {
                        Some(c) if !doc.labels[c].is_empty() => {
                            format!("{}:{}", v.short(), doc.labels[c])
                        }
                        _ => v.short().to_string(),
                    };
                    if ui
                        .selectable_label(doc.channel_view == v, text)
                        .on_hover_text("Channel view (A toggles alpha)")
                        .clicked()
                    {
                        doc.set_channel_view(v);
                    }
                }
                ui.label("View:");
                ui.separator();
                // What's left of the row: where Ctrl+S writes, or what just happened.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let news = self
                        .status
                        .as_ref()
                        .filter(|(_, t)| crate::app::now() - t < 8.0);
                    if let Some((msg, _)) = news {
                        ui.add(egui::Label::new(RichText::new(msg).italics()).truncate())
                            .on_hover_text(msg);
                    } else if let Some((t, path)) = &target {
                        let c = theme::p();
                        let color = if t.read_only { c.warn } else { c.muted };
                        let hover = if t.read_only {
                            "In the game or Mod Hub folder. Save asks where to put a copy."
                        } else {
                            "Ctrl+S writes this file"
                        };
                        ui.add(egui::Label::new(RichText::new(&t.text).color(color)).truncate())
                            .on_hover_text(format!("{hover}:\n{}", path.display()));
                    }
                });
            });
        });
    }

    pub fn central(&mut self, ui: &mut egui::Ui) {
        if self.docs.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() / 3.0);
                    ui.label(
                        RichText::new("Malen.org")
                            .family(theme::semibold())
                            .size(20.0)
                            .color(theme::p().text),
                    );
                    ui.label("Open a texture (Ctrl+O), drop one onto the window, or start a new image (Ctrl+N).");
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 160.0).max(0.0) / 2.0);
                        if theme::primary(ui, "Open…").clicked() {
                            self.open_dialog();
                        }
                        if theme::button(ui, "New…").clicked() {
                            self.dialog = Some(Dialog::new_image(&self.settings, self.clipboard.get().as_deref()));
                        }
                    });
                });
            });
            return;
        }
        // Tab strip with thumbnails.
        let mut switch = None;
        let mut close = None;
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, d) in self.docs.iter().enumerate() {
                        let c = theme::p();
                        let on = i == self.current;
                        let frame = egui::Frame::new()
                            .fill(if on { c.raised } else { c.panel })
                            .stroke(egui::Stroke::new(
                                1.0,
                                if on { c.line_strong } else { c.line },
                            ))
                            .corner_radius(theme::RADIUS)
                            .inner_margin(4.0);
                        let tab = frame.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(t) = &d.thumb {
                                    let s = t.size_vec2();
                                    ui.add(egui::Image::new((t.id(), s * (28.0 / s.x.max(s.y)))));
                                }
                                let r = ui.add(egui::Label::new(d.title()).sense(Sense::click()));
                                if r.clicked() {
                                    switch = Some(i);
                                }
                                if let Some(p) = &d.path {
                                    r.on_hover_text(p.display().to_string());
                                }
                                if theme::small_button(ui, "×")
                                    .on_hover_text("Close (Ctrl+W)")
                                    .clicked()
                                {
                                    close = Some(i);
                                }
                            });
                        });
                        if on {
                            let r = tab.response.rect;
                            let bar = egui::Rect::from_min_max(
                                r.left_bottom() - vec2(0.0, 2.0),
                                r.right_bottom(),
                            );
                            ui.painter().rect_filled(bar, 0.0, c.accent);
                        }
                    }
                });
            });
        if let Some(i) = switch {
            self.current = i;
        }
        if let Some(i) = close {
            self.close_doc(i, false);
            return;
        }
        if self.docs.is_empty() {
            return;
        }
        if self.wrap.open {
            let w = ui.available_width();
            egui::Panel::right("wrap")
                .resizable(true)
                .default_size(w * 0.45)
                .size_range(260.0..=(w - 200.0).max(260.0))
                .frame(theme::panel_frame().inner_margin(egui::Margin::same(8)))
                .show(ui, |ui| self.wrap_panel(ui));
        }
        let area = ui.available_rect_before_wrap();
        self.canvas(ui);
        // The canvas "lands" with a sweep when you switch images.
        theme::change_sweep(ui, "doc-sweep", self.current as u64, area);
    }
}

/// The font picker: a filter box over every font, each with a sample.
fn font_list(
    ui: &mut egui::Ui,
    font: &mut String,
    filter: &mut String,
    samples: &mut std::collections::HashMap<String, egui::TextureHandle>,
) {
    let fonts = text::fonts();
    let chosen = fonts.entry(font).name.clone();
    egui::ComboBox::from_id_salt("textfont")
        .width(190.0)
        .height(420.0)
        .truncate()
        .selected_text(&chosen)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_width(400.0);
            let search = ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("Filter fonts…")
                    .desired_width(f32::INFINITY),
            );
            // Ready to type a font's name as soon as the list opens.
            if !search.has_focus() {
                search.request_focus();
            }
            let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
            let shown: Vec<_> = fonts
                .entries
                .iter()
                .filter(|e| {
                    let name = e.name.to_lowercase();
                    words.iter().all(|w| name.contains(w))
                })
                .collect();
            if shown.is_empty() {
                ui.label("No font matches.");
            }
            let mut pick = None;
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                pick = shown.first().map(|e| e.name.clone());
            }
            let row = 26.0;
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .auto_shrink([false, true])
                .show_rows(ui, row, shown.len(), |ui, range| {
                    for e in &shown[range] {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(ui.available_width(), row), Sense::click());
                        let c = theme::p();
                        let on = e.name == chosen;
                        if on || resp.hovered() {
                            let fill = if on { c.accent } else { c.raised };
                            ui.painter().rect_filled(rect, theme::RADIUS, fill);
                        }
                        let fg = if on { c.on_accent } else { c.text };
                        ui.painter()
                            .with_clip_rect(rect.with_max_x(rect.left() + 205.0))
                            .text(
                                rect.left_center() + vec2(6.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                &e.name,
                                egui::TextStyle::Body.resolve(ui.style()),
                                fg,
                            );
                        let tex = samples
                            .entry(e.name.clone())
                            .or_insert_with(|| font_sample(ui.ctx(), &e.name));
                        let at = rect.left_center() + vec2(215.0, 0.0);
                        let size = tex.size_vec2() / 2.0;
                        ui.painter().with_clip_rect(rect).image(
                            tex.id(),
                            egui::Rect::from_min_size(at - vec2(0.0, size.y / 2.0), size),
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            fg,
                        );
                        if resp.clicked() {
                            pick = Some(e.name.clone());
                        }
                    }
                });
            if let Some(p) = pick {
                *font = p;
                filter.clear();
                ui.close();
            }
        });
}

/// "Abc 123" in the given font, white on clear, at twice its size on screen.
fn font_sample(ctx: &egui::Context, font: &str) -> egui::TextureHandle {
    const SIZE: [usize; 2] = [340, 50];
    let style = text::TextStyle {
        font: font.to_string(),
        size: 32.0,
        ..Default::default()
    };
    let l = text::Layout::new("AaBbGg 0123", &style);
    let top = ((SIZE[1] as f32 - l.height()) / 2.0).round();
    let place = text::Placement {
        at: (2.0, top),
        angle: 0.0,
    };
    let mut img = egui::ColorImage::filled(SIZE, Color32::TRANSPARENT);
    if let Some(c) = text::cover(&l, place, true, SIZE[0] as u32, SIZE[1] as u32) {
        let w = (c.r.2 - c.r.0) as usize;
        for (i, v) in c.data.iter().enumerate() {
            let (x, y) = (c.r.0 as usize + i % w, c.r.1 as usize + i / w);
            img.pixels[y * SIZE[0] + x] = Color32::from_white_alpha((v * 255.0 + 0.5) as u8);
        }
    }
    ctx.load_texture(format!("font-{font}"), img, egui::TextureOptions::LINEAR)
}

const CENTRE_LAYER: &str =
    "Move everything on this layer to the middle of the image. Transparent edges don't count.";

/// What was changed in the Move Selected Pixels options.
#[derive(Default)]
struct LiftChange {
    /// A new width (true) or height (false).
    size: Option<(bool, f32)>,
    sampling: bool,
    /// A number is still being dragged.
    held: bool,
    centre: bool,
}

fn lift_options(
    ui: &mut egui::Ui,
    ts: &mut crate::settings::ToolSettings,
    b: Option<ShapeBox>,
) -> LiftChange {
    let mut out = LiftChange::default();
    if let Some(b) = b {
        for (width, name, half) in [(true, "Width", b.hw), (false, "Height", b.hh)] {
            ui.label(name);
            let mut v = (half.abs() * 2.0).round();
            let r = ui.add(
                egui::DragValue::new(&mut v)
                    .range(1.0..=16384.0)
                    .max_decimals(0)
                    .suffix(" px")
                    .update_while_editing(false),
            );
            if r.changed() {
                out.size = Some((width, v));
            }
            out.held |= r.dragged();
        }
    }
    ui.checkbox(&mut ts.keep_proportions, "Keep proportions")
        .on_hover_text(
            "Corners and the two numbers resize without stretching. Side handles always stretch.",
        );
    ui.separator();
    for (s, name, tip) in [
        (
            Sampling::Smooth,
            "Smooth",
            "Blend pixels when resizing or rotating",
        ),
        (
            Sampling::Nearest,
            "Nearest (pixel art)",
            "Copy the closest pixel: hard edges, no new colours",
        ),
    ] {
        out.sampling |= ui
            .selectable_value(&mut ts.sampling, s, name)
            .on_hover_text(tip)
            .changed();
    }
    ui.separator();
    out.centre = ui
        .button("Centre")
        .on_hover_text("Move the pasted or selected pixels to the middle of the image. With nothing selected, it centres what can be seen on the layer.")
        .clicked();
    out
}

fn paint_mode(ui: &mut egui::Ui, m: &mut PaintMode) {
    ui.separator();
    ui.selectable_value(m, PaintMode::Normal, "Normal")
        .on_hover_text("Paint over what is there");
    ui.selectable_value(m, PaintMode::Overwrite, "Overwrite")
        .on_hover_text("Replace pixels, alpha included");
}

fn flood_options(ui: &mut egui::Ui, ts: &mut crate::settings::ToolSettings) {
    ui.separator();
    ui.selectable_value(&mut ts.contiguous, true, "Contiguous");
    ui.selectable_value(&mut ts.contiguous, false, "Global");
    ui.label("Tolerance");
    let mut t = ts.tolerance * 100.0;
    if ui
        .add(
            egui::Slider::new(&mut t, 0.0..=100.0)
                .suffix("%")
                .max_decimals(0),
        )
        .changed()
    {
        ts.tolerance = t / 100.0;
    }
    ui.label("Sample");
    ui.selectable_value(&mut ts.sample, SampleFrom::Layer, "Layer");
    ui.selectable_value(&mut ts.sample, SampleFrom::Image, "Image");
}

fn swatch(ui: &egui::Ui, r: egui::Rect, c: [u8; 4]) {
    let p = ui.painter();
    // Checker behind so transparent colours read clearly.
    let half = r.width() / 2.0;
    for (i, j) in [(0, 0), (1, 1)] {
        p.rect_filled(
            egui::Rect::from_min_size(
                r.min + vec2(i as f32 * half, j as f32 * half),
                Vec2::splat(half),
            ),
            0.0,
            Color32::from_gray(150),
        );
    }
    p.rect_filled(
        r,
        0.0,
        Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]),
    );
    p.rect_stroke(
        r,
        0.0,
        egui::Stroke::new(1.0, Color32::BLACK),
        egui::StrokeKind::Outside,
    );
}

/// A hex colour box you can type into. While it has focus your text is
/// kept as typed (half-finished codes included); the colour changes as
/// soon as the text is a whole code (RGB or RRGGBB, with or without #,
/// or RRGGBBAA to set alpha too).
fn hex_field(ui: &mut egui::Ui, id: &str, color: &mut [u8; 4]) {
    let id = ui.make_persistent_id(id);
    let mut text: String = ui
        .data_mut(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| to_hex(*color));
    let resp = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id.with("edit"))
            .desired_width(90.0)
            .char_limit(9)
            .font(egui::TextStyle::Monospace),
    );
    if resp.changed() {
        let digits = text.trim().trim_start_matches('#').len();
        if let Some(mut c) = from_hex(&text) {
            if digits != 8 {
                c[3] = color[3];
            }
            *color = c;
        }
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        // Not editing: always show the current colour.
        ui.data_mut(|d| d.remove::<String>(id));
    }
}

pub fn to_hex(c: [u8; 4]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub fn from_hex(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    if s.len() == 3 {
        // Short form: F80 = FF8800.
        let d = |i: usize| u8::from_str_radix(&s[i..i + 1], 16).ok().map(|v| v * 17);
        return Some([d(0)?, d(1)?, d(2)?, 255]);
    }
    if s.len() != 6 && s.len() != 8 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?, if s.len() == 8 { b(6)? } else { 255 }])
}

/// A side panel heading in the Blueprint style: small upper-case mono text.
fn section_title(text: &str) -> RichText {
    RichText::new(text.to_uppercase())
        .monospace()
        .size(10.5)
        .extra_letter_spacing(1.2)
        .color(theme::p().muted)
}
