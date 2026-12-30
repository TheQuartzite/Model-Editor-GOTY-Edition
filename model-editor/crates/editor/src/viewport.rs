//! The 3D preview: the whole model put together (every node of one LOD, moved into
//! place, with each part's material and base-colour texture), drawn with OpenGL
//! inside the egui window.
//!
//! Loading happens on a background thread so a big model doesn't freeze the
//! window. Files are watched: when a texture, material, mesh or the model itself is
//! saved, the preview reloads and keeps the camera where it was.
//!
//! Mouse: left-drag orbits, Ctrl + left-drag moves the sun, right- or
//! middle-drag pans, the wheel zooms, double-click frames the model again. While
//! the Pan well window is open, a click places the well and its outline drags.
//!
//! A freshly opened model plays a short build-up: its wireframe sweeps in, then
//! the surfaces sweep over it. Labels (`labelList`) are drawn with sample text,
//! and `lightSourceList` lights shine on the model and a ground plane.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Color32, RichText};
use eframe::egui_glow;
use eframe::glow::{self, HasContext};

use crate::{memory, surroundings, theme};
use tpf3_formats::budget::{self, LodCost};
use tpf3_formats::lights::{Aim, Shown, ShownFace};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mtl::Mtl;
use tpf3_formats::panwell::{DrawnPart, Well};
use tpf3_formats::scene::{
    self, ConsistCar, Label, LightKind, LightShape, MaterialLook, ModelLocation, Scene,
};
use tpf3_formats::texture::{Compressed, GpuFormats, Rgba};
use tpf3_formats::workspace::Workspace;

use crate::decals::{self, DecalTool};
use crate::flare::{self, Batches, Blend, Flare, Outcome, Run};
use crate::icons::{self, Family, IconKind};
use crate::placer::{self, Placer};
use crate::splice_fx;
use crate::view::{self, ViewMode, ViewSettings};

/// What the tree has selected, so matching parts can be lit up.
#[derive(Clone, PartialEq)]
pub enum Highlight {
    None,
    Mesh(String),
    Material(String),
}

/// Where a click landed on the model.
#[derive(Clone, Copy, Debug)]
pub struct Pick {
    /// Index into [`Scene::parts`].
    pub part: usize,
    /// Triangle within that part.
    pub triangle: usize,
    pub point: [f32; 3],
    /// Unit normal of the surface, towards the camera.
    pub normal: [f32; 3],
    /// Shift or Ctrl was held: add to what's picked.
    pub add: bool,
}

/// Triangles drawn over the model in one colour: what's picked, or a part about
/// to be added. Where something is in front they show through faintly.
pub struct Extra {
    pub triangles: Vec<[f32; 3]>,
    pub color: Color32,
    pub alpha: f32,
}

struct Camera {
    target: [f32; 3],
    yaw: f32,
    pitch: f32,
    distance: f32,
}

impl Camera {
    fn framing(sc: &Scene) -> Camera {
        let c = (0..3).map(|k| (sc.bb_min[k] + sc.bb_max[k]) * 0.5);
        let target: Vec<f32> = c.collect();
        let r = (0..3)
            .map(|k| (sc.bb_max[k] - sc.bb_min[k]).powi(2))
            .sum::<f32>()
            .sqrt()
            .max(0.5)
            * 0.5;
        Camera {
            target: [target[0], target[1], target[2]],
            // Three-quarter view from the front-left, like a store screenshot.
            yaw: 0.7,
            pitch: 0.3,
            distance: r * 2.6,
        }
    }

    fn eye(&self) -> [f32; 3] {
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        [
            self.target[0] + self.distance * cp * self.yaw.cos(),
            self.target[1] + self.distance * cp * self.yaw.sin(),
            self.target[2] + self.distance * sp,
        ]
    }
}

/// Summary of the loaded scene that the UI needs (the geometry lives on the GPU).
struct Loaded {
    lod: usize,
    lod_count: usize,
    triangles: usize,
    parts: usize,
    size: [f32; 3],
    costs: Vec<LodCost>,
    problems: Vec<String>,
    watched: Vec<(PathBuf, Option<std::time::SystemTime>)>,
}

/// A part's vertex data, interleaved off the UI thread so that handing it to the
/// GPU is all that's left.
struct Prepared {
    /// position, normal, uv per vertex.
    verts: Vec<f32>,
    /// The Normals overlay lines, in the same layout. Empty unless they are shown.
    normal_lines: Vec<f32>,
    /// The Tangents overlay lines, in the same layout. Empty unless they are shown.
    tangent_lines: Vec<f32>,
    centre: [f32; 3],
}

/// What the preview shows: one model, or a multiple unit's cars in a row.
#[derive(Clone)]
enum Source {
    Model(Workspace, ModelLocation, Mdl),
    Unit(Workspace, Vec<ConsistCar>),
}

struct Job {
    rx: Receiver<Result<(Scene, Vec<Prepared>), String>>,
    keep_camera: bool,
}

pub struct Viewport {
    gl: Option<Arc<glow::Context>>,
    renderer: Option<Arc<Mutex<Renderer>>>,
    renderer_error: Option<String>,
    source: Option<Source>,
    lod: usize,
    camera: Option<Camera>,
    loaded: Option<Loaded>,
    job: Option<Job>,
    load_error: Option<String>,
    flip_v: bool,
    show_grid: bool,
    show_problems: bool,
    last_poll: f64,
    /// The loaded scene without its geometry (that's on the GPU): nodes and
    /// animations, for posing.
    anim_scene: Option<Scene>,
    anim: AnimState,
    lights: LightSwitches,
    view: ViewSettings,
    /// Anti-aliasing as the window was opened with.
    started: u16,
    options_open: bool,
    options_tab: usize,
    /// When the load animation started (egui time), and whether one is due on
    /// the next frame.
    intro: Option<f64>,
    intro_pending: bool,
    /// When the model is all there, which is when its name plate appears, and
    /// whether that is to be worked out on the next frame.
    arrived: Option<f64>,
    arrive_pending: bool,
    /// What the name plate says.
    pub plate: Option<NamePlate>,
    /// Ctrl + left-drag is moving the sun.
    sun_drag: bool,
    /// The light effect round the model while it is validated. It starts with
    /// the first frame drawn after it was asked for.
    flare: Option<Run>,
    flare_due: bool,
    /// The Model Splicer's effect for what it just did.
    splice_effect: Option<splice_fx::Playing>,
    /// Meshes (by path as the model writes it) left out of the preview.
    pub hidden: std::collections::HashSet<String>,
    /// The cblend/dirt/rust maps of the loaded scene are on the GPU.
    wear_loaded: bool,
    /// Which overlay lines the last load was asked to make: normals, tangents.
    lines_made: [bool; 2],
    /// A material being edited: file, unsaved text and how that looks.
    material: Option<(PathBuf, String, MaterialLook)>,
    /// The demo texts the labels on the GPU were drawn with (None: redraw).
    labels_drawn: Option<crate::labels::LabelTexts>,
    /// The in-game icons window.
    icons: IconsUi,
    /// The Decals tool, when its panel is open.
    pub decal_tool: Option<DecalTool>,
    /// Why icons can't be saved beside this model (game or Mod Hub files), if so.
    pub icons_read_only: Option<String>,
    /// The number of the label that was just clicked, for the app to open.
    pub clicked_label: Option<usize>,
    /// The Pan well window's outline, while that window is open.
    pub well: Option<WellOutline>,
    /// What the mouse did to it, for the window to act on.
    pub well_input: Option<WellInput>,
    well_drag: Option<WellHandle>,
    well_preview: Option<WellPreview>,
    /// The Model Splicer's box, while that panel is open, and what the mouse did
    /// to it: which handle, and how far along its way (metres).
    pub splice: Option<SpliceBox>,
    pub splice_input: Option<(usize, f64)>,
    /// The handle being dragged, and where along its way it was taken hold of.
    splice_drag: Option<(usize, f64)>,
    /// Marks and handles of a tool that places things (see [`crate::placer`]).
    pub placer: Option<Placer>,
    /// The model's own labels, while others are shown.
    own_labels: Option<Vec<Label>>,
    /// The last frame's view, to find what's under the mouse.
    last_view_proj: Option<[f32; 16]>,
    /// Clicks pick a spot on the model (into `picked`) while this is on.
    pub picking: bool,
    pub picked: Option<Pick>,
    /// Goes up each time a scene is loaded.
    pub loads: u64,
    /// Emitters of the open Particles tab, drawn over the model.
    pub emitters: Vec<view::EmitterMark>,
    /// What is new about the Labels row, while it is marked, and whether the row
    /// has been used since.
    /// Shown instead of a playing animation.
    pub lean: Option<LeanPreview>,
    /// The Lights panel's lights, shown instead of the model's own.
    lit: Option<LitPreview>,
    pub labels_news: Option<theme::News>,
    pub labels_used: bool,
}

/// What the Pan well window shows in the 3D view.
#[derive(Clone, Copy)]
pub struct WellOutline {
    pub well: Well,
    pub roof_z: f64,
    pub floor_z: f64,
    /// The well can be cut as it is.
    pub ok: bool,
}

/// A box in the 3D view with handles that each slide along one line.
pub struct SpliceBox {
    /// From the box's own space into the model's.
    pub place: [f64; 16],
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub ok: bool,
    pub handles: Vec<Handle>,
}

pub struct Handle {
    pub at: [f64; 3],
    /// Which way it slides (a unit vector).
    pub dir: [f64; 3],
    /// Drawn as an arrow from here; as a square if there's none.
    pub from: Option<[f64; 3]>,
}

/// The mouse did something to the well in the 3D view.
pub enum WellInput {
    /// A click on the view: a ray from the eye through that point.
    Pick([f64; 3], [f64; 3]),
    /// The outline was dragged to this.
    Drag(Well),
}

/// Changed geometry to show instead of the loaded one, by node and sub-mesh.
pub struct WellPreview {
    pub lod: usize,
    pub parts: Vec<(usize, usize, DrawnPart)>,
    /// The well itself with its colour and metal/gloss/AO textures, when it has
    /// a material of its own.
    pub own: Option<(DrawnPart, Rgba, Rgba)>,
}

/// Parts of the loaded model leaning over, for the Tilt panel.
pub struct LeanPreview {
    /// Per node of the shown LOD: where it goes from rest.
    pub nodes: Vec<[f32; 16]>,
}

/// The lights of the open Lights panel, with changes that aren't saved.
pub struct LitPreview {
    pub shown: Shown,
    /// Materials by the path the model writes, and whether interior lights reach them.
    pub inside: std::collections::HashMap<String, bool>,
}

/// Which part of the outline is being dragged.
#[derive(Clone, Copy, PartialEq)]
enum WellHandle {
    /// All of it, held at this offset from the centre.
    Move([f64; 2]),
    /// One edge: 0 to 3 for -x, +x, -y, +y.
    Edge(usize),
}

/// Draw calls and triangles of every LOD, and what they mean.
fn costs_table(ui: &mut egui::Ui, costs: &[LodCost]) {
    egui::Grid::new("lod-costs").num_columns(3).show(ui, |ui| {
        for head in ["", "Draw calls", "Triangles"] {
            ui.strong(head);
        }
        ui.end_row();
        for (i, c) in costs.iter().enumerate() {
            ui.label(format!("LOD {i}"));
            ui.label(budget::thousands(c.draw_calls));
            let missing = if c.unread > 0 { " or more" } else { "" };
            ui.label(format!("{}{missing}", budget::thousands(c.triangles)));
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    ui.set_max_width(320.0);
    ui.label("Every different pair of mesh part and material is one draw call. Skinned meshes and sorted materials take one for each copy. The wiki allows many in LOD 0, and wants about 1 in the last LOD.");
}

/// The plate in the preview's corner: the open model and how its mod validated.
pub struct NamePlate {
    pub title: String,
    pub detail: String,
    pub result: Option<(String, Color32)>,
    /// Goes up with every validation, so the result can stamp on.
    pub validated: u64,
}

/// Pictures to draw off screen on the next paint, for the icons.
struct IconRequest {
    shots: Vec<(IconKind, u32, u32, Frame)>,
    /// Recolour masks to put on the GPU first.
    textures: Vec<(PathBuf, Rgba)>,
}

type IconSlot = Arc<Mutex<Option<Result<Vec<(IconKind, Rgba)>, String>>>>;

/// State of the Icons window.
struct IconsUi {
    open: bool,
    /// Indexed like [`IconKind::ALL`].
    want: [bool; 5],
    /// Waiting for the GPU to draw them.
    request: Option<IconRequest>,
    pending: Option<IconSlot>,
    /// What the last run wrote: thumbnail, file, size.
    written: Vec<(IconKind, egui::TextureHandle, PathBuf, [u32; 2])>,
    notes: Vec<String>,
    error: Option<String>,
}

/// Seconds the load animation takes: wireframe sweep, then surface sweep.
const INTRO_WIRE: f64 = 0.7;
const INTRO_SOLID_START: f64 = 0.45;
const INTRO_SOLID: f64 = 0.85;
/// How much brighter icons are lit than the preview, to match the official
/// editor's pictures.
const ICON_EXPOSURE: f32 = 1.35;
/// Most lights the shader takes at once.
const MAX_LAMPS: usize = 16;

/// What the Numbers checkbox does, in the Labels row and in Options.
pub const NUMBERS_HINT: &str = "Highlight every label and show its number: its place in the .mdl's labelList, counted from 1 as Validate and the All values tab do (so ones of type NONE count, though they aren't drawn). Faint ones face away from you. Click a number to change that label.";

fn ease(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    // Ease out cubic: fast in, soft landing.
    (1.0 - (1.0 - t).powi(3)) as f32
}

/// How long the ring takes to pass, in seconds.
const RING: f64 = 0.6;

/// The ring that passes behind a model once it has loaded, `t` (0 to 1) of the
/// way through, facing the camera: a circle with a dashed one round it, four
/// markers, and faint rays. Position and colour per vertex, as triangles.
fn ring_mesh(cam: &Camera, fov: f32, t: f32) -> Vec<f32> {
    let half = cam.distance * (fov.clamp(10.0, 120.0).to_radians() * 0.5).tan();
    let e = theme::ease_out(t);
    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();
    let right = [-sy, cy, 0.0];
    let up = [-sp * cy, -sp * sy, cp];
    let a = theme::p().accent;
    let accent = [a.r(), a.g(), a.b()].map(|x| x as f32 / 255.0);
    let mut out = Vec::new();
    // A point `r` half-heights from the middle at `angle`, `glow` bright.
    let mut point = |r: f32, angle: f32, off: [f32; 2], glow: f32| {
        let (s, c) = angle.sin_cos();
        let (x, y) = ((r * c + off[0]) * half, (r * s + off[1]) * half);
        for k in 0..3 {
            out.push(cam.target[k] + right[k] * x + up[k] * y);
        }
        out.extend(accent.map(|c| c * glow));
        out.extend([0.0, 0.0]);
    };
    let radius = 0.15 + 1.15 * e;
    let turn = 0.4 * e;
    let glow = (1.0 - t).powf(0.6) * (t * 8.0).min(1.0);
    let tau = std::f32::consts::TAU;
    let mut arc = |r0: f32, r1: f32, a0: f32, a1: f32, off: [f32; 2], g0: f32, g1: f32| {
        for (r, a, g) in [
            (r0, a0, g0),
            (r1, a0, g1),
            (r1, a1, g1),
            (r0, a0, g0),
            (r1, a1, g1),
            (r0, a1, g0),
        ] {
            point(r, a, off, g);
        }
    };
    const STEPS: usize = 96;
    for i in 0..STEPS {
        let a0 = turn + tau * i as f32 / STEPS as f32;
        let a1 = turn + tau * (i + 1) as f32 / STEPS as f32;
        arc(radius, radius + 0.008, a0, a1, [0.0; 2], glow, glow);
        if i % 2 == 0 {
            arc(
                radius * 1.07,
                radius * 1.07 + 0.004,
                a0,
                a1,
                [0.0; 2],
                glow * 0.7,
                glow * 0.7,
            );
        }
    }
    for (i, size) in [0.022, 0.016, 0.022, 0.014].into_iter().enumerate() {
        let (s, c) = (turn + 0.7 + tau * i as f32 / 4.0).sin_cos();
        let off = [c * (radius + 0.004), s * (radius + 0.004)];
        for k in 0..16 {
            let (a0, a1) = (tau * k as f32 / 16.0, tau * (k + 1) as f32 / 16.0);
            arc(0.0, size, a0, a1, off, glow, glow);
        }
    }
    let ray = 0.22 * (1.0 - t).powi(2) * (t * 8.0).min(1.0);
    for i in 0..9 {
        let mid = tau * i as f32 / 9.0 + 0.2 * e + 0.13 * (i * i % 5) as f32;
        let w = 0.045 + 0.02 * (i % 3) as f32;
        arc(0.0, 1.1, mid - w, mid + w, [0.0; 2], ray, 0.0);
    }
    out
}

/// What the animation controls are set to.
struct AnimState {
    /// The event being shown (`open_doors_left`, …); `None` shows the model at rest.
    event: Option<String>,
    /// Milliseconds into the animation.
    time: f64,
    playing: bool,
    looping: bool,
    last_frame: f64,
}

impl Viewport {
    pub fn new(gl: Option<Arc<glow::Context>>) -> Self {
        surroundings::prepare();
        let (renderer, renderer_error) = match &gl {
            Some(gl) => match Renderer::new(gl) {
                Ok(r) => (Some(Arc::new(Mutex::new(r))), None),
                Err(e) => {
                    crashlog::action(format!("3D preview: renderer failed: {e}"));
                    (None, Some(e))
                }
            },
            None => (None, Some("this window has no OpenGL context".into())),
        };
        Viewport {
            gl,
            renderer,
            renderer_error,
            source: None,
            lod: 0,
            camera: None,
            loaded: None,
            job: None,
            load_error: None,
            flip_v: false,
            show_grid: true,
            show_problems: false,
            last_poll: 0.0,
            anim_scene: None,
            wear_loaded: false,
            lines_made: [false; 2],
            material: None,
            anim: AnimState {
                event: None,
                time: 0.0,
                playing: false,
                looping: true,
                last_frame: 0.0,
            },
            lights: LightSwitches {
                night: false,
                on: [true; 6],
                blink_lit: true,
            },
            view: ViewSettings::load(),
            started: ViewSettings::load().anti_aliasing,
            options_open: false,
            options_tab: 0,
            intro: None,
            intro_pending: false,
            arrived: None,
            arrive_pending: false,
            plate: None,
            sun_drag: false,
            flare: None,
            flare_due: false,
            splice_effect: None,
            hidden: Default::default(),
            labels_drawn: None,
            clicked_label: None,
            icons: IconsUi {
                open: false,
                want: [true; 5],
                request: None,
                pending: None,
                written: Vec::new(),
                notes: Vec::new(),
                error: None,
            },
            decal_tool: None,
            icons_read_only: None,
            well: None,
            well_input: None,
            well_drag: None,
            well_preview: None,
            splice: None,
            splice_input: None,
            splice_drag: None,
            placer: None,
            own_labels: None,
            last_view_proj: None,
            picking: false,
            picked: None,
            loads: 0,
            emitters: Vec::new(),
            lean: None,
            lit: None,
            labels_news: None,
            labels_used: false,
        }
    }

    /// The loaded scene (its textures and normals live on the GPU only).
    pub fn scene(&self) -> Option<&Scene> {
        self.anim_scene.as_ref().filter(|_| self.job.is_none())
    }

    /// Show these labels instead of the model's own, or (`None`) those again.
    pub fn show_labels(&mut self, labels: Option<Vec<Label>>) {
        let Some(sc) = &mut self.anim_scene else {
            return;
        };
        let new = match labels {
            Some(l) => {
                let own = std::mem::replace(&mut sc.labels, l);
                self.own_labels.get_or_insert(own);
                true
            }
            None => self.own_labels.take().map(|l| sc.labels = l).is_some(),
        };
        if new {
            self.labels_drawn = None;
        }
    }

    /// Metres that look a fifth as high as the view, that far from the eye.
    pub fn reach_at(&self, p: [f64; 3]) -> f64 {
        let Some(cam) = &self.camera else { return 1.0 };
        let eye = cam.eye().map(f64::from);
        let d = (0..3).map(|k| (eye[k] - p[k]).powi(2)).sum::<f64>().sqrt();
        d * f64::from(self.view.fov.to_radians() * 0.5).tan() * 0.4
    }

    /// Draw these over the model, instead of the ones before.
    pub fn set_extras(&mut self, extras: &[Extra]) {
        if let (Some(r), Some(gl)) = (&self.renderer, &self.gl) {
            if let Err(e) = r.lock().unwrap().set_extras(gl, extras) {
                crashlog::action(format!("3D preview: highlight: {e}"));
            }
        }
    }

    /// The nearest surface under `pos` in the view.
    fn pick(
        &self,
        view_proj: &[f32; 16],
        rect: egui::Rect,
        pos: egui::Pos2,
        eye: [f32; 3],
        add: bool,
    ) -> Option<Pick> {
        let sc = self.anim_scene.as_ref()?;
        let inv = scene::invert(&view_proj.map(f64::from))?;
        let x = f64::from((pos.x - rect.left()) / rect.width() * 2.0 - 1.0);
        let y = f64::from(1.0 - (pos.y - rect.top()) / rect.height() * 2.0);
        // A point well inside the view, on the line from the eye through the click.
        let p: Vec<f64> = (0..4)
            .map(|r| inv[r] * x + inv[4 + r] * y + inv[8 + r] * 0.5 + inv[12 + r])
            .collect();
        let far = [0, 1, 2].map(|k| (p[k] / p[3]) as f32);
        let dir = [0, 1, 2].map(|k| far[k] - eye[k]);
        let (part, triangle, t) = sc
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !self.hidden.contains(&p.mesh_path))
            .filter_map(|(i, p)| {
                let (tri, t) = nearest_hit(eye, dir, &p.positions)?;
                Some((i, tri, t))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let v = &sc.parts[part].positions[triangle * 3..triangle * 3 + 3];
        let mut normal = face_normal(v[0], v[1], v[2]);
        if (0..3).map(|k| normal[k] * dir[k]).sum::<f32>() > 0.0 {
            normal = normal.map(|v| -v);
        }
        Some(Pick {
            part,
            triangle,
            point: [0, 1, 2].map(|k| eye[k] + dir[k] * t),
            normal,
            add,
        })
    }

    /// Show a new model (resets LOD and camera).
    ///
    /// The model that's already shown, opened again after an edit, keeps its LOD,
    /// hidden parts and camera.
    pub fn set_model(&mut self, ws: Workspace, file: PathBuf, mdl: Option<Mdl>) {
        let same = matches!(&self.source, Some(Source::Model(_, l, _)) if l.file == file);
        let camera = self.camera.take().filter(|_| same);
        self.clear();
        let Some(mdl) = mdl else {
            self.hidden.clear();
            return;
        };
        let loc = ModelLocation::find(&ws, &file);
        if !same {
            self.hidden.clear();
            self.lod = 0;
            self.splice_effect = None;
        }
        self.lod = self.lod.min(mdl.lods().len().saturating_sub(1));
        self.source = Some(Source::Model(ws, loc, mdl));
        self.camera = camera;
        self.start_load(self.camera.is_some());
    }

    /// Show a multiple unit: its cars one behind the other, front car first.
    /// `keep_camera` keeps the view when only the unit's order or cars changed.
    pub fn set_consist(&mut self, ws: Workspace, cars: Vec<ConsistCar>, keep_camera: bool) {
        if !keep_camera {
            self.clear();
            self.hidden.clear();
            self.lod = 0;
        }
        if cars.is_empty() {
            self.clear();
            return;
        }
        self.source = Some(Source::Unit(ws, cars));
        self.start_load(keep_camera && self.camera.is_some());
    }

    pub fn clear(&mut self) {
        self.icons.written.clear();
        self.icons.notes.clear();
        self.icons.error = None;
        self.icons.request = None;
        self.source = None;
        self.loaded = None;
        self.anim_scene = None;
        self.anim.event = None;
        self.anim.playing = false;
        self.camera = None;
        self.job = None;
        self.load_error = None;
        if let (Some(r), Some(gl)) = (&self.renderer, &self.gl) {
            r.lock().unwrap().clear(gl);
        }
    }

    /// The LOD on screen, once it has loaded.
    pub fn shown_lod(&self) -> Option<usize> {
        self.loaded.as_ref().map(|l| l.lod)
    }

    /// Turn the camera to look down at something `size` metres across.
    pub fn look_down_at(&mut self, target: [f64; 3], size: f64) {
        self.camera = Some(Camera {
            target: target.map(|v| v as f32),
            yaw: 0.6,
            pitch: 0.75,
            distance: (size as f32 * 2.8).max(1.0),
        });
        self.intro = None;
        self.intro_pending = false;
    }

    /// Turn the camera to something `size` metres across: straight from the side, or
    /// a little from the front and above.
    pub fn look_at(&mut self, target: [f64; 3], size: f64, from_side: bool) {
        let (yaw, pitch) = if from_side {
            (std::f32::consts::FRAC_PI_2, 0.03)
        } else {
            (1.1, 0.25)
        };
        self.camera = Some(Camera {
            target: target.map(|v| v as f32),
            yaw,
            pitch,
            distance: (size as f32 * 1.5).max(1.0),
        });
        self.intro = None;
        self.intro_pending = false;
    }

    /// How far the model is from a point along a direction, without the parts whose node
    /// is called `skip` or starts with that and `_`.
    pub fn depth_along(&self, from: [f64; 3], dir: [f64; 3], skip: Option<&str>) -> Option<f64> {
        let sc = self.anim_scene.as_ref()?;
        let (o, d) = (from.map(|v| v as f32), dir.map(|v| v as f32));
        let skipped = |node: usize| {
            let name = sc
                .nodes
                .get(node)
                .map(|n| tpf3_formats::parts::leaf(&n.path));
            let rest = name.zip(skip).and_then(|(n, s)| n.strip_prefix(s));
            rest.is_some_and(|r| r.is_empty() || r.starts_with('_'))
        };
        sc.parts
            .iter()
            .filter(|p| !self.hidden.contains(&p.mesh_path) && !skipped(p.node))
            .filter_map(|p| nearest_hit(o, d, &p.positions))
            .map(|(_, t)| f64::from(t))
            .min_by(f64::total_cmp)
    }

    /// Turn the camera to look at something that faces `aim`, a little from one side.
    pub fn look_along(&mut self, target: [f64; 3], aim: Aim, size: f64) {
        self.camera = Some(Camera {
            target: target.map(|v| v as f32),
            yaw: (aim.turn as f32 + 25.0).to_radians(),
            pitch: (aim.tilt as f32 + 12.0).to_radians().clamp(-1.5, 1.5),
            distance: (size as f32 * 1.8).max(0.6),
        });
        self.intro = None;
        self.intro_pending = false;
    }

    /// Turn the camera to the front of the vehicle, a little to one side.
    pub fn look_at_front(&mut self) {
        let Some(l) = &self.loaded else { return };
        let [length, width, height] = l.size;
        self.camera = Some(Camera {
            target: [length * 0.35, 0.0, height * 0.45],
            yaw: 0.22,
            pitch: 0.12,
            distance: width.max(height) * 2.1,
        });
        self.intro = None;
        self.intro_pending = false;
    }

    /// Show these lights instead of the model's own, or (`None`) its own again.
    pub fn set_lights(&mut self, lit: Option<LitPreview>) {
        if lit.is_none() && self.lit.is_none() {
            return;
        }
        self.lit = lit;
        if let (Some(r), Some(gl)) = (&self.renderer, &self.gl) {
            let faces = self.lit.as_ref().map_or(&[][..], |l| &l.shown.faces);
            if let Err(e) = r.lock().unwrap().set_lamps(gl, faces) {
                crashlog::action(format!("3D preview: lights: {e}"));
            }
        }
    }

    /// Whether the scene is darkened.
    pub fn night(&mut self) -> &mut bool {
        &mut self.lights.night
    }

    /// The box round what's loaded.
    pub fn bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        let sc = self.scene()?;
        Some((sc.bb_min.map(f64::from), sc.bb_max.map(f64::from)))
    }

    /// Show a well in the loaded model, or (`None`) the model as it is.
    pub fn set_well_preview(&mut self, preview: Option<WellPreview>) {
        if preview.is_none() && self.well_preview.is_none() {
            return;
        }
        self.well_preview = preview;
        self.apply_well_preview();
    }

    fn apply_well_preview(&mut self) {
        let (Some(r), Some(gl), Some(sc)) = (&self.renderer, &self.gl, &self.anim_scene) else {
            return;
        };
        let p = self.well_preview.as_ref().filter(|p| p.lod == sc.lod);
        if let Err(e) = r.lock().unwrap().show_well(gl, sc, p) {
            crashlog::action(format!("3D preview: pan well: {e}"));
        }
    }

    /// Mouse on the well outline. Returns true while it has the mouse.
    fn well_mouse(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response) -> bool {
        let (Some(o), Some(vp)) = (self.well, self.last_view_proj) else {
            self.well_drag = None;
            return false;
        };
        if response.drag_started_by(egui::PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin());
            self.well_drag = from.and_then(|pos| {
                let edge = well_handles(&o).iter().position(|h| {
                    project(&vp, *h, rect)
                        .is_some_and(|s| s.distance(pos) < theme::touch::reach(12.0))
                });
                if let Some(i) = edge {
                    return Some(WellHandle::Edge(i));
                }
                let p = on_level(&vp, rect, pos, o.roof_z)?;
                let d = [p[0] - o.well.x, p[1] - o.well.y];
                (d[0].abs() < o.well.length / 2.0 && d[1].abs() < o.well.width / 2.0)
                    .then_some(WellHandle::Move(d))
            });
        }
        if let Some(h) = self.well_drag {
            let at = response
                .interact_pointer_pos()
                .and_then(|pos| on_level(&vp, rect, pos, o.roof_z));
            if let Some(p) = at {
                let mut w = o.well;
                // Whole centimetres, so the numbers in the window stay readable.
                let cm = |v: f64| (v * 100.0).round() / 100.0;
                match h {
                    WellHandle::Move(d) => {
                        w.x = cm(p[0] - d[0]);
                        w.y = cm(p[1] - d[1]);
                        // The middle of the vehicle holds on to it a little.
                        if w.y.abs() < 0.05 {
                            w.y = 0.0;
                        }
                    }
                    WellHandle::Edge(i) => {
                        let (lo, hi) = (w.lo(), w.hi());
                        let k = i / 2;
                        let still = if i % 2 == 0 { hi[k] } else { lo[k] };
                        let size = cm((p[k] - still).abs()).max(0.1);
                        // Across the vehicle both edges move, so it stays centred.
                        if k == 0 {
                            w.length = size;
                            let half = size / if i % 2 == 0 { -2.0 } else { 2.0 };
                            w.x = ((still + half) * 1000.0).round() / 1000.0;
                        } else {
                            w.width = cm((p[1] - w.y).abs() * 2.0).max(0.1);
                        }
                    }
                }
                if w != o.well {
                    self.well_input = Some(WellInput::Drag(w));
                }
            }
            if response.drag_stopped() || !response.dragged() {
                self.well_drag = None;
            }
            return true;
        }
        if response.clicked() {
            if let Some((from, dir)) = response
                .interact_pointer_pos()
                .and_then(|pos| ray(&vp, rect, pos))
            {
                self.well_input = Some(WellInput::Pick(from, dir));
            }
        }
        false
    }

    /// The well's outline, floor and handles, drawn over the 3D view.
    fn draw_well(&self, ui: &egui::Ui, rect: egui::Rect, vp: &[f32; 16]) {
        let Some(o) = &self.well else { return };
        let (lo, hi) = (o.well.lo(), o.well.hi());
        let colour = if o.ok {
            theme::p().accent
        } else {
            theme::p().warn
        };
        let corner = |i: usize, z: f64| {
            let c = [
                [lo[0], lo[1]],
                [hi[0], lo[1]],
                [hi[0], hi[1]],
                [lo[0], hi[1]],
            ][i % 4];
            project(vp, [c[0] as f32, c[1] as f32, z as f32], rect)
        };
        let painter = ui.painter_at(rect);
        let line = |a: Option<egui::Pos2>, b: Option<egui::Pos2>, w: f32, c: Color32| {
            if let (Some(a), Some(b)) = (a, b) {
                painter.line_segment([a, b], egui::Stroke::new(w, c));
            }
        };
        for i in 0..4 {
            line(corner(i, o.roof_z), corner(i + 1, o.roof_z), 2.0, colour);
            let faint = colour.gamma_multiply(0.45);
            line(corner(i, o.floor_z), corner(i + 1, o.floor_z), 1.0, faint);
            line(corner(i, o.roof_z), corner(i, o.floor_z), 1.0, faint);
        }
        let mouse = ui.input(|i| i.pointer.hover_pos());
        for (i, h) in well_handles(o).iter().enumerate() {
            let Some(p) = project(vp, *h, rect) else {
                continue;
            };
            let hot = self.well_drag == Some(WellHandle::Edge(i))
                || (self.well_drag.is_none() && mouse.is_some_and(|m| m.distance(p) < 12.0));
            let r =
                egui::Rect::from_center_size(p, egui::Vec2::splat(if hot { 13.0 } else { 9.0 }));
            painter.rect_filled(r, 1.0, if hot { theme::p().text } else { colour });
            painter.rect_stroke(
                r,
                1.0,
                egui::Stroke::new(1.0, theme::p().viewport),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// Mouse on the splicer's handles. Returns true while it has the mouse.
    fn splice_mouse(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response) -> bool {
        let (Some(b), Some(vp)) = (&self.splice, self.last_view_proj) else {
            self.splice_drag = None;
            return false;
        };
        // How far along a handle's way the mouse points.
        let along = |h: &Handle, pos: egui::Pos2| {
            let (from, dir) = ray(&vp, rect, pos)?;
            along_line(h.at, h.dir, from, dir)
        };
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.splice_drag = ui.input(|i| i.pointer.press_origin()).and_then(|pos| {
                let i = nearest_handle(&b.handles, &vp, rect, pos)?;
                Some((i, along(&b.handles[i], pos)?))
            });
        }
        let Some((i, start)) = self.splice_drag else {
            return false;
        };
        let moved = b
            .handles
            .get(i)
            .zip(response.interact_pointer_pos())
            .and_then(|(h, pos)| along(h, pos))
            .map(|t| t - start)
            .filter(|t| t.abs() > 1e-4 && t.abs() < 500.0);
        if let Some(t) = moved {
            self.splice_input = Some((i, t));
            ui.ctx().request_repaint();
        }
        if response.drag_stopped() || !response.dragged() {
            self.splice_drag = None;
        }
        true
    }

    /// Mouse on the marks and handles of a tool that places things. Returns true
    /// while they have the mouse.
    fn placer_mouse(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response) -> bool {
        // Ctrl is for moving the sun.
        let ctrl = ui.input(|i| i.modifiers.ctrl);
        let Some(mut p) = self
            .placer
            .take_if(|p| p.is_dragging() || !(ctrl || self.sun_drag))
        else {
            return false;
        };
        let mut has = false;
        if let (Some(vp), Some(cam)) = (self.last_view_proj, &self.camera) {
            let (eye, cut) = (cam.eye(), p.cut);
            let surface = |pos: egui::Pos2| {
                let (mut from, dir) = ray(&vp, rect, pos)?;
                // From above a cut, look on from where the line goes through it.
                if let Some(cut) = cut.filter(|c| from[2] > *c) {
                    let t = (cut - from[2]) / dir[2];
                    if !t.is_finite() || t <= 0.0 {
                        return None;
                    }
                    from = [0, 1, 2].map(|k| from[k] + dir[k] * t);
                }
                let (t, normal, part) = self.surface_along(from, dir)?;
                let point = [0, 1, 2].map(|k| from[k] + dir[k] * t);
                let seen = cut.is_none_or(|c| point[2] <= c + 1e-6);
                seen.then_some(placer::Spot {
                    point,
                    normal,
                    part: Some(part),
                })
            };
            let e = placer::Eye {
                view_proj: &vp,
                rect,
                eye: eye.map(f64::from),
                surface: &surface,
            };
            has = p.mouse(ui, response, &e);
        }
        self.placer = Some(p);
        has
    }

    /// The nearest surface from `from` along `dir`: how far, which way it faces
    /// (towards where the line comes from), and the part it belongs to.
    pub fn surface_along(&self, from: [f64; 3], dir: [f64; 3]) -> Option<(f64, [f64; 3], usize)> {
        let sc = self.anim_scene.as_ref()?;
        let (o, d) = (from.map(|v| v as f32), dir.map(|v| v as f32));
        let (part, tri, t) = sc
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !self.hidden.contains(&p.mesh_path))
            .filter_map(|(i, p)| nearest_hit(o, d, &p.positions).map(|(tri, t)| (i, tri, t)))
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let v = &sc.parts[part].positions[tri * 3..tri * 3 + 3];
        let mut n = face_normal(v[0], v[1], v[2]);
        if (0..3).map(|k| n[k] * d[k]).sum::<f32>() > 0.0 {
            n = n.map(|v| -v);
        }
        Some((f64::from(t), n.map(f64::from), part))
    }

    /// The splicer's box and handles, drawn over the 3D view.
    fn draw_splice(&self, ui: &egui::Ui, rect: egui::Rect, vp: &[f32; 16]) {
        let Some(b) = self.splice.as_ref().filter(|_| !self.effect_plays()) else {
            return;
        };
        let colour = if b.ok {
            theme::p().accent
        } else {
            theme::p().warn
        };
        let painter = ui.painter_at(rect);
        let spot = |p: [f64; 3]| project(vp, p.map(|v| v as f32), rect);
        let line = |a: [f64; 3], c: [f64; 3], w: f32| {
            if let (Some(a), Some(c)) = (spot(a), spot(c)) {
                painter.line_segment([a, c], egui::Stroke::new(w, colour));
            }
        };
        let corner = |i: usize| {
            let c = [0, 1, 2].map(|k| if i >> k & 1 == 0 { b.lo[k] } else { b.hi[k] });
            tpf3_formats::parts::apply(&b.place, c)
        };
        for i in 0..8usize {
            for k in 0..3 {
                if i >> k & 1 == 0 {
                    line(corner(i), corner(i | 1 << k), 1.5);
                }
            }
        }
        let hot = self.splice_drag.map(|(i, _)| i).or_else(|| {
            let m = ui.input(|i| i.pointer.hover_pos())?;
            nearest_handle(&b.handles, vp, rect, m)
        });
        for (i, h) in b.handles.iter().enumerate() {
            let Some(p) = spot(h.at) else { continue };
            let hot = hot == Some(i);
            // Not the box's colour: the piece is tinted with it.
            let ink = if hot { colour } else { theme::p().text };
            let edge = egui::Stroke::new(1.0, theme::p().viewport);
            if let Some(from) = h.from {
                line(from, h.at, 2.5);
                let way = spot(from).map_or(egui::Vec2::ZERO, |f| (p - f).normalized());
                // Pointing at the eye there is no way on screen: a dot then.
                if way.length() < 0.5 {
                    painter.circle(p, 6.0, ink, edge);
                    continue;
                }
                let (long, side) = (if hot { 15.0 } else { 12.0 }, way.rot90());
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        p + way * long * 0.6,
                        p - way * long * 0.5 + side * long * 0.5,
                        p - way * long * 0.5 - side * long * 0.5,
                    ],
                    ink,
                    edge,
                ));
            } else {
                let side = if hot { 13.0 } else { 9.0 };
                let r = egui::Rect::from_center_size(p, egui::Vec2::splat(side));
                painter.rect_filled(r, 1.0, ink);
                painter.rect_stroke(r, 1.0, edge, egui::StrokeKind::Outside);
            }
        }
    }

    fn start_load(&mut self, keep_camera: bool) {
        let Some(source) = self.source.clone() else {
            return;
        };
        if !keep_camera {
            // The name plate goes until the model is there again.
            self.arrived = None;
        }
        let lod = self.lod;
        let gpu = self
            .renderer
            .as_ref()
            .map(|r| r.lock().unwrap().gpu_formats)
            .unwrap_or_default();
        match &source {
            Source::Model(_, loc, _) => {
                crashlog::action(format!("3D preview: load {} LOD {lod}", loc.file.display()))
            }
            Source::Unit(_, cars) => crashlog::action(format!(
                "3D preview: load multiple unit of {} cars, LOD {lod}",
                cars.len()
            )),
        }
        let lines = [self.view.normals, self.view.tangents];
        self.lines_made = lines;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("preview-load".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let t = std::time::Instant::now();
                    let sc = match &source {
                        Source::Model(ws, loc, mdl) => scene::build_for_gpu(ws, loc, mdl, lod, gpu),
                        Source::Unit(ws, cars) => scene::build_consist(ws, cars, lod, gpu),
                    };
                    let prepared = prepare(&sc, lines);
                    crashlog::action(format!(
                        "3D preview: read and prepared in {} ms",
                        t.elapsed().as_millis()
                    ));
                    (sc, prepared)
                }))
                .map_err(|p| {
                    p.downcast_ref::<String>()
                        .cloned()
                        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_else(|| "unknown panic".into())
                });
                let _ = tx.send(r.map_err(|e| format!("loading crashed: {e}")));
            })
            .expect("spawn preview loader");
        self.job = Some(Job { rx, keep_camera });
    }

    /// The Normals and Tangents lines take more room than the model itself, so they
    /// are only made once they are switched on.
    fn make_missing_lines(&mut self) {
        let [normals, tangents] = self.lines_made;
        let missing = self.view.normals && !normals || self.view.tangents && !tangents;
        if missing && self.job.is_none() {
            self.start_load(true);
        }
    }

    /// Auto LOD: pick the LOD whose visibleFrom..visibleTo holds the camera
    /// distance (times the LOD scale), as the game does.
    fn auto_lod(&mut self) {
        if !self.view.auto_lod || self.job.is_some() {
            return;
        }
        let (Some(Source::Model(_, _, mdl)), Some(cam)) = (&self.source, &self.camera) else {
            return;
        };
        let d = (cam.distance * self.view.lod_scale) as f64;
        let lods = mdl.lods();
        let want = lods
            .iter()
            .position(|l| {
                d >= l.visible_from.unwrap_or(0.0).max(0.0)
                    && (l.visible_to.is_none_or(|t| t <= 0.0 || d < t))
            })
            .or_else(|| (!lods.is_empty()).then(|| lods.len() - 1));
        if let Some(want) = want.filter(|w| *w != self.lod) {
            self.lod = want;
            self.start_load(true);
        }
    }

    /// Show a material as `text` has it, before it is saved to `file`. Cheap to call
    /// every frame. None shows the saved one again.
    pub fn preview_material(&mut self, edited: Option<(&std::path::Path, &str)>) {
        let Some((file, text)) = edited else {
            self.material = None;
            return;
        };
        if matches!(&self.material, Some((f, t, _)) if f == file && t == text) {
            return;
        }
        // Text that can't be read (yet) leaves the last look standing.
        if let Ok(mtl) = Mtl::parse(text) {
            self.material = Some((file.into(), text.into(), MaterialLook::read(&mtl)));
        }
    }

    /// Read every file again now, e.g. after the editor changed a material.
    pub fn refresh(&mut self) {
        self.reload();
    }

    /// Re-read the model file itself (it may have been edited) and reload.
    fn reload(&mut self) {
        let read = |f: &std::path::Path| {
            std::fs::read_to_string(f)
                .map_err(|e| e.to_string())
                .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()))
        };
        match self.source.as_mut() {
            Some(Source::Model(_, loc, mdl)) => match read(&loc.file) {
                Ok(m) => *mdl = m,
                Err(e) => {
                    self.load_error = Some(format!("can't re-read the model: {e}"));
                    return;
                }
            },
            Some(Source::Unit(_, cars)) => {
                for c in cars.iter_mut() {
                    match read(&c.model.file) {
                        Ok(m) => c.mdl = m,
                        Err(e) => {
                            self.load_error = Some(format!("can't re-read car {}: {e}", c.label));
                            return;
                        }
                    }
                }
            }
            None => {}
        }
        self.start_load(true);
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let res = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("the loader stopped unexpectedly".into()),
        };
        let keep = job.keep_camera;
        self.job = None;
        match res {
            Ok((sc, prepared)) => {
                for p in &sc.problems {
                    crashlog::action(format!("3D preview problem: {p}"));
                }
                crashlog::action(format!(
                    "3D preview: {} parts, {} triangles, {} textures",
                    sc.parts.len(),
                    sc.triangles,
                    sc.textures.len() + sc.gpu_textures.len()
                ));
                if let (Some(r), Some(gl)) = (&self.renderer, &self.gl) {
                    let t = std::time::Instant::now();
                    if let Err(e) = r.lock().unwrap().upload(gl, &sc, prepared) {
                        self.load_error = Some(e);
                    }
                    crashlog::action(format!(
                        "3D preview: sent to the GPU in {} ms ({} textures kept compressed)",
                        t.elapsed().as_millis(),
                        sc.gpu_textures.len()
                    ));
                }
                if !keep || self.camera.is_none() {
                    self.camera = Some(Camera::framing(&sc));
                    self.intro_pending = self.view.load_animation;
                    self.intro = None;
                    self.arrive_pending = true;
                }
                self.loaded = Some(Loaded {
                    lod: sc.lod,
                    lod_count: sc.lod_count,
                    triangles: sc.triangles,
                    parts: sc.parts.len(),
                    size: [0, 1, 2].map(|k| sc.bb_max[k] - sc.bb_min[k]),
                    costs: sc.costs.clone(),
                    problems: sc.problems.clone(),
                    watched: sc.watched.clone(),
                });
                self.load_error = None;
                if self
                    .anim
                    .event
                    .as_ref()
                    .is_some_and(|e| !sc.animations.contains_key(e))
                {
                    self.anim.event = None;
                    self.anim.playing = false;
                }
                let mut sc = sc;
                // Positions stay, for picking parts by clicking them.
                for p in &mut sc.parts {
                    p.tangents = Vec::new();
                    p.normals = Vec::new();
                    p.uvs = Vec::new();
                }
                sc.textures.clear();
                sc.gpu_textures.clear();
                self.anim_scene = Some(sc);
                self.own_labels = None;
                self.loads += 1;
                if let Some(p) = self.splice_effect.as_mut().filter(|p| p.waits) {
                    p.waits = false;
                    // What was lit up before the change is where the effect goes.
                    self.set_extras(&[]);
                }
                self.wear_loaded = false;
                self.labels_drawn = None;
                if self.well_preview.is_some() {
                    self.apply_well_preview();
                }
                memory::give_back();
            }
            Err(e) => {
                crashlog::action(format!("3D preview: {e}"));
                self.load_error = Some(e);
                self.splice_effect = None;
            }
        }
    }

    /// Reload when any file the preview read has changed on disk.
    fn poll_files(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if now - self.last_poll < 1.0 || self.job.is_some() {
            return;
        }
        self.last_poll = now;
        let Some(l) = &self.loaded else { return };
        let changed = l
            .watched
            .iter()
            .find(|(p, t)| scene::mtime(p) != *t)
            .map(|(p, _)| p.clone());
        if let Some(p) = changed {
            crashlog::action(format!("3D preview: {} changed, reloading", p.display()));
            self.reload();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, highlight: &Highlight) {
        let ctx = ui.ctx().clone();
        self.poll_job(&ctx);
        self.poll_files(&ctx);
        self.auto_lod();
        self.make_missing_lines();

        // Toolbar.
        ui.horizontal_wrapped(|ui| {
            row_name(ui, "3D preview", true);
            if let Some(l) = &self.loaded {
                let mut lod = self.lod;
                let auto = self.view.auto_lod;
                let names: Vec<String> = (0..l.lod_count)
                    .map(|i| match auto && i == lod {
                        true => format!("LOD {i} (auto)"),
                        false => format!("LOD {i}"),
                    })
                    .collect();
                if let Some(i) = theme::dropdown(ui, "lod", 120.0, &names, Some(lod), "") {
                    lod = i;
                }
                if lod != self.lod {
                    // Picking a LOD by hand turns Auto LOD off.
                    if self.view.auto_lod {
                        self.view.auto_lod = false;
                        self.view.save();
                    }
                    self.lod = lod;
                    self.start_load(true);
                }
            }
            theme::button_group(ui, |ui| {
if theme::button(ui, "Frame")
                .on_hover_text("Fit the whole model in view (or double-click the view)")
                .clicked()
            {
                self.camera = None;
                self.start_load(false);
            }
            if theme::button(ui, "Reload")
                .on_hover_text("Read every file again. This also happens by itself when a file is saved.")
                .clicked()
            {
                self.reload();
            }
});
            ui.checkbox(&mut self.show_grid, "Grid");
            ui.checkbox(&mut self.flip_v, "Flip textures")
                .on_hover_text("Turn every texture upside down. Use it if a livery shows up mirrored top to bottom, and tell me so the default can be fixed.");
            if self.job.is_some() {
                ui.spinner();
                ui.weak("Loading…");
            }
        });

        self.view_bar(ui);
        self.animation_bar(ui);
        self.lights_bar(ui);
        self.labels_bar(ui);
        let wire_ok = self
            .renderer
            .as_ref()
            .is_none_or(|r| !r.lock().unwrap().is_es);
        if view::options_window(
            &ctx,
            &mut self.options_open,
            &mut self.options_tab,
            &mut self.view,
            self.started,
            wire_ok,
        ) {
            self.view.save();
        }

        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let [br, bgc, bb] = self.view.background;
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(br, bgc, bb));

        if let Some(e) = &self.renderer_error {
            centered_text(ui, rect, &format!("3D preview isn't available: {e}"));
            return;
        }
        if self.source.is_none() {
            centered_text(ui, rect, "Open a model to see it here.");
            return;
        }

        let on_well = self.well_mouse(ui, rect, &response)
            || self.splice_mouse(ui, rect, &response)
            || self.placer_mouse(ui, rect, &response);
        let ctrl = ui.input(|i| i.modifiers.ctrl) && !on_well;
        // The decal being placed gets the mouse first.
        let mut on_decal = on_well;
        if let Some(cam) = self
            .camera
            .as_ref()
            .filter(|_| !on_well && !ctrl && !self.sun_drag)
        {
            let view_proj = self.view_proj(cam, rect);
            let v = decals::View::new(rect, ui.clip_rect(), view_proj, cam.eye());
            let animated = self.anim.event.is_some();
            if let Some(t) = &mut self.decal_tool {
                on_decal = t.interact(&ctx, &response, &v, self.lod, &self.hidden, animated);
            }
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.sun_drag = ctrl;
        }
        // Pressing Ctrl part-way through a drag switches it to the sun too.
        if ctrl && response.dragged_by(egui::PointerButton::Primary) {
            self.sun_drag = true;
        }
        if let Some(cam) = self.camera.as_mut() {
            if response.dragged_by(egui::PointerButton::Primary) && !on_decal {
                let d = response.drag_delta();
                if self.sun_drag {
                    // Sideways turns the sun round the model, up and down raises it.
                    self.view.sun_yaw -= d.x * 0.01;
                    self.view.sun_pitch = (self.view.sun_pitch - d.y * 0.01).clamp(0.05, 1.55);
                } else {
                    cam.yaw -= d.x * 0.01;
                    cam.pitch = (cam.pitch + d.y * 0.01).clamp(-1.5, 1.5);
                }
            }
            if response.drag_stopped() && self.sun_drag {
                self.sun_drag = false;
                self.view.save();
                crashlog::action(format!(
                    "3D preview: sun moved to {:.0}° up",
                    self.view.sun_pitch.to_degrees()
                ));
            }
            if response.dragged_by(egui::PointerButton::Secondary)
                || response.dragged_by(egui::PointerButton::Middle)
            {
                move_view(cam, response.drag_delta());
            }
            // Two fingers, and the touch bar.
            if let Some(v) = theme::touch::view(ui, rect, true) {
                move_view(cam, v.pan);
                cam.distance = (cam.distance / v.zoom).clamp(0.05, 5000.0);
                ctx.request_repaint();
            }
            // Also with the pointer on a label's number.
            if response.contains_pointer() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    cam.distance = (cam.distance * (-scroll * 0.002).exp()).clamp(0.05, 5000.0);
                }
            }
            // With the well on screen or while picking parts, clicks do that instead.
            if response.double_clicked()
                && self.well.is_none()
                && !self.picking
                && self.placer.is_none()
            {
                self.camera = None;
                self.start_load(false);
            }
        }

        if let (Some(cam), Some(r)) = (&self.camera, &self.renderer) {
            let node_pose = self.current_node_pose();
            let pose = node_pose.as_ref().and_then(|np| {
                let sc = self.anim_scene.as_ref()?;
                Some(Arc::new(
                    sc.parts.iter().map(|p| np[p.node]).collect::<Vec<_>>(),
                ))
            });
            let now = ui.input(|i| i.time);
            if self.intro_pending {
                self.intro_pending = false;
                self.intro = Some(now);
            }
            if self.arrive_pending {
                self.arrive_pending = false;
                let build = INTRO_SOLID_START + INTRO_SOLID;
                self.arrived = Some(now + self.intro.map_or(0.0, |_| build));
            }
            let motion = theme::motion(&ctx).unwrap_or(theme::Motion::NONE);
            let since = self.arrived.map_or(f64::NEG_INFINITY, |t| now - t);
            if since < RING + 0.5 {
                ctx.request_repaint();
            }
            let ring = if motion.ring && (0.0..RING).contains(&since) {
                ring_mesh(cam, self.view.fov, (since / RING) as f32)
            } else {
                Vec::new()
            };
            let intro_t = self.intro.map(|t0| now - t0);
            if intro_t.is_some_and(|t| t > INTRO_SOLID_START + INTRO_SOLID + 0.1) {
                self.intro = None;
            }
            // Sweep plane for the load animation, from the back of the model to
            // the front on a slant.
            let reveal = match (intro_t, &self.anim_scene) {
                (Some(t), Some(sc)) => {
                    ctx.request_repaint();
                    let n = {
                        let v = [1.0f32, 0.0, 0.45];
                        let l = (v[0] * v[0] + v[2] * v[2]).sqrt();
                        [v[0] / l, 0.0, v[2] / l]
                    };
                    let mut lo = f32::MAX;
                    let mut hi = f32::MIN;
                    for i in 0..8 {
                        let c = [0, 1, 2].map(|k| {
                            if i >> k & 1 == 0 {
                                sc.bb_min[k]
                            } else {
                                sc.bb_max[k]
                            }
                        });
                        let d = n[0] * c[0] + n[1] * c[1] + n[2] * c[2];
                        lo = lo.min(d);
                        hi = hi.max(d);
                    }
                    let band = (hi - lo).max(0.1) * 0.06;
                    let (lo, hi) = (lo - band, hi + band);
                    let at = |p: f32| lo + (hi - lo) * p;
                    Some(Reveal {
                        normal: n,
                        wire: at(ease(t / INTRO_WIRE)),
                        solid: at(ease((t - INTRO_SOLID_START) / INTRO_SOLID)),
                        band,
                    })
                }
                _ => None,
            };
            if self.anim.playing {
                ctx.request_repaint();
            }
            let mut lights = self.lights;
            lights.blink_lit = (now * 1.5).fract() < 0.5;
            if lights.on[3] && self.has_lights().0.contains(&LightKind::Blink) {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            let view_proj = self.view_proj(cam, rect);
            self.last_view_proj = Some(view_proj);
            if self.picking && response.clicked() && !self.sun_drag {
                if let Some(pos) = response.interact_pointer_pos() {
                    let add = ui.input(|i| i.modifiers.shift || i.modifiers.ctrl);
                    self.picked = self.pick(&view_proj, rect, pos, cam.eye(), add);
                    // The panel that asked is drawn before this, so it sees it next time.
                    ctx.request_repaint();
                }
            }
            let lines = self
                .anim_scene
                .as_ref()
                .map(|sc| {
                    let mut v = self.view.clone();
                    if self.placer.is_some() {
                        // The tool draws these, where they are now.
                        (v.seats, v.entrances, v.label_outlines) = (false, false, false);
                    }
                    view::overlay_lines(&v, sc, &self.emitters)
                })
                .unwrap_or_default();
            // Lights come on once the load animation has built the model.
            let project_lights = self.view.light_projection || self.lit.is_some();
            let lamps = if project_lights && reveal.is_none() {
                self.lamps(&lights, node_pose.as_deref())
            } else {
                Vec::new()
            };
            let ground = project_lights && !self.sources().is_empty();
            let ground_size = self
                .loaded
                .as_ref()
                .map_or(20.0, |l| l.size.iter().fold(0.0f32, |a, b| a.max(*b)) * 3.0)
                .max(30.0);
            let intro_done = reveal.is_none();
            // Colour blend / dirt / rust: read the cblend maps the first time it's wanted.
            let wear = self.view.color_blend || self.view.dirt > 0.0 || self.view.rust > 0.0;
            if wear && !self.wear_loaded {
                if let (Some(sc), Some(gl)) = (&self.anim_scene, &self.gl) {
                    let mut seen = std::collections::HashSet::new();
                    let mut textures = Vec::new();
                    for m in &sc.materials {
                        let Some(p) = &m.cblend else { continue };
                        if seen.insert(p.clone()) {
                            match tpf3_formats::texture::load(p) {
                                Ok((img, _)) => textures.push((p.clone(), img)),
                                Err(e) => crashlog::action(format!(
                                    "3D preview: cblend map of {}: {e}",
                                    m.path
                                )),
                            }
                        }
                    }
                    r.lock().unwrap().add_textures(gl, &textures);
                    self.wear_loaded = true;
                }
            }
            // Labels: redrawn into textures when the demo texts or the model change.
            if self.labels_drawn.as_ref() != Some(&self.view.label_texts) {
                if let (Some(sc), Some(gl)) = (&self.anim_scene, &self.gl) {
                    let t = std::time::Instant::now();
                    if let Err(e) = r.lock().unwrap().set_labels(gl, sc, &self.view.label_texts) {
                        crashlog::action(format!("3D preview: labels: {e}"));
                    }
                    crashlog::action(format!(
                        "3D preview: {} labels drawn in {} ms",
                        sc.labels.len(),
                        t.elapsed().as_millis()
                    ));
                    self.labels_drawn = Some(self.view.label_texts.clone());
                }
            }
            let label_pose = match &self.anim_scene {
                Some(sc) if self.view.labels && intro_done && !sc.labels.is_empty() => {
                    Some(Arc::new(
                        sc.labels
                            .iter()
                            .map(|l| match (node_pose.as_deref(), l.node) {
                                (Some(np), Some(n)) => np[n],
                                _ => IDENTITY_F32,
                            })
                            .collect::<Vec<_>>(),
                    ))
                }
                _ => None,
            };
            let decal = self.decal_tool.as_ref().and_then(DecalTool::drawn);
            if let (Some(d), Some(gl)) = (&decal, &self.gl) {
                r.lock().unwrap().set_decal_picture(gl, d);
            }
            let light = self
                .view
                .background
                .iter()
                .map(|c| u32::from(*c))
                .sum::<u32>()
                > 384;
            let mut flare = Flare::default();
            if let Some(sc) = &self.anim_scene {
                let scenery = flare::Scenery {
                    view_proj,
                    eye: cam.eye(),
                    size: rect.size(),
                    min: sc.bb_min,
                    max: sc.bb_max,
                    light_background: light,
                };
                if let Some(run) = &mut self.flare {
                    if std::mem::take(&mut self.flare_due) {
                        *run = Run::new(now, run.outcome);
                    }
                    match flare::draw(run, now, &scenery) {
                        Some(f) => flare = f,
                        None => self.flare = None,
                    }
                }
                // The next click ends it.
                if self.effect_plays() && ui.input(|i| i.pointer.any_pressed()) {
                    self.splice_effect = None;
                }
                if let Some(p) = &mut self.splice_effect {
                    match p.draw(now, &scenery) {
                        Some(f) => flare.add(f),
                        None => self.splice_effect = None,
                    }
                }
            }
            if self.flare.is_some() || self.splice_effect.is_some() {
                ctx.request_repaint();
            }
            let frame = Frame {
                hidden: Arc::new({
                    let mut h = self.hidden.clone();
                    if let Some(t) = &self.decal_tool {
                        h.extend(t.replaced_meshes().iter().cloned());
                    }
                    h
                }),
                decal: decal.as_ref().map(|d| {
                    let runs = d.runs.iter().map(|(node, n)| {
                        let m = node_pose.as_ref().and_then(|p| p.get(*node));
                        (m.copied().unwrap_or(IDENTITY_F32), *n)
                    });
                    (d.verts.clone(), runs.collect())
                }),
                decal_solid: decal.as_ref().is_some_and(|d| d.finish.is_some()),
                decal_gloss: decal.as_ref().map_or(0.5, |d| d.gloss),
                material: self
                    .material
                    .as_ref()
                    .map(|(f, _, look)| (f.clone(), *look)),
                label_pose,
                sun: self.view.sun_dir(),
                lamps: Arc::new(lamps),
                inside: Arc::new(
                    self.lit
                        .as_ref()
                        .map(|l| l.inside.clone())
                        .unwrap_or_default(),
                ),
                ground: ground.then_some(ground_size),
                reveal,
                cut: self.placer.as_ref().and_then(|p| p.cut).map(|c| c as f32),
                lights,
                pose,
                view: self.view.clone(),
                lines: Arc::new(lines),
                ring: Arc::new(ring),
                flare: Arc::new(flare),
                view_proj,
                eye: cam.eye(),
                flip_v: self.flip_v,
                grid: self.show_grid,
                highlight: highlight.clone(),
                time: ui.input(|i| i.time) as f32,
                see_through: false,
                no_extras: self.effect_plays(),
                exposure: 1.0,
                mask: false,
            };
            if highlight != &Highlight::None {
                // The selection's glow pulses slowly: 30 frames a second is plenty,
                // and leaves the rest of the window idle between them.
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
            let r = r.clone();
            ui.painter().add(egui::PaintCallback {
                rect,
                callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                    // egui's scissor covers the whole panel; narrow it to the view so
                    // clearing doesn't wipe the toolbar.
                    let v = info.viewport_in_pixels();
                    let c = info.clip_rect_in_pixels();
                    let x0 = v.left_px.max(c.left_px);
                    let y0 = v.from_bottom_px.max(c.from_bottom_px);
                    let x1 = (v.left_px + v.width_px).min(c.left_px + c.width_px);
                    let y1 = (v.from_bottom_px + v.height_px).min(c.from_bottom_px + c.height_px);
                    if x1 <= x0 || y1 <= y0 {
                        return;
                    }
                    unsafe {
                        painter.gl().enable(glow::SCISSOR_TEST);
                        painter.gl().scissor(x0, y0, x1 - x0, y1 - y0);
                    }
                    r.lock().unwrap().paint(painter.gl(), &frame);
                })),
            });
            if let Some(req) = self.icons.request.take() {
                let slot: IconSlot = Arc::new(Mutex::new(None));
                self.icons.pending = Some(slot.clone());
                let req = Mutex::new(Some(req));
                let r = self.renderer.clone().expect("drawing needs the renderer");
                ui.painter().add(egui::PaintCallback {
                    rect,
                    callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                        let Some(req) = req.lock().unwrap().take() else {
                            return;
                        };
                        let gl = painter.gl();
                        let mut r = r.lock().unwrap();
                        r.add_textures(gl, &req.textures);
                        let mut out = Vec::new();
                        let mut err = None;
                        for (kind, w, h, f) in &req.shots {
                            match r.render_offscreen(gl, f, *w, *h, 4) {
                                Ok(img) => out.push((*kind, img)),
                                Err(e) => {
                                    err = Some(e);
                                    break;
                                }
                            }
                        }
                        // Back to where egui draws (it restores the rest itself).
                        unsafe {
                            gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo());
                        }
                        *slot.lock().unwrap() = Some(match err {
                            Some(e) => Err(e),
                            None => Ok(out),
                        });
                    })),
                });
                ctx.request_repaint();
            }
            // Drawn after the 3D view so they sit on top of it.
            if self.view.node_names {
                if let Some(sc) = &self.anim_scene {
                    for n in &sc.nodes {
                        let w = &n.rest_world;
                        let p = [w[12] as f32, w[13] as f32, w[14] as f32];
                        if let Some(pos) = project(&view_proj, p, rect) {
                            let name = n.path.rsplit('/').next().unwrap_or(&n.path);
                            ui.painter().text(
                                pos,
                                egui::Align2::LEFT_BOTTOM,
                                name,
                                egui::FontId::proportional(11.0),
                                Color32::from_rgb(255, 230, 150),
                            );
                        }
                    }
                }
            }
            if let Some(sc) = self
                .anim_scene
                .as_ref()
                .filter(|_| self.placer.is_none())
                .filter(|sc| self.view.label_numbers && intro_done && !sc.labels.is_empty())
            {
                let pose: Vec<[f32; 16]> = sc
                    .labels
                    .iter()
                    .map(|l| match (node_pose.as_deref(), l.node) {
                        (Some(np), Some(n)) => np[n],
                        _ => IDENTITY_F32,
                    })
                    .collect();
                // Tools that work on the model keep the mouse to themselves.
                let clickable = self.well.is_none()
                    && !self.picking
                    && self.decal_tool.is_none()
                    && self.placer.is_none();
                let hit = crate::label_marks::show(
                    ui,
                    rect,
                    &sc.labels,
                    &pose,
                    &view_proj,
                    cam.eye(),
                    clickable,
                );
                // A multiple unit has no model of its own to show values of.
                self.clicked_label = hit
                    .map(|i| &sc.labels[i])
                    .filter(|l| l.car.is_none())
                    .map(|l| l.number);
            }
            self.draw_well(ui, rect, &view_proj);
            self.draw_splice(ui, rect, &view_proj);
            if let Some(p) = &self.placer {
                let e = placer::Eye {
                    view_proj: &view_proj,
                    rect,
                    eye: cam.eye().map(f64::from),
                    surface: &|_| None,
                };
                p.paint(ui, &e);
            }
            if self.sun_drag || (ctrl && response.hovered()) {
                self.draw_sun(ui, rect, &view_proj, cam);
            }
        } else if self.job.is_some() {
            centered_text(ui, rect, "Putting the model together…");
        }

        if let (Some(t), Some(cam)) = (&self.decal_tool, &self.camera) {
            let v = decals::View::new(rect, ui.clip_rect(), self.view_proj(cam, rect), cam.eye());
            t.paint_handles(ui, &v, self.anim.event.is_some());
        }
        self.overlay(ui, rect);
        self.name_plate(ui, rect);
        self.poll_icons(&ctx);
        self.icons_window(&ctx);
    }

    /// The wireframe phase when a model opens (saved with the view settings).
    pub fn load_animation(&self) -> bool {
        self.view.load_animation
    }

    pub fn set_load_animation(&mut self, on: bool) {
        self.view.load_animation = on;
        self.view.save();
    }

    /// Play a model's arrival again without reading it from disk.
    pub fn replay(&mut self) {
        if self.loaded.is_some() {
            self.intro = None;
            self.intro_pending = self.view.load_animation;
            self.arrived = None;
            self.arrive_pending = true;
        }
    }

    /// Play the validation effect round the model. Without an outcome its rings
    /// go on until [`Viewport::flare_result`].
    pub fn play_flare(&mut self, outcome: Option<Outcome>) {
        if self.loaded.is_some() {
            self.flare = Some(Run::new(0.0, outcome));
            self.flare_due = true;
        }
    }

    /// One of the Model Splicer's effects is on screen. The box and what is lit up
    /// for the next step would cover it.
    fn effect_plays(&self) -> bool {
        self.splice_effect.as_ref().is_some_and(|p| !p.waits)
    }

    /// Play one of the Model Splicer's effects: now, or once the model it changed
    /// has been read again.
    pub fn play_splice(&mut self, effect: splice_fx::Effect, after_reload: bool) {
        self.splice_effect = Some(splice_fx::Playing::new(effect, after_reload));
    }

    /// What the effect was waiting for, or None if there won't be a result.
    pub fn flare_result(&mut self, outcome: Option<Outcome>) {
        match (&mut self.flare, outcome) {
            (Some(run), Some(_)) => run.outcome = run.outcome.or(outcome),
            (Some(run), None) if run.outcome.is_none() => self.flare = None,
            _ => {}
        }
    }

    /// Bottom left: the model's name, what it's made of and the last result of
    /// Validate. It opens once the model is all there.
    fn name_plate(&self, ui: &egui::Ui, rect: egui::Rect) {
        let ctx = ui.ctx();
        let (Some(plate), Some(t0)) = (&self.plate, self.arrived) else {
            return;
        };
        let since = ctx.input(|i| i.time) - t0;
        if !theme::motion(ctx).is_some_and(|m| m.name_plate)
            || self.arrive_pending
            || since < 0.0
            || rect.height() < 160.0
        {
            return;
        }
        let c = theme::p();
        let line = |text: &str, font: egui::FontId, col: Color32| {
            ui.painter().layout_no_wrap(text.to_string(), font, col)
        };
        let title = line(
            &plate.title,
            egui::FontId::new(16.0, theme::semibold()),
            c.text,
        );
        let detail = line(&plate.detail, egui::FontId::proportional(12.0), c.text_dim);
        let chip = plate.result.as_ref().map(|(text, col)| {
            let font = egui::FontId::new(12.0, theme::semibold());
            (line(text, font, c.on_accent), *col)
        });
        let chip_w = chip.as_ref().map_or(0.0, |(g, _)| g.size().x + 20.0);
        let gap = if chip.is_some() { 10.0 } else { 0.0 };
        let w = (title.size().x + gap + chip_w).max(detail.size().x) + 28.0;
        let full = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 12.0, rect.bottom() - 12.0 - 50.0),
            egui::vec2(w.min(rect.width() - 24.0), 50.0),
        );
        let edge = chip.as_ref().map_or(c.accent, |(_, col)| *col);
        let open = theme::ease_out(since as f32 / 0.26);
        let mut seen = full;
        seen.set_width(full.width() * open);
        let p = ui.painter().with_clip_rect(seen.intersect(rect));
        p.rect_filled(full, 0.0, c.chrome.gamma_multiply(0.92));
        p.rect_filled(
            egui::Rect::from_min_size(full.min, egui::vec2(4.0, full.height())),
            0.0,
            edge,
        );
        let at = full.min + egui::vec2(14.0, 6.0);
        let title_size = title.size();
        p.galley(at, title, c.text);
        p.galley(at + egui::vec2(0.0, 21.0), detail, c.text_dim);
        if let Some((g, col)) = chip {
            let r = egui::Rect::from_min_size(
                at + egui::vec2(title_size.x + gap, (title_size.y - 18.0) / 2.0),
                egui::vec2(chip_w, 18.0),
            );
            theme::parallelogram(&p, r.left(), r.top(), r.width() - 5.0, r.height(), 5.0, col);
            p.galley(r.center() - g.size() / 2.0, g, c.on_accent);
            theme::stamp(ui, "name-plate", plate.validated, r, col);
        }
    }

    /// View mode buttons and the Options window button.
    fn view_bar(&mut self, ui: &mut egui::Ui) {
        let wire_ok = self
            .renderer
            .as_ref()
            .is_none_or(|r| !r.lock().unwrap().is_es);
        ui.horizontal_wrapped(|ui| {
            row_name(ui, "View", false);
            let before = self.view.clone();
            for m in ViewMode::ALL {
                if m == ViewMode::Wire && !wire_ok {
                    continue;
                }
                ui.selectable_value(&mut self.view.mode, m, m.label())
                    .on_hover_text(m.hint());
            }
            ui.separator();
            ui.checkbox(&mut self.view.ambient_occlusion, "AO")
                .on_hover_text("Ambient occlusion from each material's metal/gloss/AO map");
            ui.checkbox(&mut self.view.reflections, "Reflections")
                .on_hover_text(crate::view::REFLECTIONS_HINT);
            ui.checkbox(&mut self.view.shadow, "Shadow");
            if theme::button(ui, "Options…").clicked() {
                self.options_open = !self.options_open;
            }
            if self.view != before {
                self.view.save();
            }
        });
    }

    /// Animation picker and playback controls. Hidden when the model has none.
    fn animation_bar(&mut self, ui: &mut egui::Ui) {
        let Some(sc) = &self.anim_scene else { return };
        if sc.animations.is_empty() {
            return;
        }
        let now = ui.input(|i| i.time);
        let len = self
            .anim
            .event
            .as_ref()
            .map_or(0.0, |e| sc.animation_length(e));
        if self.anim.playing {
            self.anim.time += (now - self.anim.last_frame).clamp(0.0, 0.1)
                * 1000.0
                * f64::from(self.view.anim_speed.clamp(0.05, 10.0));
            if self.anim.time > len {
                if self.anim.looping && len > 0.0 {
                    self.anim.time %= len;
                } else {
                    self.anim.time = len;
                    self.anim.playing = false;
                }
            }
        }
        self.anim.last_frame = now;
        let names: Vec<(String, f64)> = sc
            .animations
            .keys()
            .map(|k| (k.clone(), sc.animation_length(k)))
            .collect();
        ui.horizontal_wrapped(|ui| {
            row_name(ui, "Animation", false);
            let mut pick = self.anim.event.clone();
            let labels: Vec<String> = std::iter::once("None (at rest)".to_string())
                .chain(
                    names
                        .iter()
                        .map(|(n, l)| format!("{n}  ({:.1} s)", l / 1000.0)),
                )
                .collect();
            let here = match &pick {
                None => Some(0),
                Some(e) => names.iter().position(|(n, _)| n == e).map(|i| i + 1),
            };
            let missing = pick.clone().unwrap_or_default();
            if let Some(i) = theme::dropdown(ui, "anim", 230.0, &labels, here, &missing) {
                pick = i.checked_sub(1).map(|i| names[i].0.clone());
            }
            if pick != self.anim.event {
                crashlog::action(format!("3D preview: animation {pick:?}"));
                self.anim.event = pick;
                self.anim.time = 0.0;
                self.anim.playing = self.anim.event.is_some();
            }
            let picked = self.anim.event.is_some();
            let label = if self.anim.playing { "Pause" } else { "Play" };
            // Play, the slider and Loop stay on one line.
            let slider = ui.spacing().slider_width + ui.spacing().interact_size.x;
            keep_together(ui, slider + 150.0);
            if theme::button_ex(ui, label, theme::Kind::Normal, picked).clicked() {
                if !self.anim.playing && self.anim.time >= len {
                    self.anim.time = 0.0;
                }
                self.anim.playing = !self.anim.playing;
            }
            let slider = egui::Slider::new(&mut self.anim.time, 0.0..=len.max(1.0))
                .suffix(" ms")
                .fixed_decimals(0);
            if ui.add_enabled(picked, slider).dragged() {
                self.anim.playing = false;
            }
            ui.add_enabled(picked, egui::Checkbox::new(&mut self.anim.looping, "Loop"));
        });
    }

    /// The camera as a matrix for a view of `rect`.
    fn view_proj(&self, cam: &Camera, rect: egui::Rect) -> [f32; 16] {
        let aspect = rect.width() / rect.height().max(1.0);
        let near = (cam.distance * 0.01).max(0.01);
        let proj = perspective(
            self.view.fov.clamp(10.0, 120.0).to_radians(),
            aspect,
            near,
            cam.distance * 20.0 + 100.0,
        );
        mul(&proj, &look_at(cam.eye(), cam.target, [0.0, 0.0, 1.0]))
    }

    /// The light sources to show: the model's, or those of the Lights panel.
    fn sources(&self) -> &[scene::LightSource] {
        match (&self.lit, &self.anim_scene) {
            (Some(l), _) => &l.shown.sources,
            (None, Some(sc)) => &sc.lights,
            (None, None) => &[],
        }
    }

    /// Which light switches this model has, and whether it has interior surfaces.
    fn has_lights(&self) -> (Vec<LightKind>, bool) {
        let Some(sc) = &self.anim_scene else {
            return (Vec::new(), false);
        };
        let mut kinds: Vec<LightKind> = sc
            .parts
            .iter()
            .filter_map(|p| p.light)
            .chain(self.sources().iter().map(|l| l.kind))
            .chain(
                self.lit
                    .iter()
                    .flat_map(|l| l.shown.faces.iter().filter_map(|f| f.glows)),
            )
            .collect();
        kinds.sort();
        kinds.dedup();
        (kinds, sc.materials.iter().any(|m| m.interior))
    }

    /// Demo text for the model's labels. Hidden when it has none.
    fn labels_bar(&mut self, ui: &mut egui::Ui) {
        let Some(sc) = &self.anim_scene else { return };
        if sc.labels.is_empty() {
            return;
        }
        let kinds: Vec<String> = sc.labels.iter().map(|l| l.kind.clone()).collect();
        let count = sc.labels.len();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            row_name(ui, "Labels", false);
            if let Some(n) = &self.labels_news {
                theme::new_tag(ui).on_hover_ui(|ui| {
                    ui.set_max_width(320.0);
                    theme::news_note(ui, n);
                });
            }
            changed |= ui
                .checkbox(&mut self.view.labels, format!("Show ({count})"))
                .changed();
            changed |= ui
                .checkbox(&mut self.view.label_outlines, "Outlines")
                .on_hover_text("A marker at each label's lower-left corner and a rectangle round the space it has")
                .changed();
            changed |= ui
                .checkbox(&mut self.view.label_numbers, "Numbers")
                .on_hover_text(NUMBERS_HINT)
                .changed();
            let shown = self.view.labels;
            let font = egui::TextStyle::Body.resolve(ui.style());
            for (kind, name, text) in self.view.label_texts.fields() {
                if kinds.iter().any(|k| k == kind) {
                    let wide = if kind == "LINE_NAME" { 50.0 } else { 120.0 };
                    let named = theme::text_width(ui, name, &font);
                    keep_together(ui, named + wide + 24.0);
                    ui.add_enabled(shown, egui::Label::new(name))
                        .on_hover_text(kind);
                    let edit = egui::TextEdit::singleline(text).desired_width(wide);
                    changed |= ui.add_enabled(shown, edit).lost_focus();
                }
            }
        })
        .response
        .on_hover_text(
            "Demo text to see how the model's labels fit (all types are in Options › Config). Nothing here is saved to the model.",
        );
        if changed {
            self.labels_used = true;
            self.view.save();
        }
    }

    /// Light switches and the night view. Hidden when the model has no lights.
    fn lights_bar(&mut self, ui: &mut egui::Ui) {
        let (kinds, interior) = self.has_lights();
        if kinds.is_empty() && !interior {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            row_name(ui, "Lights", false);
            for (i, k) in LightKind::ALL.iter().enumerate() {
                let shown = kinds.contains(k) || (*k == LightKind::Interior && interior);
                if shown {
                    ui.checkbox(&mut self.lights.on[i], k.label());
                }
            }
            ui.separator();
            ui.checkbox(&mut self.lights.night, "Night")
                .on_hover_text("Darken the scene so the lights stand out");
            // The Lights panel always shows what its lights shine on.
            if self.lit.is_none()
                && !self.sources().is_empty()
                && ui
                    .checkbox(&mut self.view.light_projection, "Light projection")
                    .on_hover_text("Let the model's light sources shine on it and the ground, to judge their strength")
                    .changed()
            {
                self.view.save();
            }
        });
    }

    /// Per node: where the playing animation has moved it from rest.
    fn current_node_pose(&self) -> Option<Vec<[f32; 16]>> {
        let sc = self.anim_scene.as_ref()?;
        if let Some(l) = self.lit.as_ref().filter(|l| !l.shown.moved.is_empty()) {
            let of = |n: &scene::SceneNode| {
                let name = tpf3_formats::parts::leaf(&n.path);
                let m = l.shown.moved.iter().find(|(k, _)| k == name);
                m.map_or(IDENTITY_F32, |(_, m)| m.map(|v| v as f32))
            };
            return Some(sc.nodes.iter().map(of).collect());
        }
        if let Some(l) = &self.lean {
            let of = |i| l.nodes.get(i).copied().unwrap_or(IDENTITY_F32);
            return Some((0..sc.nodes.len()).map(of).collect());
        }
        let e = self.anim.event.as_ref()?;
        sc.node_pose(e, self.anim.time)
    }

    /// The light sources that are switched on, placed where the animation has
    /// them, brightest first.
    fn lamps(&self, sw: &LightSwitches, node_pose: Option<&[[f32; 16]]>) -> Vec<Lamp> {
        let mut out: Vec<Lamp> = self
            .sources()
            .iter()
            .filter(|l| sw.is_on(l.kind))
            .filter_map(|l| {
                let m = match (node_pose, l.node) {
                    (Some(np), Some(n)) if n < np.len() => mul(&np[n], &l.transf),
                    _ => l.transf,
                };
                let x = [m[0], m[1], m[2]];
                let scale = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
                // A node hidden by scaling it to nothing turns its light off.
                if scale < 1e-3 {
                    return None;
                }
                let cos = |deg: f32| deg.to_radians().cos();
                let outer = cos(l.angle_max);
                Some(Lamp {
                    pos: [m[12], m[13], m[14]],
                    dir: x.map(|v| v / scale),
                    spot: l.shape == LightShape::Spot,
                    half_length: if l.shape == LightShape::Tube {
                        l.length * scale / 2.0
                    } else {
                        0.0
                    },
                    color: l.color.map(|c| c * l.strength * scale.min(1.0)),
                    radius: l.radius * scale,
                    cos_outer: outer,
                    cos_inner: cos(l.angle_min).max(outer + 0.001),
                    interior_only: l.interior_only,
                    back_face_lit: l.back_face_lit,
                })
            })
            .collect();
        let power = |l: &Lamp| l.color.iter().sum::<f32>() * l.radius;
        out.sort_by(|a, b| power(b).total_cmp(&power(a)));
        out.truncate(MAX_LAMPS);
        out
    }

    /// The sun as a disc in the sky with a line to the model, while it's being moved.
    fn draw_sun(&self, ui: &egui::Ui, rect: egui::Rect, view_proj: &[f32; 16], cam: &Camera) {
        let d = self.view.sun_dir();
        let r = cam.distance * 0.45;
        let sky = [0, 1, 2].map(|k| cam.target[k] + d[k] * r);
        let ground = [cam.target[0], cam.target[1], 0.0];
        let painter = ui.painter().with_clip_rect(rect);
        let sun_col = Color32::from_rgb(255, 214, 110);
        if let (Some(s), Some(g)) = (
            project(view_proj, sky, rect),
            project(view_proj, ground, rect),
        ) {
            painter.add(egui::Shape::dashed_line(
                &[s, g],
                egui::Stroke::new(1.0, sun_col.gamma_multiply(0.6)),
                6.0,
                4.0,
            ));
            painter.circle_filled(s, 9.0, sun_col);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let v = egui::vec2(a.cos(), a.sin());
                painter.line_segment(
                    [s + v * 12.0, s + v * 17.0],
                    egui::Stroke::new(2.0, sun_col),
                );
            }
            painter.text(
                s + egui::vec2(20.0, -4.0),
                egui::Align2::LEFT_BOTTOM,
                format!("Sun {:.0}° up", self.view.sun_pitch.to_degrees()),
                egui::FontId::proportional(12.0),
                sun_col,
            );
        }
    }

    /// Size, triangle count and problems, drawn over the top-left of the view.
    fn overlay(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let area = rect.shrink(8.0);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        if let Some(e) = &self.load_error {
            child.colored_label(theme::p().err, e);
        }
        let Some(l) = &self.loaded else { return };
        child.label(
            RichText::new(format!(
                "LOD {} of {} · {} parts · {} triangles · {:.2} × {:.2} × {:.2} m",
                l.lod, l.lod_count, l.parts, l.triangles, l.size[0], l.size[1], l.size[2]
            ))
            .color(theme::p().text_dim)
            .small(),
        );
        if !l.costs.is_empty() {
            let each: Vec<String> = (l.costs.iter())
                .map(|c| budget::thousands(c.draw_calls))
                .collect();
            let text = match each.len() {
                1 => budget::draw_calls(l.costs[0].draw_calls),
                n => format!("Draw calls, LOD 0 to {}: {}", n - 1, each.join(" · ")),
            };
            child
                .label(RichText::new(text).color(theme::p().text_dim).small())
                .on_hover_ui(|ui| costs_table(ui, &l.costs));
        }
        if l.problems.is_empty() {
            return;
        }
        let label = format!(
            "{} problem{} putting it together (click to {})",
            l.problems.len(),
            if l.problems.len() == 1 { "" } else { "s" },
            if self.show_problems { "hide" } else { "show" }
        );
        if child
            .add(
                egui::Label::new(RichText::new(label).color(theme::p().warn))
                    .sense(egui::Sense::click()),
            )
            .clicked()
        {
            self.show_problems = !self.show_problems;
        }
        if self.show_problems {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(190))
                .inner_margin(6.0)
                .corner_radius(2.0)
                .show(&mut child, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(area.height() * 0.5)
                        .show(ui, |ui| {
                            for p in &l.problems {
                                ui.label(RichText::new(format!("• {p}")).small());
                            }
                            ui.weak("Missing parts are skipped; everything else is still shown.");
                        });
                });
        }
    }

    pub fn destroy(&mut self) {
        if let (Some(r), Some(gl)) = (&self.renderer, &self.gl) {
            r.lock().unwrap().destroy(gl);
        }
    }

    /// Show the Icon Maker window (the Screenshot button).
    pub fn open_icons(&mut self) {
        crashlog::action("icons: window opened");
        self.icons.open = true;
    }

    /// A frame for an icon: the model at rest, lights off, no grid, shadow,
    /// labels or overlays, a fixed sun from the front and above, on a
    /// see-through background.
    fn icon_frame(&self, view_proj: [f32; 16], eye: [f32; 3], mask: bool) -> Frame {
        let view = ViewSettings {
            mode: ViewMode::Lit,
            ambient_occlusion: self.view.ambient_occlusion,
            // Their light is matched to the official editor's pictures without them.
            reflections: false,
            shadow: false,
            normals: false,
            labels: false,
            ..ViewSettings::default()
        };
        // From the front, on the camera's side, and high: the side the icons
        // show is fully lit.
        let sun = {
            let v = [0.35f32, -0.55, 0.76];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / l)
        };
        Frame {
            sun,
            lamps: Arc::new(Vec::new()),
            inside: Default::default(),
            ground: None,
            reveal: None,
            cut: None,
            ring: Default::default(),
            flare: Default::default(),
            view_proj,
            eye,
            flip_v: self.flip_v,
            grid: false,
            highlight: Highlight::None,
            time: 0.0,
            pose: None,
            lights: LightSwitches {
                night: false,
                on: [false; 6],
                blink_lit: false,
            },
            view,
            lines: Arc::new(Vec::new()),
            hidden: Arc::new(self.hidden.clone()),
            decal: None,
            decal_solid: false,
            decal_gloss: 0.5,
            material: None,
            label_pose: None,
            see_through: true,
            no_extras: false,
            mask,
            exposure: ICON_EXPOSURE,
        }
    }

    /// Plan the pictures and ask the next paint to draw them.
    fn request_icons(&mut self) {
        self.icons.error = None;
        self.icons.notes.clear();
        let (Some(sc), Some(Source::Model(_, loc, _))) = (&self.anim_scene, &self.source) else {
            self.icons.error = Some("Icons are made from a single model: open a vehicle .mdl (for a multiple unit, each car's own .mdl).".into());
            return;
        };
        let file = loc.file.clone();
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let family = Family::guess(&file, &text);
        let stem = icons::stem(&file);
        let dir = icons::icons_dir(&file);
        let (lo, hi) = (sc.bb_min, sc.bb_max);
        let mut shots = Vec::new();
        for (i, kind) in IconKind::ALL.iter().enumerate() {
            if !self.icons.want[i] {
                continue;
            }
            let (w, h, vp, eye) = match kind {
                IconKind::Store => {
                    let (w, h) = icons::tga_size(&dir.join(kind.file_name(&stem)))
                        .unwrap_or(icons::STORE_DEFAULT);
                    let (vp, eye) = store_camera(lo, hi, w as f32 / h as f32);
                    (w, h, vp, eye)
                }
                IconKind::Small | IconKind::SmallCblend => {
                    let v = icons::small_view(lo, hi, family);
                    let (vp, eye) = side_camera(&v, lo, hi);
                    (v.width, v.height, vp, eye)
                }
                IconKind::Icon20 | IconKind::Icon20Cblend => {
                    let v = icons::icon20_view(lo, hi, family);
                    let (vp, eye) = side_camera(&v, lo, hi);
                    (v.width, v.height, vp, eye)
                }
            };
            shots.push((*kind, w, h, self.icon_frame(vp, eye, kind.is_mask())));
        }
        if shots.is_empty() {
            self.icons.error = Some("Tick at least one icon to make.".into());
            return;
        }
        // Recolour masks: read the materials' cblend maps now (the preview skips them).
        let mut textures = Vec::new();
        if shots.iter().any(|s| s.0.is_mask()) {
            let mut seen = std::collections::HashSet::new();
            for m in &sc.materials {
                let Some(p) = &m.cblend else { continue };
                if !seen.insert(p.clone()) {
                    continue;
                }
                match tpf3_formats::texture::load(p) {
                    Ok((img, _)) => textures.push((p.clone(), img)),
                    Err(e) => self
                        .icons
                        .notes
                        .push(format!("Recolour mask of \"{}\" skipped: {e}", m.path)),
                }
            }
            if textures.is_empty() {
                self.icons.notes.push(
                    "No material has a recolour map (map_cblend_dirt_rust), so the masks are empty: players can't recolour this vehicle.".into(),
                );
            }
        }
        if self.lod != 0 {
            self.icons.notes.push(format!(
                "Drawn from LOD {}, as the preview shows it.",
                self.lod
            ));
        }
        if !self.hidden.is_empty() {
            self.icons.notes.push(format!(
                "{} mesh{} hidden in the model tree {} left out.",
                self.hidden.len(),
                if self.hidden.len() == 1 { "" } else { "es" },
                if self.hidden.len() == 1 { "is" } else { "are" }
            ));
        }
        crashlog::action(format!(
            "icons: drawing {} pictures for {}",
            shots.len(),
            file.display()
        ));
        self.icons.request = Some(IconRequest { shots, textures });
    }

    /// Save the pictures once the GPU has drawn them.
    fn poll_icons(&mut self, ctx: &egui::Context) {
        let Some(slot) = &self.icons.pending else {
            return;
        };
        let Some(res) = slot.lock().unwrap().take() else {
            ctx.request_repaint();
            return;
        };
        self.icons.pending = None;
        let pics = match res {
            Ok(p) => p,
            Err(e) => {
                crashlog::action(format!("icons: {e}"));
                self.icons.error = Some(format!("Couldn't draw the icons: {e}"));
                return;
            }
        };
        let Some(Source::Model(_, loc, _)) = &self.source else {
            return;
        };
        let file = loc.file.clone();
        let stem = icons::stem(&file);
        let dir = icons::icons_dir(&file);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let family = Family::guess(&file, &text);
        self.icons.written.clear();
        for (kind, mut img) in pics {
            // Rail vehicles stand on a strip of track, as in the official icons.
            if family.has_track() && kind != IconKind::Store {
                let scale = img.height as f32 / icons::small_height(family) as f32;
                icons::add_track(
                    &mut img,
                    icons::ground_px(family, scale) as u32,
                    kind.is_mask(),
                );
            }
            let path = dir.join(kind.file_name(&stem));
            if let Err(e) = icons::save(&path, &img) {
                crashlog::action(format!("icons: {e}"));
                self.icons.error = Some(e);
                continue;
            }
            crashlog::action(format!(
                "icons: wrote {} ({} × {})",
                path.display(),
                img.width,
                img.height
            ));
            let tex = ctx.load_texture(
                format!("icon-{kind:?}"),
                egui::ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.pixels,
                ),
                egui::TextureOptions::LINEAR,
            );
            self.icons
                .written
                .push((kind, tex, path, [img.width, img.height]));
        }
        for (k, value) in icons::overridden_fields(&text, &stem) {
            self.icons.notes.push(format!(
                "The model sets {} = \"{value}\", so the game shows that file, not the new {}. Remove the line to use the new one.",
                k.description_field(),
                k.label().to_lowercase()
            ));
        }
    }

    fn icons_window(&mut self, ctx: &egui::Context) {
        if !self.icons.open {
            return;
        }
        let mut open = true;
        let mut go = false;
        let file = match &self.source {
            Some(Source::Model(_, l, _)) => Some(l.file.clone()),
            _ => None,
        };
        egui::Window::new("Icon Maker")
            .open(&mut open)
            .resizable(true)
            .default_size([560.0, 720.0])
            .show(ctx, |ui| {
                let Some(file) = file else {
                    ui.label("Icons are made from a single model. Open a vehicle .mdl (for a multiple unit, each car's own .mdl).");
                    return;
                };
                let stem = icons::stem(&file);
                let dir = icons::icons_dir(&file);
                ui.label(format!("Saved as {}/{}_…@2x.tga", dir.display(), stem));
                ui.weak("Side views are 16 px per metre like the base game's (112 px high, trams 96); the list icon is 40 px high. A store picture that's already there keeps its size; a new one is 512 × 288.");
                ui.add_space(4.0);
                for (i, k) in IconKind::ALL.iter().enumerate() {
                    let exists = dir.join(k.file_name(&stem)).is_file();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.icons.want[i], k.label())
                            .on_hover_text(k.hint());
                        if exists {
                            ui.weak("(replaces the one there)");
                        }
                    });
                }
                ui.add_space(4.0);
                let busy = self.icons.request.is_some() || self.icons.pending.is_some();
                match &self.icons_read_only {
                    Some(why) => {
                        ui.colored_label(theme::p().warn, why);
                    }
                    None => {
                        ui.horizontal(|ui| {
                            if theme::button_ex(ui, "Make icons", theme::Kind::Normal, !busy)
                                .clicked()
                            {
                                go = true;
                            }
                            if busy {
                                ui.spinner();
                            }
                        });
                    }
                }
                if let Some(e) = &self.icons.error {
                    ui.colored_label(theme::p().err, e);
                }
                for n in &self.icons.notes {
                    ui.colored_label(theme::p().warn, n);
                }
                if !self.icons.written.is_empty() {
                    ui.separator();
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        for (k, tex, path, [w, h]) in &self.icons.written {
                            ui.label(format!(
                                "{} · {} × {} · {}",
                                k.label(),
                                w,
                                h,
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ));
                            // Checkerboard-ish backing so see-through areas show.
                            let size = egui::vec2(*w as f32, *h as f32);
                            // Big pictures at reduced size so the small ones fit beside them.
                            let scale = (ui.available_width() / size.x)
                                .min(if size.x > 400.0 { 0.6 } else { 1.0 });
                            let (rect, _) =
                                ui.allocate_exact_size(size * scale, egui::Sense::hover());
                            ui.painter()
                                .rect_filled(rect, 0.0, Color32::from_rgb(70, 74, 80));
                            ui.painter().image(
                                tex.id(),
                                rect,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            ui.add_space(6.0);
                        }
                    });
                }
            });
        self.icons.open = open;
        if go {
            self.request_icons();
            ctx.request_repaint();
        }
    }
}

/// An orthographic side view from the -Y side, the front (+X) on the right,
/// the side the official editor's icons show.
fn side_camera(v: &icons::SideView, lo: [f32; 3], hi: [f32; 3]) -> ([f32; 16], [f32; 3]) {
    let depth = (hi[1] - lo[1]).max(1.0);
    let eye = [v.centre_x, lo[1] - 50.0, v.centre_z];
    let view = look_at(eye, [v.centre_x, lo[1] - 49.0, v.centre_z], [0.0, 0.0, 1.0]);
    let (hw, hh) = (
        v.width as f32 * 0.5 * v.m_per_px,
        v.height as f32 * 0.5 * v.m_per_px,
    );
    let proj = ortho(-hw, hw, -hh, hh, 1.0, 50.0 + depth + 50.0);
    (mul(&proj, &view), eye)
}

/// A three-quarter perspective view like the official editor's store picture:
/// the front (+X) on the right, the -Y side receding to the left, from a little
/// above the roof line and close enough that the model fills the picture.
fn store_camera(lo: [f32; 3], hi: [f32; 3], aspect: f32) -> ([f32; 16], [f32; 3]) {
    let (yaw, pitch, fov) = (-0.45f32, 0.05f32, 40f32.to_radians());
    let dir = [
        pitch.cos() * yaw.cos(),
        pitch.cos() * yaw.sin(),
        pitch.sin(),
    ];
    let target = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    let radius = (0..3)
        .map(|k| (hi[k] - lo[k]).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(0.5)
        * 0.5;
    let corners: Vec<[f32; 3]> = (0..8)
        .map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }))
        .collect();
    let make = |target: [f32; 3], dist: f32| {
        let eye = [0, 1, 2].map(|k| target[k] + dir[k] * dist);
        let near = (dist * 0.02).max(0.01);
        let vp = mul(
            &perspective(fov, aspect, near, dist + radius * 2.0 + 10.0),
            &look_at(eye, target, [0.0, 0.0, 1.0]),
        );
        (vp, eye)
    };
    // From a fixed distance (close, for the official pictures' strong
    // perspective), zoom and shift the picture itself so the box's corners
    // just fit: exact, where moving the camera to fit is not.
    let (vp, eye) = make(target, radius * 2.2);
    let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for c in &corners {
        let p: [f32; 4] = std::array::from_fn(|r| {
            vp[r] * c[0] + vp[4 + r] * c[1] + vp[8 + r] * c[2] + vp[12 + r]
        });
        let w = p[3].max(1e-4);
        x0 = x0.min(p[0] / w);
        x1 = x1.max(p[0] / w);
        y0 = y0.min(p[1] / w);
        y1 = y1.max(p[1] / w);
    }
    let s = 0.95 / ((x1 - x0) * 0.5).max((y1 - y0) * 0.5).max(1e-4);
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let mut crop = IDENTITY_F32;
    crop[0] = s;
    crop[5] = s;
    crop[12] = -s * cx;
    crop[13] = -s * cy;
    (mul(&crop, &vp), eye)
}

/// The name in front of a row above the view, in a column of its own so that the
/// rows line up.
fn row_name(ui: &mut egui::Ui, name: &str, strong: bool) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let column = theme::text_width(ui, "3D preview", &font).ceil();
    let gap = (column - theme::text_width(ui, name, &font)).max(0.0);
    if strong {
        ui.strong(name);
    } else {
        ui.label(name);
    }
    ui.add_space(gap);
}

/// In a row that wraps, moves to the next line unless `width` still fits on this one.
fn keep_together(ui: &mut egui::Ui, width: f32) {
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
}

fn centered_text(ui: &egui::Ui, rect: egui::Rect, text: &str) {
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(15.0),
        theme::p().muted,
    );
}

// ----- Rendering -----

/// A light source ready for the shader, in model space.
#[derive(Clone, Copy)]
struct Lamp {
    pos: [f32; 3],
    dir: [f32; 3],
    spot: bool,
    /// Of a tube along `dir`; 0 for the others.
    half_length: f32,
    /// Colour times strength.
    color: [f32; 3],
    radius: f32,
    cos_outer: f32,
    cos_inner: f32,
    interior_only: bool,
    back_face_lit: bool,
}

/// Where the load animation's sweep has got to: surfaces past `solid` (and
/// wireframe past `wire`) along `normal` aren't drawn yet.
#[derive(Clone, Copy)]
struct Reveal {
    normal: [f32; 3],
    wire: f32,
    solid: f32,
    /// Width of the glowing leading edge.
    band: f32,
}

/// Vertices, and a matrix and length per run of them.
type DecalDraw = (Arc<Vec<f32>>, Vec<([f32; 16], usize)>);

#[derive(Clone)]
struct Frame {
    /// Brightness of sunlit surfaces (1 for the preview; icons are brighter,
    /// like the official editor's).
    exposure: f32,
    /// Unit vector towards the sun.
    sun: [f32; 3],
    lamps: Arc<Vec<Lamp>>,
    /// Materials whose `lightMask` is being changed: whether interior lights reach them.
    inside: Arc<std::collections::HashMap<String, bool>>,
    /// Half-size of the ground plane, when light pools should show on it.
    ground: Option<f32>,
    reveal: Option<Reveal>,
    /// Nothing above this height is drawn.
    cut: Option<f32>,
    view_proj: [f32; 16],
    eye: [f32; 3],
    flip_v: bool,
    grid: bool,
    highlight: Highlight,
    time: f32,
    /// Per scene part: where the playing animation has moved it.
    pose: Option<Arc<Vec<[f32; 16]>>>,
    lights: LightSwitches,
    view: ViewSettings,
    /// Overlay line vertices (see [`view::overlay_lines`]).
    lines: Arc<Vec<f32>>,
    /// Triangles of the ring behind the model, in the same layout, added to
    /// what is already drawn.
    ring: Arc<Vec<f32>>,
    /// The effect Validate plays round the model.
    flare: Arc<Flare>,
    /// Meshes the model tree has hidden.
    hidden: Arc<std::collections::HashSet<String>>,
    /// Per label: where the playing animation has moved it. None hides labels.
    label_pose: Option<Arc<Vec<[f32; 16]>>>,
    /// The decal being placed: position, normal, uv per vertex, and where the
    /// animation has moved each run of vertices.
    decal: Option<DecalDraw>,
    /// It's a raised plate: a solid, not a picture laid over what's behind.
    decal_solid: bool,
    /// How shiny it is, when it isn't a plate.
    decal_gloss: f32,
    /// A material being edited: its file, and how it would look saved.
    material: Option<(PathBuf, MaterialLook)>,
    /// Icons: clear to fully see-through instead of the background colour.
    see_through: bool,
    /// Leave out the triangles lit up over the model.
    no_extras: bool,
    /// Icons: draw the recolour mask instead of the model's colours.
    mask: bool,
}

/// The preview's light switches.
#[derive(Clone, Copy)]
struct LightSwitches {
    night: bool,
    /// Indexed like [`LightKind::ALL`].
    on: [bool; 6],
    /// Blinkers are lit in this half of their cycle.
    blink_lit: bool,
}

impl LightSwitches {
    fn is_on(&self, k: LightKind) -> bool {
        let i = LightKind::ALL.iter().position(|x| *x == k).unwrap_or(0);
        self.on[i] && (k != LightKind::Blink || self.blink_lit)
    }
}

struct GpuPart {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertices: i32,
    texture: Option<PathBuf>,
    transparent: bool,
    cutout: bool,
    /// Index into the scene's parts (and the pose).
    part: usize,
    light: Option<LightKind>,
    interior: bool,
    mga: Option<PathBuf>,
    normal: Option<PathBuf>,
    gloss_in_alpha: bool,
    look: MaterialLook,
    material_file: Option<PathBuf>,
    /// `map_cblend_dirt_rust` as the material names it; only uploaded when
    /// icons are made or the colour blend / dirt / rust preview is on (see
    /// [`Renderer::add_textures`]).
    cblend: Option<PathBuf>,
    /// Short lines along the vertex normals, for the Normals overlay.
    normal_lines: Option<(glow::VertexArray, glow::Buffer, i32)>,
    /// Short lines along the vertex tangents, for the Tangents overlay.
    tangent_lines: Option<(glow::VertexArray, glow::Buffer, i32)>,
    mesh_path: String,
    material_path: Option<String>,
    /// Centre, for sorting see-through parts back to front.
    centre: [f32; 3],
}

/// A label on the GPU: a textured quad in its own plane.
struct GpuLabel {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    tex: glow::Texture,
    /// Index into the scene's labels (and the label pose).
    index: usize,
    /// Colour times `alpha` in w.
    tint: [f32; 4],
    emissive: bool,
}

/// An [`Extra`] on the GPU.
struct GpuExtra {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertices: i32,
    tint: [f32; 4],
}

pub struct Renderer {
    program: glow::Program,
    extras: Vec<GpuExtra>,
    /// Faces of the Lights panel's lights.
    lamp_parts: Vec<GpuPart>,
    labels: Vec<GpuLabel>,
    white: glow::Texture,
    /// What shiny surfaces reflect (see [`crate::surroundings`]).
    surroundings: Option<glow::Texture>,
    parts: Vec<GpuPart>,
    textures: HashMap<PathBuf, glow::Texture>,
    grid: Option<(glow::VertexArray, glow::Buffer, i32)>,
    /// A unit square on the ground, scaled to size when drawn.
    ground: Option<(glow::VertexArray, glow::Buffer)>,
    /// For overlay lines rebuilt every frame.
    lines: Option<(glow::VertexArray, glow::Buffer)>,
    /// For the decal being placed, also rebuilt every frame.
    decal: Option<(glow::VertexArray, glow::Buffer)>,
    /// Its picture, and which one that is.
    decal_picture: Option<(glow::Texture, u64)>,
    /// Its metal, gloss and AO, when it's a raised plate.
    decal_finish: Option<glow::Texture>,
    /// OpenGL ES has no wireframe mode.
    pub is_es: bool,
    /// Compressed texture formats the GPU takes as they are.
    gpu_formats: GpuFormats,
    /// Uniform locations, looked up once instead of on every draw.
    uniforms: std::cell::RefCell<HashMap<&'static str, Option<glow::UniformLocation>>>,
    /// While a well is shown: the parts it changed (index into `parts`) with
    /// their own buffers and vertex counts, to put back afterwards.
    set_aside: Vec<(usize, glow::VertexArray, glow::Buffer, i32)>,
}

const VERT: &str = r#"
in vec3 a_pos;
in vec3 a_nrm;
in vec2 a_uv;
uniform mat4 u_view_proj;
uniform mat4 u_model;
uniform float u_flip;
out vec3 v_nrm;
out vec2 v_uv;
out vec3 v_pos;
void main() {
    vec4 p = u_model * vec4(a_pos, 1.0);
    v_nrm = mat3(u_model) * a_nrm;
    v_uv = vec2(a_uv.x, u_flip > 0.5 ? 1.0 - a_uv.y : a_uv.y);
    v_pos = p.xyz;
    gl_Position = u_view_proj * p;
}
"#;

const FRAG: &str = r#"
in vec3 v_nrm;
in vec2 v_uv;
in vec3 v_pos;
uniform sampler2D u_tex;
uniform sampler2D u_mga;
uniform float u_has_mga;
uniform sampler2D u_nrm;
uniform float u_has_nrm;
uniform float u_normal_scale;
uniform vec3 u_albedo_scale;
uniform float u_alpha_scale;
// Metal, gloss and AO where there's no texture of them.
uniform vec3 u_finish;
uniform float u_gloss_a;
uniform samplerCube u_env;
uniform float u_env_top;
uniform float u_real;
uniform float u_glass;
uniform sampler2D u_cbl;
uniform float u_has_cbl;
uniform vec3 u_cb_color;
uniform vec3 u_wear;
uniform float u_ao;
uniform int u_mode;
uniform float u_vcol;
uniform vec4 u_tint;
uniform float u_lit;
uniform float u_glow;
uniform float u_opaque;
uniform float u_alpha_min;
uniform float u_alpha_max;
uniform float u_sun;
uniform vec3 u_extra;
uniform vec3 u_eye;
uniform vec3 u_sun_dir;
// Light sources: position + shape (0 spot, 1 point), direction + cos(outer),
// colour * strength + reach, cos(inner) + interior-only + back-face-lit + half the
// length of a tube along the direction.
uniform int u_nlamps;
uniform vec4 u_lpos[16];
uniform vec4 u_ldir[16];
uniform vec4 u_lcol[16];
uniform vec4 u_lopt[16];
uniform float u_interior;
// Ground plane: flat colour plus the light that lands on it.
uniform float u_ground;
// Load animation: nothing past dot(xyz, pos) > w; a glowing edge u_edge wide.
uniform vec4 u_clip;
uniform float u_edge;
uniform vec3 u_edge_col;
out vec4 out_color;

// How a point is lit: base colour in linear light, metal, gloss, AO.
struct Surface { vec3 n; vec3 v; vec3 base; float metal; float rough; float ao; };

vec3 to_linear(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }

// Khronos PBR Neutral: keeps base colours as they are and rolls off highlights.
vec3 to_screen(vec3 c) {
    float x = min(c.r, min(c.g, c.b));
    c -= x < 0.08 ? x - 6.25 * x * x : 0.04;
    float peak = max(c.r, max(c.g, c.b));
    if (peak > 0.76) {
        float now = 1.0 - 0.0576 / (peak + 0.24 - 0.76);
        c *= now / peak;
        c = mix(c, vec3(now), 1.0 - 1.0 / (0.15 * (peak - now) + 1.0));
    }
    return pow(clamp(c, 0.0, 1.0), vec3(1.0 / 2.2));
}

// The highlight of one light in direction l (GGX), before its brightness.
vec3 highlight(Surface s, vec3 l) {
    float nl = max(dot(s.n, l), 0.0);
    if (nl <= 0.0) return vec3(0.0);
    vec3 h = normalize(l + s.v);
    float nh = max(dot(s.n, h), 0.0);
    float nv = max(dot(s.n, s.v), 0.001);
    float r = max(s.rough, 0.09);
    float a2 = r * r * r * r;
    float d = nh * nh * (a2 - 1.0) + 1.0;
    float spread = a2 / (3.14159 * d * d);
    float shade = 0.5 / (nl * sqrt(nv * nv * (1.0 - a2) + a2) + nv * sqrt(nl * nl * (1.0 - a2) + a2));
    vec3 f0 = mix(vec3(0.04), s.base, s.metal);
    vec3 f = f0 + (1.0 - f0) * pow(1.0 - max(dot(s.v, h), 0.0), 5.0);
    return f * spread * shade * nl;
}

// The light that lands on a surface facing n; adds its highlights to `shine`.
vec3 lamps(vec3 p, vec3 n, Surface s, inout vec3 shine) {
    vec3 sum = vec3(0.0);
    for (int i = 0; i < u_nlamps; i++) {
        if (u_lopt[i].y > 0.5 && u_interior < 0.5) continue;
        vec3 to_l = u_lpos[i].xyz - p;
        // From the nearest point of a tube.
        float along = clamp(-dot(to_l, u_ldir[i].xyz), -u_lopt[i].w, u_lopt[i].w);
        to_l += u_ldir[i].xyz * along;
        float d = length(to_l);
        vec3 l = to_l / max(d, 0.0001);
        float f = clamp(1.0 - d / u_lcol[i].w, 0.0, 1.0);
        f *= f;
        if (u_lpos[i].w < 0.5) {
            f *= smoothstep(u_ldir[i].w, u_lopt[i].x, dot(-l, u_ldir[i].xyz));
        }
        float nd = dot(n, l);
        nd = u_lopt[i].z > 0.5 ? abs(nd) : max(nd, 0.0);
        sum += u_lcol[i].rgb * f * nd;
        if (u_real > 0.5 && f > 0.0) shine += u_lcol[i].rgb * f * highlight(s, l);
    }
    return sum;
}

// The normal map's bumps on a surface facing n. The directions the texture runs in
// come from how it changes across the screen, so no tangents are needed.
vec3 bumped(vec3 n) {
    vec3 px = dFdx(v_pos), py = dFdy(v_pos);
    vec2 tx = dFdx(v_uv), ty = dFdy(v_uv);
    vec3 a = cross(py, n), b = cross(n, px);
    vec3 t = a * tx.x + b * ty.x;
    vec3 u = a * tx.y + b * ty.y;
    float most = max(dot(t, t), dot(u, u));
    if (most < 1e-20) return n;
    vec2 m = (texture(u_nrm, v_uv).rg * 255.0 - 128.0) / 127.0;
    float up = sqrt(max(1.0 - dot(m, m), 0.0));
    m *= u_normal_scale;
    return normalize((t * m.x + u * m.y) * inversesqrt(most) + n * max(up, 0.05));
}

void main() {
    // Overlays carry their colour where a normal would be, and how see-through
    // they are where a texture coordinate would.
    if (u_vcol > 0.5) {
        out_color = vec4(v_nrm, 1.0 - v_uv.x);
        return;
    }
    float ahead = u_clip.w - dot(u_clip.xyz, v_pos);
    if (ahead < 0.0) discard;
    if (u_ground > 0.5) {
        vec3 none = vec3(0.0);
        vec3 up = vec3(0.0, 0.0, 1.0);
        Surface s = Surface(up, up, none, 0.0, 1.0, 1.0);
        vec3 g = u_tint.rgb + vec3(0.42) * lamps(v_pos, up, s, none);
        out_color = vec4(g, 1.0);
        return;
    }
    vec4 c = texture(u_tex, v_uv) * u_tint;
    float gloss_a = c.a;
    c.rgb *= pow(max(u_albedo_scale, 0.0), vec3(1.0 / 2.2));
    c.a = min(c.a * u_alpha_scale, 1.0);
    // Cut-outs and the two passes of see-through materials.
    if (c.a < u_alpha_min || c.a > u_alpha_max) discard;
    vec3 rgb = c.rgb;
    vec3 n = normalize(v_nrm);
    vec3 to_eye = normalize(u_eye - v_pos);
    if (dot(n, to_eye) < 0.0) n = -n;
    vec3 mga = u_has_mga > 0.5 ? texture(u_mga, v_uv).rgb : u_finish;
    if (u_gloss_a > 0.5) mga.g = gloss_a;
    // View modes: 1 geometry, 3 flat, 4 normals, 5 metal, 6 gloss, 7 AO.
    if (u_mode == 4) { out_color = vec4(n * 0.5 + 0.5, 1.0); return; }
    if (u_mode == 5) { out_color = vec4(vec3(mga.r), 1.0); return; }
    if (u_mode == 6) { out_color = vec4(vec3(mga.g), 1.0); return; }
    if (u_mode == 7) { out_color = vec4(vec3(mga.b), 1.0); return; }
    // 8: recolour mask for icons, the red channel of map_cblend_dirt_rust.
    if (u_mode == 8) {
        float m = u_has_cbl > 0.5 ? texture(u_cbl, v_uv).r : 0.0;
        out_color = vec4(vec3(m), u_opaque > 0.5 ? 1.0 : c.a);
        return;
    }
    if (u_mode == 1 && u_lit > 0.5) rgb = vec3(0.72);
    // Colour blend, dirt and rust (R, G, B of map_cblend_dirt_rust; TPF2 layout).
    if (u_has_cbl > 0.5 && u_mode == 0) {
        vec3 m = texture(u_cbl, v_uv).rgb;
        rgb = mix(rgb, rgb * u_cb_color * 1.6, m.r * u_wear.x);
        rgb = mix(rgb, vec3(0.32, 0.27, 0.21), m.g * u_wear.y);
        rgb = mix(rgb, vec3(0.42, 0.20, 0.08), m.b * u_wear.z);
        // Dirt and rust are dull.
        mga.rg *= 1.0 - 0.85 * max(m.g * u_wear.y, m.b * u_wear.z);
    }
    if (u_lit > 0.5 && u_real > 0.5 && u_mode == 0) {
        vec3 face = n;
        if (u_has_nrm > 0.5) n = bumped(n);
        float ao = u_ao > 0.5 ? mga.b : 1.0;
        Surface s = Surface(n, to_eye, to_linear(rgb), mga.r, clamp(1.0 - mga.g, 0.0, 1.0), ao);
        // Not all the way to linear light, or night would be black.
        float day = pow(u_sun, 1.4);
        float d = max(dot(n, u_sun_dir), 0.0);
        // A bump can't catch a sun that is behind the surface.
        d *= smoothstep(-0.1, 0.1, dot(face, u_sun_dir));
        // Nor one that has set.
        d *= smoothstep(-0.05, 0.05, u_sun_dir.z);
        vec3 shine = vec3(0.0);
        vec3 light = vec3((mix(0.24, 0.42, 0.5 + 0.5 * n.z) * ao + 0.78 * d * mix(1.0, ao, 0.5)) * day)
            + 0.7 * u_extra + 0.6 * lamps(v_pos, n, s, shine);
        vec3 matte = s.base * (1.0 - s.metal) * light;
        shine += 2.4 * day * smoothstep(0.0, 0.02, d) * highlight(s, u_sun_dir);
        // The surroundings, as blurred as the surface is rough (Karis' split sum).
        float nv = max(dot(n, to_eye), 0.0);
        vec3 f0 = mix(vec3(0.04), s.base, s.metal);
        vec4 r = s.rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
        float k = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
        vec2 fr = vec2(-1.04, 1.04) * k + r.zw;
        vec3 way = reflect(-to_eye, n);
        vec3 around = textureLod(u_env, way, s.rough * u_env_top).rgb;
        // Creases, and the inside of a vehicle, don't see the sky.
        float open = clamp(pow(nv + ao, exp2(-16.0 * s.rough - 1.0)) - 1.0 + ao, 0.0, 1.0);
        open *= clamp(1.0 + 2.0 * dot(way, face), 0.0, 1.0);
        open *= u_interior > 0.5 ? 0.35 : 1.0;
        shine += around * (f0 * fr.x + fr.y) * open * day;
        rgb = to_screen(matte + shine);
        // Glass is see-through, what it reflects isn't.
        if (u_glass > 0.5) {
            vec3 plain = to_screen(matte);
            rgb = plain * c.a + (rgb - plain);
        }
    } else if (u_lit > 0.5 && u_mode != 3) {
        float d = max(dot(n, u_sun_dir), 0.0);
        float sky = 0.5 + 0.5 * n.z;
        vec3 none = vec3(0.0);
        float ao = (u_ao > 0.5 && u_mode == 0) ? mga.b : 1.0;
        rgb *= (0.30 * ao + 0.15 * sky * ao + 0.70 * d * mix(1.0, ao, 0.5)) * u_sun + u_extra
            + 0.6 * lamps(v_pos, n, Surface(n, n, rgb, 0.0, 1.0, 1.0), none);
    } else if (u_glass > 0.5) {
        rgb *= c.a;
    }
    float cover = u_glass > 0.5 ? c.a : 1.0;
    rgb = mix(rgb, vec3(1.0, 0.55, 0.1) * cover, u_glow);
    if (ahead < u_edge) rgb = mix(rgb, u_edge_col * cover, 1.0 - ahead / u_edge);
    out_color = vec4(rgb, u_opaque > 0.5 ? 1.0 : c.a);
}
"#;

impl Renderer {
    fn new(gl: &glow::Context) -> Result<Self, String> {
        let sv = egui_glow::ShaderVersion::get(gl);
        if !sv.is_new_shader_interface() {
            return Err(format!(
                "the graphics driver only offers {sv:?}; the preview needs OpenGL 3.3 or OpenGL ES 3.0"
            ));
        }
        let header = format!(
            "{}\n{}",
            sv.version_declaration(),
            if sv.version_declaration().contains(" es") {
                "precision highp float;"
            } else {
                ""
            }
        );
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src, name) in [
                (glow::VERTEX_SHADER, VERT, "vertex"),
                (glow::FRAGMENT_SHADER, FRAG, "fragment"),
            ] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, &format!("{header}\n{src}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(format!(
                        "{name} shader didn't compile ({}): {}",
                        sv.version_declaration(),
                        gl.get_shader_info_log(s)
                    ));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.bind_attrib_location(program, 0, "a_pos");
            gl.bind_attrib_location(program, 1, "a_nrm");
            gl.bind_attrib_location(program, 2, "a_uv");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(format!(
                    "shaders didn't link: {}",
                    gl.get_program_info_log(program)
                ));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            let white = upload_texture(
                gl,
                &Rgba {
                    width: 1,
                    height: 1,
                    pixels: vec![255; 4],
                },
            )?;
            let mut r = Renderer {
                program,
                extras: Vec::new(),
                lamp_parts: Vec::new(),
                labels: Vec::new(),
                white,
                surroundings: None,
                parts: Vec::new(),
                textures: HashMap::new(),
                grid: None,
                ground: None,
                lines: None,
                decal: None,
                decal_picture: None,
                decal_finish: None,
                is_es: sv.version_declaration().contains(" es"),
                gpu_formats: gpu_formats(gl),
                uniforms: Default::default(),
                set_aside: Vec::new(),
            };
            crashlog::action(format!(
                "3D preview: GPU takes compressed textures: {:?}",
                r.gpu_formats
            ));
            r.grid = Some(r.make_grid(gl)?);
            let mut q: Vec<f32> = Vec::new();
            for (x, y) in [
                (-1.0, -1.0),
                (1.0, -1.0),
                (1.0, 1.0),
                (-1.0, -1.0),
                (1.0, 1.0),
                (-1.0, 1.0),
            ] {
                q.extend_from_slice(&[x, y, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            }
            r.ground = Some(make_vao(gl, &q)?);
            r.lines = Some(make_vao(gl, &[0.0; 16])?);
            r.decal = Some(make_vao(gl, &[0.0; 24])?);
            Ok(r)
        }
    }

    fn make_grid(
        &self,
        gl: &glow::Context,
    ) -> Result<(glow::VertexArray, glow::Buffer, i32), String> {
        let mut v: Vec<f32> = Vec::new();
        let n = 20;
        for i in -n..=n {
            let f = i as f32;
            let e = n as f32;
            for (a, b) in [([f, -e], [f, e]), ([-e, f], [e, f])] {
                for p in [a, b] {
                    v.extend_from_slice(&[p[0], p[1], 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                }
            }
        }
        let (vao, vbo) = unsafe { make_vao(gl, &v)? };
        Ok((vao, vbo, (v.len() / 8) as i32))
    }

    fn clear_labels(&mut self, gl: &glow::Context) {
        unsafe {
            for l in self.labels.drain(..) {
                gl.delete_vertex_array(l.vao);
                gl.delete_buffer(l.vbo);
                gl.delete_texture(l.tex);
            }
        }
    }

    /// Draw every label of the scene into a texture, with `texts` as demo text.
    fn set_labels(
        &mut self,
        gl: &glow::Context,
        sc: &Scene,
        texts: &crate::labels::LabelTexts,
    ) -> Result<(), String> {
        self.clear_labels(gl);
        for (index, l) in sc.labels.iter().enumerate() {
            let text = texts.text_for(l);
            let Some(img) = crate::labels::render(l, &text) else {
                continue;
            };
            let m = &l.transf;
            let at = |x: f32, y: f32| [0, 1, 2].map(|r| m[r] * x + m[4 + r] * y + m[12 + r]);
            let o = at(0.0, 0.0);
            let (ax, ay) = (at(1.0, 0.0), at(0.0, 1.0));
            let n = face_normal(o, ax, ay);
            let [x0, y0, x1, y1] = img.quad;
            let mut v: Vec<f32> = Vec::with_capacity(48);
            // Counter-clockwise seen from the front (X × Y).
            for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
                let p = at(x, y);
                let uv = [(x - x0) / (x1 - x0), (y1 - y) / (y1 - y0)];
                v.extend_from_slice(&[p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]);
            }
            unsafe {
                let tex = upload_texture(gl, &img.image)?;
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                for w in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, w, glow::CLAMP_TO_EDGE as i32);
                }
                gl.bind_texture(glow::TEXTURE_2D, None);
                let (vao, vbo) = make_vao(gl, &v)?;
                self.labels.push(GpuLabel {
                    vao,
                    vbo,
                    tex,
                    index,
                    tint: [l.color[0], l.color[1], l.color[2], l.alpha],
                    emissive: l.emissive,
                });
            }
        }
        Ok(())
    }

    /// Show changed geometry in place of the loaded parts, or put them back.
    fn show_well(
        &mut self,
        gl: &glow::Context,
        sc: &Scene,
        preview: Option<&WellPreview>,
    ) -> Result<(), String> {
        for (i, vao, vbo, n) in std::mem::take(&mut self.set_aside) {
            let p = &mut self.parts[i];
            unsafe {
                gl.delete_vertex_array(p.vao);
                gl.delete_buffer(p.vbo);
            }
            (p.vao, p.vbo, p.vertices) = (vao, vbo, n);
        }
        // The well's own part is always the last one.
        if self.parts.last().is_some_and(|p| p.part == WELL_PART) {
            if let Some(p) = self.parts.pop() {
                unsafe {
                    gl.delete_vertex_array(p.vao);
                    gl.delete_buffer(p.vbo);
                }
            }
        }
        let keys = ["pan well colour", "pan well mga"].map(PathBuf::from);
        for k in &keys {
            if let Some(t) = self.textures.remove(k) {
                unsafe { gl.delete_texture(t) };
            }
        }
        let Some(preview) = preview else {
            return Ok(());
        };
        for (node, submesh, d) in &preview.parts {
            let at = self.parts.iter().position(|p| {
                sc.parts
                    .get(p.part)
                    .is_some_and(|s| s.node == *node && s.submesh == *submesh)
            });
            let Some(i) = at else { continue };
            let (vao, vbo) =
                unsafe { make_vao(gl, &interleave(&d.positions, &d.normals, &d.uvs))? };
            let p = &mut self.parts[i];
            self.set_aside.push((i, p.vao, p.vbo, p.vertices));
            (p.vao, p.vbo, p.vertices) = (vao, vbo, d.positions.len() as i32);
        }
        if let Some((d, colour, mga)) = &preview.own {
            let (vao, vbo) =
                unsafe { make_vao(gl, &interleave(&d.positions, &d.normals, &d.uvs))? };
            for (k, img) in keys.iter().zip([colour, mga]) {
                let t = unsafe { upload_texture(gl, img)? };
                self.textures.insert(k.clone(), t);
            }
            let [colour, mga] = keys;
            self.parts.push(GpuPart {
                vao,
                vbo,
                vertices: d.positions.len() as i32,
                texture: Some(colour),
                transparent: false,
                cutout: false,
                part: WELL_PART,
                light: None,
                interior: false,
                mga: Some(mga),
                normal: None,
                gloss_in_alpha: false,
                look: MaterialLook::default(),
                material_file: None,
                cblend: None,
                normal_lines: None,
                tangent_lines: None,
                mesh_path: String::new(),
                material_path: None,
                centre: d.positions.first().copied().unwrap_or_default(),
            });
        }
        Ok(())
    }

    fn clear(&mut self, gl: &glow::Context) {
        self.clear_labels(gl);
        for (_, vao, vbo, _) in self.set_aside.drain(..) {
            unsafe {
                gl.delete_vertex_array(vao);
                gl.delete_buffer(vbo);
            }
        }
        unsafe {
            for p in self.parts.drain(..).chain(self.lamp_parts.drain(..)) {
                gl.delete_vertex_array(p.vao);
                gl.delete_buffer(p.vbo);
                for (vao, vbo, _) in [p.normal_lines, p.tangent_lines].into_iter().flatten() {
                    gl.delete_vertex_array(vao);
                    gl.delete_buffer(vbo);
                }
            }
            for (_, t) in self.textures.drain() {
                gl.delete_texture(t);
            }
        }
    }

    /// Show the faces of these lights, instead of the ones before.
    fn set_lamps(&mut self, gl: &glow::Context, faces: &[ShownFace]) -> Result<(), String> {
        for p in self.lamp_parts.drain(..) {
            unsafe {
                gl.delete_vertex_array(p.vao);
                gl.delete_buffer(p.vbo);
            }
        }
        for f in faces.iter().filter(|f| f.shell.positions.len() >= 3) {
            let key = PathBuf::from(format!("lamp {}", f.picture));
            if !self.textures.contains_key(&key) {
                let t = unsafe { upload_texture(gl, &f.image)? };
                self.textures.insert(key.clone(), t);
            }
            let s = &f.shell;
            let (vao, vbo) =
                unsafe { make_vao(gl, &interleave(&s.positions, &s.normals, &s.uvs))? };
            self.lamp_parts.push(GpuPart {
                vao,
                vbo,
                vertices: s.positions.len() as i32,
                texture: Some(key),
                transparent: false,
                cutout: false,
                part: LAMP_PART,
                light: f.glows,
                interior: false,
                mga: None,
                normal: None,
                gloss_in_alpha: false,
                look: match f.glows {
                    Some(_) => MaterialLook {
                        emissive_color: f.color,
                        ..Default::default()
                    },
                    None => MaterialLook {
                        albedo_scale: f.color,
                        ..Default::default()
                    },
                },
                material_file: None,
                cblend: None,
                normal_lines: None,
                tangent_lines: None,
                mesh_path: String::new(),
                material_path: None,
                centre: s.positions[0],
            });
        }
        Ok(())
    }

    fn set_extras(&mut self, gl: &glow::Context, extras: &[Extra]) -> Result<(), String> {
        for e in self.extras.drain(..) {
            unsafe {
                gl.delete_vertex_array(e.vao);
                gl.delete_buffer(e.vbo);
            }
        }
        for e in extras.iter().filter(|e| e.triangles.len() >= 3) {
            let mut v = Vec::with_capacity(e.triangles.len() * 8);
            for t in e.triangles.as_chunks::<3>().0 {
                let n = face_normal(t[0], t[1], t[2]);
                for p in t {
                    v.extend_from_slice(&[p[0], p[1], p[2], n[0], n[1], n[2], 0.0, 0.0]);
                }
            }
            let (vao, vbo) = unsafe { make_vao(gl, &v)? };
            let c = |x: u8| f32::from(x) / 255.0;
            self.extras.push(GpuExtra {
                vao,
                vbo,
                vertices: (v.len() / 8) as i32,
                tint: [c(e.color.r()), c(e.color.g()), c(e.color.b()), e.alpha],
            });
        }
        Ok(())
    }

    /// The highlight and the part about to be added: solid-looking where they can be
    /// seen, faint where something is in front.
    unsafe fn paint_extras(&self, gl: &glow::Context) {
        let u = |n: &'static str| self.uniform(gl, n);
        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(-1.0, -4.0);
        gl.depth_mask(false);
        gl.uniform_1_i32(u("u_mode").as_ref(), 0);
        gl.uniform_1_i32(u("u_nlamps").as_ref(), 0);
        gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_lit").as_ref(), 1.0);
        gl.uniform_1_f32(u("u_interior").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_has_mga").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_has_cbl").as_ref(), 0.0);
        gl.uniform_3_f32(u("u_extra").as_ref(), 0.3, 0.3, 0.3);
        gl.uniform_1_f32(u("u_alpha_min").as_ref(), -1.0);
        gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
        gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &IDENTITY_F32);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
        for (func, alpha) in [(glow::GREATER, 0.3), (glow::LEQUAL, 1.0)] {
            gl.depth_func(func);
            // The part in sight hides its own back.
            gl.depth_mask(func == glow::LEQUAL);
            for e in &self.extras {
                let t = e.tint;
                gl.uniform_4_f32(u("u_tint").as_ref(), t[0], t[1], t[2], t[3] * alpha);
                gl.bind_vertex_array(Some(e.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, e.vertices);
            }
        }
        gl.depth_func(glow::LEQUAL);
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.disable(glow::BLEND);
        gl.depth_mask(true);
    }

    fn destroy(&mut self, gl: &glow::Context) {
        let _ = self.set_extras(gl, &[]);
        self.clear(gl);
        unsafe {
            if let Some((vao, vbo, _)) = self.grid.take() {
                gl.delete_vertex_array(vao);
                gl.delete_buffer(vbo);
            }
            if let Some((vao, vbo)) = self.ground.take() {
                gl.delete_vertex_array(vao);
                gl.delete_buffer(vbo);
            }
            for (vao, vbo) in [self.lines.take(), self.decal.take()].into_iter().flatten() {
                gl.delete_vertex_array(vao);
                gl.delete_buffer(vbo);
            }
            if let Some(t) = self.decal_finish.take() {
                gl.delete_texture(t);
            }
            if let Some((t, _)) = self.decal_picture.take() {
                gl.delete_texture(t);
            }
            gl.delete_texture(self.white);
            if let Some(t) = self.surroundings.take() {
                gl.delete_texture(t);
            }
            gl.delete_program(self.program);
        }
    }

    fn uniform(&self, gl: &glow::Context, name: &'static str) -> Option<glow::UniformLocation> {
        *self
            .uniforms
            .borrow_mut()
            .entry(name)
            .or_insert_with(|| unsafe { gl.get_uniform_location(self.program, name) })
    }

    fn upload(
        &mut self,
        gl: &glow::Context,
        sc: &Scene,
        prepared: Vec<Prepared>,
    ) -> Result<(), String> {
        self.clear(gl);
        if self.surroundings.is_none() {
            // Without them everything still shows, with the plain lighting.
            self.surroundings = unsafe { upload_surroundings(gl) }
                .map_err(|e| crashlog::action(format!("3D preview: surroundings: {e}")))
                .ok();
        }
        for (path, img) in &sc.textures {
            let t = unsafe { upload_texture(gl, img)? };
            self.textures.insert(path.clone(), t);
        }
        for (path, c) in &sc.gpu_textures {
            // A refused texture leaves its parts grey; the rest still shows.
            match unsafe { upload_compressed(gl, c) } {
                Ok(t) => {
                    self.textures.insert(path.clone(), t);
                }
                Err(e) => crashlog::action(format!("3D preview: {}: {e}", path.display())),
            }
        }
        for (pi, (p, prep)) in sc.parts.iter().zip(prepared).enumerate() {
            let n = p.positions.len();
            if n < 3 {
                continue;
            }
            let (vao, vbo) = unsafe { make_vao(gl, &prep.verts)? };
            let nl = prep.normal_lines;
            let centre = prep.centre;
            let normal_lines = if nl.is_empty() {
                None
            } else {
                let (a, b) = unsafe { make_vao(gl, &nl)? };
                Some((a, b, (nl.len() / 8) as i32))
            };
            let tl = prep.tangent_lines;
            let tangent_lines = if tl.is_empty() {
                None
            } else {
                let (a, b) = unsafe { make_vao(gl, &tl)? };
                Some((a, b, (tl.len() / 8) as i32))
            };
            let mat = p.material.map(|i| &sc.materials[i]);
            self.parts.push(GpuPart {
                vao,
                vbo,
                vertices: n as i32,
                texture: mat.and_then(|m| m.albedo.clone()),
                transparent: mat.is_some_and(|m| m.transparent),
                cutout: mat.is_some_and(|m| m.cutout),
                part: pi,
                light: p.light,
                interior: mat.is_some_and(|m| m.interior),
                mga: mat.and_then(|m| m.mga.clone()),
                normal: mat.and_then(|m| m.normal.clone()),
                gloss_in_alpha: mat.is_some_and(|m| m.gloss_in_alpha),
                look: mat.map(|m| m.look).unwrap_or_default(),
                material_file: mat.and_then(|m| m.file.clone()),
                cblend: mat.and_then(|m| m.cblend.clone()),
                normal_lines,
                tangent_lines,
                mesh_path: p.mesh_path.clone(),
                material_path: mat.map(|m| m.path.clone()),
                centre,
            });
        }
        Ok(())
    }

    /// Put extra textures on the GPU (the recolour masks the icons need),
    /// under the paths the parts know them by. Ones already there are skipped.
    fn add_textures(&mut self, gl: &glow::Context, textures: &[(PathBuf, Rgba)]) {
        for (path, img) in textures {
            if self.textures.contains_key(path) {
                continue;
            }
            match unsafe { upload_texture(gl, img) } {
                Ok(t) => {
                    self.textures.insert(path.clone(), t);
                }
                Err(e) => crashlog::action(format!("icons: {}: {e}", path.display())),
            }
        }
    }

    /// Put the picture of the decal being placed on the GPU, if it's a new one.
    fn set_decal_picture(&mut self, gl: &glow::Context, d: &decals::Drawn) {
        if self.decal_picture.is_some_and(|(_, id)| id == d.picture_id) {
            return;
        }
        match unsafe { upload_texture(gl, &d.picture) } {
            Ok(t) => {
                if let Some((old, _)) = self.decal_picture.replace((t, d.picture_id)) {
                    unsafe { gl.delete_texture(old) };
                }
            }
            Err(e) => crashlog::action(format!("decal picture: {e}")),
        }
        let finish = d.finish.as_ref().and_then(|f| {
            unsafe { upload_texture(gl, f) }
                .map_err(|e| crashlog::action(format!("decal finish: {e}")))
                .ok()
        });
        if let Some(old) = std::mem::replace(&mut self.decal_finish, finish) {
            unsafe { gl.delete_texture(old) };
        }
    }

    /// Draw `f` into a picture of its own, `w` × `h` pixels: drawn `ss` times
    /// bigger and shrunk, for smooth edges. Leaves the framebuffer unbound.
    fn render_offscreen(
        &self,
        gl: &glow::Context,
        f: &Frame,
        w: u32,
        h: u32,
        ss: u32,
    ) -> Result<Rgba, String> {
        unsafe {
            let max = gl
                .get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE)
                .min(gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE))
                .max(1024) as u32;
            let mut ss = ss.max(1);
            while ss > 1 && (w * ss > max || h * ss > max) {
                ss -= 1;
            }
            let (fw, fh) = ((w * ss) as i32, (h * ss) as i32);
            let fbo = gl.create_framebuffer()?;
            let color = gl.create_renderbuffer()?;
            let depth = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, fw, fh);
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, fw, fh);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(color),
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            let result = if status != glow::FRAMEBUFFER_COMPLETE {
                Err(format!(
                    "the graphics driver refused a {fw} × {fh} picture (status {status:#x})"
                ))
            } else {
                gl.disable(glow::SCISSOR_TEST);
                gl.viewport(0, 0, fw, fh);
                gl.color_mask(true, true, true, true);
                self.paint(gl, f);
                let mut buf = vec![0u8; (fw * fh * 4) as usize];
                gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                gl.read_pixels(
                    0,
                    0,
                    fw,
                    fh,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut buf)),
                );
                Ok(crate::icons::downsample(&buf, fw as u32, fh as u32, ss))
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(fbo);
            gl.delete_renderbuffer(color);
            gl.delete_renderbuffer(depth);
            result
        }
    }

    /// No material scales, normal map or finish texture: `finish` all over.
    unsafe fn plain_material(&self, gl: &glow::Context, finish: [f32; 3]) {
        let u = |n: &'static str| self.uniform(gl, n);
        gl.uniform_1_f32(u("u_has_nrm").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_normal_scale").as_ref(), 1.0);
        gl.uniform_3_f32(u("u_albedo_scale").as_ref(), 1.0, 1.0, 1.0);
        gl.uniform_1_f32(u("u_alpha_scale").as_ref(), 1.0);
        gl.uniform_1_f32(u("u_gloss_a").as_ref(), 0.0);
        gl.uniform_3_f32(u("u_finish").as_ref(), finish[0], finish[1], finish[2]);
    }

    /// Part of the effect Validate plays: colours already placed on the view. It
    /// leaves no depth. With `depth`, what is behind the model stays hidden.
    unsafe fn paint_flare(&self, gl: &glow::Context, f: &Frame, batches: &Batches, depth: bool) {
        let (Some((vao, vbo)), false) = (&self.lines, batches.is_empty()) else {
            return;
        };
        let u = |n: &'static str| self.uniform(gl, n);
        if !depth {
            gl.disable(glow::DEPTH_TEST);
        }
        gl.depth_mask(false);
        gl.enable(glow::BLEND);
        gl.uniform_1_f32(u("u_vcol").as_ref(), 1.0);
        gl.uniform_1_f32(u("u_flip").as_ref(), 0.0);
        gl.uniform_matrix_4_f32_slice(u("u_view_proj").as_ref(), false, &IDENTITY_F32);
        gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &IDENTITY_F32);
        gl.bind_vertex_array(Some(*vao));
        for (blend, v) in batches {
            let onto = match blend {
                Blend::Add => glow::ONE,
                Blend::Mix => glow::ONE_MINUS_SRC_ALPHA,
            };
            gl.blend_func_separate(glow::SRC_ALPHA, onto, glow::ZERO, glow::ONE);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(*vbo));
            let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::DYNAMIC_DRAW);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.draw_arrays(glow::TRIANGLES, 0, (v.len() / 8) as i32);
        }
        gl.disable(glow::BLEND);
        gl.uniform_1_f32(u("u_vcol").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_flip").as_ref(), if f.flip_v { 1.0 } else { 0.0 });
        gl.uniform_matrix_4_f32_slice(u("u_view_proj").as_ref(), false, &f.view_proj);
        gl.depth_mask(true);
        gl.enable(glow::DEPTH_TEST);
    }

    /// Every shown part in one colour. The caller sets the depth, stencil and
    /// blending; the uniforms the parts share are put back.
    unsafe fn paint_silhouette(&self, gl: &glow::Context, f: &Frame, c: [f32; 3], alpha: f32) {
        let u = |n: &'static str| self.uniform(gl, n);
        gl.uniform_1_i32(u("u_mode").as_ref(), 0);
        gl.uniform_1_f32(u("u_lit").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_real").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_glass").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_has_cbl").as_ref(), 0.0);
        gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
        self.plain_material(gl, PLAIN_FINISH);
        // The sweep's edge colour, as if every pixel were right on the edge.
        gl.uniform_4_f32(u("u_clip").as_ref(), 0.0, 0.0, 0.0, 0.0);
        gl.uniform_1_f32(u("u_edge").as_ref(), 1.0);
        gl.uniform_3_f32(u("u_edge_col").as_ref(), c[0], c[1], c[2]);
        gl.uniform_4_f32(u("u_tint").as_ref(), 1.0, 1.0, 1.0, alpha);
        gl.active_texture(glow::TEXTURE0);
        let shown = |p: &&GpuPart| !f.hidden.contains(&p.mesh_path);
        for p in self.parts.iter().filter(shown) {
            // Cut-outs keep their holes; elsewhere the texture's alpha isn't shape.
            let holes = p.texture.as_ref().filter(|_| p.cutout);
            let tex = holes.and_then(|t| self.textures.get(t)).copied();
            let least = if tex.is_some() { 0.5 * alpha } else { -1.0 };
            gl.uniform_1_f32(u("u_alpha_min").as_ref(), least);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex.unwrap_or(self.white)));
            let pose = f.pose.as_ref().and_then(|ps| ps.get(p.part)).copied();
            let pose = pose.unwrap_or(IDENTITY_F32);
            gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &pose);
            gl.bind_vertex_array(Some(p.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, p.vertices);
        }
        let a = theme::p().accent;
        let accent = [a.r(), a.g(), a.b()].map(|x| x as f32 / 255.0);
        gl.uniform_3_f32(u("u_edge_col").as_ref(), accent[0], accent[1], accent[2]);
        gl.uniform_4_f32(u("u_clip").as_ref(), 0.0, 0.0, 0.0, 1.0);
        gl.uniform_1_f32(u("u_edge").as_ref(), 0.0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
    }

    /// The outline round the model: the model itself, drawn again a little to
    /// every side. The stencil keeps it off the model and off itself.
    unsafe fn paint_outline(&self, gl: &glow::Context, f: &Frame) {
        let Some((c, alpha, wide)) = f.flare.outline else {
            return;
        };
        let u = |n: &'static str| self.uniform(gl, n);
        gl.disable(glow::DEPTH_TEST);
        gl.depth_mask(false);
        gl.stencil_mask(0xff);
        gl.clear_stencil(0);
        gl.clear(glow::STENCIL_BUFFER_BIT);
        gl.enable(glow::STENCIL_TEST);
        gl.stencil_func(glow::EQUAL, 0, 0xff);
        gl.stencil_op(glow::KEEP, glow::KEEP, glow::INCR);
        gl.color_mask(false, false, false, false);
        self.paint_silhouette(gl, f, c, 1.0);
        gl.color_mask(true, true, true, true);
        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ZERO,
            glow::ONE,
        );
        for i in 0..8 {
            let (s, k) = (std::f32::consts::TAU * i as f32 / 8.0).sin_cos();
            let mut aside = IDENTITY_F32;
            aside[12] = k * wide[0];
            aside[13] = s * wide[1];
            let m = mul(&aside, &f.view_proj);
            gl.uniform_matrix_4_f32_slice(u("u_view_proj").as_ref(), false, &m);
            self.paint_silhouette(gl, f, c, alpha);
        }
        gl.uniform_matrix_4_f32_slice(u("u_view_proj").as_ref(), false, &f.view_proj);
        gl.disable(glow::BLEND);
        gl.disable(glow::STENCIL_TEST);
        gl.depth_mask(true);
        gl.enable(glow::DEPTH_TEST);
    }

    fn paint(&self, gl: &glow::Context, f: &Frame) {
        unsafe {
            // Options › Environment › Background (theme::p().viewport by default).
            let bg = f.view.background.map(|c| c as f32 / 255.0);
            if f.see_through {
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
            } else {
                gl.clear_color(bg[0], bg[1], bg[2], 1.0);
            }
            gl.clear_depth_f32(1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.disable(glow::CULL_FACE);
            gl.use_program(Some(self.program));
            let u = |n: &'static str| self.uniform(gl, n);
            gl.uniform_matrix_4_f32_slice(u("u_view_proj").as_ref(), false, &f.view_proj);
            gl.uniform_1_f32(u("u_flip").as_ref(), if f.flip_v { 1.0 } else { 0.0 });
            gl.uniform_3_f32(u("u_eye").as_ref(), f.eye[0], f.eye[1], f.eye[2]);
            gl.uniform_1_i32(u("u_tex").as_ref(), 0);
            gl.uniform_1_i32(u("u_mga").as_ref(), 1);
            gl.uniform_1_i32(u("u_cbl").as_ref(), 2);
            gl.uniform_1_f32(u("u_has_cbl").as_ref(), 0.0);
            gl.uniform_1_i32(u("u_nrm").as_ref(), 3);
            gl.uniform_1_i32(u("u_env").as_ref(), 4);
            gl.uniform_1_f32(u("u_env_top").as_ref(), surroundings::LEVELS as f32 - 1.0);
            gl.active_texture(glow::TEXTURE4);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, self.surroundings);
            if !self.is_es {
                gl.enable(glow::TEXTURE_CUBE_MAP_SEAMLESS);
            }
            let real =
                f.view.reflections && f.view.mode == ViewMode::Lit && self.surroundings.is_some();
            gl.uniform_1_f32(u("u_real").as_ref(), if real { 1.0 } else { 0.0 });
            gl.uniform_1_f32(u("u_glass").as_ref(), 0.0);
            self.plain_material(gl, PLAIN_FINISH);
            let cb = f.view.color_blend_color.map(|c| c as f32 / 255.0);
            gl.uniform_3_f32(u("u_cb_color").as_ref(), cb[0], cb[1], cb[2]);
            gl.uniform_3_f32(
                u("u_wear").as_ref(),
                if f.view.color_blend { 1.0 } else { 0.0 },
                f.view.dirt,
                f.view.rust,
            );
            gl.uniform_1_i32(u("u_mode").as_ref(), 0);
            gl.uniform_1_f32(u("u_vcol").as_ref(), 0.0);
            gl.uniform_1_f32(u("u_has_mga").as_ref(), 0.0);
            gl.uniform_1_f32(
                u("u_ao").as_ref(),
                if f.view.ambient_occlusion { 1.0 } else { 0.0 },
            );
            gl.uniform_3_f32(u("u_sun_dir").as_ref(), f.sun[0], f.sun[1], f.sun[2]);
            gl.uniform_1_f32(u("u_interior").as_ref(), 0.0);
            gl.uniform_1_f32(u("u_ground").as_ref(), 0.0);
            let n = f.lamps.len().min(MAX_LAMPS);
            gl.uniform_1_i32(u("u_nlamps").as_ref(), n as i32);
            if n > 0 {
                let mut pos = Vec::with_capacity(n * 4);
                let mut dir = Vec::with_capacity(n * 4);
                let mut col = Vec::with_capacity(n * 4);
                let mut opt = Vec::with_capacity(n * 4);
                let b = |x: bool| if x { 1.0 } else { 0.0 };
                for l in f.lamps.iter().take(n) {
                    pos.extend_from_slice(&[l.pos[0], l.pos[1], l.pos[2], b(!l.spot)]);
                    dir.extend_from_slice(&[l.dir[0], l.dir[1], l.dir[2], l.cos_outer]);
                    col.extend_from_slice(&[l.color[0], l.color[1], l.color[2], l.radius]);
                    opt.extend_from_slice(&[
                        l.cos_inner,
                        b(l.interior_only),
                        b(l.back_face_lit),
                        l.half_length,
                    ]);
                }
                gl.uniform_4_f32_slice(u("u_lpos[0]").as_ref(), &pos);
                gl.uniform_4_f32_slice(u("u_ldir[0]").as_ref(), &dir);
                gl.uniform_4_f32_slice(u("u_lcol[0]").as_ref(), &col);
                gl.uniform_4_f32_slice(u("u_lopt[0]").as_ref(), &opt);
            }
            // No load animation: nothing is ever past the clip plane.
            let clip_off = |which: Option<f32>| {
                let (nrm, w) = match (f.reveal, which) {
                    (Some(r), Some(w)) => (r.normal, w),
                    (None, Some(w)) => ([0.0, 0.0, 1.0], w),
                    _ => ([0.0, 0.0, 0.0], 1.0),
                };
                gl.uniform_4_f32(u("u_clip").as_ref(), nrm[0], nrm[1], nrm[2], w);
                gl.uniform_1_f32(
                    u("u_edge").as_ref(),
                    f.reveal.filter(|_| which.is_some()).map_or(0.0, |r| r.band),
                );
            };
            let accent = theme::p().accent;
            gl.uniform_3_f32(
                u("u_edge_col").as_ref(),
                accent.r() as f32 / 255.0,
                accent.g() as f32 / 255.0,
                accent.b() as f32 / 255.0,
            );
            clip_off(None);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
            gl.active_texture(glow::TEXTURE0);
            let pulse = 0.25 + 0.15 * (f.time * 4.0).sin();

            // Ground plane for light pools, just under the grid.
            if let (Some(size), Some((vao, _))) = (f.ground, &self.ground) {
                let shaded = matches!(
                    f.view.mode,
                    ViewMode::Lit | ViewMode::Geometry | ViewMode::Flat
                );
                if shaded {
                    gl.disable(glow::BLEND);
                    gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                    let g = if f.lights.night { 0.55 } else { 1.0 };
                    gl.uniform_4_f32(u("u_tint").as_ref(), 0.075 * g, 0.11 * g, 0.18 * g, 1.0);
                    gl.uniform_1_f32(u("u_ground").as_ref(), 1.0);
                    gl.uniform_1_f32(u("u_lit").as_ref(), 0.0);
                    gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                    gl.uniform_1_f32(u("u_alpha_min").as_ref(), -1.0);
                    gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                    let m: [f32; 16] = [
                        size, 0.0, 0.0, 0.0, 0.0, size, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
                        -0.004, 1.0,
                    ];
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &m);
                    gl.bind_vertex_array(Some(*vao));
                    gl.draw_arrays(glow::TRIANGLES, 0, 6);
                    gl.uniform_1_f32(u("u_ground").as_ref(), 0.0);
                }
            }

            if f.grid {
                if let Some((vao, _, n)) = &self.grid {
                    gl.disable(glow::BLEND);
                    gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                    gl.uniform_4_f32(u("u_tint").as_ref(), 0.25, 0.26, 0.28, 1.0);
                    gl.uniform_1_f32(u("u_lit").as_ref(), 0.0);
                    gl.uniform_3_f32(u("u_extra").as_ref(), 0.0, 0.0, 0.0);
                    gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                    gl.uniform_1_f32(u("u_opaque").as_ref(), 1.0);
                    gl.uniform_1_f32(u("u_alpha_min").as_ref(), -1.0);
                    gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &IDENTITY_F32);
                    gl.bind_vertex_array(Some(*vao));
                    gl.draw_arrays(glow::LINES, 0, *n);
                }
            }

            // The ring goes behind the whole model, so it is drawn before it and
            // leaves no depth.
            if let (Some((vao, vbo)), false) = (&self.lines, f.ring.is_empty()) {
                gl.disable(glow::DEPTH_TEST);
                gl.depth_mask(false);
                gl.enable(glow::BLEND);
                gl.blend_func_separate(glow::ONE, glow::ONE, glow::ZERO, glow::ONE);
                gl.uniform_1_f32(u("u_vcol").as_ref(), 1.0);
                gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &IDENTITY_F32);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(*vbo));
                let bytes: Vec<u8> = f.ring.iter().flat_map(|x| x.to_le_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::DYNAMIC_DRAW);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                gl.bind_vertex_array(Some(*vao));
                gl.draw_arrays(glow::TRIANGLES, 0, (f.ring.len() / 8) as i32);
                gl.uniform_1_f32(u("u_vcol").as_ref(), 0.0);
                gl.disable(glow::BLEND);
                gl.depth_mask(true);
                gl.enable(glow::DEPTH_TEST);
            }

            let shown = |p: &GpuPart| !f.hidden.contains(&p.mesh_path);
            let all = || self.parts.iter().chain(&self.lamp_parts);
            let pose_of = |p: &GpuPart| {
                f.pose
                    .as_ref()
                    .and_then(|ps| ps.get(p.part))
                    .copied()
                    .unwrap_or(IDENTITY_F32)
            };

            // Ground shadow: every part squashed onto the ground along the sun.
            // Thousands of squashed triangles overlap at the same height, so depth
            // alone can't stop them darkening a pixel twice (rounding lets some
            // through, which looked like stripy z-fighting). The stencil buffer
            // marks each pixel the first time it is shaded and refuses it after.
            // Depth LESS stays as a fallback for a driver without a stencil buffer.
            let shaded = matches!(
                f.view.mode,
                ViewMode::Lit | ViewMode::Geometry | ViewMode::Flat
            );
            clip_off(f.reveal.map(|r| r.solid).or(f.cut));
            if f.view.shadow && shaded {
                let (lx, ly) = (f.sun[0], f.sun[1]);
                // A very low sun would throw the shadow off to the horizon.
                let lz = f.sun[2].max(0.12);
                let flatten: [f32; 16] = [
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    0.0,
                    -lx / lz,
                    -ly / lz,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.002,
                    1.0,
                ];
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_func(glow::LESS);
                gl.stencil_mask(0xff);
                gl.clear_stencil(0);
                gl.clear(glow::STENCIL_BUFFER_BIT);
                gl.enable(glow::STENCIL_TEST);
                gl.stencil_func(glow::EQUAL, 0, 0xff);
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::INCR);
                // Pull the shadow towards the camera so it never fights the grid
                // or the ground plane, however far away the camera is.
                gl.enable(glow::POLYGON_OFFSET_FILL);
                gl.polygon_offset(-1.0, -4.0);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                gl.uniform_1_f32(u("u_lit").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_alpha_min").as_ref(), -1.0);
                gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                let a = if f.lights.night { 0.2 } else { 0.5 };
                gl.uniform_4_f32(u("u_tint").as_ref(), 0.0, 0.0, 0.0, a);
                for p in all().filter(|p| p.light.is_none() && shown(p)) {
                    let m = mul(&flatten, &pose_of(p));
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &m);
                    gl.bind_vertex_array(Some(p.vao));
                    gl.draw_arrays(glow::TRIANGLES, 0, p.vertices);
                }
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.disable(glow::STENCIL_TEST);
                gl.depth_func(glow::LEQUAL);
                gl.disable(glow::BLEND);
            }

            self.paint_flare(gl, f, &f.flare.under, false);
            self.paint_outline(gl, f);
            clip_off(f.reveal.map(|r| r.solid).or(f.cut));
            gl.uniform_1_f32(u("u_real").as_ref(), if real { 1.0 } else { 0.0 });
            let mode = if f.mask { 8 } else { f.view.mode.code() };
            gl.uniform_1_i32(u("u_mode").as_ref(), mode);
            let wire = f.view.mode == ViewMode::Wire && !self.is_es;
            if wire {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
            }
            gl.uniform_1_f32(u("u_lit").as_ref(), 1.0);
            gl.uniform_1_f32(
                u("u_sun").as_ref(),
                if f.lights.night || f.view.is_night() {
                    0.22
                } else {
                    f.view.daylight() * f.exposure
                },
            );
            let tex_of = |p: &GpuPart| {
                p.texture
                    .as_ref()
                    .and_then(|t| self.textures.get(t))
                    .copied()
            };
            // With real light sources inside, the plain interior light would drown them.
            let sources_inside = f.lamps.iter().any(|l| l.interior_only);
            // `alpha` is (min, max) of the texture alpha drawn in this pass.
            let draw = |p: &GpuPart, alpha: (f32, f32)| {
                let lit_up = match &f.highlight {
                    Highlight::None => false,
                    Highlight::Mesh(m) => &p.mesh_path == m,
                    Highlight::Material(m) => p.material_path.as_ref() == Some(m),
                };
                let tex = tex_of(p);
                let look = match &f.material {
                    Some((file, look)) if p.material_file.as_ref() == Some(file) => look,
                    _ => &p.look,
                };
                // No texture: plain light grey, or blue-grey for glass.
                let mut tint = match (tex.is_some(), p.transparent) {
                    (true, _) => [1.0, 1.0, 1.0, 1.0],
                    (false, false) => [0.75, 0.75, 0.75, 1.0],
                    (false, true) => [0.6, 0.65, 0.7, 1.0],
                };
                let interior = p
                    .material_path
                    .as_ref()
                    .and_then(|m| f.inside.get(m))
                    .copied()
                    .unwrap_or(p.interior);
                let mut lit = 1.0;
                let mut extra = [0.0f32; 3];
                if let Some(k) = p.light {
                    // A light: unshaded, full colour when on, dark glass when off.
                    lit = 0.0;
                    let c = look.emissive_color;
                    tint = if f.lights.is_on(k) {
                        let w = if tex.is_some() { 1.0 } else { 0.95 };
                        [c[0] * w, c[1] * w, c[2] * w, 1.0]
                    } else {
                        [0.12, 0.12, 0.13, 1.0]
                    };
                } else if interior && !sources_inside && f.lights.is_on(LightKind::Interior) {
                    extra = if f.lights.night {
                        [0.85, 0.8, 0.65]
                    } else {
                        [0.25, 0.24, 0.2]
                    };
                }
                gl.uniform_1_f32(u("u_lit").as_ref(), lit);
                gl.uniform_1_f32(u("u_interior").as_ref(), if interior { 1.0 } else { 0.0 });
                gl.uniform_3_f32(u("u_extra").as_ref(), extra[0], extra[1], extra[2]);
                gl.uniform_4_f32(u("u_tint").as_ref(), tint[0], tint[1], tint[2], tint[3]);
                let mga = p.mga.as_ref().and_then(|t| self.textures.get(t)).copied();
                gl.uniform_1_f32(
                    u("u_has_mga").as_ref(),
                    if mga.is_some() { 1.0 } else { 0.0 },
                );
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(mga.unwrap_or(self.white)));
                let nrm = p.normal.as_ref().and_then(|t| self.textures.get(t));
                gl.uniform_1_f32(
                    u("u_has_nrm").as_ref(),
                    if nrm.is_some() { 1.0 } else { 0.0 },
                );
                gl.active_texture(glow::TEXTURE3);
                gl.bind_texture(glow::TEXTURE_2D, Some(nrm.copied().unwrap_or(self.white)));
                gl.uniform_1_f32(u("u_normal_scale").as_ref(), look.normal_scale);
                let a = look.albedo_scale;
                gl.uniform_3_f32(u("u_albedo_scale").as_ref(), a[0], a[1], a[2]);
                gl.uniform_1_f32(u("u_alpha_scale").as_ref(), look.alpha_scale);
                gl.uniform_1_f32(
                    u("u_gloss_a").as_ref(),
                    if p.gloss_in_alpha { 1.0 } else { 0.0 },
                );
                let cbl = p
                    .cblend
                    .as_ref()
                    .and_then(|t| self.textures.get(t))
                    .copied();
                gl.uniform_1_f32(
                    u("u_has_cbl").as_ref(),
                    if cbl.is_some() { 1.0 } else { 0.0 },
                );
                gl.active_texture(glow::TEXTURE2);
                gl.bind_texture(glow::TEXTURE_2D, Some(cbl.unwrap_or(self.white)));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex.unwrap_or(self.white)));
                gl.uniform_1_f32(u("u_glow").as_ref(), if lit_up { pulse } else { 0.0 });
                gl.uniform_1_f32(u("u_alpha_min").as_ref(), alpha.0);
                gl.uniform_1_f32(u("u_alpha_max").as_ref(), alpha.1);
                gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &pose_of(p));
                gl.bind_vertex_array(Some(p.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, p.vertices);
            };

            // Solid pass: opaque parts (cut-outs drop low alpha), plus the solid
            // areas of see-through parts, e.g. a body whose texture has windows.
            // A see-through part without a texture is drawn solid: its alpha is
            // unknown, and drawing it as glass hides what it is.
            // Load animation: the wireframe sweeps in first, in the accent colour,
            // and the surfaces sweep over it.
            if let Some(r) = f
                .reveal
                .filter(|r| r.wire > r.solid && !self.is_es && !wire)
            {
                clip_off(Some(r.wire));
                gl.uniform_1_i32(u("u_mode").as_ref(), 0);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                gl.disable(glow::BLEND);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                gl.uniform_1_f32(u("u_lit").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_opaque").as_ref(), 1.0);
                gl.uniform_1_f32(u("u_alpha_min").as_ref(), -1.0);
                gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                gl.uniform_3_f32(u("u_extra").as_ref(), 0.0, 0.0, 0.0);
                let a = theme::p().accent;
                gl.uniform_4_f32(
                    u("u_tint").as_ref(),
                    a.r() as f32 / 255.0 * 0.8,
                    a.g() as f32 / 255.0 * 0.8,
                    a.b() as f32 / 255.0 * 0.8,
                    1.0,
                );
                gl.uniform_1_f32(u("u_edge").as_ref(), 0.0);
                for p in self.parts.iter().filter(|p| shown(p)) {
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &pose_of(p));
                    gl.bind_vertex_array(Some(p.vao));
                    gl.draw_arrays(glow::TRIANGLES, 0, p.vertices);
                }
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                gl.uniform_1_i32(u("u_mode").as_ref(), mode);
                clip_off(Some(r.solid));
            }
            gl.disable(glow::BLEND);
            gl.uniform_1_f32(u("u_opaque").as_ref(), 1.0);
            for p in all().filter(|p| shown(p)) {
                let range = match (p.transparent, tex_of(p).is_some()) {
                    (true, true) => (0.98, 2.0),
                    _ if p.cutout && tex_of(p).is_some() => (0.5, 2.0),
                    _ => (-1.0, 2.0),
                };
                draw(p, range);
            }

            // Labels: on their boards, behind anything in front of them, lit by
            // the sun unless EMISSIVE. Seen from behind they aren't drawn.
            let label_modes = matches!(
                f.view.mode,
                ViewMode::Lit | ViewMode::Geometry | ViewMode::Flat
            );
            if let (Some(lp), false, true) = (&f.label_pose, wire, label_modes) {
                gl.enable(glow::BLEND);
                gl.blend_func_separate(
                    glow::SRC_ALPHA,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                );
                gl.depth_mask(false);
                gl.enable(glow::POLYGON_OFFSET_FILL);
                gl.polygon_offset(-1.0, -4.0);
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
                gl.front_face(glow::CCW);
                gl.uniform_1_i32(u("u_mode").as_ref(), 0);
                gl.uniform_1_f32(u("u_flip").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_interior").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_has_mga").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_has_cbl").as_ref(), 0.0);
                gl.uniform_3_f32(u("u_extra").as_ref(), 0.0, 0.0, 0.0);
                gl.uniform_1_f32(u("u_alpha_min").as_ref(), 0.004);
                gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                self.plain_material(gl, PLAIN_FINISH);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.white));
                gl.active_texture(glow::TEXTURE0);
                for l in &self.labels {
                    let t = l.tint;
                    gl.uniform_4_f32(u("u_tint").as_ref(), t[0], t[1], t[2], t[3]);
                    gl.uniform_1_f32(u("u_lit").as_ref(), if l.emissive { 0.0 } else { 1.0 });
                    let m = lp.get(l.index).copied().unwrap_or(IDENTITY_F32);
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &m);
                    gl.bind_texture(glow::TEXTURE_2D, Some(l.tex));
                    gl.bind_vertex_array(Some(l.vao));
                    gl.draw_arrays(glow::TRIANGLES, 0, 6);
                }
                gl.disable(glow::CULL_FACE);
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
                gl.uniform_1_i32(u("u_mode").as_ref(), mode);
                gl.uniform_1_f32(u("u_flip").as_ref(), if f.flip_v { 1.0 } else { 0.0 });
            }

            // Blended pass: the see-through areas, back to front.
            let mut glass: Vec<&GpuPart> = self
                .parts
                .iter()
                .filter(|p| p.transparent && tex_of(p).is_some() && shown(p))
                .collect();
            let d2 = |c: &[f32; 3]| (0..3).map(|k| (c[k] - f.eye[k]).powi(2)).sum::<f32>();
            glass.sort_by(|a, b| d2(&b.centre).total_cmp(&d2(&a.centre)));
            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.depth_mask(false);
            gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
            if real {
                // The shader has already multiplied the colour by its opacity.
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                gl.uniform_1_f32(u("u_glass").as_ref(), 1.0);
            }
            glass.into_iter().for_each(|p| draw(p, (0.004, 0.98)));
            // The decal being placed: like a saved one, last so it's on top of glass.
            if let (Some((v, runs)), Some((vao, vbo)), Some((tex, _))) =
                (&f.decal, &self.decal, &self.decal_picture)
            {
                if f.decal_solid {
                    gl.uniform_1_f32(u("u_glass").as_ref(), 0.0);
                    gl.disable(glow::BLEND);
                    gl.depth_mask(true);
                } else {
                    gl.enable(glow::POLYGON_OFFSET_FILL);
                    gl.polygon_offset(-1.0, -2.0);
                }
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(*vbo));
                let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::DYNAMIC_DRAW);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                self.plain_material(gl, [0.0, f.decal_gloss, 1.0]);
                gl.uniform_1_f32(u("u_lit").as_ref(), 1.0);
                gl.uniform_1_f32(u("u_interior").as_ref(), 0.0);
                gl.uniform_3_f32(u("u_extra").as_ref(), 0.0, 0.0, 0.0);
                gl.uniform_4_f32(u("u_tint").as_ref(), 1.0, 1.0, 1.0, 1.0);
                let finish = self.decal_finish.filter(|_| f.decal_solid);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(finish.unwrap_or(self.white)));
                let has_finish = if finish.is_some() { 1.0 } else { 0.0 };
                gl.uniform_1_f32(u("u_has_mga").as_ref(), has_finish);
                gl.uniform_1_f32(u("u_has_cbl").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_glow").as_ref(), 0.0);
                gl.uniform_1_f32(u("u_flip").as_ref(), 0.0);
                // A solid's texture is clear around its outline, which doesn't count.
                let alpha_min = if f.decal_solid { -1.0 } else { 0.004 };
                gl.uniform_1_f32(u("u_alpha_min").as_ref(), alpha_min);
                gl.uniform_1_f32(
                    u("u_opaque").as_ref(),
                    if f.decal_solid { 1.0 } else { 0.0 },
                );
                gl.uniform_1_f32(u("u_alpha_max").as_ref(), 2.0);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
                gl.bind_vertex_array(Some(*vao));
                let mut first = 0;
                for (m, n) in runs {
                    gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, m);
                    gl.draw_arrays(glow::TRIANGLES, first, *n as i32);
                    first += *n as i32;
                }
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.uniform_1_f32(u("u_opaque").as_ref(), 0.0);
                gl.enable(glow::BLEND);
                gl.depth_mask(false);
                gl.uniform_1_f32(u("u_flip").as_ref(), if f.flip_v { 1.0 } else { 0.0 });
            }
            if wire {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            }
            gl.disable(glow::BLEND);
            gl.depth_mask(true);

            // Everything from here on is drawn in plain colours.
            gl.uniform_1_f32(u("u_glass").as_ref(), 0.0);
            gl.uniform_1_f32(u("u_real").as_ref(), 0.0);
            self.plain_material(gl, PLAIN_FINISH);

            // Overlays: vertex normals (with depth), then guides on top of everything.
            clip_off(None);
            if !self.extras.is_empty() && !f.see_through && !f.no_extras {
                self.paint_extras(gl);
            }
            gl.uniform_1_f32(u("u_vcol").as_ref(), 1.0);
            if f.view.tangents {
                for p in self.parts.iter().filter(|p| shown(p)) {
                    if let Some((vao, _, n)) = &p.tangent_lines {
                        gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &pose_of(p));
                        gl.bind_vertex_array(Some(*vao));
                        gl.draw_arrays(glow::LINES, 0, *n);
                    }
                }
            }
            if f.view.normals {
                for p in self.parts.iter().filter(|p| shown(p)) {
                    if let Some((vao, _, n)) = &p.normal_lines {
                        gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &pose_of(p));
                        gl.bind_vertex_array(Some(*vao));
                        gl.draw_arrays(glow::LINES, 0, *n);
                    }
                }
            }
            if let (Some((vao, vbo)), false) = (&self.lines, f.lines.is_empty()) {
                gl.disable(glow::DEPTH_TEST);
                gl.uniform_matrix_4_f32_slice(u("u_model").as_ref(), false, &IDENTITY_F32);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(*vbo));
                let bytes: Vec<u8> = f.lines.iter().flat_map(|x| x.to_le_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::DYNAMIC_DRAW);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                gl.bind_vertex_array(Some(*vao));
                gl.draw_arrays(glow::LINES, 0, (f.lines.len() / 8) as i32);
            }
            gl.uniform_1_f32(u("u_vcol").as_ref(), 0.0);
            if let Some((c, alpha)) = f.flare.wash {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_mask(false);
                gl.enable(glow::BLEND);
                gl.blend_func_separate(
                    glow::SRC_ALPHA,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ZERO,
                    glow::ONE,
                );
                self.paint_silhouette(gl, f, c, alpha);
                gl.disable(glow::BLEND);
            }
            gl.enable(glow::DEPTH_TEST);
            self.paint_flare(gl, f, &f.flare.around, true);
            self.paint_flare(gl, f, &f.flare.over, false);

            gl.depth_mask(true);
            gl.disable(glow::DEPTH_TEST);
            gl.active_texture(glow::TEXTURE4);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }
}

const IDENTITY_F32: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Metal, gloss and AO of what has no texture of them: half-shiny paint.
const PLAIN_FINISH: [f32; 3] = [0.0, 0.5, 1.0];

/// The part number of a well that isn't in the scene.
const WELL_PART: usize = usize::MAX;
/// The part number of a face that isn't in the scene.
const LAMP_PART: usize = usize::MAX - 1;

/// Where the outline's edge handles sit: -x, +x, -y, +y.
fn well_handles(o: &WellOutline) -> [[f32; 3]; 4] {
    let (lo, hi, w) = (o.well.lo(), o.well.hi(), o.well);
    [[lo[0], w.y], [hi[0], w.y], [w.x, lo[1]], [w.x, hi[1]]]
        .map(|p| [p[0] as f32, p[1] as f32, o.roof_z as f32])
}

/// The ray through a point of the view: where it starts and which way it goes.
pub(crate) fn ray(
    vp: &[f32; 16],
    rect: egui::Rect,
    pos: egui::Pos2,
) -> Option<([f64; 3], [f64; 3])> {
    let inv = scene::invert(&vp.map(f64::from))?;
    let x = ((pos.x - rect.left()) / rect.width() * 2.0 - 1.0) as f64;
    let y = (1.0 - (pos.y - rect.top()) / rect.height() * 2.0) as f64;
    let at = |z: f64| {
        let c = [x, y, z, 1.0];
        let v = [0, 1, 2, 3].map(|r| (0..4).map(|k| inv[k * 4 + r] * c[k]).sum::<f64>());
        [v[0] / v[3], v[1] / v[3], v[2] / v[3]]
    };
    let (a, b) = (at(-1.0), at(1.0));
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    (l.is_finite() && l > 0.0).then(|| (a, d.map(|v| v / l)))
}

/// How far along the line through `at` the nearest point to a ray is. None if they
/// run nearly the same way.
pub(crate) fn along_line(
    at: [f64; 3],
    dir: [f64; 3],
    from: [f64; 3],
    ray: [f64; 3],
) -> Option<f64> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let w = [0, 1, 2].map(|k| at[k] - from[k]);
    let b = dot(dir, ray);
    let d = 1.0 - b * b;
    (d > 1e-3).then(|| (b * dot(ray, w) - dot(dir, w)) / d)
}

/// Move the model across the screen by `d` points.
fn move_view(cam: &mut Camera, d: egui::Vec2) {
    let s = cam.distance * 0.0015;
    let (sy, cy) = cam.yaw.sin_cos();
    // Right and up as seen on screen.
    let right = [-sy, cy, 0.0];
    let up = [
        -cam.pitch.sin() * cy,
        -cam.pitch.sin() * sy,
        cam.pitch.cos(),
    ];
    for k in 0..3 {
        cam.target[k] += (-d.x * right[k] + d.y * up[k]) * s;
    }
}

/// The handle under the mouse.
fn nearest_handle(
    handles: &[Handle],
    vp: &[f32; 16],
    rect: egui::Rect,
    pos: egui::Pos2,
) -> Option<usize> {
    handles
        .iter()
        .enumerate()
        .filter_map(|(i, h)| {
            let p = project(vp, h.at.map(|v| v as f32), rect)?;
            Some((i, p.distance(pos)))
        })
        .filter(|(_, d)| *d < theme::touch::reach(13.0))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Where the ray through `pos` meets the level plane at height `z`.
fn on_level(vp: &[f32; 16], rect: egui::Rect, pos: egui::Pos2, z: f64) -> Option<[f64; 2]> {
    let (a, d) = ray(vp, rect, pos)?;
    let t = (z - a[2]) / d[2];
    (t.is_finite() && t > 0.0).then(|| [a[0] + d[0] * t, a[1] + d[1] * t])
}

fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
    [n[0] / l, n[1] / l, n[2] / l]
}

/// The nearest triangle of a triangle list that the line `o + t × d` (t > 0) goes
/// through: (triangle, t).
fn nearest_hit(o: [f32; 3], d: [f32; 3], positions: &[[f32; 3]]) -> Option<(usize, f32)> {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let mut best: Option<(usize, f32)> = None;
    for (i, t) in positions.as_chunks::<3>().0.iter().enumerate() {
        let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
        let p = cross(d, e2);
        let det = dot(e1, p);
        if det == 0.0 {
            continue;
        }
        let s = sub(o, t[0]);
        let u = dot(s, p) / det;
        let q = cross(s, e1);
        let v = dot(d, q) / det;
        let at = dot(e2, q) / det;
        // Written so that a NaN from a sliver of a triangle is never a hit.
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && at > 0.0 && best.is_none_or(|b| at < b.1) {
            best = Some((i, at));
        }
    }
    best
}

unsafe fn make_vao(
    gl: &glow::Context,
    v: &[f32],
) -> Result<(glow::VertexArray, glow::Buffer), String> {
    let vao = gl.create_vertex_array()?;
    let vbo = gl.create_buffer()?;
    gl.bind_vertex_array(Some(vao));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    // f32s as their bytes, without a copy (every target this runs on is little-endian).
    let bytes = std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v));
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
    let stride = 8 * 4;
    gl.enable_vertex_attrib_array(0);
    gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
    gl.enable_vertex_attrib_array(1);
    gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
    gl.enable_vertex_attrib_array(2);
    gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, stride, 24);
    gl.bind_vertex_array(None);
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    Ok((vao, vbo))
}

/// position, normal, uv per vertex, as [`make_vao`] takes them.
fn interleave(positions: &[[f32; 3]], normals: &[[f32; 3]], uvs: &[[f32; 2]]) -> Vec<f32> {
    let mut v = Vec::with_capacity(positions.len() * 8);
    for (i, pos) in positions.iter().enumerate() {
        let nrm = normals.get(i).copied().unwrap_or_else(|| {
            // No normals in the mesh: use the triangle's own.
            let t = i / 3 * 3;
            face_normal(positions[t], positions[t + 1], positions[t + 2])
        });
        let uv = uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        v.extend_from_slice(&[pos[0], pos[1], pos[2], nrm[0], nrm[1], nrm[2], uv[0], uv[1]]);
    }
    v
}

/// Interleave every part's vertices (and its Normals overlay lines). Runs on the
/// loader thread.
fn prepare(sc: &Scene, [normals, tangents]: [bool; 2]) -> Vec<Prepared> {
    let size = (0..3)
        .map(|k| sc.bb_max[k] - sc.bb_min[k])
        .fold(0.0f32, f32::max)
        .max(0.5);
    let total: usize = sc.parts.iter().map(|p| p.positions.len()).sum();
    // At most about 300,000 normal lines in all.
    let step = total.div_ceil(300_000).max(1);
    sc.parts
        .iter()
        .map(|p| {
            let n = p.positions.len();
            if n < 3 {
                return Prepared {
                    verts: Vec::new(),
                    normal_lines: Vec::new(),
                    tangent_lines: Vec::new(),
                    centre: [0.0; 3],
                };
            }
            let v = interleave(&p.positions, &p.normals, &p.uvs);
            let mut centre = [0.0f32; 3];
            for pos in &p.positions {
                for k in 0..3 {
                    centre[k] += pos[k] / n as f32;
                }
            }
            let mut nl: Vec<f32> = Vec::new();
            if normals && !p.normals.is_empty() {
                let len = size * 0.012;
                for i in (0..n).step_by(step) {
                    let a = p.positions[i];
                    let d = p.normals[i];
                    let b = [a[0] + d[0] * len, a[1] + d[1] * len, a[2] + d[2] * len];
                    nl.extend_from_slice(&[a[0], a[1], a[2], 0.3, 0.6, 1.0, 0.0, 0.0]);
                    nl.extend_from_slice(&[b[0], b[1], b[2], 0.3, 0.6, 1.0, 0.0, 0.0]);
                }
            }
            let mut tl: Vec<f32> = Vec::new();
            if tangents && p.tangents.len() == n {
                let len = size * 0.012;
                for i in (0..n).step_by(step) {
                    let a = p.positions[i];
                    let d = p.tangents[i];
                    let b = [a[0] + d[0] * len, a[1] + d[1] * len, a[2] + d[2] * len];
                    tl.extend_from_slice(&[a[0], a[1], a[2], 1.0, 0.55, 0.15, 0.0, 0.0]);
                    tl.extend_from_slice(&[b[0], b[1], b[2], 1.0, 0.55, 0.15, 0.0, 0.0]);
                }
            }
            Prepared {
                verts: v,
                tangent_lines: tl,
                normal_lines: nl,
                centre,
            }
        })
        .collect()
}

/// Which compressed formats this GPU takes directly. `TPF3ME_DECODE_TEXTURES=1`
/// turns it off, to compare with the decoded look.
fn gpu_formats(gl: &glow::Context) -> GpuFormats {
    if std::env::var_os("TPF3ME_DECODE_TEXTURES").is_some_and(|v| v != "0") {
        return GpuFormats::default();
    }
    let ext = gl.supported_extensions();
    let v = gl.version();
    GpuFormats {
        s3tc: ext.contains("GL_EXT_texture_compression_s3tc"),
        bptc: ext.contains("GL_ARB_texture_compression_bptc")
            || ext.contains("GL_EXT_texture_compression_bptc")
            || (!v.is_embedded && (v.major, v.minor) >= (4, 2)),
        rgtc: !v.is_embedded || ext.contains("GL_EXT_texture_compression_rgtc"),
    }
}

/// Hand a block-compressed texture and its stored mip levels to the GPU.
unsafe fn upload_compressed(gl: &glow::Context, c: &Compressed) -> Result<glow::Texture, String> {
    use tpf3_formats::texture::BcFormat;
    // Plain (not sRGB) formats, like the decoded path's RGBA8.
    let format = match c.format {
        BcFormat::Bc1 => 0x83F1, // COMPRESSED_RGBA_S3TC_DXT1_EXT
        BcFormat::Bc2 => 0x83F2, // COMPRESSED_RGBA_S3TC_DXT3_EXT
        BcFormat::Bc3 => 0x83F3, // COMPRESSED_RGBA_S3TC_DXT5_EXT
        BcFormat::Bc5 => 0x8DBD, // COMPRESSED_RG_RGTC2
        BcFormat::Bc7 => 0x8E8C, // COMPRESSED_RGBA_BPTC_UNORM
    };
    // Clear any error left from before, so the check below is about this texture.
    for _ in 0..16 {
        if gl.get_error() == glow::NO_ERROR {
            break;
        }
    }
    let t = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    for (i, level) in c.levels.iter().enumerate() {
        gl.compressed_tex_image_2d(
            glow::TEXTURE_2D,
            i as i32,
            format,
            (c.width >> i).max(1) as i32,
            (c.height >> i).max(1) as i32,
            0,
            level.len() as i32,
            level,
        );
    }
    // A chain that stops before 1×1 is still complete up to here.
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_BASE_LEVEL, 0);
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAX_LEVEL,
        c.levels.len() as i32 - 1,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR_MIPMAP_LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    anisotropic(gl);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
    gl.bind_texture(glow::TEXTURE_2D, None);
    let err = gl.get_error();
    if err != glow::NO_ERROR {
        gl.delete_texture(t);
        return Err(format!(
            "the GPU refused a {:?} texture (GL error {err:#x})",
            c.format
        ));
    }
    Ok(t)
}

/// Keep the bound texture sharp where it's seen at a slant, if the driver can.
unsafe fn anisotropic(gl: &glow::Context) {
    let ext = gl.supported_extensions();
    if ext.contains("GL_EXT_texture_filter_anisotropic")
        || ext.contains("GL_ARB_texture_filter_anisotropic")
    {
        let max = gl.get_parameter_f32(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT);
        gl.tex_parameter_f32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAX_ANISOTROPY_EXT,
            max.clamp(1.0, 8.0),
        );
    }
}

/// Halve `img` (2x2 box filter) until both sides fit in `max`.
fn shrink_to_fit(img: &Rgba, max: u32) -> Option<Rgba> {
    if img.width <= max && img.height <= max {
        return None;
    }
    let mut cur = img.clone();
    while cur.width > max || cur.height > max {
        let (w, h) = ((cur.width / 2).max(1), (cur.height / 2).max(1));
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(cur.width - 1);
                        let sy = (y * 2 + dy).min(cur.height - 1);
                        sum += cur.pixels[((sy * cur.width + sx) * 4 + c) as usize] as u32;
                    }
                    out[((y * w + x) * 4 + c) as usize] = (sum / 4) as u8;
                }
            }
        }
        cur = Rgba {
            width: w,
            height: h,
            pixels: out,
        };
    }
    Some(cur)
}

/// The surroundings as a cube map, each mip level blurrier than the last.
unsafe fn upload_surroundings(gl: &glow::Context) -> Result<glow::Texture, String> {
    let t = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(t));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
    for (i, level) in surroundings::take().iter().enumerate() {
        for (face, pixels) in level.faces.iter().enumerate() {
            let bytes: Vec<u8> = pixels
                .iter()
                .flatten()
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            gl.tex_image_2d(
                glow::TEXTURE_CUBE_MAP_POSITIVE_X + face as u32,
                i as i32,
                glow::R11F_G11F_B10F as i32,
                level.side as i32,
                level.side as i32,
                0,
                glow::RGB,
                glow::FLOAT,
                glow::PixelUnpackData::Slice(Some(&bytes)),
            );
        }
    }
    for (name, value) in [
        (glow::TEXTURE_MAX_LEVEL, surroundings::LEVELS as u32 - 1),
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, name, value as i32);
    }
    gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
    Ok(t)
}

unsafe fn upload_texture(gl: &glow::Context, img: &Rgba) -> Result<glow::Texture, String> {
    // Big textures (8K is common in older mods) are more than some GPUs take.
    let max = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(1024) as u32;
    let shrunk = shrink_to_fit(img, max);
    let img = shrunk.as_ref().unwrap_or(img);
    let t = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        img.width as i32,
        img.height as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(Some(&img.pixels)),
    );
    gl.generate_mipmap(glow::TEXTURE_2D);
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR_MIPMAP_LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    anisotropic(gl);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
    gl.bind_texture(glow::TEXTURE_2D, None);
    Ok(t)
}

// ----- Small column-major matrix helpers -----

/// Where a model-space point lands on screen, if it's in front of the camera.
pub(crate) fn project(view_proj: &[f32; 16], p: [f32; 3], rect: egui::Rect) -> Option<egui::Pos2> {
    let m = view_proj;
    let c: [f32; 4] =
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
    if c[3] <= 1e-4 {
        return None;
    }
    let (x, y) = (c[0] / c[3], c[1] / c[3]);
    if !(-1.0..=1.0).contains(&x) || !(-1.0..=1.0).contains(&y) {
        return None;
    }
    Some(egui::pos2(
        rect.left() + (x * 0.5 + 0.5) * rect.width(),
        rect.top() + (0.5 - y * 0.5) * rect.height(),
    ))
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

fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> [f32; 16] {
    let mut m = [0.0; 16];
    m[0] = 2.0 / (r - l);
    m[5] = 2.0 / (t - b);
    m[10] = -2.0 / (f - n);
    m[12] = -(r + l) / (r - l);
    m[13] = -(t + b) / (t - b);
    m[14] = -(f + n) / (f - n);
    m[15] = 1.0;
    m
}

/// A camera for other modules' tests.
#[cfg(test)]
pub(crate) fn camera_for_tests(eye: [f32; 3], target: [f32; 3], aspect: f32) -> [f32; 16] {
    mul(
        &perspective(0.8, aspect, 0.1, 500.0),
        &look_at(eye, target, [0.0, 0.0, 1.0]),
    )
}

fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> [f32; 16] {
    let f = 1.0 / (fovy * 0.5).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = (far + near) / (near - far);
    m[11] = -1.0;
    m[14] = 2.0 * far * near / (near - far);
    m
}

fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let norm = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let f = norm([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0,
        s[1],
        u[1],
        -f[1],
        0.0,
        s[2],
        u[2],
        -f[2],
        0.0,
        -dot(s, eye),
        -dot(u, eye),
        dot(f, eye),
        1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_lines_are_only_made_when_asked_for() {
        let up = vec![[0.0, 0.0, 1.0]; 3];
        let sc = Scene {
            parts: vec![scene::Part {
                node_path: "a".into(),
                node: 0,
                mesh_path: "a.msh".into(),
                submesh: 0,
                material: None,
                light: None,
                positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: up.clone(),
                uvs: vec![[0.0; 2]; 3],
                tangents: up,
            }],
            ..Default::default()
        };
        let made = |lines| {
            let p = prepare(&sc, lines).remove(0);
            assert_eq!(p.verts.len(), 3 * 8);
            [!p.normal_lines.is_empty(), !p.tangent_lines.is_empty()]
        };
        assert_eq!(made([false, false]), [false, false]);
        assert_eq!(made([true, false]), [true, false]);
        assert_eq!(made([false, true]), [false, true]);
    }

    #[test]
    fn a_line_hits_the_nearest_triangle() {
        let tri = |z: f32| [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]];
        let list: Vec<[f32; 3]> = [tri(0.0), tri(2.0), tri(9.0)].concat();
        let hit = |x: f32, dz: f32| nearest_hit([x, 0.2, 5.0], [0.0, 0.0, dz], &list);
        assert_eq!(hit(0.2, -1.0), Some((1, 3.0)));
        assert_eq!(hit(0.2, 1.0), Some((2, 4.0)));
        assert_eq!(hit(0.9, -1.0), None);
    }

    #[test]
    fn camera_maths_puts_the_target_in_the_middle() {
        let eye = [10.0, 0.0, 5.0];
        let vp = mul(
            &perspective(0.75, 1.5, 0.1, 100.0),
            &look_at(eye, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
        );
        let p = [0.0f32, 0.0, 1.0, 1.0];
        let clip: Vec<f32> = (0..4)
            .map(|r| (0..4).map(|k| vp[k * 4 + r] * p[k]).sum())
            .collect();
        assert!((clip[0] / clip[3]).abs() < 1e-5);
        assert!((clip[1] / clip[3]).abs() < 1e-5);
        let z = clip[2] / clip[3];
        assert!(z > -1.0 && z < 1.0);
    }
}
