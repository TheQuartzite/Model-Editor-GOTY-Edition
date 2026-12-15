//! The 3D preview's view settings (view mode, graphics options, overlays), the
//! Options window that edits them, and the guide lines the overlays draw.
//!
//! Settings are saved to `~/.config/tf3-model-editor/view.json`, apart from the
//! main settings. Anti-aliasing is read from there at start-up (the window
//! always waits for the screen's refresh, so there's no VSync switch).

use std::path::PathBuf;

use eframe::egui;
use serde::{Deserialize, Serialize};
use tf3_formats::scene::Scene;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ViewMode {
    /// Textured and shaded.
    #[default]
    Lit,
    /// Shaded plain grey: the shapes only.
    Geometry,
    /// Edges only.
    Wire,
    /// Textured, no shading.
    Flat,
    /// Surface directions as colours.
    Normals,
    /// The `map_metal_gloss_ao` channels on their own.
    Metal,
    Gloss,
    Ao,
}

impl ViewMode {
    pub const ALL: [ViewMode; 8] = [
        ViewMode::Lit,
        ViewMode::Geometry,
        ViewMode::Wire,
        ViewMode::Flat,
        ViewMode::Normals,
        ViewMode::Metal,
        ViewMode::Gloss,
        ViewMode::Ao,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Lit => "Lit",
            ViewMode::Geometry => "Geometry",
            ViewMode::Wire => "Wire",
            ViewMode::Flat => "Flat",
            ViewMode::Normals => "Normals",
            ViewMode::Metal => "Metal",
            ViewMode::Gloss => "Gloss",
            ViewMode::Ao => "AO",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ViewMode::Lit => "Textured and shaded, like in game",
            ViewMode::Geometry => "Plain grey with shading: just the shapes",
            ViewMode::Wire => "Only the triangle edges",
            ViewMode::Flat => "Textures with no shading",
            ViewMode::Normals => "Which way each surface faces, as colours",
            ViewMode::Metal => "Red channel of the metal/gloss/AO map (white = metal)",
            ViewMode::Gloss => "Green channel of the metal/gloss/AO map (white = shiny)",
            ViewMode::Ao => "Blue channel of the metal/gloss/AO map (dark = shaded)",
        }
    }

    /// The number the shader uses.
    pub fn code(self) -> i32 {
        ViewMode::ALL.iter().position(|m| *m == self).unwrap_or(0) as i32
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewSettings {
    pub mode: ViewMode,
    // Graphics
    /// Darken by the ambient occlusion baked into each material's metal/gloss/AO map.
    pub ambient_occlusion: bool,
    /// A shadow on the ground under the model.
    pub shadow: bool,
    /// Multisampling: 0 (off), 2, 4 or 8. Takes effect after a restart.
    pub anti_aliasing: u16,
    // Render settings
    pub axes: bool,
    pub nodes: bool,
    pub node_names: bool,
    pub bounding_box: bool,
    pub extent_box: bool,
    pub collider: bool,
    // Locator settings
    pub seats: bool,
    pub entrances: bool,
    pub light_sources: bool,
    pub particles: bool,
    pub waterline: bool,
    // Vertex settings
    pub normals: bool,
    /// Draw `labelList` text (destination boards and the like).
    pub labels: bool,
    /// Markers and rectangles where the labels sit (the official editor's
    /// "Render Label Outlines").
    pub label_outlines: bool,
    /// Demo text for each label type.
    pub label_texts: crate::labels::LabelTexts,
    /// Let `lightSourceList` lights shine on the model and the ground.
    pub light_projection: bool,
    /// Draw a new model's wireframe first, then build the surfaces over it.
    pub load_animation: bool,
    /// Where the sun is: compass angle and height above the horizon, in radians.
    pub sun_yaw: f32,
    pub sun_pitch: f32,
    /// How fast animations play (1 = as made).
    pub anim_speed: f32,
    /// Camera field of view, in degrees (top to bottom).
    pub fov: f32,
    /// Background colour behind the model (sRGB).
    pub background: [u8; 3],
}

/// The preview's background before anyone changes it (theme viewport #0C1424).
pub const BACKGROUND: [u8; 3] = [12, 20, 36];

/// The sun's starting place: high, from the front left.
pub const SUN_YAW: f32 = 0.661;
pub const SUN_PITCH: f32 = 0.963;

impl ViewSettings {
    /// Unit vector pointing at the sun.
    pub fn sun_dir(&self) -> [f32; 3] {
        let (cp, sp) = (self.sun_pitch.cos(), self.sun_pitch.sin());
        [cp * self.sun_yaw.cos(), cp * self.sun_yaw.sin(), sp]
    }
}

impl Default for ViewSettings {
    fn default() -> Self {
        ViewSettings {
            mode: ViewMode::Lit,
            ambient_occlusion: true,
            shadow: true,
            anti_aliasing: 4,
            axes: false,
            nodes: false,
            node_names: false,
            bounding_box: false,
            extent_box: false,
            collider: false,
            seats: false,
            entrances: false,
            light_sources: false,
            particles: false,
            waterline: false,
            normals: false,
            labels: true,
            label_outlines: false,
            label_texts: Default::default(),
            light_projection: true,
            load_animation: true,
            sun_yaw: SUN_YAW,
            sun_pitch: SUN_PITCH,
            anim_speed: 1.0,
            fov: 43.0,
            background: BACKGROUND,
        }
    }
}

fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir)
        .join("tf3-model-editor")
        .join("view.json")
}

impl ViewSettings {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, t);
        }
    }
}

/// The Options window. Returns true if anything changed.
pub fn options_window(
    ctx: &egui::Context,
    open: &mut bool,
    tab: &mut usize,
    v: &mut ViewSettings,
    started: u16,
    wire_ok: bool,
) -> bool {
    let before = v.clone();
    egui::Window::new("Options")
        .open(open)
        .resizable(false)
        .default_width(460.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(tab, 0, "Rendering");
                ui.selectable_value(tab, 1, "Graphics");
                ui.selectable_value(tab, 2, "Config");
                ui.selectable_value(tab, 3, "Environment");
            });
            ui.separator();
            if *tab == 0 {
                ui.strong("Render settings");
                ui.checkbox(&mut v.axes, "Axes")
                    .on_hover_text("X red, Y green, Z blue, from the model's origin");
                ui.checkbox(&mut v.nodes, "Nodes")
                    .on_hover_text("A small axis cross at every node");
                ui.checkbox(&mut v.node_names, "Node names");
                ui.checkbox(&mut v.bounding_box, "Bounding box")
                    .on_hover_text("boundingInfo from the .mdl (yellow)");
                ui.checkbox(&mut v.extent_box, "Extent box")
                    .on_hover_text("The box around the geometry of this LOD (cyan)");
                ui.checkbox(&mut v.collider, "Collider")
                    .on_hover_text("The .mdl's collider box (magenta)");
                ui.add_space(6.0);
                ui.strong("Locator settings");
                ui.checkbox(&mut v.seats, "Seat locators")
                    .on_hover_text("seatProvider seats: crew orange, passengers green");
                ui.checkbox(&mut v.entrances, "Entrance locators")
                    .on_hover_text("transportVehicle entrances: the paths passengers walk");
                ui.checkbox(&mut v.light_sources, "Light source locators")
                    .on_hover_text("lightSourceList lights (yellow)");
                ui.checkbox(&mut v.particles, "Particle system locators");
                ui.checkbox(&mut v.waterline, "Waterline")
                    .on_hover_text("waterVehicle waterLine (ships)");
                ui.add_space(6.0);
                ui.strong("Vertex settings");
                ui.checkbox(&mut v.normals, "Normals")
                    .on_hover_text("A short line along each vertex normal");
                ui.add_space(6.0);
                ui.strong("Model settings");
                ui.checkbox(&mut v.labels, "Labels")
                    .on_hover_text("labelList text such as destination boards and line numbers, drawn on the model the way the game does, with the demo texts from the Config tab");
                ui.checkbox(&mut v.label_outlines, "Label outlines")
                    .on_hover_text("A marker at each label's lower-left corner and a rectangle round the space it has");
                ui.checkbox(&mut v.light_projection, "Light projection").on_hover_text(
                    "lightSourceList lights shine on the model and the ground, so you can judge how strong headlights and tail lights are. Best with Night on.",
                );
            } else if *tab == 2 {
                ui.strong("Label settings");
                ui.label("Demo text for each label type. Nothing here is saved to the model.");
                egui::Grid::new("label_texts").num_columns(2).show(ui, |ui| {
                    for (kind, name, text) in v.label_texts.fields() {
                        ui.label(name).on_hover_text(kind);
                        ui.add(egui::TextEdit::singleline(text).desired_width(220.0));
                        ui.end_row();
                    }
                });
                if ui.button("Reset demo texts").clicked() {
                    v.label_texts = Default::default();
                }
                ui.add_space(6.0);
                ui.strong("General");
                ui.horizontal(|ui| {
                    ui.label("Animation speed");
                    ui.add(
                        egui::Slider::new(&mut v.anim_speed, 0.1..=4.0)
                            .logarithmic(true)
                            .suffix("×"),
                    );
                    if ui.small_button("1×").clicked() {
                        v.anim_speed = 1.0;
                    }
                });
            } else if *tab == 3 {
                ui.strong("Camera");
                ui.horizontal(|ui| {
                    ui.label("Field of view");
                    ui.add(egui::Slider::new(&mut v.fov, 15.0..=100.0).suffix("°"));
                    if ui.small_button("Reset").clicked() {
                        v.fov = 43.0;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Background");
                    ui.color_edit_button_srgb(&mut v.background);
                    if ui.small_button("Reset").clicked() {
                        v.background = BACKGROUND;
                    }
                });
                ui.add_space(6.0);
                ui.strong("Sun");
                ui.label("Ctrl + left-drag in the view moves the sun. Night (in the Lights bar, when the model has lights) darkens the scene.");
            } else {
                ui.strong("Graphics settings");
                ui.checkbox(&mut v.ambient_occlusion, "Ambient occlusion").on_hover_text(
                    "Darken creases and insides by the AO baked into each material's metal/gloss/AO map",
                );
                ui.checkbox(&mut v.shadow, "Ground shadow");
                ui.checkbox(&mut v.load_animation, "Load animation")
                    .on_hover_text("When a model opens, draw its wireframe first and build the surfaces over it");
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "Sun: {:.0}° up, {:.0}° round",
                        v.sun_pitch.to_degrees(),
                        v.sun_yaw.to_degrees().rem_euclid(360.0)
                    ))
                    .on_hover_text("Ctrl + left-drag in the view moves the sun");
                    if ui.button("Reset sun").clicked() {
                        v.sun_yaw = SUN_YAW;
                        v.sun_pitch = SUN_PITCH;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Anti-aliasing");
                    egui::ComboBox::from_id_salt("aa")
                        .selected_text(match v.anti_aliasing {
                            0 => "Off".to_string(),
                            n => format!("{n}x"),
                        })
                        .show_ui(ui, |ui| {
                            for n in [0u16, 2, 4, 8] {
                                let l = if n == 0 { "Off".into() } else { format!("{n}x") };
                                ui.selectable_value(&mut v.anti_aliasing, n, l);
                            }
                        });
                });
                if v.anti_aliasing != started {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 190, 90),
                        "Anti-aliasing changes after restarting the editor.",
                    );
                }
                if !wire_ok {
                    ui.weak("Wire view isn't available with this graphics driver (OpenGL ES).");
                }
                ui.weak("Bloom, reflections and screen-space effects aren't part of the preview.");
            }
            ui.add_space(8.0);
            if ui.button("Reset to default").clicked() {
                let mode = v.mode;
                *v = ViewSettings {
                    mode,
                    ..Default::default()
                };
            }
        });
    *v != before
}

/// Line segments for the overlays: each vertex is position, colour, unused uv
/// (8 floats), two vertices per segment.
pub fn overlay_lines(v: &ViewSettings, sc: &Scene) -> Vec<f32> {
    let mut out = Vec::new();
    let mut seg = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        out.extend_from_slice(&[a[0], a[1], a[2], c[0], c[1], c[2], 0.0, 0.0]);
        out.extend_from_slice(&[b[0], b[1], b[2], c[0], c[1], c[2], 0.0, 0.0]);
    };
    let size = (0..3)
        .map(|k| sc.bb_max[k] - sc.bb_min[k])
        .fold(0.0f32, f32::max)
        .max(0.5);
    let apply = |m: &[f32; 16], p: [f32; 3]| -> [f32; 3] {
        [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    };
    let cross =
        |seg: &mut dyn FnMut([f32; 3], [f32; 3], [f32; 3]), m: &[f32; 16], s: f32, rgb: bool| {
            let o = apply(m, [0.0; 3]);
            for (k, c) in [[1.0, 0.25, 0.25], [0.3, 1.0, 0.3], [0.35, 0.5, 1.0]]
                .iter()
                .enumerate()
            {
                let mut d = [0.0; 3];
                d[k] = s;
                let col = if rgb { *c } else { [1.0, 0.9, 0.3] };
                seg(o, apply(m, d), col);
            }
        };
    let boxed = |seg: &mut dyn FnMut([f32; 3], [f32; 3], [f32; 3]),
                 m: &[f32; 16],
                 lo: [f32; 3],
                 hi: [f32; 3],
                 c: [f32; 3]| {
        let corner = |i: usize| {
            apply(
                m,
                [
                    if i & 1 == 0 { lo[0] } else { hi[0] },
                    if i & 2 == 0 { lo[1] } else { hi[1] },
                    if i & 4 == 0 { lo[2] } else { hi[2] },
                ],
            )
        };
        for i in 0..8usize {
            for bit in [1, 2, 4] {
                if i & bit == 0 {
                    seg(corner(i), corner(i | bit), c);
                }
            }
        }
    };
    let id: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let o = &sc.overlays;
    if v.axes {
        cross(&mut seg, &id, size * 0.35, true);
    }
    if v.nodes {
        for n in &sc.nodes {
            cross(&mut seg, &n.rest_world.map(|x| x as f32), size * 0.04, true);
        }
    }
    if v.bounding_box {
        if let Some((lo, hi)) = o.bounding_box {
            boxed(&mut seg, &id, lo, hi, [1.0, 0.85, 0.2]);
        }
    }
    if v.extent_box {
        boxed(&mut seg, &id, sc.bb_min, sc.bb_max, [0.3, 0.9, 1.0]);
    }
    if v.collider {
        if let Some((m, h)) = o.collider {
            boxed(&mut seg, &m, h.map(|x| -x), h, [1.0, 0.3, 0.9]);
        }
    }
    if v.seats {
        for (m, crew) in &o.seats {
            let c = if *crew {
                [1.0, 0.6, 0.2]
            } else {
                [0.4, 1.0, 0.5]
            };
            boxed(&mut seg, m, [-0.2, -0.2, 0.0], [0.2, 0.2, 0.45], c);
            // Facing direction.
            seg(apply(m, [0.0, 0.0, 0.25]), apply(m, [0.45, 0.0, 0.25]), c);
        }
    }
    if v.entrances {
        for path in &o.entrances {
            for w in path.windows(2) {
                seg(w[0], w[1], [1.0, 1.0, 1.0]);
            }
            for p in path {
                let m = translate(*p);
                cross(&mut seg, &m, 0.15, false);
            }
        }
    }
    if v.label_outlines {
        let c = [0.35, 0.85, 1.0];
        for l in &sc.labels {
            let m = &l.transf;
            let (w, h) = (l.size[0], l.size[1]);
            let at = |x: f32, y: f32| apply(m, [x, y, 0.0]);
            let corners = [at(0.0, 0.0), at(w, 0.0), at(w, h), at(0.0, h)];
            for i in 0..4 {
                seg(corners[i], corners[(i + 1) % 4], c);
            }
            // Lines of text, when there are several.
            for i in 1..l.lines.max(1) {
                let y = h * i as f32 / l.lines as f32;
                seg(at(0.0, y), at(w, y), [c[0] * 0.6, c[1] * 0.6, c[2] * 0.6]);
            }
            // Marker at the lower-left corner: where `transf` points.
            let t = h.min(w) * 0.3;
            seg(at(0.0, 0.0), at(t, t), [1.0, 0.9, 0.3]);
            seg(at(-t * 0.5, 0.0), at(t * 0.5, 0.0), [1.0, 0.9, 0.3]);
            seg(at(0.0, -t * 0.5), at(0.0, t * 0.5), [1.0, 0.9, 0.3]);
        }
    }
    if v.light_sources {
        for m in &o.light_sources {
            cross(&mut seg, m, 0.3, false);
            let p = apply(m, [0.0; 3]);
            let q = apply(m, [-0.3, 0.0, 0.0]);
            seg(p, q, [1.0, 0.9, 0.3]);
        }
    }
    if v.particles {
        for p in &o.particles {
            cross(&mut seg, &translate(*p), 0.25, true);
        }
    }
    if v.waterline && o.waterline.len() > 1 {
        let n = o.waterline.len();
        for i in 0..n {
            let a = o.waterline[i];
            let b = o.waterline[(i + 1) % n];
            seg([a[0], a[1], 0.0], [b[0], b[1], 0.0], [0.3, 0.6, 1.0]);
        }
    }
    out
}

fn translate(p: [f32; 3]) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, p[0], p[1], p[2], 1.0,
    ]
}
