//! The wrapped view: the open texture shown on the TPF3 model that uses it,
//! updated live as you paint.
//!
//! Malen looks for the model itself: from the texture's mod folder it finds
//! the `.mtl` files that name the texture and the `.mdl` files that use those
//! materials. Models are read with the model editor's own `tpf3-formats` crate,
//! so paths resolve exactly as they do in the editor (and the game).
//!
//! Hovering the model puts a crosshair on the canvas where that spot is on the
//! texture; hovering the canvas marks the matching spots on the model.

pub mod gpu;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};
use eframe::egui_wgpu;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation, Scene};

use gpu::{
    Batch, CANVAS, CUTOUT, CanvasUpload, GREY, MeshData, SEE_THROUGH, TexSlot, Uniforms, Vertex,
    WrapCallback,
};

/// One drawable part of the model, kept for building the mesh and for picking.
struct Part {
    material: Option<usize>,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
}

pub struct Material {
    pub name: String,
    pub albedo: Option<PathBuf>,
    pub mga: Option<PathBuf>,
    transparent: bool,
    cutout: bool,
    /// Index into `Loaded::textures` of its own colour texture.
    texture: Option<usize>,
}

struct Loaded {
    model: PathBuf,
    parts: Vec<Part>,
    materials: Vec<Material>,
    textures: Vec<Arc<(u32, u32, Vec<u8>)>>,
    bb_min: [f32; 3],
    bb_max: [f32; 3],
    triangles: usize,
    problems: Vec<String>,
}

struct Camera {
    yaw: f32,
    pitch: f32,
    dist: f32,
    target: [f32; 3],
}

impl Camera {
    fn eye(&self) -> [f32; 3] {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        [
            self.target[0] + self.dist * cp * self.yaw.cos(),
            self.target[1] + self.dist * cp * self.yaw.sin(),
            self.target[2] + self.dist * sp,
        ]
    }

    /// Forward, right and up unit vectors.
    fn basis(&self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let f = norm(sub(self.target, self.eye()));
        let r = norm(cross(f, [0.0, 0.0, 1.0]));
        let u = cross(r, f);
        (f, r, u)
    }
}

const FOV_Y: f32 = 0.75;

/// What the canvas needs from the wrapped view to draw its crosshair.
#[derive(Clone, Copy)]
pub struct CanvasMark {
    /// Image pixel under the model cursor.
    pub px: (f32, f32),
}

pub struct WrapView {
    pub open: bool,
    /// The texture the candidates were found for.
    searched_for: Option<PathBuf>,
    pub candidates: Vec<PathBuf>,
    loading: Option<(PathBuf, Receiver<Result<Loaded, String>>)>,
    loaded: Option<Loaded>,
    /// The texture the canvas parts were chosen for.
    matched_for: Option<PathBuf>,
    /// Materials drawn with the open image.
    pub canvas_materials: BTreeSet<usize>,
    /// Materials whose parts are hidden.
    pub hidden_materials: BTreeSet<usize>,
    mesh: Option<Arc<MeshData>>,
    mesh_dirty: bool,
    next_id: u64,
    cam: Camera,
    pub flip_v: bool,
    pub lit: bool,
    pub mute_others: bool,
    gpu_canvas: Arc<AtomicU64>,
    /// Where the model cursor is on the texture, for the canvas crosshair.
    pub mark: Option<CanvasMark>,
    pub error: Option<String>,
    show_problems: bool,
    /// Width / height of the 3D area last frame.
    aspect: f32,
    /// Frame the model once the 3D area's size is known.
    needs_frame: bool,
}

impl Default for WrapView {
    fn default() -> Self {
        WrapView {
            open: false,
            searched_for: None,
            candidates: Vec::new(),
            loading: None,
            loaded: None,
            matched_for: None,
            canvas_materials: BTreeSet::new(),
            hidden_materials: BTreeSet::new(),
            mesh: None,
            mesh_dirty: false,
            next_id: 1,
            cam: Camera {
                yaw: -2.3,
                pitch: 0.35,
                dist: 10.0,
                target: [0.0; 3],
            },
            flip_v: false,
            lit: true,
            mute_others: false,
            gpu_canvas: Arc::new(AtomicU64::new(0)),
            mark: None,
            error: None,
            show_problems: false,
            aspect: 1.0,
            needs_frame: false,
        }
    }
}

/// What the wrapped view gets from the open image each frame.
pub struct CanvasInfo<'a> {
    pub key: u64,
    pub path: Option<&'a Path>,
    pub size: [u32; 2],
    /// Pixels that changed since the last frame (or everything, when `full`).
    pub pending: Option<CanvasUpload>,
    /// Image pixel under the canvas cursor.
    pub cursor: Option<(i64, i64)>,
}

impl WrapView {
    pub fn model(&self) -> Option<&Path> {
        self.loading
            .as_ref()
            .map(|(p, _)| p.as_path())
            .or(self.loaded.as_ref().map(|l| l.model.as_path()))
    }

    /// Look for models using `texture` (once per texture).
    pub fn search(&mut self, texture: Option<&Path>) {
        if self.searched_for.as_deref() == texture {
            return;
        }
        self.searched_for = texture.map(Path::to_path_buf);
        self.candidates = texture.map(find_models).unwrap_or_default();
    }

    /// Look for models again next time: what uses which texture changed.
    pub fn search_again(&mut self) {
        self.searched_for = None;
    }

    pub fn load(&mut self, model: PathBuf) {
        if self.model() == Some(model.as_path()) {
            return;
        }
        let (tx, rx) = channel();
        let m = model.clone();
        std::thread::Builder::new()
            .name("wrap-load".into())
            .spawn(move || {
                let _ = tx.send(load_model(&m));
            })
            .ok();
        self.loading = Some((model, rx));
        self.error = None;
    }

    pub fn unload(&mut self) {
        self.loading = None;
        self.loaded = None;
        self.mesh = None;
        self.matched_for = None;
        self.canvas_materials.clear();
        self.hidden_materials.clear();
    }

    fn part_hidden(&self, material: Option<usize>) -> bool {
        material.is_some_and(|m| self.hidden_materials.contains(&m))
    }

    pub fn toggle_hidden(&mut self, i: usize) {
        if !self.hidden_materials.remove(&i) {
            self.hidden_materials.insert(i);
        }
        self.mesh_dirty = true;
    }

    pub fn toggle_material(&mut self, i: usize) {
        if !self.canvas_materials.remove(&i) {
            self.canvas_materials.insert(i);
        }
        self.mesh_dirty = true;
    }

    /// Pick the materials that use `texture` as their colour map (or, failing
    /// that, as their metal/gloss/AO map).
    fn match_materials(&mut self, texture: Option<&Path>) {
        let Some(l) = &self.loaded else { return };
        if self.matched_for.as_deref() == texture {
            return;
        }
        self.matched_for = texture.map(Path::to_path_buf);
        let Some(tex) = texture else {
            self.canvas_materials.clear();
            self.mesh_dirty = true;
            return;
        };
        let pick = |f: fn(&Material) -> Option<&PathBuf>| -> BTreeSet<usize> {
            let exact: BTreeSet<usize> = (0..l.materials.len())
                .filter(|&i| f(&l.materials[i]).is_some_and(|p| same_texture(p, tex, true)))
                .collect();
            if !exact.is_empty() {
                return exact;
            }
            (0..l.materials.len())
                .filter(|&i| f(&l.materials[i]).is_some_and(|p| same_texture(p, tex, false)))
                .collect()
        };
        let mut set = pick(|m| m.albedo.as_ref());
        if set.is_empty() {
            set = pick(|m| m.mga.as_ref());
        }
        self.canvas_materials = set;
        self.mesh_dirty = true;
    }

    fn rebuild_mesh(&mut self) {
        let Some(l) = &self.loaded else {
            self.mesh = None;
            return;
        };
        let mut vertices = Vec::with_capacity(l.triangles * 3);
        let mut batches: Vec<Batch> = Vec::new();
        // Group parts by what they're drawn with.
        let mut groups: BTreeMap<(bool, u8, usize, bool), Vec<usize>> = BTreeMap::new();
        for (pi, p) in l.parts.iter().enumerate() {
            if p.material
                .is_some_and(|i| self.hidden_materials.contains(&i))
            {
                continue;
            }
            let m = p.material.and_then(|i| l.materials.get(i));
            let canvas = p
                .material
                .is_some_and(|i| self.canvas_materials.contains(&i));
            let transparent = m.is_some_and(|m| m.transparent);
            // The open image is drawn last, so where another part lies exactly
            // on top of it (a second shell, a decal sheet) the image wins.
            let (kind, idx) = if canvas {
                (2u8, 0usize)
            } else if let Some(t) = m.and_then(|m| m.texture) {
                (0, t)
            } else {
                (1, 0)
            };
            let cutout = m.is_some_and(|m| m.cutout);
            groups
                .entry((transparent, kind, idx, cutout))
                .or_default()
                .push(pi);
        }
        for ((transparent, kind, idx, cutout), parts) in groups {
            let start = vertices.len() as u32;
            let mut flags = if cutout { CUTOUT } else { 0 };
            if transparent {
                flags |= SEE_THROUGH;
            }
            let tex = match kind {
                2 => {
                    flags |= CANVAS;
                    TexSlot::Canvas
                }
                0 => TexSlot::Other(idx),
                _ => {
                    flags |= GREY;
                    TexSlot::White
                }
            };
            for pi in parts {
                let p = &l.parts[pi];
                for k in 0..p.positions.len() {
                    vertices.push(Vertex {
                        pos: p.positions[k],
                        nrm: p.normals.get(k).copied().unwrap_or([0.0, 0.0, 1.0]),
                        uv: p.uvs.get(k).copied().unwrap_or([0.0, 0.0]),
                        flags,
                    });
                }
            }
            let count = vertices.len() as u32 - start;
            if count > 0 {
                batches.push(Batch {
                    start,
                    count,
                    tex,
                    transparent,
                });
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        self.mesh = Some(Arc::new(MeshData {
            id,
            vertices,
            batches,
            textures: l.textures.clone(),
        }));
    }

    fn frame_model(&mut self) {
        let Some(l) = &self.loaded else { return };
        let c = [0, 1, 2].map(|k| (l.bb_min[k] + l.bb_max[k]) / 2.0);
        let r = len(sub(l.bb_max, l.bb_min)).max(0.1) / 2.0;
        self.cam.target = c;
        // Fit the narrower side of the view.
        let half = (FOV_Y / 2.0).tan() * self.aspect.min(1.0);
        self.cam.dist = r / half.max(0.05) * 0.8;
    }

    fn view_proj(&self, aspect: f32) -> [f32; 16] {
        let r = self
            .loaded
            .as_ref()
            .map_or(5.0, |l| len(sub(l.bb_max, l.bb_min)).max(0.1) / 2.0);
        let near = (self.cam.dist - r * 1.5)
            .max(self.cam.dist * 0.002)
            .max(0.005);
        let far = self.cam.dist + r * 3.0 + 1.0;
        mul(
            &perspective(FOV_Y, aspect, near, far),
            &look_at(self.cam.eye(), self.cam.target, [0.0, 0.0, 1.0]),
        )
    }

    /// The world-space ray through `p` (a point in `rect`).
    fn ray(&self, rect: Rect, p: Pos2) -> ([f32; 3], [f32; 3]) {
        let (f, r, u) = self.cam.basis();
        let nx = (p.x - rect.center().x) / (rect.width() / 2.0);
        let ny = (rect.center().y - p.y) / (rect.height() / 2.0);
        let t = (FOV_Y / 2.0).tan();
        let aspect = rect.width() / rect.height().max(1.0);
        let d = norm(add(f, add(scale(r, nx * t * aspect), scale(u, ny * t))));
        (self.cam.eye(), d)
    }

    /// Nearest hit along a ray: distance, part, first vertex of the triangle,
    /// and barycentric weights.
    fn raycast(&self, o: [f32; 3], d: [f32; 3]) -> Option<(f32, usize, usize, [f32; 3])> {
        let l = self.loaded.as_ref()?;
        let mut best: Option<(f32, usize, usize, [f32; 3])> = None;
        for (pi, p) in l.parts.iter().enumerate() {
            if self.part_hidden(p.material) {
                continue;
            }
            // The open image wins a tie, as it does when drawn.
            let canvas = p
                .material
                .is_some_and(|m| self.canvas_materials.contains(&m));
            for (ti, t) in p.positions.chunks_exact(3).enumerate() {
                if let Some((dist, b)) = ray_tri(o, d, t[0], t[1], t[2]) {
                    let better = best.is_none_or(|x| {
                        let tie = (dist - x.0).abs() <= 1e-4 * dist.max(1.0);
                        if tie { canvas } else { dist < x.0 }
                    });
                    if better {
                        best = Some((dist, pi, ti * 3, b));
                    }
                }
            }
        }
        best
    }

    /// Texture coordinates (0..1, flip applied) of a hit on a canvas part.
    fn uv_of_hit(&self, part: usize, v0: usize, b: [f32; 3]) -> Option<[f32; 2]> {
        let l = self.loaded.as_ref()?;
        let p = &l.parts[part];
        if !p
            .material
            .is_some_and(|m| self.canvas_materials.contains(&m))
        {
            return None;
        }
        let uv = |k: usize| p.uvs.get(v0 + k).copied().unwrap_or([0.0, 0.0]);
        let (a, bb, c) = (uv(0), uv(1), uv(2));
        let mut u = [
            a[0] * b[0] + bb[0] * b[1] + c[0] * b[2],
            a[1] * b[0] + bb[1] * b[1] + c[1] * b[2],
        ];
        if self.flip_v {
            u[1] = 1.0 - u[1];
        }
        Some(u)
    }

    /// Every spot on the model's canvas parts that shows texture point `uv`.
    fn spots_for_uv(&self, uv: [f32; 2]) -> Vec<[f32; 3]> {
        let Some(l) = &self.loaded else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in &l.parts {
            if self.part_hidden(p.material) {
                continue;
            }
            if !p
                .material
                .is_some_and(|m| self.canvas_materials.contains(&m))
            {
                continue;
            }
            for (ti, t) in p.positions.chunks_exact(3).enumerate() {
                let k = ti * 3;
                let (Some(a), Some(b), Some(c)) =
                    (p.uvs.get(k), p.uvs.get(k + 1), p.uvs.get(k + 2))
                else {
                    continue;
                };
                // Textures repeat, so compare within the same tile as the triangle.
                let tile = [a[0].floor(), a[1].floor()];
                let q = [uv[0] + tile[0], uv[1] + tile[1]];
                if let Some(w) = barycentric_2d(q, *a, *b, *c) {
                    out.push(add(
                        add(scale(t[0], w[0]), scale(t[1], w[1])),
                        scale(t[2], w[2]),
                    ));
                    if out.len() >= 8 {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// Draw the panel. Call with the current image (if any).
    pub fn ui(&mut self, ui: &mut egui::Ui, canvas: Option<CanvasInfo<'_>>) -> WrapAction {
        let mut action = WrapAction::None;

        // Finished loading?
        if let Some((_, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(l)) => {
                    self.loaded = Some(l);
                    self.loading = None;
                    self.matched_for = None;
                    self.needs_frame = true;
                }
                Ok(Err(e)) => {
                    self.error = Some(e);
                    self.loading = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint(),
                Err(_) => self.loading = None,
            }
        }
        let tex_path = canvas.as_ref().and_then(|c| c.path);
        self.search(tex_path);
        self.match_materials(tex_path);
        if self.mesh_dirty {
            self.mesh_dirty = false;
            self.rebuild_mesh();
        }

        // ---- header
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("WRAPPED VIEW")
                    .monospace()
                    .size(10.5)
                    .extra_letter_spacing(1.2)
                    .color(blueprint::p().muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("×")
                    .on_hover_text("Close the wrapped view (Ctrl+Shift+W)")
                    .clicked()
                {
                    action = WrapAction::Close;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let current = self
                .model()
                .map(crate::app::file_name)
                .unwrap_or_else(|| "Choose a model".into());
            egui::ComboBox::from_id_salt("wrap-model")
                .selected_text(current)
                .width(200.0)
                .show_ui(ui, |ui| {
                    if self.candidates.is_empty() {
                        ui.label(RichText::new("No model in this mod uses this texture").weak());
                    }
                    for c in self.candidates.clone() {
                        let on = self.model() == Some(c.as_path());
                        if ui
                            .selectable_label(on, crate::app::file_name(&c))
                            .on_hover_text(c.display().to_string())
                            .clicked()
                        {
                            action = WrapAction::Chose(c);
                        }
                    }
                });
            if ui
                .button("Browse…")
                .on_hover_text("Pick any .mdl file")
                .clicked()
            {
                action = WrapAction::Browse;
            }
            if self.loaded.is_some()
                && ui
                    .button("Frame")
                    .on_hover_text("Fit the model in view (double-click)")
                    .clicked()
            {
                self.frame_model();
            }
            if self.loaded.is_some()
                && ui
                    .button("Shrink UVs…")
                    .on_hover_text(
                        "Put what this model uses of its textures on one smaller sheet. Made for spliced models",
                    )
                    .clicked()
            {
                action = WrapAction::Shrink;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.flip_v, "Flip V").on_hover_text(
                "Read the texture upside down. Turn on if the image is flipped compared with the game.",
            );
            ui.checkbox(&mut self.lit, "Lighting");
            ui.checkbox(&mut self.mute_others, "Fade other parts")
                .on_hover_text("Grey out parts that use other textures, so this one stands out");
        });

        let mut toggle = None;
        let mut hide = None;
        let mut bulk: Option<bool> = None;
        if let Some(l) = &self.loaded {
            let n = self.canvas_materials.len();
            let hidden = self.hidden_materials.len();
            let mut header = if n == 0 {
                "No part uses this texture. Tick materials to show it on them:".to_string()
            } else {
                format!(
                    "Showing this image on {n} material{}",
                    if n == 1 { "" } else { "s" }
                )
            };
            if hidden > 0 {
                header.push_str(&format!(" · {hidden} hidden"));
            }
            egui::CollapsingHeader::new(RichText::new(header).size(12.0))
                .id_salt("wrap-mats")
                .default_open(n == 0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("Show all")
                            .on_hover_text("Show every part of the model")
                            .clicked()
                        {
                            bulk = Some(false);
                        }
                        if ui
                            .small_button("Only this image")
                            .on_hover_text("Hide every part that doesn't show the open image")
                            .clicked()
                        {
                            bulk = Some(true);
                        }
                    });
                    ui.label(
                        RichText::new(
                            "Left box: show the part. Right box: put the open image on it.",
                        )
                        .size(10.5)
                        .color(blueprint::p().muted),
                    );
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for (i, m) in l.materials.iter().enumerate() {
                                let short =
                                    m.name.rsplit('/').next().unwrap_or(&m.name).to_string();
                                ui.horizontal(|ui| {
                                    let mut shown = !self.hidden_materials.contains(&i);
                                    if ui
                                        .checkbox(&mut shown, "")
                                        .on_hover_text("Show or hide the parts with this material")
                                        .changed()
                                    {
                                        hide = Some(i);
                                    }
                                    let mut on = self.canvas_materials.contains(&i);
                                    let text = if shown {
                                        RichText::new(short)
                                    } else {
                                        RichText::new(short).color(blueprint::p().muted)
                                    };
                                    if ui
                                        .checkbox(&mut on, text)
                                        .on_hover_text(m.name.clone())
                                        .changed()
                                    {
                                        toggle = Some(i);
                                    }
                                });
                            }
                        });
                });
            if !l.problems.is_empty() {
                let t = format!(
                    "{} problem{} reading the model (click)",
                    l.problems.len(),
                    if l.problems.len() == 1 { "" } else { "s" }
                );
                if ui
                    .add(
                        egui::Label::new(RichText::new(t).color(blueprint::p().warn).size(11.5))
                            .sense(Sense::click()),
                    )
                    .clicked()
                {
                    self.show_problems = !self.show_problems;
                }
                if self.show_problems {
                    egui::ScrollArea::vertical()
                        .id_salt("wrap-problems")
                        .max_height(100.0)
                        .show(ui, |ui| {
                            for p in &l.problems {
                                ui.label(RichText::new(p).size(11.0).weak());
                            }
                        });
                }
            }
        }
        if let Some(i) = toggle {
            self.toggle_material(i);
        }
        if let Some(i) = hide {
            self.toggle_hidden(i);
        }
        if let Some(only) = bulk {
            let count = self.loaded.as_ref().map_or(0, |l| l.materials.len());
            self.hidden_materials = if only {
                (0..count)
                    .filter(|i| !self.canvas_materials.contains(i))
                    .collect()
            } else {
                BTreeSet::new()
            };
            self.mesh_dirty = true;
        }
        ui.add_space(4.0);

        // ---- 3D area
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let bg = blueprint::p().viewport;
        painter.rect_filled(rect, 0.0, bg);
        self.mark = None;

        if let Some((p, _)) = &self.loading {
            centered(
                &painter,
                rect,
                &format!("Loading {}…", crate::app::file_name(p)),
            );
            return action;
        }
        if let Some(e) = &self.error {
            centered(&painter, rect, &format!("Couldn't load the model:\n{e}"));
            return action;
        }
        if self.loaded.is_none() {
            let msg = match (&canvas, self.candidates.is_empty()) {
                (None, _) => "Open a texture to see it on its model.".to_string(),
                (Some(c), _) if c.path.is_none() => {
                    "Save the image inside a mod first, or Browse… for a model.".to_string()
                }
                (_, true) => {
                    "No model in this texture's mod uses it.\nBrowse… for a model.".to_string()
                }
                _ => "Choose a model above.".to_string(),
            };
            centered(&painter, rect, &msg);
            return action;
        }

        self.aspect = rect.width() / rect.height().max(1.0);
        if std::mem::take(&mut self.needs_frame) {
            self.frame_model();
        }

        // Camera input.
        if resp.dragged_by(egui::PointerButton::Primary) {
            let d = resp.drag_delta();
            self.cam.yaw -= d.x * 0.008;
            self.cam.pitch = (self.cam.pitch + d.y * 0.008).clamp(-1.55, 1.55);
        }
        if resp.dragged_by(egui::PointerButton::Secondary)
            || resp.dragged_by(egui::PointerButton::Middle)
        {
            let d = resp.drag_delta();
            let (_, r, u) = self.cam.basis();
            let k = self.cam.dist * (FOV_Y / 2.0).tan() * 2.0 / rect.height().max(1.0);
            self.cam.target = add(self.cam.target, add(scale(r, -d.x * k), scale(u, d.y * k)));
        }
        if resp.hovered() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = (-scroll * 0.0015).exp() / zoom;
            if f != 1.0 {
                self.cam.dist = (self.cam.dist * f).clamp(0.05, 5000.0);
            }
        }
        if resp.double_clicked() {
            self.frame_model();
        }

        // Canvas upload.
        let ppp = ui.ctx().pixels_per_point();
        let size_px = [
            (rect.width() * ppp).round().max(1.0) as u32,
            (rect.height() * ppp).round().max(1.0) as u32,
        ];
        let canvas_key = canvas.as_ref().map_or(0, |c| c.key);
        let mut canvas = canvas;
        let mut upload = canvas.as_mut().and_then(|c| c.pending.take());
        if canvas_key != 0
            && self.gpu_canvas.load(Ordering::Relaxed) != canvas_key
            && upload
                .as_ref()
                .is_none_or(|u| u.region != [0, 0, u.size[0], u.size[1]])
        {
            action = WrapAction::NeedFullCanvas;
            upload = None;
        }
        let vp = self.view_proj(rect.width() / rect.height().max(1.0));
        let eye = self.cam.eye();
        let cb = WrapCallback {
            mesh: self.mesh.clone(),
            canvas: upload.map(Arc::new),
            canvas_key,
            gpu_canvas: self.gpu_canvas.clone(),
            uniforms: Uniforms {
                view_proj: vp,
                eye: [eye[0], eye[1], eye[2], 1.0],
                params: [
                    self.flip_v as u8 as f32,
                    self.lit as u8 as f32,
                    self.mute_others as u8 as f32,
                    0.0,
                ],
            },
            size_px,
            clear: [bg.r(), bg.g(), bg.b()].map(|c| srgb_to_linear(c) as f64),
        };
        painter.add(egui_wgpu::Callback::new_paint_callback(rect, cb));

        // Model cursor → texture crosshair.
        let img_size = canvas.as_ref().map(|c| c.size).unwrap_or([0, 0]);
        if let Some(hp) = resp.hover_pos() {
            let (o, d) = self.ray(rect, hp);
            if let Some((_, part, v0, b)) = self.raycast(o, d) {
                if let Some(uv) = self.uv_of_hit(part, v0, b) {
                    let u = uv[0].rem_euclid(1.0);
                    let v = uv[1].rem_euclid(1.0);
                    self.mark = Some(CanvasMark {
                        px: (u * img_size[0] as f32, v * img_size[1] as f32),
                    });
                    painter.circle_stroke(hp, 5.0, Stroke::new(1.5, blueprint::p().accent));
                }
            }
        }

        // Canvas cursor → spots on the model.
        if let Some((x, y)) = canvas.as_ref().and_then(|c| c.cursor) {
            if img_size[0] > 0 && img_size[1] > 0 {
                let mut uv = [
                    (x as f32 + 0.5) / img_size[0] as f32,
                    (y as f32 + 0.5) / img_size[1] as f32,
                ];
                if self.flip_v {
                    uv[1] = 1.0 - uv[1];
                }
                if (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]) {
                    let accent = blueprint::p().accent;
                    for s in self.spots_for_uv(uv) {
                        let Some(sp) = project(&vp, s, rect) else {
                            continue;
                        };
                        // Hidden behind something? Draw it hollow.
                        let o = eye;
                        let to = sub(s, o);
                        let dist = len(to);
                        let visible = self
                            .raycast(o, norm(to))
                            .is_none_or(|h| h.0 >= dist - dist * 0.002 - 0.002);
                        if visible {
                            painter.circle_filled(sp, 4.5, accent);
                            painter.circle_stroke(sp, 6.5, Stroke::new(1.0, Color32::BLACK));
                        } else {
                            painter.circle_stroke(
                                sp,
                                4.5,
                                Stroke::new(1.5, accent.gamma_multiply(0.7)),
                            );
                        }
                    }
                }
            }
        }

        if let Some(l) = &self.loaded {
            painter.text(
                rect.left_bottom() + vec2(8.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                format!(
                    "{} triangles · drag: turn · right-drag: move · scroll: zoom",
                    l.triangles
                ),
                egui::FontId::proportional(11.0),
                blueprint::p().muted,
            );
        }
        action
    }
}

pub enum WrapAction {
    None,
    Close,
    Browse,
    Chose(PathBuf),
    /// Open the Shrink UVs window for the model shown.
    Shrink,
    /// The GPU doesn't hold this image yet; send all of it next frame.
    NeedFullCanvas,
}

fn centered(p: &egui::Painter, rect: Rect, text: &str) {
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        blueprint::p().muted,
    );
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

// ------------------------------------------------------------ finding models

fn lower_no_ext(p: &Path) -> String {
    p.with_extension("").to_string_lossy().to_lowercase()
}

/// Same texture file, ignoring `.dds`/`.tga`. Without `exact`, only the file
/// names are compared.
fn same_texture(a: &Path, b: &Path, exact: bool) -> bool {
    if exact {
        let canon = |p: &Path| {
            p.parent()
                .and_then(|d| d.canonicalize().ok())
                .map(|d| d.join(p.file_name().unwrap_or_default()))
                .unwrap_or_else(|| p.to_path_buf())
        };
        lower_no_ext(&canon(a)) == lower_no_ext(&canon(b))
    } else {
        let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
        stem(a).is_some() && stem(a) == stem(b)
    }
}

/// The `content` folder a texture sits in.
fn content_dir_of(file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .find(|a| {
            a.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("content"))
        })
        .map(Path::to_path_buf)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, budget: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, out, budget),
            Ok(_) => out.push(p),
            Err(_) => {}
        }
    }
}

/// Models in the texture's mod whose materials name the texture.
pub fn find_models(texture: &Path) -> Vec<PathBuf> {
    let Some(content) = content_dir_of(texture) else {
        return Vec::new();
    };
    let Some(stem) = texture
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
    else {
        return Vec::new();
    };
    let mut files = Vec::new();
    let mut budget = 50_000;
    walk(&content, &mut files, &mut budget);
    let ext = |p: &Path, e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    let mtls: Vec<String> = files
        .iter()
        .filter(|p| ext(p, "mtl"))
        .filter(|p| {
            std::fs::read_to_string(p)
                .map(|t| t.to_lowercase().contains(&stem))
                .unwrap_or(false)
        })
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .collect();
    if mtls.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| ext(p, "mdl"))
        .filter(|p| {
            std::fs::read_to_string(p)
                .map(|t| {
                    let t = t.to_lowercase();
                    mtls.iter().any(|m| t.contains(m.as_str()))
                })
                .unwrap_or(false)
        })
        .collect();
    out.sort();
    out
}

// ------------------------------------------------------------ loading

fn load_model(file: &Path) -> Result<Loaded, String> {
    let text =
        std::fs::read_to_string(file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
    let mdl = Mdl::parse(text).map_err(|e| format!("{}: {e}", file.display()))?;
    let cfg = crate::mods::EditorConfig::load();
    let ws = cfg.workspace(scene::mod_root_of(file).as_deref());
    let loc = ModelLocation::find(&ws, file);
    let sc: Scene = scene::build(&ws, &loc, &mdl, 0);
    if sc.parts.is_empty() {
        let mut msg = "nothing to draw in LOD 0".to_string();
        if let Some(p) = sc.problems.first() {
            msg.push_str(&format!(" ({p})"));
        }
        return Err(msg);
    }
    let mut tex_index: BTreeMap<PathBuf, usize> = BTreeMap::new();
    let mut textures = Vec::new();
    let materials = sc
        .materials
        .iter()
        .map(|m| {
            let texture = m.albedo.as_ref().and_then(|a| {
                let img = sc.textures.get(a)?;
                Some(*tex_index.entry(a.clone()).or_insert_with(|| {
                    textures.push(Arc::new((img.width, img.height, img.pixels.clone())));
                    textures.len() - 1
                }))
            });
            Material {
                name: m.path.clone(),
                albedo: m.albedo.clone(),
                mga: m.mga.clone(),
                transparent: m.transparent,
                cutout: m.cutout,
                texture,
            }
        })
        .collect();
    let triangles = sc.triangles;
    Ok(Loaded {
        model: file.to_path_buf(),
        parts: sc
            .parts
            .into_iter()
            .map(|p| Part {
                material: p.material,
                positions: p.positions,
                normals: p.normals,
                uvs: p.uvs,
            })
            .collect(),
        materials,
        textures,
        bb_min: sc.bb_min,
        bb_max: sc.bb_max,
        triangles,
        problems: sc.problems,
    })
}

// ------------------------------------------------------------ maths

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    scale(a, 1.0 / len(a).max(1e-12))
}

/// Möller–Trumbore, both sides. Returns distance and barycentric weights.
fn ray_tri(
    o: [f32; 3],
    d: [f32; 3],
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) -> Option<(f32, [f32; 3])> {
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 1e-5).then_some((t, [1.0 - u - v, u, v]))
}

/// Weights of `p` in the 2D triangle a, b, c, if it's inside.
fn barycentric_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> Option<[f32; 3]> {
    let v0 = [b[0] - a[0], b[1] - a[1]];
    let v1 = [c[0] - a[0], c[1] - a[1]];
    let v2 = [p[0] - a[0], p[1] - a[1]];
    let den = v0[0] * v1[1] - v1[0] * v0[1];
    if den.abs() < 1e-14 {
        return None;
    }
    let v = (v2[0] * v1[1] - v1[0] * v2[1]) / den;
    let w = (v0[0] * v2[1] - v2[0] * v0[1]) / den;
    let u = 1.0 - v - w;
    let eps = -1e-5;
    (u >= eps && v >= eps && w >= eps).then_some([u, v, w])
}

fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut o = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

/// Right-handed perspective with depth 0..1 (wgpu), column-major.
#[rustfmt::skip]
fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / (fovy / 2.0).tan();
    let nf = 1.0 / (near - far);
    [
        f / aspect, 0.0, 0.0, 0.0,
        0.0, f, 0.0, 0.0,
        0.0, 0.0, far * nf, -1.0,
        0.0, 0.0, near * far * nf, 0.0,
    ]
}

#[rustfmt::skip]
fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = norm(sub(target, eye));
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [
        s[0], u[0], -f[0], 0.0,
        s[1], u[1], -f[1], 0.0,
        s[2], u[2], -f[2], 0.0,
        -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0,
    ]
}

fn project(vp: &[f32; 16], p: [f32; 3], rect: Rect) -> Option<Pos2> {
    let x = vp[0] * p[0] + vp[4] * p[1] + vp[8] * p[2] + vp[12];
    let y = vp[1] * p[0] + vp[5] * p[1] + vp[9] * p[2] + vp[13];
    let w = vp[3] * p[0] + vp[7] * p[1] + vp[11] * p[2] + vp[15];
    if w <= 1e-6 {
        return None;
    }
    let (nx, ny) = (x / w, y / w);
    let s = pos2(
        rect.center().x + nx * rect.width() / 2.0,
        rect.center().y - ny * rect.height() / 2.0,
    );
    rect.contains(s).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_triangle_and_gives_weights() {
        let (t, w) = ray_tri(
            [0.25, 0.25, 5.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        )
        .unwrap();
        assert!((t - 5.0).abs() < 1e-5);
        assert!((w[0] - 0.5).abs() < 1e-5 && (w[1] - 0.25).abs() < 1e-5);
        assert!(
            ray_tri(
                [2.0, 2.0, 5.0],
                [0.0, 0.0, -1.0],
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0]
            )
            .is_none()
        );
    }

    #[test]
    fn uv_inside_triangle() {
        let w = barycentric_2d([0.25, 0.25], [0.0, 0.0], [1.0, 0.0], [0.0, 1.0]).unwrap();
        assert!((w[0] - 0.5).abs() < 1e-5);
        assert!(barycentric_2d([0.9, 0.9], [0.0, 0.0], [1.0, 0.0], [0.0, 1.0]).is_none());
    }

    #[test]
    fn projection_puts_target_in_the_middle() {
        let vp = mul(
            &perspective(FOV_Y, 1.0, 0.1, 100.0),
            &look_at([10.0, 0.0, 0.0], [0.0; 3], [0.0, 0.0, 1.0]),
        );
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0));
        let p = project(&vp, [0.0; 3], rect).unwrap();
        assert!((p.x - 100.0).abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3);
        // +Z is up on screen.
        assert!(project(&vp, [0.0, 0.0, 1.0], rect).unwrap().y < 100.0);
    }

    #[test]
    fn finds_models_that_use_a_texture() {
        let dir = std::env::temp_dir().join(format!("malen-wrap-{}", std::process::id()));
        let c = dir.join("content");
        std::fs::create_dir_all(c.join("res/textures/v")).unwrap();
        std::fs::create_dir_all(c.join("res/models/material/v")).unwrap();
        std::fs::create_dir_all(c.join("res/models/model/v")).unwrap();
        std::fs::write(c.join("res/textures/v/body_alb.dds"), b"x").unwrap();
        std::fs::write(
            c.join("res/models/material/v/body.mtl"),
            "map_albedo = { fileName = \"v/body_alb.dds\" }",
        )
        .unwrap();
        std::fs::write(c.join("res/models/material/v/other.mtl"), "x").unwrap();
        std::fs::write(
            c.join("res/models/model/v/a.mdl"),
            "materials = { \"v/body.mtl\" }",
        )
        .unwrap();
        std::fs::write(
            c.join("res/models/model/v/b.mdl"),
            "materials = { \"v/other.mtl\" }",
        )
        .unwrap();
        let found = find_models(&c.join("res/textures/v/body_alb.dds"));
        assert_eq!(found, vec![c.join("res/models/model/v/a.mdl")]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
