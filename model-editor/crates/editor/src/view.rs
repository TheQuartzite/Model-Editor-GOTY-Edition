//! The 3D preview's view settings (view mode, graphics options, overlays), the
//! Options window that edits them, and the guide lines the overlays draw.
//!
//! Settings are saved to `~/.config/tpf3-model-editor/view.json`, apart from the
//! main settings. Anti-aliasing is read from there at start-up (the window
//! always waits for the screen's refresh, so there's no VSync switch).

use std::path::PathBuf;

use eframe::egui;
use serde::{Deserialize, Serialize};
use tpf3_formats::scene::Scene;

use crate::theme;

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
    /// Shine, roughness, metal and normal maps, with surroundings to reflect.
    pub reflections: bool,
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
    /// Highlight every label and show its number in the `labelList`.
    pub label_numbers: bool,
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
    // Locators from the docs' list (axles, wheels, bogies, fake bogies, cargo).
    pub axles: bool,
    pub wheels: bool,
    pub bogies: bool,
    pub fake_bogies: bool,
    pub cargo_bays: bool,
    pub cargo_slots: bool,
    /// A short line along each vertex tangent.
    pub tangents: bool,
    /// Pick the LOD by camera distance, as the game does.
    pub auto_lod: bool,
    /// Multiplies the camera distance when choosing the LOD automatically.
    pub lod_scale: f32,
    /// A 1.8 m person beside the model, to judge its size.
    pub reference_figure: bool,
    /// Show the colour blend (company colour) where the cblend mask says.
    pub color_blend: bool,
    pub color_blend_color: [u8; 3],
    /// Dirt and rust age, 0 (new) to 1 (worst), on the cblend/dirt/rust map.
    pub dirt: f32,
    pub rust: f32,
    /// How full the vehicle is (0 to 1), for the cargo bay and slot locators.
    pub fill: f32,
    /// Light the scene by the time of day instead of the sun you placed.
    pub use_time_of_day: bool,
    /// Hours, 0 to 24.
    pub time_of_day: f32,
}

pub const REFLECTIONS_HINT: &str = "Show how shiny, rough or metallic each surface is, with a sky and landscape to reflect. Uses the material's metal/gloss/AO map, normal map and scales. Works in the Lit view.";

/// The preview's background before anyone changes it (theme viewport #0C1424).
pub const BACKGROUND: [u8; 3] = [12, 20, 36];

/// The sun's starting place: high, from the front left.
pub const SUN_YAW: f32 = 0.661;
pub const SUN_PITCH: f32 = 0.963;

impl ViewSettings {
    /// Unit vector pointing at the sun.
    pub fn sun_dir(&self) -> [f32; 3] {
        let (yaw, pitch) = if self.use_time_of_day {
            sun_at(self.time_of_day)
        } else {
            (self.sun_yaw, self.sun_pitch)
        };
        let (cp, sp) = (pitch.cos(), pitch.sin());
        [cp * yaw.cos(), cp * yaw.sin(), sp]
    }

    /// How bright the sun is: 1 by day, low at night (time of day only).
    pub fn daylight(&self) -> f32 {
        if !self.use_time_of_day {
            return 1.0;
        }
        let (_, pitch) = sun_at(self.time_of_day);
        (0.22 + 0.78 * (pitch.sin() / 0.35).clamp(0.0, 1.0)).clamp(0.22, 1.0)
    }

    /// Night by the clock (lights look their best).
    pub fn is_night(&self) -> bool {
        self.use_time_of_day && sun_at(self.time_of_day).1 < 0.0
    }
}

/// Sun compass angle and height (radians) at `hours`: rises in the east at 6,
/// highest at noon (60°), sets at 18.
pub fn sun_at(hours: f32) -> (f32, f32) {
    let day = (hours.rem_euclid(24.0) - 6.0) / 12.0; // 0 sunrise, 1 sunset
    let pitch = (day * std::f32::consts::PI).sin() * 60f32.to_radians();
    let yaw = std::f32::consts::FRAC_PI_2 - day * std::f32::consts::PI;
    (yaw, pitch)
}

impl Default for ViewSettings {
    fn default() -> Self {
        ViewSettings {
            mode: ViewMode::Lit,
            ambient_occlusion: true,
            reflections: true,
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
            label_numbers: false,
            label_texts: Default::default(),
            light_projection: true,
            load_animation: true,
            sun_yaw: SUN_YAW,
            sun_pitch: SUN_PITCH,
            anim_speed: 1.0,
            fov: 43.0,
            background: BACKGROUND,
            axles: false,
            wheels: false,
            bogies: false,
            fake_bogies: false,
            cargo_bays: false,
            cargo_slots: false,
            tangents: false,
            auto_lod: false,
            lod_scale: 1.0,
            reference_figure: false,
            color_blend: false,
            color_blend_color: [200, 40, 40],
            dirt: 0.0,
            rust: 0.0,
            fill: 1.0,
            use_time_of_day: false,
            time_of_day: 12.0,
        }
    }
}

fn path() -> PathBuf {
    let base = platform::config_dir().unwrap_or_else(std::env::temp_dir);
    platform::model_editor_dir(&base).join("view.json")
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
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut v.axles, "Axles")
                        .on_hover_text("config.axles: nodes that only roll (white circles)");
                    ui.checkbox(&mut v.wheels, "Wheels")
                        .on_hover_text("config.wheels: nodes that roll and steer (cyan circles)");
                    ui.checkbox(&mut v.bogies, "Bogies")
                        .on_hover_text("config.steeringParts / bogies: parts that turn (orange)");
                    ui.checkbox(&mut v.fake_bogies, "Fake bogies")
                        .on_hover_text("config.fakeBogies of this LOD: where the body meets the lane (magenta), and the pivot");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut v.cargo_bays, "Cargo bays")
                        .on_hover_text("loadIndicator cargo bays (green boxes); the fill level is set in Config");
                    ui.checkbox(&mut v.cargo_slots, "Cargo slots")
                        .on_hover_text("loadIndicator slots; the filled ones are bright");
                });
                ui.add_space(6.0);
                ui.strong("Vertex settings");
                ui.checkbox(&mut v.normals, "Normals")
                    .on_hover_text("A short line along each vertex normal");
                ui.checkbox(&mut v.tangents, "Tangents")
                    .on_hover_text("A short line along each vertex tangent (orange), from the mesh's tangent data");
                ui.checkbox(&mut v.reference_figure, "Reference figure")
                    .on_hover_text("A 1.8 m person standing beside the model, to judge its size");
                ui.add_space(6.0);
                ui.strong("Model settings");
                ui.checkbox(&mut v.labels, "Labels")
                    .on_hover_text("labelList text such as destination boards and line numbers, drawn on the model the way the game does, with the demo texts from the Config tab");
                ui.checkbox(&mut v.label_outlines, "Label outlines")
                    .on_hover_text("A marker at each label's lower-left corner and a rectangle round the space it has");
                ui.checkbox(&mut v.label_numbers, "Label numbers")
                    .on_hover_text(crate::viewport::NUMBERS_HINT);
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
                ui.weak("A label can show only the letters or only the number of a line's name. A line called N12 has both.");
                if theme::button(ui, "Reset demo texts").clicked() {
                    v.label_texts = Default::default();
                }
                ui.add_space(6.0);
                ui.strong("Paint and wear");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut v.color_blend, "Colour blend")
                        .on_hover_text("Tint where the material's colour blend mask allows (red channel of map_cblend_dirt_rust), like a company colour");
                    ui.color_edit_button_srgb(&mut v.color_blend_color);
                });
                ui.horizontal(|ui| {
                    ui.label("Dirt");
                    ui.add(egui::Slider::new(&mut v.dirt, 0.0..=1.0));
                    ui.label("Rust");
                    ui.add(egui::Slider::new(&mut v.rust, 0.0..=1.0));
                });
                ui.weak("Masks are read as R colour blend, G dirt, B rust (the TPF2 layout); not confirmed for TPF3.");
                ui.add_space(6.0);
                ui.strong("Load");
                ui.horizontal(|ui| {
                    ui.label("Passengers / cargo");
                    ui.add(egui::Slider::new(&mut v.fill, 0.0..=1.0).custom_formatter(|x, _| format!("{:.0}%", x * 100.0)));
                });
                ui.weak("Shown on the cargo bay and slot locators.");
                ui.add_space(6.0);
                ui.strong("Level of detail");
                ui.checkbox(&mut v.auto_lod, "Auto LOD")
                    .on_hover_text("Switch LODs by camera distance, using each LOD's visibleFrom/visibleTo, as the game does");
                ui.horizontal(|ui| {
                    ui.label("LOD scale");
                    ui.add(egui::Slider::new(&mut v.lod_scale, 0.25..=4.0).logarithmic(true).suffix("×"));
                });
                ui.add_space(6.0);
                ui.strong("General");
                ui.horizontal(|ui| {
                    ui.label("Animation speed");
                    ui.add(
                        egui::Slider::new(&mut v.anim_speed, 0.1..=4.0)
                            .logarithmic(true)
                            .suffix("×"),
                    );
                    if theme::small_button(ui, "1×").clicked() {
                        v.anim_speed = 1.0;
                    }
                });
            } else if *tab == 3 {
                ui.strong("Camera");
                ui.horizontal(|ui| {
                    ui.label("Field of view");
                    ui.add(egui::Slider::new(&mut v.fov, 15.0..=100.0).suffix("°"));
                    if theme::small_button(ui, "Reset").clicked() {
                        v.fov = 43.0;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Background");
                    ui.color_edit_button_srgb(&mut v.background);
                    if theme::small_button(ui, "Reset").clicked() {
                        v.background = BACKGROUND;
                    }
                });
                ui.add_space(6.0);
                ui.strong("Sun");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut v.use_time_of_day, "Time of day");
                    ui.add_enabled(
                        v.use_time_of_day,
                        egui::Slider::new(&mut v.time_of_day, 0.0..=24.0).custom_formatter(|h, _| {
                            let m = (h * 60.0).round() as i64;
                            format!("{:02}:{:02}", (m / 60) % 24, m % 60)
                        }),
                    );
                });
                ui.label("With Time of day the sun follows the clock and it gets dark at night. Otherwise Ctrl + left-drag in the view moves the sun, and Night (in the Lights bar, when the model has lights) darkens the scene.");
            } else {
                ui.strong("Graphics settings");
                ui.checkbox(&mut v.ambient_occlusion, "Ambient occlusion").on_hover_text(
                    "Darken creases and insides by the AO baked into each material's metal/gloss/AO map",
                );
                ui.checkbox(&mut v.reflections, "Reflections").on_hover_text(REFLECTIONS_HINT);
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
                    if theme::button(ui, "Reset sun").clicked() {
                        v.sun_yaw = SUN_YAW;
                        v.sun_pitch = SUN_PITCH;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Anti-aliasing");
                    const STEPS: [u16; 4] = [0, 2, 4, 8];
                    let here = STEPS.iter().position(|n| *n == v.anti_aliasing);
                    let names = ["Off", "2x", "4x", "8x"];
                    if let Some(i) = theme::dropdown(ui, "aa", 90.0, &names, here, "") {
                        v.anti_aliasing = STEPS[i];
                    }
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
                ui.weak("The model reflects a made-up landscape, not itself. Bloom and screen-space effects aren't part of the preview.");
            }
            ui.add_space(8.0);
            if theme::button(ui, "Reset to default").clicked() {
                let mode = v.mode;
                *v = ViewSettings {
                    mode,
                    ..Default::default()
                };
            }
        });
    *v != before
}

/// A particle emitter being edited: where it is and which way its particles go.
#[derive(Clone, Debug, PartialEq)]
pub struct EmitterMark {
    pub at: [f32; 3],
    pub velocity: [f32; 3],
    pub selected: bool,
}

/// Line segments for the overlays: each vertex is position, colour, unused uv
/// (8 floats), two vertices per segment.
pub fn overlay_lines(v: &ViewSettings, sc: &Scene, emitters: &[EmitterMark]) -> Vec<f32> {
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
    for m in emitters {
        cross(
            &mut seg,
            &translate(m.at),
            if m.selected { 0.5 } else { 0.2 },
            m.selected,
        );
        let len = m.velocity.iter().map(|x| x * x).sum::<f32>().sqrt();
        if len > 1e-4 {
            // The arrow's length only hints at the speed.
            let l = len.sqrt().clamp(0.4, 2.0) / len;
            let tip = [0, 1, 2].map(|k| m.at[k] + m.velocity[k] * l);
            seg(m.at, tip, [1.0, 0.9, 0.3]);
        }
    }
    if v.particles && emitters.is_empty() {
        for p in &o.particles {
            cross(&mut seg, &translate(*p), 0.25, true);
        }
    }
    let circle =
        |seg: &mut dyn FnMut([f32; 3], [f32; 3], [f32; 3]), m: &[f32; 16], r: f32, c: [f32; 3]| {
            // A wheel turns about its node's Y axis: the disc is in X/Z.
            let n = 20;
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                let b = (i + 1) as f32 / n as f32 * std::f32::consts::TAU;
                seg(
                    apply(m, [r * a.cos(), 0.0, r * a.sin()]),
                    apply(m, [r * b.cos(), 0.0, r * b.sin()]),
                    c,
                );
            }
            seg(apply(m, [0.0, -0.15, 0.0]), apply(m, [0.0, 0.15, 0.0]), c);
        };
    if v.axles {
        for (m, r) in &o.axles {
            circle(&mut seg, m, *r, [0.95, 0.95, 0.95]);
        }
    }
    if v.wheels {
        for (m, r) in &o.wheels {
            circle(&mut seg, m, *r, [0.3, 0.9, 1.0]);
        }
    }
    if v.bogies {
        for m in &o.bogies {
            cross(&mut seg, m, 0.6, false);
            boxed(
                &mut seg,
                m,
                [-0.4, -0.4, -0.05],
                [0.4, 0.4, 0.05],
                [1.0, 0.6, 0.2],
            );
        }
    }
    if v.fake_bogies {
        let c = [1.0, 0.35, 0.85];
        for (p, pivot) in &o.fake_bogies {
            seg(*p, [p[0], p[1], p[2] + 1.2], c);
            seg([p[0] - 0.3, p[1], p[2]], [p[0] + 0.3, p[1], p[2]], c);
            seg([p[0], p[1] - 0.3, p[2]], [p[0], p[1] + 0.3, p[2]], c);
            if (pivot[0] - p[0]).abs() > 1e-4 {
                seg(
                    [p[0], p[1], p[2] + 0.6],
                    [pivot[0], pivot[1], pivot[2] + 0.6],
                    c,
                );
                seg(*pivot, [pivot[0], pivot[1], pivot[2] + 0.9], c);
            }
        }
    }
    if v.cargo_bays {
        for (m, lo, hi, level) in &o.cargo_bays {
            boxed(&mut seg, m, *lo, *hi, [0.35, 0.9, 0.4]);
            let f = v.fill.clamp(0.0, 1.0);
            if f > 0.0 {
                let top = lo[2] + (hi[2] - lo[2]) * f;
                let c = [0.75, 1.0, 0.45];
                if *level {
                    // A bulk load: the surface at its height, crossed.
                    let at = |x: f32, y: f32| apply(m, [x, y, top]);
                    seg(at(lo[0], lo[1]), at(hi[0], lo[1]), c);
                    seg(at(hi[0], lo[1]), at(hi[0], hi[1]), c);
                    seg(at(hi[0], hi[1]), at(lo[0], hi[1]), c);
                    seg(at(lo[0], hi[1]), at(lo[0], lo[1]), c);
                    seg(at(lo[0], lo[1]), at(hi[0], hi[1]), c);
                    seg(at(hi[0], lo[1]), at(lo[0], hi[1]), c);
                } else {
                    boxed(&mut seg, m, *lo, [hi[0], hi[1], top], c);
                }
            }
        }
    }
    if v.cargo_slots {
        let n = o.cargo_slots.len();
        let full = (v.fill.clamp(0.0, 1.0) * n as f32).round() as usize;
        for (i, m) in o.cargo_slots.iter().enumerate() {
            let c = if i < full {
                [0.75, 1.0, 0.45]
            } else {
                [0.3, 0.45, 0.3]
            };
            boxed(&mut seg, m, [-0.25, -0.25, 0.0], [0.25, 0.25, 0.3], c);
        }
    }
    if v.reference_figure {
        // A 1.8 m stick person on the ground, beside the model's left side.
        let x = (sc.bb_min[0] + sc.bb_max[0]) * 0.5;
        let y = sc.bb_min[1] - 0.8;
        let c = [0.95, 0.85, 0.6];
        let p = |dx: f32, dz: f32| [x + dx, y, dz];
        seg(p(-0.15, 0.0), p(0.0, 0.9), c);
        seg(p(0.15, 0.0), p(0.0, 0.9), c);
        seg(p(0.0, 0.9), p(0.0, 1.5), c);
        seg(p(-0.3, 1.05), p(0.0, 1.42), c);
        seg(p(0.3, 1.05), p(0.0, 1.42), c);
        let n = 12;
        for i in 0..n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let b = (i + 1) as f32 / n as f32 * std::f32::consts::TAU;
            seg(
                p(0.12 * a.cos(), 1.65 + 0.15 * a.sin()),
                p(0.12 * b.cos(), 1.65 + 0.15 * b.sin()),
                c,
            );
        }
        seg(p(0.5, 0.0), p(0.5, 1.8), [0.6, 0.6, 0.6]);
        seg(p(0.4, 1.8), p(0.6, 1.8), [0.6, 0.6, 0.6]);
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
