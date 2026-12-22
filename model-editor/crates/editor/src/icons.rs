//! In-game icons for a vehicle, rendered by the 3D preview.
//!
//! TF3 shows three icons per vehicle model (wiki "Repaint Mods", and the base
//! game's `ModelMetadataUtil.addIconMetadata` defaults), kept in `icons/` beside
//! the `.mdl` and stored at double size under an `@2x.tga` name:
//!
//! | File | Used for | How it's drawn here |
//! |---|---|---|
//! | `<name>_store@2x.tga` | details in the Vehicle Store | three-quarter perspective view |
//! | `<name>_icon_small@2x.tga` (+ `_cblend`) | compact Vehicle Store list | side view of the -Y side, front right, 16 px per metre, 112 px high (trams 96), on a strip of track for rail vehicles |
//! | `<name>_icon20@2x.tga` (+ `_cblend`) | other windows and lists | side view, 40 px high |
//!
//! The side-view sizes come from the base game's own small icons (rail 112 px
//! high, trams 96, width growing about 16 px per metre, never past 1024). The
//! store icon's size isn't documented: an existing file's size is kept, and new
//! ones are 512 × 288.
//!
//! The `_cblend` masks are grey where the player can recolour the vehicle
//! (the red channel of the materials' `map_cblend_dirt_rust`), on the same
//! transparent background.

use std::path::{Path, PathBuf};

use tf3_formats::texture::Rgba;

/// The five pictures the icon maker can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    Store,
    Small,
    SmallCblend,
    Icon20,
    Icon20Cblend,
}

impl IconKind {
    pub const ALL: [IconKind; 5] = [
        IconKind::Store,
        IconKind::Small,
        IconKind::SmallCblend,
        IconKind::Icon20,
        IconKind::Icon20Cblend,
    ];

    /// The file name for a model called `stem` (its `.mdl` name without the extension).
    pub fn file_name(self, stem: &str) -> String {
        let suffix = match self {
            IconKind::Store => "_store",
            IconKind::Small => "_icon_small",
            IconKind::SmallCblend => "_icon_small_cblend",
            IconKind::Icon20 => "_icon20",
            IconKind::Icon20Cblend => "_icon20_cblend",
        };
        format!("{stem}{suffix}@2x.tga")
    }

    pub fn label(self) -> &'static str {
        match self {
            IconKind::Store => "Store picture",
            IconKind::Small => "Small icon",
            IconKind::SmallCblend => "Small icon recolour mask",
            IconKind::Icon20 => "List icon (20 px)",
            IconKind::Icon20Cblend => "List icon recolour mask",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            IconKind::Store => "The big picture in the Vehicle Store's details (icon3d)",
            IconKind::Small => "The Vehicle Store's compact list (iconSmall)",
            IconKind::SmallCblend => {
                "Where the small icon takes the player's chosen colour (iconSmallCblend)"
            }
            IconKind::Icon20 => "Line and vehicle windows and other lists (icon20)",
            IconKind::Icon20Cblend => {
                "Where the list icon takes the player's chosen colour (icon20cblend)"
            }
        }
    }

    pub fn is_mask(self) -> bool {
        matches!(self, IconKind::SmallCblend | IconKind::Icon20Cblend)
    }

    /// The `description` field that would point the game somewhere else.
    pub fn description_field(self) -> &'static str {
        match self {
            IconKind::Store => "icon3d",
            IconKind::Small => "iconSmall",
            IconKind::SmallCblend => "iconSmallCblend",
            IconKind::Icon20 => "icon20",
            IconKind::Icon20Cblend => "icon20cblend",
        }
    }
}

/// Pixels per metre of the small side view at @2x size.
pub const SMALL_PX_PER_M: f32 = 16.0;
/// The widest side icon the base game has.
pub const MAX_SIDE_WIDTH: u32 = 1024;
/// Height of the 20 px icon at @2x size.
pub const ICON20_HEIGHT: u32 = 40;
/// A new store picture's size.
pub const STORE_DEFAULT: (u32, u32) = (512, 288);
/// Pixels left free under the wheels of a road vehicle's side view.
const GROUND_MARGIN: f32 = 4.0;
/// Height of the strip of track under a rail vehicle's small icon, as the
/// official editor draws it (rail head, then sleepers and ballast).
pub const TRACK_PX: f32 = 8.0;
/// Pixels left free at each end of a side view.
const END_MARGIN: f32 = 2.0;

/// What kind of vehicle the model is: the small icon's height, and whether it
/// stands on a strip of track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Tram,
    Rail,
    Other,
}

impl Family {
    /// From the model's file path and text: `vehicle/tram/…`, or a `"TRAM"` carrier.
    pub fn guess(file: &Path, mdl_text: &str) -> Family {
        let p = file.to_string_lossy().replace('\\', "/").to_lowercase();
        let carrier = |c: &str| {
            let want = format!("carrier=\"{c}\"");
            mdl_text.lines().any(|l| l.replace(' ', "").contains(&want))
        };
        if p.contains("/vehicle/tram/") || carrier("TRAM") {
            Family::Tram
        } else if p.contains("/vehicle/train/") || carrier("RAIL") {
            Family::Rail
        } else {
            Family::Other
        }
    }

    /// Rail vehicles and trams stand on a strip of track in their side icons.
    pub fn has_track(self) -> bool {
        matches!(self, Family::Tram | Family::Rail)
    }

    pub fn small_height(self) -> u32 {
        match self {
            Family::Tram => 96,
            Family::Rail | Family::Other => 112,
        }
    }
}

/// A side view: where the camera looks and how big the picture is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideView {
    pub width: u32,
    pub height: u32,
    /// World units (metres) per pixel.
    pub m_per_px: f32,
    /// World point at the middle of the picture (x, z).
    pub centre_x: f32,
    pub centre_z: f32,
}

/// Lay out a side view of a model whose bounding box is `bb_min`..`bb_max`
/// (Z up, vehicle along X), `height` pixels high at `px_per_m`, with the ground
/// `ground_px` above the bottom edge.
pub fn side_view(
    bb_min: [f32; 3],
    bb_max: [f32; 3],
    height: u32,
    px_per_m: f32,
    ground_px: f32,
) -> SideView {
    let len = (bb_max[0] - bb_min[0]).max(0.1);
    let top = bb_max[2].max(0.1);
    // The ground (z = 0) sits just above the bottom edge; a model that floats
    // below it (e.g. a ship's hull) is lifted into view.
    let bottom = bb_min[2].min(0.0);
    let tall = top - bottom;
    let h = height as f32;
    let mut ppm = px_per_m;
    // Too tall for the strip: shrink until it fits.
    if tall * ppm > h - ground_px - 1.0 {
        ppm = (h - ground_px - 1.0) / tall;
    }
    // Too long: shrink until it fits the widest icon.
    let max_w = MAX_SIDE_WIDTH as f32 - 2.0 * END_MARGIN;
    if len * ppm > max_w {
        ppm = max_w / len;
    }
    let mut width = (len * ppm + 2.0 * END_MARGIN).ceil() as u32;
    width += width % 2;
    let width = width.clamp(8, MAX_SIDE_WIDTH);
    let m_per_px = 1.0 / ppm;
    // The bottom edge of the picture is `ground_px` under `bottom`.
    let bottom_edge = bottom - ground_px * m_per_px;
    SideView {
        width,
        height,
        m_per_px,
        centre_x: (bb_min[0] + bb_max[0]) * 0.5,
        centre_z: bottom_edge + h * 0.5 * m_per_px,
    }
}

/// Where the ground sits above the bottom edge of a side view `scale` times
/// the small icon's size: on top of the track, or just above the edge.
pub fn ground_px(family: Family, scale: f32) -> f32 {
    if family.has_track() {
        (TRACK_PX * scale).round().max(2.0)
    } else {
        GROUND_MARGIN * scale.max(0.5)
    }
}

/// The small icon's height for `family` (112, trams 96).
pub fn small_height(family: Family) -> u32 {
    family.small_height()
}

/// The small icon's layout.
pub fn small_view(bb_min: [f32; 3], bb_max: [f32; 3], family: Family) -> SideView {
    side_view(
        bb_min,
        bb_max,
        family.small_height(),
        SMALL_PX_PER_M,
        ground_px(family, 1.0),
    )
}

/// The 20 px icon's layout: the small icon scaled down to 40 px high.
pub fn icon20_view(bb_min: [f32; 3], bb_max: [f32; 3], family: Family) -> SideView {
    let scale = ICON20_HEIGHT as f32 / family.small_height() as f32;
    side_view(
        bb_min,
        bb_max,
        ICON20_HEIGHT,
        SMALL_PX_PER_M * scale,
        ground_px(family, scale),
    )
}

/// Put a strip of track `px` high along the bottom of a side view, behind the
/// vehicle: a light rail head on top of dark sleepers in brown ballast. In a
/// recolour mask the track is black (never recoloured) but still solid, so
/// the mask covers the same pixels as the icon.
pub fn add_track(img: &mut Rgba, px: u32, mask: bool) {
    let (w, h) = (img.width, img.height);
    let px = px.min(h);
    let rail_rows = (px / 4).max(1);
    for y in h - px..h {
        let row = y - (h - px);
        for x in 0..w {
            let track: [u8; 3] = if mask {
                [0, 0, 0]
            } else if row < rail_rows {
                [176, 172, 166]
            } else if row == rail_rows {
                [92, 88, 84]
            } else if (x / (px.max(4) / 2 + 2)) % 2 == 0 {
                // Sleepers and the ballast between them.
                [98, 78, 60]
            } else {
                [118, 98, 78]
            };
            let i = ((y * w + x) * 4) as usize;
            let p = &mut img.pixels[i..i + 4];
            // Vehicle (straight alpha) over opaque track.
            let a = p[3] as u32;
            for c in 0..3 {
                p[c] = ((p[c] as u32 * a + track[c] as u32 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
        }
    }
}

/// `icons/` beside the model.
pub fn icons_dir(model: &Path) -> PathBuf {
    model
        .parent()
        .map(|d| d.join("icons"))
        .unwrap_or_else(|| PathBuf::from("icons"))
}

/// The model's name for its icons: the `.mdl` file name without the extension.
pub fn stem(model: &Path) -> String {
    model
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "model".into())
}

/// `description` fields in the model that send the game to other icon files.
/// The icons written here are only used where the field is absent (the default
/// path) or names them.
pub fn overridden_fields(mdl_text: &str, stem: &str) -> Vec<(IconKind, String)> {
    let mut out = Vec::new();
    for k in IconKind::ALL {
        let field = k.description_field();
        for line in mdl_text.lines() {
            let t = line.trim_start();
            let Some(rest) = t.strip_prefix(field) else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let Some(value) = rest.split('"').nth(1) else {
                continue;
            };
            let default = k.file_name(stem).replace("@2x", "");
            if value != format!("icons/{default}") {
                out.push((k, value.to_string()));
            }
        }
    }
    out
}

/// The width and height of a `.tga` already on disk, from its header.
pub fn tga_size(path: &Path) -> Option<(u32, u32)> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 18 {
        return None;
    }
    let w = u16::from_le_bytes([b[12], b[13]]) as u32;
    let h = u16::from_le_bytes([b[14], b[15]]) as u32;
    (w > 0 && h > 0).then_some((w, h))
}

/// An uncompressed 32-bit TGA, top row first in `img`, stored bottom row first
/// (the usual TGA order, which every reader handles).
pub fn encode_tga(img: &Rgba) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut out = Vec::with_capacity(18 + w * h * 4);
    out.extend_from_slice(&[0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    out.push(32);
    // 8 alpha bits, origin bottom left.
    out.push(8);
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let p = &img.pixels[i..i + 4];
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    out
}

/// Shrink a supersampled picture by `factor` (box filter), from GL's
/// bottom-row-first, premultiplied pixels to top-row-first straight alpha.
pub fn downsample(src: &[u8], w: u32, h: u32, factor: u32) -> Rgba {
    let (ow, oh) = (w / factor, h / factor);
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    let n = (factor * factor) as f32;
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = [0f32; 4];
            for dy in 0..factor {
                for dx in 0..factor {
                    let sx = ox * factor + dx;
                    // GL rows start at the bottom.
                    let sy = h - 1 - (oy * factor + dy);
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += src[i + c] as f32;
                    }
                }
            }
            let a = sum[3] / n;
            let o = ((oy * ow + ox) * 4) as usize;
            for c in 0..3 {
                // Un-premultiply so edges don't go dark against the game's background.
                let v = if a > 0.0 { sum[c] / n * 255.0 / a } else { 0.0 };
                out[o + c] = v.round().clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    Rgba {
        width: ow,
        height: oh,
        pixels: out,
    }
}

/// Write `img` to `path`, making `icons/` first.
pub fn save(path: &Path, img: &Rgba) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("can't make {}: {e}", d.display()))?;
    }
    let tmp = path.with_extension("tga.part");
    std::fs::write(&tmp, encode_tga(img))
        .map_err(|e| format!("can't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("can't write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_base_game() {
        assert_eq!(IconKind::Store.file_name("ecitaro"), "ecitaro_store@2x.tga");
        assert_eq!(
            IconKind::Small.file_name("ecitaro"),
            "ecitaro_icon_small@2x.tga"
        );
        assert_eq!(
            IconKind::SmallCblend.file_name("ecitaro"),
            "ecitaro_icon_small_cblend@2x.tga"
        );
        assert_eq!(
            IconKind::Icon20.file_name("ecitaro"),
            "ecitaro_icon20@2x.tga"
        );
        assert_eq!(
            IconKind::Icon20Cblend.file_name("ecitaro"),
            "ecitaro_icon20_cblend@2x.tga"
        );
        let m = Path::new("/m/content/vehicle/bus/ecitaro/ecitaro.mdl");
        assert_eq!(
            icons_dir(m),
            Path::new("/m/content/vehicle/bus/ecitaro/icons")
        );
        assert_eq!(stem(m), "ecitaro");
    }

    #[test]
    fn small_icon_matches_base_game_sizes() {
        // A 13.3 m railbus, 3.6 m tall: base game's is 224 × 112.
        let v = small_view([-6.65, -1.5, 0.0], [6.65, 1.5, 3.6], Family::Rail);
        assert_eq!(v.height, 112);
        assert!((216..=228).contains(&v.width), "{}", v.width);
        assert!((v.m_per_px - 1.0 / 16.0).abs() < 1e-6);
        // Trams are 96 high.
        let t = small_view([-15.0, -1.2, 0.0], [15.0, 1.2, 3.5], Family::Tram);
        assert_eq!(t.height, 96);
        // A very long unit is capped at 1024 wide.
        let l = small_view([-40.0, -1.2, 0.0], [40.0, 1.2, 4.0], Family::Other);
        assert_eq!(l.width, MAX_SIDE_WIDTH);
        // The 20 px icon is 40 high, same proportions.
        let s = icon20_view([-6.65, -1.5, 0.0], [6.65, 1.5, 3.6], Family::Other);
        assert_eq!(s.height, 40);
        assert!((76..=84).contains(&s.width), "{}", s.width);
    }

    #[test]
    fn side_view_keeps_the_model_inside() {
        let bb = ([-5.0, -1.0, 0.0], [5.0, 1.0, 12.0]);
        let v = small_view(bb.0, bb.1, Family::Other);
        let top_px = (v.centre_z - bb.1[2]) / v.m_per_px + v.height as f32 / 2.0;
        let ground_px = (v.centre_z - 0.0) / v.m_per_px + v.height as f32 / 2.0;
        assert!(top_px >= 0.0, "top at {top_px}");
        assert!(ground_px <= v.height as f32, "ground at {ground_px}");
    }

    #[test]
    fn guesses_trams() {
        assert_eq!(
            Family::guess(Path::new("/x/content/vehicle/tram/t/t.mdl"), ""),
            Family::Tram
        );
        assert_eq!(
            Family::guess(Path::new("/x/a.mdl"), "  carrier = \"TRAM\",\n"),
            Family::Tram
        );
        assert_eq!(
            Family::guess(
                Path::new("/x/content/vehicle/train/a/a.mdl"),
                "carrier = \"RAIL\""
            ),
            Family::Rail
        );
        assert_eq!(
            Family::guess(Path::new("/x/content/vehicle/bus/a/a.mdl"), ""),
            Family::Other
        );
        assert!(Family::Rail.has_track() && Family::Tram.has_track());
        assert!(!Family::Other.has_track());
    }

    #[test]
    fn track_goes_behind_the_vehicle() {
        // Column 0 empty, column 1 opaque red; 8 rows.
        let mut px = Vec::new();
        for _ in 0..8 {
            px.extend_from_slice(&[0, 0, 0, 0, 255, 0, 0, 255]);
        }
        let mut img = Rgba {
            width: 2,
            height: 8,
            pixels: px,
        };
        add_track(&mut img, 4, false);
        let at = |x: usize, y: usize| &img.pixels[(y * 2 + x) * 4..(y * 2 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "above the track stays see-through");
        assert_eq!(at(0, 7)[3], 255, "track is solid");
        assert_eq!(at(1, 7), &[255, 0, 0, 255], "vehicle stays in front");
        let mut m = Rgba {
            width: 1,
            height: 4,
            pixels: vec![0; 16],
        };
        add_track(&mut m, 2, true);
        assert_eq!(&m.pixels[12..16], &[0, 0, 0, 255]);
    }

    #[test]
    fn finds_icon_fields_that_point_elsewhere() {
        let mdl = r#"
            description = {
                icon20 = "icons/abc_icon20.tga",
                iconSmall = "::/vehicle/bus/ecitaro/icons/ecitaro_icon_small.tga",
            },
        "#;
        let o = overridden_fields(mdl, "abc");
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].0, IconKind::Small);
        assert!(overridden_fields(mdl, "zzz")
            .iter()
            .any(|(k, _)| *k == IconKind::Icon20));
    }

    #[test]
    fn tga_round_trips() {
        let img = Rgba {
            width: 2,
            height: 2,
            pixels: vec![
                255, 0, 0, 255, 0, 255, 0, 128, //
                0, 0, 255, 0, 10, 20, 30, 40,
            ],
        };
        let bytes = encode_tga(&img);
        let back = tf3_formats::texture::decode_tga(&bytes).unwrap();
        assert_eq!((back.width, back.height), (2, 2));
        assert_eq!(back.pixels, img.pixels);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("icons/x@2x.tga");
        save(&p, &img).unwrap();
        assert_eq!(tga_size(&p), Some((2, 2)));
    }

    #[test]
    fn downsample_unpremultiplies_and_flips() {
        // 2×2 supersampled to 1×1: two opaque red, two empty -> half-covered red.
        let src = [
            255, 0, 0, 255, 255, 0, 0, 255, //
            0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let o = downsample(&src, 2, 2, 2);
        assert_eq!(&o.pixels, &[255, 0, 0, 128]);
        // Flip: GL's bottom row becomes the top row.
        let src = [1, 1, 1, 255, 2, 2, 2, 255];
        let o = downsample(&src, 1, 2, 1);
        assert_eq!(&o.pixels[..4], &[2, 2, 2, 255]);
    }
}
