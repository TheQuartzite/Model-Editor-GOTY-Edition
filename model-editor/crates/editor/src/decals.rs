//! Decals: put an image anywhere on the open model as a thin mesh that takes the
//! shape of the surface behind it.
//!
//! [`DecalTool`] is both halves: the panel on the right (the model's decals, and
//! the settings of the one being placed) and the handles drawn over the 3D
//! preview. Drag the decal to move it over the model, a corner to scale it, the
//! round handle to turn it. Dragging anywhere else still turns the model.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use tpf3_formats::decal::art::Art;
use tpf3_formats::decal::files::{self, Saved};
use tpf3_formats::decal::geom::{self, Frame, Tri, V3};
use tpf3_formats::decal::{test_sheet, Decal, Fit};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::texture::Rgba;
use tpf3_formats::workspace::Workspace;

use crate::theme;

/// Longest side of the picture the preview shows while placing.
const PREVIEW_SIDE: u32 = 2048;

pub enum DecalEvent {
    None,
    Close,
    /// Write these files; the text says what was done.
    Write(String, files::Changes),
}

/// What the renderer needs to draw the decal being placed.
#[derive(Clone)]
pub struct Drawn {
    /// Position, normal, uv per vertex.
    pub verts: Arc<Vec<f32>>,
    /// The node each run of vertices lies on (so it moves with doors), and its length.
    pub runs: Arc<Vec<(usize, usize)>>,
    pub picture: Arc<Rgba>,
    /// Changes whenever the picture does.
    pub picture_id: u64,
}

struct Editing {
    decal: Decal,
    /// The decal this replaces, when an existing one is being changed.
    old: Option<Saved>,
    art: Art,
    picture: Arc<Rgba>,
    picture_id: u64,
    /// The mirroring `picture` was made with.
    pictured: bool,
    /// The decal the vertices below were made for.
    pressed: Option<Decal>,
    verts: Arc<Vec<f32>>,
    runs: Arc<Vec<(usize, usize)>>,
    /// A new decal waiting to be put where the camera looks.
    unplaced: bool,
    keep_shape: bool,
}

/// The model's triangles for one LOD, read in the background.
struct Surface {
    lod: usize,
    hidden: HashSet<String>,
    tris: Arc<Vec<Tri>>,
}

#[derive(Clone, Copy)]
enum Drag {
    /// From the point under the pointer to the decal's middle.
    Move(V3),
    /// Pointer distance from the middle at the start, and the size then.
    Scale(f32, f32, f32),
    /// Pointer angle at the start, and the decal's angle then (degrees).
    Turn(f32, f32),
}

pub struct DecalTool {
    ws: Workspace,
    model: ModelLocation,
    mdl: Mdl,
    saved: Vec<Saved>,
    editing: Option<Editing>,
    surface: Option<Surface>,
    loading: Option<(usize, HashSet<String>, Receiver<Vec<Tri>>)>,
    saving: Option<Receiver<Result<files::Plan, String>>>,
    /// `saving` is a test sheet, not the decal itself.
    testing: bool,
    drag: Option<Drag>,
    /// Face straight sideways (or up, or along) on nearly flat surfaces.
    square: bool,
    message: Option<(bool, String)>,
    next_picture: u64,
}

impl DecalTool {
    pub fn new(ws: Workspace, file: &Path, mdl: Mdl) -> Self {
        let model = ModelLocation::find(&ws, file);
        let saved = files::list(&ws, &model, &mdl);
        DecalTool {
            ws,
            model,
            mdl,
            saved,
            editing: None,
            surface: None,
            loading: None,
            saving: None,
            testing: false,
            drag: None,
            square: true,
            message: None,
            next_picture: 1,
        }
    }

    pub fn file(&self) -> &Path {
        &self.model.file
    }

    /// The model changed on disk (a save, an undo, another edit).
    pub fn refresh(&mut self, ws: Workspace, mdl: Mdl) {
        let file = self.model.file.clone();
        self.model = ModelLocation::find(&ws, &file);
        self.saved = files::list(&ws, &self.model, &mdl);
        self.ws = ws;
        self.mdl = mdl;
        self.surface = None;
        self.loading = None;
        // The decal being changed may be gone (undo): then it's a new one.
        if let Some(e) = &mut self.editing {
            if let Some(o) = &e.old {
                e.old = self
                    .saved
                    .iter()
                    .find(|s| s.material == o.material)
                    .cloned();
            }
        }
    }

    /// The files were written: back to the list.
    pub fn written(&mut self) {
        self.editing = None;
        self.drag = None;
    }

    pub fn fail(&mut self, e: String) {
        self.message = Some((false, e));
    }

    /// Meshes the preview leaves out because the decal is being changed.
    pub fn replaced_meshes(&self) -> &[String] {
        self.editing
            .as_ref()
            .and_then(|e| e.old.as_ref())
            .map_or(&[], |s| &s.meshes)
    }

    /// Start a new decal from an image file.
    pub fn start(&mut self, image: &Path) {
        crashlog::action(format!("decal: image {}", image.display()));
        self.message = None;
        let art = match Art::load(image) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't use that image: {e}")),
        };
        let aspect = art.aspect();
        // A metre and a half long, but no taller than a metre.
        let width = 1.5f32.min(aspect);
        let decal = Decal {
            name: image
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "decal".into()),
            image: image.to_path_buf(),
            width,
            height: width / aspect,
            ..Default::default()
        };
        self.edit(decal, art, None);
    }

    /// Swap the image of the decal being placed, keeping its place and width.
    fn swap_image(&mut self, image: &Path) {
        let art = match Art::load(image) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't use that image: {e}")),
        };
        self.message = None;
        let Some(e) = &mut self.editing else { return };
        e.decal.height = e.decal.width / art.aspect();
        e.decal.image = image.to_path_buf();
        e.picture = picture(&art, e.decal.mirror);
        e.picture_id = self.next_picture;
        self.next_picture += 1;
        e.art = art;
        e.pressed = None;
    }

    /// Change a decal that's already on the model.
    fn change(&mut self, s: Saved) {
        // The original picture, or if that's gone, the texture made from it.
        let mut decal = s.decal.clone();
        let art: Result<Art, String> = Art::load(&decal.image).or_else(|first| {
            let stem = s.mtl_file.file_stem().unwrap_or_default().to_string_lossy();
            let tex = s.mtl_file.with_file_name(format!("tex/{stem}_alb.dds"));
            let mut a = Art::load(&tex).map_err(|_| first)?;
            // That one was mirrored and turned over when it was written.
            a.turn_over(decal.mirror, decal.flip_v);
            decal.image = tex;
            Ok(a)
        });
        match art {
            Ok(a) => {
                self.message = None;
                self.edit(decal, a, Some(s));
            }
            Err(e) => self.fail(format!("Can't read this decal's image: {e}")),
        }
    }

    fn edit(&mut self, decal: Decal, art: Art, old: Option<Saved>) {
        self.editing = Some(Editing {
            picture: picture(&art, decal.mirror),
            picture_id: self.next_picture,
            pictured: decal.mirror,
            art,
            unplaced: old.is_none(),
            old,
            decal,
            pressed: None,
            verts: Default::default(),
            runs: Default::default(),
            keep_shape: true,
        });
        self.next_picture += 1;
        self.drag = None;
    }

    /// Keep the surface and the pressed mesh up to date with the settings.
    fn update(&mut self, ctx: &egui::Context, lod: usize, hidden: &HashSet<String>) {
        if self.editing.is_none() {
            return;
        }
        if let Some((l, h, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(tris) => {
                    self.surface = Some(Surface {
                        lod: *l,
                        hidden: h.clone(),
                        tris: Arc::new(tris),
                    });
                    self.loading = None;
                    if let Some(e) = &mut self.editing {
                        e.pressed = None;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.surface = Some(Surface {
                        lod,
                        hidden: hidden.clone(),
                        tris: Default::default(),
                    });
                    self.fail("Reading the model's surface failed; see the crash log.".into());
                }
            }
        }
        let current = self
            .surface
            .as_ref()
            .is_some_and(|s| s.lod == lod && s.hidden == *hidden);
        if !current && self.loading.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ws, model, mdl) = (self.ws.clone(), self.model.clone(), self.mdl.clone());
            let mut skip = hidden.clone();
            skip.extend(self.saved.iter().flat_map(|s| s.meshes.clone()));
            skip.extend(test_sheet::meshes(&self.mdl));
            std::thread::spawn(move || {
                let (tris, problems) = files::surface(&ws, &model, &mdl, lod, &skip);
                for p in problems {
                    crashlog::action(format!("decal surface: {p}"));
                }
                let _ = tx.send(tris);
            });
            self.loading = Some((lod, hidden.clone(), rx));
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let (Some(e), Some(s)) = (&mut self.editing, &self.surface) else {
            return;
        };
        if e.pictured != e.decal.mirror {
            e.pictured = e.decal.mirror;
            e.picture = picture(&e.art, e.decal.mirror);
            e.picture_id = self.next_picture;
            self.next_picture += 1;
        }
        if !e.unplaced && e.pressed.as_ref() != Some(&e.decal) {
            let cover = e.art.cover_for(e.decal.mirror);
            let mut v = Vec::new();
            let mut runs = Vec::new();
            for f in e.decal.frames() {
                for p in geom::press(&s.tris, &e.decal, &f, &cover) {
                    for i in 0..p.positions.len() {
                        v.extend(p.positions[i]);
                        v.extend(p.normals[i]);
                        v.extend(p.uvs[i]);
                    }
                    runs.push((p.node, p.positions.len()));
                }
            }
            e.verts = Arc::new(v);
            e.runs = Arc::new(runs);
            e.pressed = Some(e.decal.clone());
        }
    }

    /// The decal being placed, for the renderer.
    pub fn drawn(&self) -> Option<Drawn> {
        let e = self.editing.as_ref().filter(|e| !e.verts.is_empty())?;
        Some(Drawn {
            verts: e.verts.clone(),
            runs: e.runs.clone(),
            picture: e.picture.clone(),
            picture_id: e.picture_id,
        })
    }

    /// Handle the mouse over the preview, before the camera does. True when the
    /// decal is using the drag, so the model shouldn't turn.
    pub fn interact(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        view: &View,
        lod: usize,
        hidden: &HashSet<String>,
        animated: bool,
    ) -> bool {
        self.update(ctx, lod, hidden);
        // The surface is known at rest only, so doors have to be shut to move a decal.
        if animated && self.editing.as_ref().is_some_and(|e| !e.unplaced) {
            self.drag = None;
            return false;
        }
        let square = self.square;
        let (Some(e), Some(s)) = (&mut self.editing, &self.surface) else {
            return false;
        };
        let hit = |at: Pos2| -> Option<(V3, V3)> {
            let (from, dir) = view.ray(at)?;
            let (d, i) = geom::pick(&s.tris, from, dir)?;
            // The side that's being looked at.
            let n = s.tris[i].face;
            let n = if geom::dot(n, dir) > 0.0 {
                geom::scale(n, -1.0)
            } else {
                n
            };
            let n = if square { geom::square_to_side(n) } else { n };
            Some((geom::add(from, geom::scale(dir, d)), n))
        };
        if e.unplaced {
            if let Some((p, n)) = hit(view.visible.center()) {
                (e.decal.center, e.decal.normal) = (p, n);
                e.unplaced = false;
                ctx.request_repaint();
            }
        }
        let frame = e.decal.frames()[0];
        let handles = Handles::new(&frame, view);
        let ptr = response.hover_pos().or(response.interact_pointer_pos());
        if response.drag_started_by(egui::PointerButton::Primary) {
            // Where the button went down, not where the drag was noticed.
            let at = ctx.input(|i| i.pointer.press_origin()).or(ptr);
            self.drag = at.zip(handles.as_ref()).and_then(|(at, h)| match h.at(at) {
                Some(Grab::Corner) => Some(Drag::Scale(
                    at.distance(h.middle).max(4.0),
                    e.decal.width,
                    e.decal.height,
                )),
                Some(Grab::Turn) => Some(Drag::Turn(h.angle(at), e.decal.angle)),
                Some(Grab::Body) => {
                    let (p, _) = hit(at)?;
                    let off = geom::sub(e.decal.center, p);
                    // Only along the surface: the depth comes from the model.
                    let n = e.decal.normal;
                    Some(Drag::Move(geom::sub(
                        off,
                        geom::scale(n, geom::dot(off, n)),
                    )))
                }
                None => None,
            });
        }
        if let (Some(d), Some(at), Some(h)) = (self.drag, response.interact_pointer_pos(), &handles)
        {
            match d {
                Drag::Move(off) => {
                    if let Some((p, n)) = hit(at) {
                        let turned = geom::dot(n, e.decal.normal) < 0.9;
                        // Round a corner the old offset means nothing.
                        let off = if turned { [0.0; 3] } else { off };
                        if turned {
                            self.drag = Some(Drag::Move(off));
                        }
                        e.decal.center = geom::add(p, off);
                        e.decal.normal = n;
                    }
                }
                Drag::Scale(from, w, hgt) => {
                    let k = (at.distance(h.middle) / from).clamp(0.01, 100.0);
                    let k = k.clamp(0.02 / w.min(hgt), 40.0 / w.max(hgt));
                    (e.decal.width, e.decal.height) = (w * k, hgt * k);
                }
                Drag::Turn(from, angle) => {
                    let mut a = angle + (h.angle(at) - from);
                    // Snap to the nearest 15° with Shift, and to level when close.
                    if ctx.input(|i| i.modifiers.shift) {
                        a = (a / 15.0).round() * 15.0;
                    } else if ((a / 90.0).round() * 90.0 - a).abs() < 2.0 {
                        a = (a / 90.0).round() * 90.0;
                    }
                    e.decal.angle = (a + 180.0).rem_euclid(360.0) - 180.0;
                }
            }
        }
        let busy = self.drag.is_some();
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.clicked() {
            // No handles: part of the decal is behind the camera.
            if let Some(at) = response.interact_pointer_pos() {
                if handles.as_ref().is_none_or(|h| h.at(at).is_none()) {
                    if let Some((p, n)) = hit(at) {
                        (e.decal.center, e.decal.normal) = (p, n);
                    }
                }
            }
        }
        if let (Some(at), Some(h)) = (ptr, &handles) {
            let icon = match (self.drag, h.at(at)) {
                (Some(Drag::Move(_)), _) => Some(egui::CursorIcon::Grabbing),
                (Some(Drag::Scale(..)), _) | (None, Some(Grab::Corner)) => {
                    Some(egui::CursorIcon::ResizeNwSe)
                }
                (Some(Drag::Turn(..)), _) | (None, Some(Grab::Turn)) => {
                    Some(egui::CursorIcon::Alias)
                }
                (None, Some(Grab::Body)) => Some(egui::CursorIcon::Grab),
                _ => None,
            };
            if let Some(i) = icon {
                ctx.set_cursor_icon(i);
            }
        }
        // Show this frame's change straight away.
        self.update(ctx, lod, hidden);
        busy
    }

    /// The outline and handles, over the preview.
    pub fn paint_handles(&self, ui: &egui::Ui, view: &View, animated: bool) {
        let Some(e) = self.editing.as_ref().filter(|e| !e.unplaced) else {
            return;
        };
        if animated {
            hint(
                ui,
                view,
                "Set Animation to None (at rest) to move the decal",
            );
            return;
        }
        let painter = ui.painter().with_clip_rect(view.rect);
        let accent = theme::p().accent;
        for (i, f) in e.decal.frames().iter().enumerate() {
            let Some(h) = Handles::new(f, view) else {
                continue;
            };
            let col = if i == 0 {
                accent
            } else {
                accent.gamma_multiply(0.45)
            };
            let mut line = h.corners.to_vec();
            line.push(h.corners[0]);
            painter.add(egui::Shape::line(line, Stroke::new(1.5, col)));
            if i > 0 || !h.facing {
                continue;
            }
            painter.line_segment([h.top, h.turn], Stroke::new(1.5, col));
            painter.circle(h.turn, 6.0, theme::p().viewport, Stroke::new(2.0, col));
            for c in h.corners {
                let r = Rect::from_center_size(c, egui::vec2(9.0, 9.0));
                painter.rect(
                    r,
                    0.0,
                    col,
                    Stroke::new(1.0, Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
            }
        }
        let behind = Handles::new(&e.decal.frames()[0], view).is_some_and(|h| !h.facing);
        let text = if self.surface.is_none() {
            "Reading the model's surface…"
        } else if e.verts.is_empty() {
            "No surface behind the decal here. Click the model to put it there."
        } else if behind {
            "The decal is on the far side. Turn the model to it, or click the model to bring it here."
        } else {
            "Drag to move · corner to scale · round handle to turn · click the model to put it there"
        };
        hint(ui, view, text);
    }

    /// The panel.
    pub fn show(&mut self, ui: &mut egui::Ui, hidden: &HashSet<String>) -> DecalEvent {
        let mut ev = DecalEvent::None;
        ui.horizontal(|ui| {
            theme::section_label(ui, "Decals");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("×")
                    .on_hover_text("Close the Decals panel")
                    .clicked()
                {
                    ev = DecalEvent::Close;
                }
            });
        });
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        // An image dropped on the window starts a decal.
        let dropped = ui
            .ctx()
            .input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(f) = dropped {
            match self.editing {
                Some(_) => self.swap_image(&f),
                None => self.start(&f),
            }
        }
        if let Some(rx) = &self.saving {
            match rx.try_recv() {
                Ok(Ok(plan)) => {
                    self.saving = None;
                    let name = self.editing.as_ref().map_or("", |e| &e.decal.name);
                    let mut m = if self.testing {
                        "Saved the test sheet".to_string()
                    } else {
                        format!("Saved decal \"{name}\" ({} triangles)", plan.triangles)
                    };
                    for n in &plan.notes {
                        crashlog::action(format!("decal: {n}"));
                    }
                    self.message = Some((true, "Saved. Undo is in the status bar below.".into()));
                    if let Some(n) = plan
                        .notes
                        .iter()
                        .find(|n| n.starts_with("LOD") && n.contains("no surface"))
                    {
                        m += &format!(". {n}");
                        self.message = Some((true, format!("Saved. {n}.")));
                    }
                    ev = DecalEvent::Write(m, plan.changes);
                }
                Ok(Err(e)) => {
                    self.saving = None;
                    self.fail(format!("Couldn't make the decal: {e}."));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.saving = None;
                    self.fail("Making the decal failed; see the crash log.".into());
                }
            }
        }
        if self.editing.is_some() {
            ui.add_enabled_ui(self.saving.is_none(), |ui| self.settings(ui, hidden));
        } else if let Some(e) = self.saved_list(ui) {
            ev = e;
        }
        if let Some((ok, m)) = &self.message {
            ui.add_space(6.0);
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        ev
    }

    fn saved_list(&mut self, ui: &mut egui::Ui) -> Option<DecalEvent> {
        ui.label("Put a logo, number or any picture on the model. It becomes a thin mesh that takes the shape of the bodyside.");
        ui.add_space(6.0);
        if theme::primary(ui, "Add an image…").clicked() {
            if let Some(f) = pick_image() {
                self.start(&f);
            }
        }
        ui.weak("PNG, JPG, WebP, BMP, TGA or DDS. See-through parts stay see-through. You can also drop a file here.");
        let content = self.ws.current.content_dir();
        if content.with_file_name("_content.json").is_file() {
            ui.colored_label(theme::p().warn, "This mod has a _content.json, a list of its files that packed mods come with. New files aren't on it, so the game may not show new decals.");
        }
        ui.add_space(10.0);
        let mut event = None;
        if !test_sheet::meshes(&self.mdl).is_empty() {
            ui.horizontal(|ui| {
                ui.strong("Test sheet");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Remove")
                        .on_hover_text("Take the numbered squares and the copy over the roof off the model, with their files")
                        .clicked()
                    {
                        event = Some(
                            test_sheet::remove(&self.model, &self.mdl)
                                .map(|c| DecalEvent::Write("Removed the test sheet".into(), c))
                                .map_err(|e| format!("Couldn't remove it: {e}")),
                        );
                    }
                });
            });
            ui.label("Start the game and note which of these it shows:");
            ui.label("Over the roof: a copy of the model's biggest part. If it's missing, the game isn't reading this file.");
            for (i, (_, _, what)) in test_sheet::TILES.iter().enumerate() {
                ui.label(format!("{}: {what}", i + 1));
            }
            ui.add_space(10.0);
        }
        if self.saved.is_empty() {
            ui.weak("This model has no decals yet.");
        } else {
            ui.strong(format!("On this model ({})", self.saved.len()));
        }
        let mut change = None;
        for s in &self.saved {
            ui.horizontal(|ui| {
                ui.label(&s.decal.name).on_hover_text(&s.material);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Remove")
                        .on_hover_text(
                            "Take it off the model and delete its files (Undo puts it back)",
                        )
                        .clicked()
                    {
                        event = Some(
                            files::remove(&self.ws, &self.model, &self.mdl, s)
                                .map(|c| {
                                    DecalEvent::Write(
                                        format!("Removed decal \"{}\"", s.decal.name),
                                        c,
                                    )
                                })
                                .map_err(|e| format!("Couldn't remove it: {e}")),
                        );
                    }
                    if theme::button(ui, "Change…").clicked() {
                        change = Some(s.clone());
                    }
                });
            });
        }
        if let Some(s) = change {
            self.change(s);
        }
        match event? {
            Ok(e) => {
                self.message = None;
                Some(e)
            }
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, hidden: &HashSet<String>) {
        let mut new_image = None;
        let mut save = false;
        let mut test = false;
        let mut cancel = false;
        let square_before = self.square;
        let Some(e) = &mut self.editing else { return };
        let aspect = e.art.aspect();
        let d = &mut e.decal;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        egui::Grid::new("decal")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(170.0));
                ui.end_row();
                ui.label("Image");
                ui.horizontal(|ui| {
                    if theme::button(ui, "Swap…").clicked() {
                        new_image = pick_image();
                    }
                    let n = d
                        .image
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    ui.add(egui::Label::new(RichText::new(n).color(theme::p().muted)).truncate())
                        .on_hover_text(d.image.display().to_string());
                });
                ui.end_row();
                ui.label("Width");
                let mut w = d.width;
                if ui.add(metres(&mut w, 0.02..=40.0)).changed() {
                    if e.keep_shape {
                        d.height *= w / d.width;
                    }
                    d.width = w;
                }
                ui.end_row();
                ui.label("Height");
                let mut h = d.height;
                if ui.add(metres(&mut h, 0.02..=40.0)).changed() {
                    if e.keep_shape {
                        d.width *= h / d.height;
                    }
                    d.height = h;
                }
                ui.end_row();
                ui.label("");
                if ui.checkbox(&mut e.keep_shape, "Keep proportions").changed() && e.keep_shape {
                    d.height = d.width / aspect;
                }
                ui.end_row();
                ui.label("Turn");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut d.angle)
                            .suffix("°")
                            .speed(0.5)
                            .range(-180.0..=180.0)
                            .max_decimals(1),
                    );
                    if theme::button(ui, "Level").clicked() {
                        d.angle = 0.0;
                    }
                });
                ui.end_row();
                ui.label("Position")
                    .on_hover_text("Along, across and above the ground");
                ui.horizontal(|ui| {
                    for v in &mut d.center {
                        ui.add(egui::DragValue::new(v).speed(0.005).max_decimals(3));
                    }
                });
                ui.end_row();
            });
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.add_space(6.0);
        ui.checkbox(&mut d.both_sides, "Also on the other side")
            .on_hover_text(
            "A second one at the same place across the vehicle, still reading the right way round",
        );
        ui.checkbox(&mut d.mirror, "Mirror the image");
        ui.checkbox(&mut self.square, "Straight from the side")
            .on_hover_text("Lay it on as seen squarely from the side, so lines stay level on a curved bodyside. Off: face the way the surface leans.");
        ui.add_space(8.0);
        ui.strong("Fit");
        ui.radio_value(&mut d.fit, Fit::Surface, "Follow every panel and rib")
            .on_hover_text("Cut from the model's own surface, so it can't sink in. Doors take their part of it along when they open.");
        ui.radio_value(&mut d.fit, Fit::Sheet, "One smooth sheet")
            .on_hover_text("Bridges door gaps and grooves up to about 6 cm wide");
        egui::CollapsingHeader::new("More").id_salt("decal-more").show(ui, |ui| {
            egui::Grid::new("decal-more-grid").num_columns(2).show(ui, |ui| {
                ui.label("Gap").on_hover_text("How far it floats off the surface. Raise it if the decal flickers in game.");
                let mut mm = d.offset * 1000.0;
                if ui.add(egui::Slider::new(&mut mm, 0.5..=30.0).suffix(" mm").max_decimals(1)).changed() {
                    d.offset = mm / 1000.0;
                }
                ui.end_row();
                ui.label("Reach").on_hover_text("How deep it looks for surface. Raise it for a big decal on a strongly curved side.");
                ui.add(egui::Slider::new(&mut d.reach, 0.02..=2.0).suffix(" m").max_decimals(2));
                ui.end_row();
                ui.label("Shine");
                ui.add(egui::Slider::new(&mut d.gloss, 0.0..=1.0).max_decimals(2));
                ui.end_row();
            });
            ui.checkbox(&mut d.flip_v, "Store the texture upside down")
                .on_hover_text("Looks the same here. Tick it only if the decal is upside down in game.");
            ui.add_space(4.0);
            let ready = !e.verts.is_empty();
            test = ui
                .add_enabled_ui(ready, |ui| theme::button(ui, "Save a test sheet here"))
                .inner
                .on_hover_text("For when decals don't show in the game. Puts eight numbered squares in this decal's place, each made another way, and a copy of the model's biggest part over the roof. The numbers the game shows tell what works. The Decals panel takes it all off again.")
                .clicked();
        });
        ui.add_space(4.0);
        ui.weak(format!("{} triangles", e.verts.len() / 24));
        if let Some(lod) = self.surface.as_ref().map(|s| s.lod) {
            let nodes = self.mdl.nodes(lod);
            let mut on: Vec<&str> = e
                .runs
                .iter()
                .filter_map(|(n, _)| nodes.get(*n)?.node_path.rsplit('/').next())
                .collect();
            on.sort_unstable();
            on.dedup();
            if !on.is_empty() {
                ui.weak(format!("On: {}", on.join(", ")))
                    .on_hover_text("The model's parts it sticks to. Hide a mesh in the model tree to leave it out.");
            }
        }
        if !hidden.is_empty() {
            ui.weak("Meshes hidden in the model tree don't take the decal.");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let ready = !e.verts.is_empty() && !e.decal.name.trim().is_empty();
            ui.add_enabled_ui(ready, |ui| {
                save = theme::primary(ui, "Save to the model").clicked();
            });
            cancel = theme::button(ui, "Cancel").clicked();
            if self.saving.is_some() {
                ui.spinner();
            }
        });
        if self.square != square_before && self.square {
            e.decal.normal = geom::square_to_side(e.decal.normal);
        }
        if let Some(f) = new_image {
            self.swap_image(&f);
        }
        if cancel {
            self.editing = None;
            self.drag = None;
            self.message = None;
        } else if save || test {
            self.save(hidden, test);
        }
    }

    fn save(&mut self, hidden: &HashSet<String>, test: bool) {
        let Some(e) = &self.editing else { return };
        let what = if test { "test sheet" } else { "save" };
        crashlog::action(format!("decal: {what} {:?}", e.decal));
        self.testing = test;
        self.message = None;
        let (tx, rx) = mpsc::channel();
        let (ws, model, mdl) = (self.ws.clone(), self.model.clone(), self.mdl.clone());
        let (decal, art, old, hidden) = (
            e.decal.clone(),
            e.art.clone(),
            e.old.clone(),
            hidden.clone(),
        );
        std::thread::spawn(move || {
            let _ = tx.send(if test {
                test_sheet::save(&ws, &model, &mdl, &decal, &hidden)
            } else {
                files::save(&ws, &model, &mdl, &decal, &art, old.as_ref(), &hidden)
            });
        });
        self.saving = Some(rx);
    }
}

fn metres(v: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::DragValue<'_> {
    egui::DragValue::new(v)
        .suffix(" m")
        .speed(0.005)
        .range(range)
        .max_decimals(3)
}

/// A line at the bottom of the preview.
fn hint(ui: &egui::Ui, view: &View, text: &str) {
    ui.painter().with_clip_rect(view.rect).text(
        view.visible.center_bottom() - egui::vec2(0.0, 12.0),
        egui::Align2::CENTER_BOTTOM,
        text,
        egui::FontId::proportional(12.5),
        theme::p().text_dim,
    );
}

fn picture(art: &Art, mirror: bool) -> Arc<Rgba> {
    let t = art.texture(mirror, PREVIEW_SIDE);
    Arc::new(Rgba {
        width: t.width(),
        height: t.height(),
        pixels: t.into_raw(),
    })
}

fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Image for the decal")
        .add_filter(
            "Images",
            &["png", "jpg", "jpeg", "webp", "bmp", "tga", "dds"],
        )
        .pick_file()
}

/// The preview's camera, for turning pointer positions into rays and back.
pub struct View {
    pub rect: Rect,
    /// The part of `rect` that isn't behind a panel.
    visible: Rect,
    view_proj: [f32; 16],
    inverse: Option<[f64; 16]>,
    eye: V3,
}

impl View {
    pub fn new(rect: Rect, clip: Rect, view_proj: [f32; 16], eye: V3) -> Self {
        View {
            rect,
            visible: rect.intersect(clip),
            inverse: scene::invert(&view_proj.map(f64::from)),
            view_proj,
            eye,
        }
    }

    /// From the eye through a point on screen.
    fn ray(&self, at: Pos2) -> Option<(V3, V3)> {
        let m = self.inverse.as_ref()?;
        let x = ((at.x - self.rect.left()) / self.rect.width() * 2.0 - 1.0) as f64;
        let y = (1.0 - (at.y - self.rect.top()) / self.rect.height() * 2.0) as f64;
        let v = [x, y, 0.5, 1.0];
        let p: Vec<f64> = (0..4)
            .map(|r| (0..4).map(|k| m[k * 4 + r] * v[k]).sum())
            .collect();
        let far = [0, 1, 2].map(|k| (p[k] / p[3]) as f32);
        Some((self.eye, geom::unit(geom::sub(far, self.eye))))
    }

    fn project(&self, p: V3) -> Option<Pos2> {
        crate::viewport::project(&self.view_proj, p, self.rect)
    }
}

enum Grab {
    Corner,
    Turn,
    Body,
}

/// The decal's outline and handles on screen.
struct Handles {
    corners: [Pos2; 4],
    middle: Pos2,
    top: Pos2,
    turn: Pos2,
    /// Seen from the front, so it can be taken hold of.
    facing: bool,
}

impl Handles {
    fn new(f: &Frame, v: &View) -> Option<Handles> {
        let c = f.corners();
        let corners = [
            v.project(c[0])?,
            v.project(c[1])?,
            v.project(c[2])?,
            v.project(c[3])?,
        ];
        let middle = v.project(f.center)?;
        let top = corners[0] + (corners[1] - corners[0]) * 0.5;
        // The handle stands a fixed distance off the top edge.
        let out = (top - middle).normalized();
        let out = if out.is_finite() && out != egui::Vec2::ZERO {
            out
        } else {
            egui::vec2(0.0, -1.0)
        };
        Some(Handles {
            corners,
            middle,
            top,
            turn: top + out * 26.0,
            facing: geom::dot(f.normal, geom::sub(v.eye, f.center)) > 0.0,
        })
    }

    fn at(&self, p: Pos2) -> Option<Grab> {
        if !self.facing {
            return None;
        }
        if p.distance(self.turn) < 11.0 {
            return Some(Grab::Turn);
        }
        if self.corners.iter().any(|c| p.distance(*c) < 10.0) {
            return Some(Grab::Corner);
        }
        // Inside the outline: on the same side of all four edges.
        let side = |i: usize| {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            (b - a).x * (p - a).y - (b - a).y * (p - a).x
        };
        let s: Vec<f32> = (0..4).map(side).collect();
        (s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)).then_some(Grab::Body)
    }

    /// Direction of `p` from the middle, anticlockwise degrees.
    fn angle(&self, p: Pos2) -> f32 {
        let d = p - self.middle;
        (-d.y).atan2(d.x).to_degrees()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_come_back_to_where_they_were_pointed() {
        let rect = Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        let eye = [6.0, -14.0, 5.0];
        let vp = crate::viewport::camera_for_tests(eye, [1.0, 0.0, 1.0], 800.0 / 600.0);
        let v = View::new(rect, rect, vp, eye);
        let target = [2.0, -1.5, 1.8];
        let at = v.project(target).unwrap();
        let (from, dir) = v.ray(at).unwrap();
        let want = geom::unit(geom::sub(target, from));
        assert!(geom::dot(dir, want) > 0.999_99, "{dir:?} {want:?}");
    }

    #[test]
    fn handles_are_found_in_order() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let eye = [0.0, -12.0, 1.0];
        let vp = crate::viewport::camera_for_tests(eye, [0.0, 0.0, 1.0], 800.0 / 600.0);
        let v = View::new(rect, rect, vp, eye);
        let d = Decal {
            center: [0.0, -1.5, 1.0],
            width: 3.0,
            height: 1.5,
            ..Default::default()
        };
        let h = Handles::new(&d.frames()[0], &v).unwrap();
        // The top left corner is up and to the left on screen.
        assert!(h.corners[0].x < h.middle.x && h.corners[0].y < h.middle.y);
        assert!(matches!(h.at(h.middle), Some(Grab::Body)));
        assert!(matches!(h.at(h.corners[2]), Some(Grab::Corner)));
        assert!(matches!(h.at(h.turn), Some(Grab::Turn)));
        assert!(h.at(egui::pos2(5.0, 5.0)).is_none());
        // From behind it can't be grabbed.
        let back = Decal {
            normal: [0.0, 1.0, 0.0],
            ..d
        };
        let h = Handles::new(&back.frames()[0], &v).unwrap();
        assert!(h.at(h.middle).is_none());
    }
}
