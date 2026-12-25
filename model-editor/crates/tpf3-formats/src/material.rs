//! Material types: which textures and settings each takes, changing a material
//! from one type to another, and making new materials.
//!
//! The types and their textures come from the tables in the TPF3 wiki's page on
//! `.mtl` files. The game itself says the same, and more, in
//! `base/content/rendering/*.mat.lua` (one file per type) and
//! `rendering/properties/*.prop.lua` (one per parameter), so where the game folder
//! is set, those win ([`Catalog::load`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::archive;
use crate::lua::{quote, Edits, LuaFile, Node, Table, Value};
use crate::mdl_edit::key_span;
use crate::mdl_tree::{self, at, Step};
use crate::mtl::{Mtl, TextureRef};
use crate::path::{reference_to, ResPath, Resolved};
use crate::workspace::Workspace;

/// How the types are grouped, as on the wiki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Solid,
    SeeThrough,
    Windows,
    Skinned,
    Other,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::Solid,
        Group::SeeThrough,
        Group::Windows,
        Group::Skinned,
        Group::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Solid => "Solid",
            Group::SeeThrough => "Glass",
            Group::Windows => "Lit",
            Group::Skinned => "Skinned",
            Group::Other => "Other",
        }
    }
}

/// Every type with its textures, one letter each (see [`map_of`]).
const TYPES: &[(&str, Group, &str)] = &[
    ("PHYSICAL", Group::Solid, "am"),
    ("PHYSICAL_OP", Group::Solid, "am12"),
    ("PHYSICAL_NRML_MAP", Group::Solid, "amn"),
    ("PHYSICAL_NRML_MAP_CBLEND", Group::Solid, "amnb"),
    ("PHYSICAL_NRML_MAP_CBLEND_DIRT", Group::Solid, "amnBdDrR"),
    ("PHYSICAL_NRML_MAP_OP", Group::Solid, "amn12"),
    ("PHYSICAL_NRML_MAP_CBLEND_OP", Group::Solid, "amnb12"),
    ("PHYSICAL_NRML_MAP_UV1_AO", Group::Solid, "amnu"),
    ("PHYSICAL_NRML_MAP_OP_UV1_AO", Group::Solid, "amnu12"),
    ("PHYSICAL_NRML_MAP_OP_UV1_AO_MASK", Group::Solid, "amnu12"),
    (
        "PHYSICAL_NRML_MAP_OP_DIRT_UV1_AO_MASK_DIRT_MASK",
        Group::Solid,
        "amnudD1",
    ),
    ("PHYSICAL_NRML_MAP_CBLEND4", Group::Solid, "amnb"),
    (
        "PHYSICAL_NRML_MAP_CBLEND_DIRT_LOGO",
        Group::Solid,
        "amnBdDrR",
    ),
    ("PHYS_TRANSPARENT", Group::SeeThrough, "Am"),
    ("PHYS_TRANSPARENT_OP", Group::SeeThrough, "Am12"),
    ("PHYS_TRANSPARENT_UV1_OP", Group::SeeThrough, "Am12"),
    ("PHYS_TRANSPARENT_NRML_MAP", Group::SeeThrough, "Amn"),
    ("PHYS_TRANSPARENT_NRML_MAP_OP", Group::SeeThrough, "Amn12"),
    (
        "PHYS_TRANSPARENT_NRML_MAP_SMOOTH_LOD",
        Group::SeeThrough,
        "Amn",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_UV1_OP",
        Group::SeeThrough,
        "Amn12",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_UV1_OP_SMOOTH_LOD",
        Group::SeeThrough,
        "Amn12",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_CBLEND",
        Group::SeeThrough,
        "Amnb",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT",
        Group::SeeThrough,
        "AmnBdDrR",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_AO_SMOOTH_LOD",
        Group::SeeThrough,
        "Amnu",
    ),
    (
        "PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT_UV1_OP",
        Group::SeeThrough,
        "AmnBdDrR12",
    ),
    ("PHYS_TRANSPARENT_DIFFUSE", Group::SeeThrough, "A"),
    ("PHYSICAL_NRML_MAP_LIGHT", Group::Windows, "amnil"),
    ("PHYSICAL_NRML_MAP_OP_LIGHT", Group::Windows, "amn12il"),
    (
        "PHYSICAL_NRML_MAP_OP_UV1_AO_LIGHT",
        Group::Windows,
        "amnu12il",
    ),
    (
        "PHYSICAL_NRML_MAP_OP_UV1_AO_MASK_LIGHT",
        Group::Windows,
        "amnu12il",
    ),
    ("PHYSICAL_NRML_MAP_OP_UV1_LIGHT", Group::Windows, "amn12il"),
    ("PHYS_TRANSPARENT_NRML_MAP_LIGHT", Group::Windows, "Amn12il"),
    (
        "PHYS_TRANSPARENT_NRML_MAP_OP_UV1_AO_MASK_LIGHT",
        Group::Windows,
        "Amnu12il",
    ),
    ("SKINNING_TEXTURED", Group::Skinned, "c"),
    ("SKINNING_EMISSIVE", Group::Skinned, "e"),
    ("SKINNING_PHYS_CBLEND4", Group::Skinned, "amb"),
    ("SKINNING_PHYS_NRML_MAP", Group::Skinned, "amn"),
    ("SKINNING_PHYS_NRML_MAP_OP", Group::Skinned, "amn12"),
    ("SKINNING_PHYS_NRML_MAP_CBLEND4", Group::Skinned, "amnb"),
    (
        "SKINNING_PHYS_NRML_MAP_CBLEND_DIRT",
        Group::Skinned,
        "amnBdDrR",
    ),
    ("SKINNING_PHYS_TRANSPARENT_NRML_MAP", Group::Skinned, "Amn"),
    (
        "SKINNING_PHYS_TRANSPARENT_NRML_MAP_OP",
        Group::Skinned,
        "Amn12",
    ),
    (
        "SKINNING_PHYS_TRANSPARENT_NRML_MAP_CBLEND4",
        Group::Skinned,
        "Amnb",
    ),
    (
        "SKINNING_PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT",
        Group::Skinned,
        "AmnbBdDrR",
    ),
    ("EMISSIVE", Group::Windows, "e"),
    ("BILLBOARD", Group::Other, "Cn"),
    ("BILLBOARD_MULTI", Group::Other, "Cn"),
    ("BILLBOARD2", Group::Other, "Cn"),
    ("LEAF_CARD", Group::Other, "Cn"),
    ("PHYSICAL_GLOSS_ONLY", Group::Other, "g"),
    ("PHYSICAL_OP_GLOSS_ONLY", Group::Other, "g12"),
];

/// Types the game has but the wiki's tables leave out. Their textures above are
/// judged by their names until the game's own files are read.
const NOT_IN_WIKI: &[&str] = &[
    "BILLBOARD2",
    "PHYSICAL_NRML_MAP_CBLEND4",
    "PHYSICAL_NRML_MAP_CBLEND_DIRT_LOGO",
    "PHYSICAL_NRML_MAP_OP_UV1_AO_MASK_LIGHT",
    "PHYSICAL_NRML_MAP_OP_UV1_LIGHT",
    "PHYS_TRANSPARENT_DIFFUSE",
    "PHYS_TRANSPARENT_NRML_MAP_AO_SMOOTH_LOD",
    "PHYS_TRANSPARENT_NRML_MAP_CBLEND_DIRT_UV1_OP",
];

fn map_of(letter: char) -> &'static str {
    match letter {
        'a' => "map_albedo",
        'A' => "map_albedo_opacity",
        'c' => "map_color",
        'C' => "map_color_alpha",
        'g' => "map_albedo_gloss",
        'e' => "map_emissive",
        'm' => "map_metal_gloss_ao",
        'n' => "map_normal",
        'u' => "map_ao",
        'b' => "map_cblend",
        'B' => "map_cblend_dirt_rust",
        'd' => "map_dirt",
        'D' => "map_dirt_normal",
        'r' => "map_rust",
        'R' => "map_rust_normal",
        '1' => "map_op_1",
        '2' => "map_op_2",
        'i' => "map_id",
        _ => "map_lgt",
    }
}

/// True for a type in the docs or known to be in the game.
pub fn is_known(name: &str) -> bool {
    TYPES.iter().any(|(t, ..)| *t == name)
}

/// The textures that hold a surface's colour. A material has one of them, and
/// which one depends on its type.
const COLOUR_MAPS: [&str; 5] = [
    "map_albedo_opacity",
    "map_albedo",
    "map_color_alpha",
    "map_color",
    "map_albedo_gloss",
];

/// What the picture for a map holds, channel by channel.
pub fn map_about(map: &str) -> &'static str {
    match map {
        "map_albedo" => "The surface's colour (red, green, blue). Alpha isn't used.",
        "map_albedo_opacity" => {
            "Colour, and in alpha how solid it is: black is clear, white is solid."
        }
        "map_color" => "Colour (red, green, blue). Alpha isn't used.",
        "map_color_alpha" => "Colour, and in alpha whether each pixel shows at all (on or off).",
        "map_albedo_gloss" => "Colour, with gloss in alpha.",
        "map_emissive" => "The colour of the light it gives off.",
        "map_metal_gloss_ao" => {
            "Red: metal. Green: gloss. Blue: ambient occlusion (black is fully shaded)."
        }
        "map_normal" => "Surface detail that catches the light, as a tangent-space normal map.",
        "map_ao" => "Ambient occlusion, laid out on the mesh's second UV set.",
        "map_cblend" => "Masks for the parts that take another colour, one in each channel.",
        "map_cblend_dirt_rust" => "Red: recolour mask. Green: how much dirt. Blue: how much rust.",
        "map_dirt" | "map_rust" | "map_dirt_normal" | "map_rust_normal" => {
            "Optional. Without it the game uses its shared one."
        }
        "map_op_1" => "A picture blended over the colour, the way Overlay 1 in the settings says.",
        "map_op_2" => "A picture blended over the colour, the way Overlay 2 in the settings says.",
        "map_id" => {
            "Greyscale: which windows light up together. Values are 0, 255, or 4 + a multiple of 8."
        }
        "map_lgt" => "Red: where the window light shows, and how strongly.",
        _ => "",
    }
}

/// Maps a material works without.
pub fn is_optional(map: &str) -> bool {
    matches!(
        map,
        "map_dirt"
            | "map_rust"
            | "map_dirt_normal"
            | "map_rust_normal"
            | "map_op_1"
            | "map_op_2"
            | "map_ao"
    )
}

/// The colour of a texture that changes nothing, for maps where that's known.
pub fn plain_colour(map: &str) -> Option<[u8; 4]> {
    Some(match map {
        m if COLOUR_MAPS.contains(&m) => [150, 150, 150, 255],
        "map_metal_gloss_ao" => [0, 90, 255, 255],
        "map_normal" => [128, 128, 255, 255],
        "map_ao" | "map_emissive" => [255; 4],
        _ => return None,
    })
}

/// A new texture for `map` in one plain colour: its file extension and contents.
pub fn plain_file(map: &str) -> Option<(&'static str, Vec<u8>)> {
    let colour = plain_colour(map)?;
    // The colour texture is there to be painted on; the others only fill in.
    let side: u32 = if map_suffix(map) == "alb" { 1024 } else { 16 };
    // Compressing a flat normal map would tilt the surface a little.
    if map == "map_normal" {
        let img = crate::texture::Rgba {
            width: side,
            height: side,
            pixels: colour.repeat((side * side) as usize),
        };
        return Some(("tga", crate::texture::encode_tga(&img)));
    }
    let img = image::RgbaImage::from_pixel(side, side, image::Rgba(colour));
    Some(("dds", crate::decal::art::to_dds(&img)))
}

/// The end of a texture's file name, as the official editor recognises it.
pub fn map_suffix(map: &str) -> &'static str {
    match map {
        "map_normal" => "nrm",
        "map_metal_gloss_ao" => "mga",
        "map_ao" => "ao",
        "map_emissive" => "emi",
        _ => "alb",
    }
}

// ----- Settings -----

/// What a setting's value is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Flag,
    /// A number: how much a drag changes it, and its range.
    Number(f64, f64, f64),
    /// A number from 0 with a slider: where the slider ends, and the most that can
    /// be typed.
    Slider(f64, f64),
    /// How much of red, green and blue, and where the sliders end: 1 changes
    /// nothing, and it can go above.
    Scales(f64),
    /// That many numbers in a list.
    Numbers(usize),
    /// Red, green and blue from 0 to 1.
    Colour,
    /// A list of colours, one for each mask.
    Colours,
    /// One of these texts.
    Choice(&'static [&'static str]),
    /// `lightMask`: which lights reach it.
    LightMask,
}

#[derive(Debug)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// What the game uses when it isn't written, as Lua. Empty if undocumented.
    pub default: &'static str,
    pub about: &'static str,
}

/// A parameter that holds settings rather than a texture.
#[derive(Debug)]
pub struct Setting {
    pub name: &'static str,
    pub label: &'static str,
    /// It sits in `vertexProperties` rather than `fragmentProperties`.
    pub vertex: bool,
    pub fields: &'static [Field],
}

const fn f(
    key: &'static str,
    label: &'static str,
    kind: Kind,
    default: &'static str,
    about: &'static str,
) -> Field {
    Field {
        key,
        label,
        kind,
        default,
        about,
    }
}

const UNIT: Kind = Kind::Slider(1.0, 1.0);
const SCALE: Kind = Kind::Slider(2.0, 1000.0);
/// The game's own template goes up to 11.5.
const PATTERN: Kind = Kind::Slider(20.0, 1000.0);
const SPEED: Kind = Kind::Number(0.01, 0.0, 1000.0);
const DISTANCE: Kind = Kind::Number(10.0, 0.0, 1e6);
const HOUR: Kind = Kind::Number(0.1, -1.0, 24.0);
const OFFSET: Kind = Kind::Number(0.1, -1000.0, 1000.0);
const OPS: Kind = Kind::Choice(&[
    "NO_OP",
    "MULTIPLICATION",
    "OVERLAY",
    "LINEAR_BURN",
    "ALPHA_BLEND",
]);
const MODES: Kind = Kind::Choice(&["TEXCOORD", "OFFSET_TEXCOORD", "WORLD_XY", "NORMAL"]);

const OVERLAY: &[Field] = &[
    f(
        "op",
        "Blend",
        OPS,
        "",
        "How the overlay is mixed with the colour under it",
    ),
    f(
        "mode",
        "Laid on by",
        MODES,
        "",
        "What places the overlay: the mesh's UVs, or its position in the world",
    ),
    f(
        "scale",
        "Scale",
        Kind::Numbers(2),
        "",
        "How often it repeats, across and down",
    ),
    f(
        "opacity",
        "Opacity",
        UNIT,
        "",
        "How strongly it shows, 0 to 1",
    ),
];

/// In the order of the game's own Materials Editor, under the same names.
pub const SETTINGS: &[Setting] = &[
    Setting {
        name: "albedo_scale",
        label: "Albedo scale",
        vertex: false,
        fields: &[f("albedoScale", "Albedo scale", Kind::Scales(2.0), "{ 1, 1, 1 }", "How much of the colour texture's red, green and blue shows. 1 changes nothing, below 1 darkens, above 1 brightens")],
    },
    Setting {
        name: "alpha_scale",
        label: "Alpha scale",
        vertex: false,
        fields: &[f("alphaScale", "Scale", SCALE, "1", "Multiplied with the texture's alpha")],
    },
    Setting {
        name: "alpha_test",
        label: "Alpha test",
        vertex: false,
        fields: &[
            f("cutout", "Cut-out", Kind::Flag, "false", "Draw half-clear pixels as a fine dot pattern. Clean at 0, 25, 50, 75 and 100 % opacity"),
            f("sorted", "Sorted", Kind::Flag, "false", "Draw it in order of distance, for smooth glass behind glass. Costs speed, so not for the lower LODs"),
            f("alphaThreshold", "Shadow from", UNIT, "0.5", "How solid a pixel must be to throw a shadow, 0 to 1"),
            f("a2CThreshold", "Visible from", UNIT, "0", "How solid a pixel must be to be drawn, 0 to 1"),
            f("disableDepthAndNormalWrite", "No depth", Kind::Flag, "false", "Don't write its depth and normals (disableDepthAndNormalWrite)"),
        ],
    },
    Setting {
        name: "color_blend",
        label: "Colour blend",
        vertex: false,
        fields: &[
            f("color", "Colour", Kind::Colour, "{ 50/255, 85/255, 38/255 }", "The colour given to the masked parts, where the game doesn't choose one"),
            f("colors", "Colours", Kind::Colours, "", "The colour given to each of the four masks, where the game doesn't choose them"),
            f("albedoScales", "Brightness", Kind::Numbers(1), "", "Match this to the brightness of the original texture, one number for each mask"),
        ],
    },
    Setting {
        name: "dirt_rust",
        label: "Dirt/rust",
        vertex: false,
        fields: &[
            f("age", "Age", UNIT, "", "0 is new, 1 is old. For models the game gives no age of their own"),
            f("dirtColor", "Dirt colour", Kind::Colour, "", "The colour of the dirt"),
            f("dirtOpacity", "Dirt opacity", UNIT, "", "How strongly dirt shows, 0 to 1"),
            f("dirtScale", "Dirt scale", PATTERN, "1", "Size of the dirt pattern"),
            f("dirtFactor", "Dirt factor", SCALE, "", "In the game's editor, but not explained in its docs. The game's template sets it to 0"),
            f("rustColor", "Rust colour", Kind::Colour, "", "The colour of the rust"),
            f("rustOpacity", "Rust opacity", UNIT, "", "How strongly rust shows, 0 to 1"),
            f("rustScale", "Rust scale", PATTERN, "1", "Size of the rust pattern"),
            f("rustFactor", "Rust factor", SCALE, "", "In the game's editor, but not explained in its docs. The game's template sets it to 0"),
        ],
    },
    Setting {
        name: "emissive_scale",
        label: "Emissive scale",
        vertex: false,
        fields: &[
            f("emissiveScale", "Strength", Kind::Scales(250.0), "{ 1, 1, 1 }", "How bright red, green and blue glow. 1 is as in the texture, and it can go above"),
            f("fromTime", "On from", HOUR, "-1", "Hour of the day, 0 to 24. -1 follows daylight and weather"),
            f("toTime", "Off at", HOUR, "-1", "Hour of the day, 0 to 24. -1 follows daylight and weather"),
        ],
    },
    Setting {
        name: "fade_out_range",
        label: "Fade-out range",
        vertex: true,
        fields: &[
            f("fadeInStartDist", "In from", DISTANCE, "0", "Distance in metres where it starts to appear"),
            f("fadeInEndDist", "In by", DISTANCE, "0", "Distance in metres where it is fully there"),
            f("fadeOutStartDist", "Out from", DISTANCE, "10000", "Distance in metres where it starts to fade"),
            f("fadeOutEndDist", "Out by", DISTANCE, "20000", "Distance in metres where it is gone"),
        ],
    },
    Setting {
        name: "light_receiver",
        label: "Light receiver",
        vertex: false,
        fields: &[
            f("lightMask", "Lit by", Kind::LightMask, "", "Which lights reach it"),
            f("disableShadowMapWrite", "No shadow", Kind::Flag, "false", "Don't let it throw a shadow"),
            f("isLegacyMaterial", "From TPF2", Kind::Flag, "false", "Read its textures the way Transport Fever 2 did, for converted mods"),
            f("lightMaxDistanceScale", "Light range", SCALE, "1", "Scales how far away lights still reach it"),
        ],
    },
    Setting {
        name: "normal_scale",
        label: "Normal scale",
        vertex: false,
        fields: &[f("normalScale", "Strength", SCALE, "1", "How strongly the normal map shows")],
    },
    Setting { name: "operation_1", label: "Operation 1 (overlay)", vertex: false, fields: OVERLAY },
    Setting { name: "operation_2", label: "Operation 2 (overlay)", vertex: false, fields: OVERLAY },
    Setting {
        name: "polygon_offset",
        label: "Polygon offset",
        vertex: false,
        fields: &[
            f("factor", "Factor", OFFSET, "0", "Below 0 draws it in front of a surface in the same place. Give Units the same number"),
            f("units", "Units", OFFSET, "0", "The same number as Factor"),
            f("forceColorWrite", "Force colour", Kind::Flag, "false", "forceColorWrite"),
            f("forceDepthWrite", "Force depth", Kind::Flag, "false", "forceDepthWrite. For the layer with the lowest offset"),
        ],
    },
    Setting {
        name: "tex_animation",
        label: "Texture animation",
        vertex: false,
        fields: &[
            f("uvSpeed", "Scroll", Kind::Numbers(2), "{ 0, 0 }", "How fast the textures slide, across and down"),
            f("frameSize", "Frames", Kind::Numbers(2), "", "Columns and rows, for a texture made of animation frames"),
            f("frameSpeed", "Frame speed", SPEED, "0", "How fast it steps through the frames"),
        ],
    },
    Setting {
        name: "two_sided",
        label: "Two-sided",
        vertex: false,
        fields: &[
            f("twoSided", "Both sides", Kind::Flag, "false", "Draw the back of each face too"),
            f("flipNormal", "Light the back", Kind::Flag, "false", "Turn the normals round on the back. Needed with a normal map"),
        ],
    },
    Setting {
        name: "window_light_color",
        label: "Window light colour",
        vertex: false,
        fields: &[
            f("color1", "Colour 1", Kind::Colour, "", "One end of the range of colours the windows light up in"),
            f("color2", "Colour 2", Kind::Colour, "", "The other end of the range"),
            f("fromTime", "On from", HOUR, "-1", "Hour of the day, 0 to 24. -1 lets the game decide"),
            f("toTime", "Off at", HOUR, "-1", "Hour of the day, 0 to 24. -1 lets the game decide"),
        ],
    },
];

pub fn setting(name: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.name == name)
}

/// Values that go together, as the game's own Materials Editor offers them.
#[derive(Debug)]
pub struct Template {
    pub setting: &'static str,
    pub name: &'static str,
    /// Each key with its value as Lua.
    pub values: &'static [(&'static str, &'static str)],
}

/// From the game's `model_editor/meta_material.lua`.
pub const TEMPLATES: &[Template] = &[
    Template {
        setting: "alpha_test",
        name: "Interior / Exterior",
        values: &[
            ("a2CThreshold", "0.9"),
            ("alphaThreshold", "0.5"),
            ("cutout", "true"),
            ("disableDepthAndNormalWrite", "false"),
            ("sorted", "false"),
        ],
    },
    Template {
        setting: "alpha_test",
        name: "Interior / Exterior Glass",
        values: &[
            ("a2CThreshold", "0.9"),
            ("alphaThreshold", "0.5"),
            ("cutout", "false"),
            ("disableDepthAndNormalWrite", "true"),
            ("sorted", "true"),
        ],
    },
    Template {
        setting: "dirt_rust",
        name: "Default dirt/rust",
        values: &[
            ("age", "0"),
            ("dirtColor", "{ 0.4039, 0.3726, 0.3516, }"),
            ("dirtFactor", "0"),
            ("dirtOpacity", "0.2"),
            ("dirtScale", "11.5"),
            ("rustColor", "{ 0.3569, 0.2514, 0.2099, }"),
            ("rustFactor", "0"),
            ("rustOpacity", "0.48"),
            ("rustScale", "6"),
        ],
    },
    Template {
        setting: "light_receiver",
        name: "Interior",
        values: &[("lightMask", "32")],
    },
    Template {
        setting: "light_receiver",
        name: "Exterior",
        values: &[("lightMask", "2")],
    },
];

impl Template {
    pub fn of(setting: &str) -> Vec<&'static Template> {
        TEMPLATES.iter().filter(|t| t.setting == setting).collect()
    }

    /// Whether the material has all of its values.
    pub fn matches(&self, m: &Mtl) -> bool {
        self.values.iter().all(|(key, want)| {
            let Some(n) = value(m, self.setting, key) else {
                return false;
            };
            match (number_list(&m.file.src, n), numbers_in(want)) {
                (Some(a), Some(b)) => {
                    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3)
                }
                _ => m.file.text(n.span) == *want,
            }
        })
    }

    /// Write its values into the material. Others of the setting stay.
    pub fn apply(&self, src: &str) -> Result<String, String> {
        let s = setting(self.setting).ok_or("no such setting")?;
        self.values.iter().try_fold(src.to_string(), |t, (key, v)| {
            set_value(&t, s, key, Some(v))
        })
    }
}

/// A value to start from where the game's default isn't documented: the game's
/// template, or what the wiki's example has.
pub fn example(setting: &str, key: &str) -> Option<&'static str> {
    if setting == "dirt_rust" {
        let t = Template::of(setting).into_iter().next()?;
        return t.values.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    }
    Some(match (setting, key) {
        ("window_light_color", "color1") => "{ 0.92, 0.81, 0.72 }",
        ("window_light_color", "color2") => "{ 0.9, 0.8, 0.7 }",
        _ => return None,
    })
}

// ----- The catalogue -----

#[derive(Debug, Clone, PartialEq)]
pub struct TypeInfo {
    pub name: String,
    pub group: Group,
    /// Its textures (`map_…`), in the order they're listed.
    pub maps: Vec<String>,
    /// Its other parameters, if the game's own file was read.
    pub settings: Option<Vec<String>>,
    /// The game's file says whether the mesh needs tangents.
    pub needs_tangent: Option<bool>,
}

impl TypeInfo {
    fn built_in(&(name, group, maps): &(&str, Group, &str)) -> Self {
        TypeInfo {
            name: name.into(),
            group,
            maps: maps.chars().map(|c| map_of(c).to_string()).collect(),
            settings: None,
            needs_tangent: None,
        }
    }

    pub fn takes(&self, map: &str) -> bool {
        self.maps.iter().any(|m| m == map)
    }

    /// How many parts of the surface take a colour of their own.
    pub fn masks(&self) -> usize {
        if self.has("CBLEND4") {
            4
        } else {
            1
        }
    }

    fn has(&self, word: &str) -> bool {
        has_word(&self.name, word)
    }

    /// Whether the type takes this setting. Without the game's file, the ones that
    /// only make sense with a certain texture go by the textures.
    pub fn takes_setting(&self, name: &str) -> bool {
        if let Some(s) = &self.settings {
            return s.iter().any(|s| s == name);
        }
        match name {
            "color_blend" => self.takes("map_cblend") || self.takes("map_cblend_dirt_rust"),
            "dirt_rust" => self.takes("map_dirt") || self.takes("map_cblend_dirt_rust"),
            "operation_1" => self.takes("map_op_1"),
            "operation_2" => self.takes("map_op_2"),
            "window_light_color" => self.takes("map_lgt"),
            "emissive_scale" => self.takes("map_emissive"),
            "normal_scale" => self.takes("map_normal"),
            "alpha_scale" => self.takes("map_albedo_opacity"),
            _ => true,
        }
    }

    /// The textures aren't in the docs, only guessed from the type's name.
    pub fn is_guess(&self) -> bool {
        self.settings.is_none() && NOT_IN_WIKI.contains(&self.name.as_str())
    }

    /// What it is, in a sentence or two.
    pub fn about(&self) -> String {
        match self.name.as_str() {
            "EMISSIVE" => return "Gives off light, for lamps and displays.".into(),
            "SKINNING_EMISSIVE" => return "Gives off light, on a skinned mesh.".into(),
            "BILLBOARD" | "BILLBOARD2" | "BILLBOARD_MULTI" => {
                return "A flat picture standing in for a tree far away.".into()
            }
            "LEAF_CARD" => return "Leaves of a tree.".into(),
            "SKINNING_TEXTURED" => return "People and animals, with a colour texture only.".into(),
            "PHYS_TRANSPARENT_DIFFUSE" => {
                return "The placeholder that the official editor gives imported models.".into()
            }
            _ => {}
        }
        let mut s = match (self.group, self.has("TRANSPARENT")) {
            (Group::Skinned, true) => "See-through, for people, animals and other skinned meshes",
            (Group::Skinned, false) => "Solid, for people, animals and other skinned meshes",
            (_, true) => "See-through, such as glass and railings",
            (_, false) => "Solid, such as bodywork and buildings",
        }
        .to_string();
        let mut with = Vec::new();
        if self.takes("map_normal") {
            with.push("surface detail");
        }
        if self.has("CBLEND4") {
            with.push("four recolour masks");
        } else if self.has("CBLEND") {
            with.push("a recolour mask");
        }
        if self.has("DIRT") {
            with.push(if self.takes("map_rust") {
                "dirt and rust"
            } else {
                "dirt"
            });
        }
        if self.takes("map_op_2") {
            with.push("two overlays");
        } else if self.takes("map_op_1") {
            with.push("an overlay");
        }
        if self.takes("map_ao") {
            with.push("its own ambient occlusion texture");
        }
        if self.takes("map_lgt") {
            with.push("windows that light up at night");
        }
        match with.split_last() {
            None => {}
            Some((one, [])) => s += &format!(", with {one}"),
            Some((last, rest)) => s += &format!(", with {} and {last}", rest.join(", ")),
        }
        s + "."
    }
}

fn has_word(name: &str, word: &str) -> bool {
    name.split('_').any(|w| w == word)
}

/// How sure the name of a map's sampler is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// Read from the game's or a mod's files, or in the docs.
    Yes,
    /// Made up after the pattern of the others.
    Guess,
}

/// Every type, and the name of the sampler inside each map.
#[derive(Debug, Clone)]
pub struct Catalog {
    pub types: Vec<TypeInfo>,
    pub(crate) samplers: BTreeMap<String, String>,
    /// How many types were read from the game's own files.
    pub from_game: usize,
}

impl Default for Catalog {
    fn default() -> Self {
        Catalog {
            types: TYPES.iter().map(TypeInfo::built_in).collect(),
            samplers: [
                ("map_albedo", "albedoTex"),
                ("map_albedo_opacity", "albedoOpacityTex"),
                ("map_metal_gloss_ao", "metalGlossAoTex"),
                ("map_normal", "normalTex"),
                ("map_id", "idTex"),
                // Not in the docs, but in the game's own materials.
                ("map_op_1", "opTex1"),
                ("map_op_2", "opTex2"),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .into(),
            from_game: 0,
        }
    }
}

impl Catalog {
    /// The docs' types, corrected and completed from the game's files, and the
    /// sampler names that the docs leave out, from the game's and the mod's
    /// materials. Takes a moment: call it off the UI thread.
    pub fn load(ws: &Workspace) -> Self {
        let mut c = Catalog::default();
        if let Some(root) = &ws.base_content {
            c.read_rendering(root);
        }
        let mut wanted: BTreeSet<String> = c
            .types
            .iter()
            .flat_map(|t| t.maps.iter())
            .filter(|m| !c.samplers.contains_key(*m))
            .cloned()
            .collect();
        let mut learn = |_: &str, bytes: &[u8]| {
            let text = String::from_utf8_lossy(bytes);
            if wanted.iter().any(|m| text.contains(m.as_str())) {
                if let Ok(m) = Mtl::parse(text.into_owned()) {
                    for t in m.textures() {
                        if !t.sampler.is_empty() && wanted.remove(&t.map) {
                            c.samplers.insert(t.map, t.sampler);
                        }
                    }
                }
            }
            !wanted.is_empty()
        };
        // The game's own first: a mod may be wrong.
        let mut roots: Vec<&Path> = ws.base_content.iter().map(|p| p.as_path()).collect();
        let current = ws.current.content_dir();
        roots.push(&current);
        roots.extend(ws.other_mods.values().map(|p| p.as_path()));
        for root in roots {
            let is_mtl = |p: &str| p.to_ascii_lowercase().ends_with(".mtl");
            if !archive::each_file(root, "", &is_mtl, &mut learn) {
                break;
            }
        }
        c
    }

    fn read_rendering(&mut self, root: &Path) {
        let mut types = Vec::new();
        let mut props = Vec::new();
        let want = |p: &str| p.ends_with(".mat.lua") || p.ends_with(".prop.lua");
        let mut each = |name: &str, bytes: &[u8]| {
            let text = String::from_utf8_lossy(bytes).into_owned();
            let stem = name.rsplit('/').next().unwrap_or(name);
            if let Some(s) = stem.strip_suffix(".mat.lua") {
                types.push((s.to_uppercase(), text));
            } else if let Some(s) = stem.strip_suffix(".prop.lua") {
                props.push((s.to_string(), text));
            }
            true
        };
        archive::each_file(root, "rendering/", &want, &mut each);
        types.sort();
        for (stem, text) in types {
            let Ok(file) = LuaFile::parse(text) else {
                continue;
            };
            let t = file.table();
            let name = match t.get_str("legacyName") {
                Some(l) if !is_known(&stem) && is_known(l) => l.to_string(),
                _ => stem,
            };
            let names: Vec<String> = t
                .get_table("properties")
                .map(|p| {
                    p.array()
                        .filter_map(|e| e.as_table()?.get_str("name"))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let (maps, settings): (Vec<_>, Vec<_>) =
                names.into_iter().partition(|n| n.starts_with("map_"));
            if maps.is_empty() {
                continue;
            }
            let needs_tangent = match t.get("needsTangentVertexAttrib").map(|n| &n.value) {
                Some(Value::Bool(b)) => Some(*b),
                _ => None,
            };
            let info = TypeInfo {
                group: self
                    .get(&name)
                    .map_or_else(|| group_by_name(&name), |t| t.group),
                name,
                maps,
                settings: Some(settings),
                needs_tangent,
            };
            self.from_game += 1;
            match self.types.iter_mut().find(|t| t.name == info.name) {
                Some(t) => *t = info,
                None => self.types.push(info),
            }
        }
        for (map, text) in props {
            if !map.starts_with("map_") {
                continue;
            }
            if let Some(s) = LuaFile::parse(text).ok().and_then(|f| sampler_in(&f.root)) {
                self.samplers.insert(map, s);
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&TypeInfo> {
        self.types.iter().find(|t| t.name == name)
    }

    /// The name of the sampler inside `map`.
    pub fn sampler(&self, map: &str) -> (String, Known) {
        match self.samplers.get(map) {
            Some(s) => (s.clone(), Known::Yes),
            None => (sampler_by_name(map), Known::Guess),
        }
    }
}

fn group_by_name(name: &str) -> Group {
    if name.starts_with("SKIN") {
        Group::Skinned
    } else if has_word(name, "LIGHT") {
        Group::Windows
    } else if name.starts_with("PHYS_TRANSPARENT") {
        Group::SeeThrough
    } else if name.starts_with("PHYSICAL") {
        Group::Solid
    } else {
        Group::Other
    }
}

/// `map_metal_gloss_ao` → `metalGlossAoTex`, the pattern of every documented one.
fn sampler_by_name(map: &str) -> String {
    let mut s = String::new();
    for (i, w) in map.trim_start_matches("map_").split('_').enumerate() {
        let mut c = w.chars();
        match c.next() {
            Some(a) if i > 0 => s.push(a.to_ascii_uppercase()),
            Some(a) => s.push(a),
            None => {}
        }
        s.push_str(c.as_str());
    }
    s + "Tex"
}

/// The first name ending in `Tex`, or `Tex` and a number, in a property file.
fn sampler_in(n: &Node) -> Option<String> {
    let ok = |s: &str| {
        s.len() > 3
            && s.trim_end_matches(|c: char| c.is_ascii_digit())
                .ends_with("Tex")
            && s.chars().all(|c| c.is_ascii_alphanumeric())
    };
    if let Some(s) = n.as_str().filter(|s| ok(s)) {
        return Some(s.to_string());
    }
    let t = n.as_table()?;
    t.named()
        .find(|(k, _)| ok(k))
        .map(|(k, _)| k.to_string())
        .or_else(|| t.entries.iter().find_map(|e| sampler_in(&e.value)))
}

// ----- Editing a material's text -----

fn params_path(rest: &[&str]) -> Vec<Step> {
    std::iter::once("params")
        .chain(rest.iter().copied())
        .map(|k| Step::Key(k.into()))
        .collect()
}

fn parse(src: &str) -> Result<Mtl, String> {
    Mtl::parse(src).map_err(|e| format!("can't read the material: {e}"))
}

/// The white space that parameters start their lines with in `src`.
fn param_indent(src: &str, params: Option<&Table>) -> String {
    params
        .and_then(|t| t.entries.last())
        .and_then(|e| {
            let line = src[..key_span(src, e.value.span)?.start]
                .rsplit('\n')
                .next()?;
            line.chars()
                .all(|c| c == ' ' || c == '\t')
                .then(|| line.to_string())
        })
        .unwrap_or_else(|| "\t\t".into())
}

/// A sampler's block for `file`.
fn sampler_body(map: &str, file: &str, indent: &str) -> String {
    let (filter, small, wrap) = match map {
        // Its values are numbers, so nothing may blend them.
        "map_id" => ("NEAREST", "NEAREST", "CLAMP_TO_EDGE"),
        _ => ("LINEAR", "LINEAR_MIPMAP_LINEAR", "REPEAT"),
    };
    let mut s = format!(
        "{{\n{indent}\tfileName = {},\n{indent}\ttype = \"TWOD\",\n\
         {indent}\tmagFilter = \"{filter}\",\n{indent}\tminFilter = \"{small}\",\n\
         {indent}\twrapS = \"{wrap}\",\n{indent}\twrapT = \"{wrap}\",\n",
        quote(file)
    );
    if map == "map_id" {
        s += &format!("{indent}\tscaleDownAllowed = false,\n");
    }
    s + indent + "}"
}

/// Give `map` the texture `file` (a path as written in the material), adding the
/// map if the material doesn't have it yet.
pub fn set_texture(src: &str, map: &str, file: &str, cat: &Catalog) -> Result<String, String> {
    let m = parse(src)?;
    let textures = m.textures();
    if let Some(t) = textures.iter().find(|t| t.map == map) {
        let mut e = Edits::new();
        e.replace_string(t.span, file);
        return e.apply(src).map_err(|e| e.to_string());
    }
    let indent = param_indent(src, m.table().get_table("params"));
    // A file converted from TPF2 names the texture straight in the map.
    let value = if textures.iter().any(|t| t.sampler.is_empty()) {
        sampler_body(map, file, &indent)
    } else {
        let inner = format!("{indent}\t\t");
        format!(
            "{{\n{indent}\tfragmentSamplers = {{\n{inner}{} = {},\n{indent}\t}},\n{indent}}}",
            cat.sampler(map).0,
            sampler_body(map, file, &inner)
        )
    };
    mdl_tree::set_at(src, &params_path(&[map]), Some(&value))
}

/// Take a parameter (a texture or a group of settings) out of the material.
pub fn remove_param(src: &str, name: &str) -> Result<String, String> {
    mdl_tree::set_at(src, &params_path(&[name]), None)
}

/// Put a parameter back the way it is in `original`: with its values there, or out.
pub fn restore_param(src: &str, original: &str, name: &str) -> Result<String, String> {
    let m = parse(original)?;
    let was = m.table().get_table("params").and_then(|p| p.get(name));
    let was = was.map(|n| m.file.text(n.span).to_string());
    mdl_tree::set_at(src, &params_path(&[name]), was.as_deref())
}

/// Whether a parameter is written the same in both materials.
pub fn same_param(a: &Mtl, b: &Mtl, name: &str) -> bool {
    let text = |m: &Mtl| {
        let n = m.table().get_table("params")?.get(name)?;
        Some(m.file.text(n.span).to_string())
    };
    text(a) == text(b)
}

/// Where a texture's sampler options sit.
fn sampler_path(t: &TextureRef) -> Vec<Step> {
    if t.sampler.is_empty() {
        params_path(&[&t.map])
    } else {
        params_path(&[&t.map, "fragmentSamplers", &t.sampler])
    }
}

/// An option of a texture, such as `redGreen` or `wrapS`, as Lua text.
pub fn texture_option(m: &Mtl, map: &str, key: &str) -> Option<String> {
    let t = m.textures().into_iter().find(|t| t.map == map)?;
    let n = at(&m.file.root, &sampler_path(&t))?.as_table()?.get(key)?;
    Some(m.file.text(n.span).to_string())
}

pub fn set_texture_option(
    src: &str,
    map: &str,
    key: &str,
    value: Option<&str>,
) -> Result<String, String> {
    let m = parse(src)?;
    let Some(t) = m.textures().into_iter().find(|t| t.map == map) else {
        return Ok(src.to_string());
    };
    let mut path = sampler_path(&t);
    path.push(Step::Key(key.into()));
    mdl_tree::set_at(src, &path, value)
}

/// The table a setting's values sit in, and the steps to it. The game writes
/// `{ { twoSided = true } }`; the plain `{ twoSided = true }` is read too.
fn setting_table<'a>(m: &'a Mtl, name: &str) -> Option<(Vec<Step>, &'a Table)> {
    ["fragmentProperties", "vertexProperties"]
        .iter()
        .find_map(|c| {
            let outer = params_path(&[name, c]);
            let mut inner = outer.clone();
            inner.push(Step::Index(0));
            let t = |p: &[Step]| at(&m.file.root, p).and_then(Node::as_table);
            t(&inner)
                .map(|t| (inner.clone(), t))
                .or_else(|| t(&outer).map(|t| (outer.clone(), t)))
        })
}

/// A setting's value as written in the material.
pub fn value<'a>(m: &'a Mtl, setting: &str, key: &str) -> Option<&'a Node> {
    setting_table(m, setting)?.1.get(key)
}

/// A number, also when written as a fraction (`50/255`).
fn number(src: &str, n: &Node) -> Option<f64> {
    n.as_number().or_else(|| {
        let (a, b) = src[n.span.start..n.span.end].split_once('/')?;
        let v = a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?;
        v.is_finite().then_some(v)
    })
}

/// The numbers a value holds, one or a list of them.
pub(crate) fn number_list(src: &str, n: &Node) -> Option<Vec<f64>> {
    match n.as_table() {
        Some(t) => t.array().map(|n| number(src, n)).collect(),
        None => number(src, n).map(|v| vec![v]),
    }
}

/// The numbers in a piece of Lua, such as a [`Field`]'s default.
pub fn numbers_in(lua: &str) -> Option<Vec<f64>> {
    let file = LuaFile::parse(format!("return {{ {lua} }}")).ok()?;
    let n = file.table().array().next()?;
    number_list(&file.src, n)
}

/// The numbers a setting's value holds: those written in the material, or else the
/// game's default where that's documented. `None` if it is neither or not numbers.
pub fn numbers(m: &Mtl, setting: &str, key: &str) -> Option<Vec<f64>> {
    match value(m, setting, key) {
        Some(n) => number_list(&m.file.src, n),
        None => {
            let s = self::setting(setting)?;
            numbers_in(s.fields.iter().find(|f| f.key == key)?.default)
        }
    }
}

/// The colours in a list of them, such as `color_blend`'s `colors`.
pub fn colours(m: &Mtl, setting: &str, key: &str) -> Option<Vec<[f64; 3]>> {
    value(m, setting, key)?
        .as_table()?
        .array()
        .map(|n| number_list(&m.file.src, n)?.try_into().ok())
        .collect()
}

/// Write a setting's value (Lua text), or with `None` take it out, and the whole
/// setting once nothing is left in it.
pub fn set_value(src: &str, s: &Setting, key: &str, v: Option<&str>) -> Result<String, String> {
    let m = parse(src)?;
    if let Some((mut path, t)) = setting_table(&m, s.name) {
        if v.is_none() && t.entries.len() <= 1 && t.get(key).is_some() {
            return remove_param(src, s.name);
        }
        path.push(Step::Key(key.into()));
        return mdl_tree::set_at(src, &path, v);
    }
    let Some(v) = v else {
        return Ok(src.to_string());
    };
    let indent = param_indent(src, m.table().get_table("params"));
    let place = if s.vertex {
        "vertexProperties"
    } else {
        "fragmentProperties"
    };
    let text = format!(
        "{{\n{indent}\t{place} = {{\n{indent}\t\t{{\n{indent}\t\t\t{key} = {v},\n\
         {indent}\t\t}},\n{indent}\t}},\n{indent}}}"
    );
    mdl_tree::set_at(src, &params_path(&[s.name]), Some(&text))
}

/// Parameters in the material that its type takes no notice of.
pub fn unused(m: &Mtl, t: &TypeInfo) -> Vec<String> {
    let Some(params) = m.table().get_table("params") else {
        return Vec::new();
    };
    params
        .named()
        .map(|(n, _)| n)
        .filter(|n| match n.starts_with("map_") {
            true => !t.takes(n),
            // One the editor doesn't know is left alone without the game's file.
            false => (t.settings.is_some() || setting(n).is_some()) && !t.takes_setting(n),
        })
        .map(str::to_string)
        .collect()
}

/// Make the material one of type `to`. The colour texture moves to the slot the new
/// type reads it from; what the new type doesn't use is taken out; and what it does
/// use is brought back from `original` (the material before any changes) if it was
/// there, so trying types one after another loses nothing.
pub fn change_type(
    src: &str,
    original: &str,
    to: &TypeInfo,
    cat: &Catalog,
) -> Result<String, String> {
    let m = parse(src)?;
    let mut out = mdl_tree::set_at(src, &[Step::Key("type".into())], Some(&quote(&to.name)))?;
    let colour = |t: &TypeInfo| COLOUR_MAPS.into_iter().find(|c| t.takes(c));
    let has = |m: &Mtl, map: &str| m.textures().iter().any(|t| t.map == map);
    if let Some(want) = colour(to).filter(|w| !has(&m, w)) {
        let from = m
            .textures()
            .into_iter()
            .find(|t| COLOUR_MAPS.contains(&t.map.as_str()));
        if let Some(t) = from {
            out = rename_map(&out, &t, want, &cat.sampler(want).0)?;
        }
    }
    for name in unused(&parse(&out)?, to) {
        out = remove_param(&out, &name)?;
    }
    let before = parse(original)?;
    if let Some(params) = before.table().get_table("params") {
        let was: Vec<String> = params.named().map(|(n, _)| n.to_string()).collect();
        let now = parse(&m.file.src)?;
        let now = now.table().get_table("params");
        for name in was {
            // Only what an earlier change of type took out comes back, not what
            // was cleared by hand while the type still used it.
            let current = m.material_type().and_then(|t| cat.get(t));
            let dropped = now.is_none_or(|t| t.get(&name).is_none())
                && current.is_none_or(|t| match name.starts_with("map_") {
                    true => !t.takes(&name),
                    false => !t.takes_setting(&name),
                });
            let wanted = match name.starts_with("map_") {
                true => to.takes(&name) && !has(&parse(&out)?, &name),
                false => to.takes_setting(&name),
            };
            if dropped && wanted {
                if let Some(n) = params.get(&name) {
                    let text = before.file.text(n.span).to_string();
                    out = mdl_tree::set_at(&out, &params_path(&[&name]), Some(&text))?;
                }
            }
        }
    }
    Ok(out)
}

/// Move a texture to another map, keeping its options.
fn rename_map(src: &str, t: &TextureRef, map: &str, sampler: &str) -> Result<String, String> {
    let m = parse(src)?;
    let odd =
        || "the colour texture is written in an unusual way, so it was left alone".to_string();
    let key = |path: &[Step]| {
        at(&m.file.root, path)
            .and_then(|n| key_span(src, n.span))
            .ok_or_else(odd)
    };
    let mut e = Edits::new();
    e.replace(key(&params_path(&[&t.map]))?, map);
    if !t.sampler.is_empty() {
        e.replace(key(&sampler_path(t))?, sampler);
    }
    let out = e.apply(src).map_err(|e| e.to_string())?;
    let ok = parse(&out)?
        .textures()
        .iter()
        .any(|n| n.map == map && n.path == t.path);
    ok.then_some(out).ok_or_else(odd)
}

/// An empty material of type `name`.
pub fn blank(name: &str) -> String {
    format!(
        "function data()\nreturn {{\n\t__version = \"\",\n\torder = 0,\n\tparams = {{\n\
         \t\tlight_receiver = {{\n\t\t\tfragmentProperties = {{\n\t\t\t\t{{\n\
         \t\t\t\t\tlightMask = 2,\n\t\t\t\t}},\n\t\t\t}},\n\t\t}},\n\t}},\n\ttype = {},\n}}\nend\n",
        quote(name)
    )
}

/// The text of the material at `from`, with its texture paths written so that they
/// still hold for a copy at `to`.
pub fn text_for_copy(src: &str, from: &Resolved, to: &Resolved) -> Result<String, String> {
    parse(src)?
        .rewrite_textures(|t| {
            let target = ResPath::parse(&t.path)
                .ok()?
                .resolve(&from.content_path, &from.scope);
            Some(reference_to(to, &target))
        })
        .map_err(|e| e.to_string())
}

/// Whether a `.dds` keeps only red and green (BC5), as normal maps often do.
pub fn is_two_channel(file: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 148];
    let read = std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head));
    if read.is_err() || &head[..4] != b"DDS " {
        return false;
    }
    match &head[84..88] {
        b"ATI2" | b"BC5U" | b"BC5S" => true,
        // DXGI_FORMAT_BC5_TYPELESS, _UNORM and _SNORM.
        b"DX10" => matches!(
            u32::from_le_bytes([head[128], head[129], head[130], head[131]]),
            82..=84
        ),
        _ => false,
    }
}
