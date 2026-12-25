//! Decals: an image laid onto a model as a thin mesh of its own.
//!
//! A decal starts as a flat 1 × 1 square, scaled to the image's proportions and
//! put anywhere on the model. [`geom`] trims that square to the parts of the image
//! that aren't see-through and presses it onto the surface behind it, so it takes
//! the shape of the bodyside. [`art`] turns the image into the textures TPF3 needs.
//! [`files`] writes it into the mod: a mesh per LOD, one material, two textures
//! and a node in the `.mdl`. The settings are kept in the material, so a decal
//! can be opened and changed later.
//!
//! An image can be a [`sheet`] of many decals: [`Decal::area`] says which part of it
//! this one shows.
//!
//! With [`Decal::plate`] set it's a [`plate`] with depth instead: a nameplate or badge.

pub mod art;
#[cfg(test)]
mod check;
pub mod files;
pub mod geom;
mod layers;
pub mod plate;
pub mod sheet;
pub mod test_sheet;
mod tidy;

use serde::{Deserialize, Serialize};

/// How the square follows the surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Follow every panel, rib and groove exactly.
    Surface,
    /// One smooth sheet that bridges door gaps and narrow grooves.
    Sheet,
}

/// The outline of a plate made from text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outline {
    Square,
    Rounded,
    Oval,
    /// No plate behind them: each letter is a piece of its own.
    LettersOnly,
}

/// Text that a plate's picture is drawn from, instead of an image file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lettering {
    /// One line or more.
    pub text: String,
    /// The font's name in the font list.
    pub font: String,
    pub outline: Outline,
    pub letter_colour: [u8; 3],
    pub plate_colour: [u8; 3],
    /// Width of the raised rim, as a share of the first line's letter size.
    pub rim: f32,
    /// Size of the lines after the first, as a share of it.
    pub small: f32,
    /// Extra space between letters, as a share of their size.
    pub spacing: f32,
}

impl Default for Lettering {
    fn default() -> Self {
        Lettering {
            text: "NAMEPLATE".into(),
            font: String::new(),
            outline: Outline::Rounded,
            letter_colour: [214, 178, 94],
            plate_colour: [140, 18, 22],
            rim: 0.1,
            small: 0.5,
            spacing: 0.04,
        }
    }
}

/// Everything needed to make a decal again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decal {
    pub name: String,
    /// The picture it was made from.
    pub image: std::path::PathBuf,
    /// The part of the picture it shows, in pixels, or `None` for all of it.
    pub area: Option<sheet::Area>,
    /// Middle of the decal, in model space (metres).
    pub center: [f32; 3],
    /// Which way it faces, away from the surface.
    pub normal: [f32; 3],
    /// Size in metres.
    pub width: f32,
    pub height: f32,
    /// Turned anticlockwise, in degrees.
    pub angle: f32,
    /// Swap left and right.
    pub mirror: bool,
    /// Swap top and bottom of the texture only (for checking orientation in game).
    pub flip_v: bool,
    /// Put a second one at the same place on the other side of the vehicle.
    pub both_sides: bool,
    pub fit: Fit,
    /// How far it floats off the surface, in metres.
    pub offset: f32,
    /// How far in front of and behind its middle it looks for surface, in metres.
    pub reach: f32,
    /// 0 matte to 1 shiny.
    pub gloss: f32,
    /// Makes it a plate with depth instead of a flat picture.
    pub plate: Option<plate::Plate>,
    /// Draws the picture from text; `image` isn't used then.
    pub lettering: Option<Lettering>,
}

impl Default for Decal {
    fn default() -> Self {
        Decal {
            name: "decal".into(),
            image: Default::default(),
            area: None,
            center: [0.0; 3],
            normal: [0.0, -1.0, 0.0],
            width: 1.0,
            height: 1.0,
            angle: 0.0,
            mirror: false,
            flip_v: false,
            both_sides: false,
            fit: Fit::Surface,
            offset: 0.005,
            reach: 0.3,
            gloss: 0.5,
            plate: None,
            lettering: None,
        }
    }
}

impl Decal {
    /// Where the square sits: one frame, or two with [`Decal::both_sides`].
    pub fn frames(&self) -> Vec<geom::Frame> {
        let f = geom::Frame::new(
            self.center,
            self.normal,
            self.angle,
            self.width,
            self.height,
        );
        let mut out = vec![f];
        if self.both_sides {
            out.push(f.other_side());
        }
        out
    }
}
