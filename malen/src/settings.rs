//! Tools, their options, and settings remembered between sessions.

use std::path::PathBuf;

use crate::io::SaveOptions;
use crate::lift::Sampling;
use crate::paint::GradientShape;
use crate::selection::SelectMode;
use crate::shapes::{ShapeKind, ShapeStyle};
use crate::text::TextStyle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    RectSelect,
    EllipseSelect,
    Lasso,
    MagicWand,
    MoveSelected,
    MoveSelection,
    Zoom,
    Pan,
    #[default]
    Brush,
    Pencil,
    Eraser,
    Bucket,
    Gradient,
    Picker,
    Shapes,
    Text,
}

impl Tool {
    /// Tool column order, two per row.
    pub const ALL: [Tool; 16] = [
        Tool::RectSelect,
        Tool::MoveSelected,
        Tool::Lasso,
        Tool::MoveSelection,
        Tool::EllipseSelect,
        Tool::Zoom,
        Tool::MagicWand,
        Tool::Pan,
        Tool::Bucket,
        Tool::Gradient,
        Tool::Brush,
        Tool::Eraser,
        Tool::Pencil,
        Tool::Picker,
        Tool::Shapes,
        Tool::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::RectSelect => "Rectangle Select",
            Tool::EllipseSelect => "Ellipse Select",
            Tool::Lasso => "Lasso Select",
            Tool::MagicWand => "Magic Wand",
            Tool::MoveSelected => "Move Selected Pixels",
            Tool::MoveSelection => "Move Selection",
            Tool::Zoom => "Zoom",
            Tool::Pan => "Pan",
            Tool::Brush => "Paintbrush",
            Tool::Pencil => "Pencil",
            Tool::Eraser => "Eraser",
            Tool::Bucket => "Paint Bucket",
            Tool::Gradient => "Gradient",
            Tool::Picker => "Color Picker",
            Tool::Shapes => "Shapes",
            Tool::Text => "Text",
        }
    }

    pub fn key(self) -> char {
        match self {
            Tool::RectSelect | Tool::EllipseSelect | Tool::Lasso | Tool::MagicWand => 'S',
            Tool::MoveSelected | Tool::MoveSelection => 'M',
            Tool::Zoom => 'Z',
            Tool::Pan => 'H',
            Tool::Brush => 'B',
            Tool::Pencil => 'P',
            Tool::Eraser => 'E',
            Tool::Bucket => 'F',
            Tool::Gradient => 'G',
            Tool::Picker => 'K',
            Tool::Shapes => 'O',
            Tool::Text => 'T',
        }
    }

    /// Tools sharing a letter, in the order repeated presses cycle through.
    pub fn group(key: char) -> &'static [Tool] {
        match key {
            'S' => &[
                Tool::RectSelect,
                Tool::Lasso,
                Tool::EllipseSelect,
                Tool::MagicWand,
            ],
            'M' => &[Tool::MoveSelected, Tool::MoveSelection],
            'Z' => &[Tool::Zoom],
            'H' => &[Tool::Pan],
            'B' => &[Tool::Brush],
            'P' => &[Tool::Pencil],
            'E' => &[Tool::Eraser],
            'F' => &[Tool::Bucket],
            'G' => &[Tool::Gradient],
            'K' => &[Tool::Picker],
            'O' => &[Tool::Shapes],
            'T' => &[Tool::Text],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PaintMode {
    #[default]
    Normal,
    Overwrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SampleFrom {
    #[default]
    Layer,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum GradientMode {
    #[default]
    Color,
    Transparency,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub brush_size: f32,
    pub hardness: f32,
    pub antialias: bool,
    pub paint_mode: PaintMode,
    pub tolerance: f32,
    pub contiguous: bool,
    pub sample: SampleFrom,
    pub select_mode: SelectMode,
    pub gradient_shape: GradientShape,
    pub gradient_mode: GradientMode,
    pub shape: ShapeKind,
    pub shape_style: ShapeStyle,
    /// Outline (or line) width in pixels.
    pub shape_width: f32,
    /// Corner radius of the rounded rectangle, in pixels.
    pub shape_radius: f32,
    pub text: TextStyle,
    /// Resizing pixels by a corner or a number keeps their proportions.
    pub keep_proportions: bool,
    pub sampling: Sampling,
}

impl Default for ToolSettings {
    fn default() -> Self {
        ToolSettings {
            brush_size: 10.0,
            hardness: 0.75,
            antialias: true,
            paint_mode: PaintMode::Normal,
            tolerance: 0.5,
            contiguous: true,
            sample: SampleFrom::Layer,
            select_mode: SelectMode::Replace,
            gradient_shape: GradientShape::Linear,
            gradient_mode: GradientMode::Color,
            shape: ShapeKind::Rectangle,
            shape_style: ShapeStyle::Outline,
            shape_width: 2.0,
            shape_radius: 8.0,
            text: TextStyle::default(),
            keep_proportions: true,
            sampling: Sampling::Smooth,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub last_folder: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub save: SaveOptions,
    pub tool: Tool,
    pub tools: ToolSettings,
    pub primary: [u8; 4],
    pub secondary: [u8; 4],
    pub new_width: u32,
    pub new_height: u32,
    /// You said "Not now" to adding the AppImage to the app menu.
    pub app_menu_declined: bool,
    /// The newest crash log you were told about.
    pub last_seen_crash: Option<PathBuf>,
    /// The model you chose for each texture in the wrapped view.
    pub wrap_models: std::collections::BTreeMap<PathBuf, PathBuf>,
    pub wrap_flip_v: bool,
    pub wrap_open: bool,
    /// The Mods list (left side) is showing.
    pub mods_open: bool,
    /// The mod whose textures the Mods list shows.
    pub mods_selected: Option<PathBuf>,
    /// What the Settings window has for Discord.
    pub discord: discord::Options,
    /// What the Settings window has for touch.
    pub touch: blueprint::touch::Options,
    /// The first-start animation and pages have been shown. Settings saved before
    /// they existed count as shown.
    #[serde(default = "yes")]
    pub welcomed: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            last_folder: None,
            recent: Vec::new(),
            save: SaveOptions::default(),
            tool: Tool::Brush,
            tools: ToolSettings::default(),
            primary: [0, 0, 0, 255],
            secondary: [255, 255, 255, 255],
            new_width: 1024,
            new_height: 1024,
            app_menu_declined: false,
            last_seen_crash: None,
            wrap_models: Default::default(),
            wrap_flip_v: false,
            wrap_open: false,
            mods_open: true,
            mods_selected: None,
            discord: Default::default(),
            touch: Default::default(),
            welcomed: false,
        }
    }
}

impl Settings {
    pub fn add_recent(&mut self, p: PathBuf) {
        self.recent.retain(|r| r != &p);
        self.recent.insert(0, p);
        self.recent.truncate(12);
    }
}
