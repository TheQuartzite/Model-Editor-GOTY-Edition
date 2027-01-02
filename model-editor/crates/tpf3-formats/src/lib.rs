//! Reading, editing and checking Transport Fever 3 mod files.
//!
//! - [`lua`]: reads the Lua data files (`.mdl`, `.mtl`, `.msh`) without running them,
//!   and edits them in place so formatting and comments survive.
//! - [`mdl`], [`mtl`], [`msh`]: what's inside models, materials and meshes.
//! - [`path`]: TPF3's path forms (`tex/a.dds`, `/x`, `::/x`, `mod_id::/x`) and how to
//!   rewrite them when a file is copied into another mod (the heart of a repaint).
//! - [`modjson`]: `mod.json` and `_metadata/modinfo.json`.
//! - [`modio`]: mods installed from the in-game Mod Hub (mod.io), and copying them
//!   into your own mods folder to edit.
//! - [`workspace`]: finding files in this mod, the base game and other mods.
//! - [`anim`]: node animations and `.ani` files, sampled for the preview.
//! - [`asset_lights`]: parked copies of a vehicle with chosen lights lit.
//! - [`asset_menu`]: the build bar's asset menus: entries, tabs and filters.
//! - [`archive`]: files packed in the `.zip` archives the game ships `content/` in.
//! - [`deps`]: the mods a mod needs, found on this machine (and what they need).
//! - [`export`]: a clean copy of a mod without the files it borrowed from them.
//! - [`mu`]: multiple units (`.mu.lua`), fixed train sets sold as one vehicle.
//! - [`mdl_details`]: a model's name, years, price, power, capacity and so on, edited in place.
//! - [`mdl_tree`]: any value in a model, set, added or removed by its place in the file.
//! - [`particles`]: a model's particle emitters (`metadata.particleSystem`).
//! - [`moddetails`]: a mod's name, description and creators, edited in place.
//! - [`decal`]: images laid onto a model as thin meshes that follow its surface.
//! - [`soundset`]: sound sets (`.snd.lua`), what a vehicle sounds like, edited in place.
//! - [`audio`]: sound files: reading them, and making them the kind the game plays.
//! - [`repair`]: putting right what [`validate`] finds, where the editor can.
//! - [`port`]: turning the trains of TPF1 and TPF2 mods into a TPF3 mod
//!   (needs the feature `port`).
//! - [`fbx`]: importing `.fbx` models from Blender and other 3D programs.
//! - [`fileops`]: copying and renaming `.mdl`/`.mtl` files with every path to them kept right.
//! - [`lamps`]: headlights and taillights for a part that is being added.
//! - [`material`]: the material types, changing a material's type, and new materials.
//! - [`panto`]: finding pantographs in other models, and the settings that raise them.
//! - [`panwell`]: cutting a pantograph well (a box-shaped recess) into a roof.
//! - [`lights`]: the lights of a model: new ones, the ones it has, and its inside.
//! - [`parts`]: taking parts out of a model, and bringing parts in from other models.
//! - [`places`]: labels, seats and entrances: reading, moving, adding and saving them.
//! - [`rise`]: making a pantograph fold and rise to the overhead wire.
//! - [`shrink`]: gathering the used areas of a model's textures on one smaller sheet.
//! - [`splice`]: cutting a piece out of a model with a box, and pasting it elsewhere.
//! - [`sync`]: keeping your staging area and the game's the same, file by file.
//! - [`tilt`]: making a train body lean into curves, and taking that out again.
//! - [`budget`]: draw calls and triangles of each LOD.
//! - [`publish`]: what Mod.io and the consoles will probably object to.
//! - [`validate`]: checks a whole mod and lists every problem at once.
//! - [`write`]: safe saving (preview, no silent overwrites, backups, protected folders).
//! - [`scene`], [`texture`]: assemble a whole model with its textures for the 3D preview.
//! - [`livery`]: the Livery Wizard engine that plans every file of a repaint.

pub mod anim;
pub mod archive;
pub mod asset_lights;
pub mod asset_menu;
pub mod audio;
pub mod budget;
pub mod decal;
pub mod defs;
pub mod deps;
pub mod export;
pub mod fbx;
pub mod fileops;
pub mod lamps;
pub mod lights;
pub mod livery;
pub mod lua;
pub mod material;
pub mod mdl;
pub mod mdl_details;
pub mod mdl_edit;
pub mod mdl_tree;
pub mod moddetails;
pub mod model_checks;
pub mod modio;
pub mod modjson;
pub mod msh;
pub mod mtl;
pub mod mu;
pub mod names;
pub mod newmod;
pub mod panto;
pub mod panwell;
pub mod particles;
pub mod parts;
pub mod path;
pub mod places;
#[cfg(feature = "port")]
pub mod port;
pub mod publish;
pub mod repair;
pub mod ride;
pub mod rise;
pub mod running;
pub mod scene;
pub mod shrink;
pub mod soundset;
pub mod splice;
pub mod sync;
pub mod texture;
pub mod tilt;
pub mod validate;
pub mod workspace;
pub mod write;
