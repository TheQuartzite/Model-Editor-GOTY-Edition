//! Turns textures into the `.dds` files TPF3 asks for.
//!
//! - `.tga` rows run from the bottom, `.dds` rows from the top, and the models' texture
//!   coordinates stay as they were: a `.tga` has to be turned over, and with it the
//!   green of a normal map.
//! - Each kind of map has its compression: DXT1 for colour and metal/gloss/AO, DXT5
//!   where alpha counts, BC5 for normal maps.
//! - Sizes are powers of two, from 16 to 4096. The game's check turns others down.

use std::path::Path;

use image::imageops::{self, FilterType};
use image::RgbaImage;

use crate::texture::{self, DdsKind};

/// What a texture is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    Colour,
    /// Colour with opacity in alpha.
    SeeThrough,
    Normal,
    /// Metal, gloss, ambient occlusion.
    Surface,
    /// Masks, glow and the like: kept as they are where possible.
    Other,
}

impl Role {
    pub fn of(map: &str) -> Role {
        match map {
            "map_albedo" | "map_color" | "map_dirt" | "map_rust" => Role::Colour,
            "map_albedo_opacity" | "map_color_alpha" => Role::SeeThrough,
            m if m.contains("normal") => Role::Normal,
            "map_metal_gloss_ao" => Role::Surface,
            _ => Role::Other,
        }
    }

    fn wants(self) -> Option<DdsKind> {
        match self {
            Role::Colour | Role::Surface => Some(DdsKind::Bc1),
            Role::SeeThrough => Some(DdsKind::Bc3),
            Role::Normal => Some(DdsKind::Bc5),
            Role::Other => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Made {
    /// The same picture, with at most its header put right.
    Kept,
    FromTga,
    Recompressed,
    Resized,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn is_dds(b: &[u8]) -> bool {
    b.len() > 128 && &b[..4] == b"DDS "
}

/// The compression a `.dds` has, and where its picture starts.
fn compression(b: &[u8]) -> Option<(DdsKind, usize)> {
    Some(match b.get(84..88)? {
        b"DXT1" => (DdsKind::Bc1, 128),
        b"DXT5" => (DdsKind::Bc3, 128),
        b"ATI2" | b"BC5U" => (DdsKind::Bc5, 128),
        b"DX10" => match u32_at(b, 128) {
            70..=72 => (DdsKind::Bc1, 148),
            76..=78 => (DdsKind::Bc3, 148),
            82 | 83 => (DdsKind::Bc5, 148),
            _ => return None,
        },
        _ => return None,
    })
}

fn good_side(n: u32) -> bool {
    n.is_power_of_two() && (16..=4096).contains(&n)
}

fn better_size(w: u32, h: u32) -> (u32, u32) {
    let nearest = |n: u32| {
        let up = n.next_power_of_two();
        if up - n <= n - up / 2 {
            up
        } else {
            up / 2
        }
    };
    let (mut w, mut h) = (nearest(w.max(1)), nearest(h.max(1)));
    while w.max(h) > 4096 {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    if w.min(h) < 16 {
        // 64 is known to pass the game's check.
        (w, h) = (w.max(64), h.max(64));
    }
    (w, h)
}

fn read(b: &[u8], name: &str) -> Result<RgbaImage, String> {
    let img = texture::decode(Path::new(name), b)?;
    RgbaImage::from_raw(img.width, img.height, img.pixels).ok_or_else(|| "it's cut short".into())
}

/// Half the size, each channel on its own: alpha may hold something else than opacity.
fn half(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    RgbaImage::from_fn(nw, nh, |x, y| {
        let mut sum = [0u32; 4];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let p = img.get_pixel((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
            for (s, c) in sum.iter_mut().zip(p.0) {
                *s += c as u32;
            }
        }
        image::Rgba(sum.map(|s| ((s + 2) / 4) as u8))
    })
}

fn encode(img: RgbaImage, kind: DdsKind) -> Vec<u8> {
    let mut levels = vec![img];
    while levels[levels.len() - 1]
        .width()
        .max(levels[levels.len() - 1].height())
        > 1
    {
        let next = half(&levels[levels.len() - 1]);
        levels.push(next);
    }
    if kind == DdsKind::Bc1 {
        // DXT1 can make pixels clear; colour maps must not.
        for p in levels.iter_mut().flat_map(|l| l.pixels_mut()) {
            p.0[3] = 255;
        }
    }
    texture::encode_dds(&levels, kind)
}

/// `bytes` (a `.tga`, `.dds` or `.png`) as a `.dds` for `role`. With `flip_gloss`, the
/// green of a metal/gloss/AO map is turned round.
pub fn for_game(
    bytes: &[u8],
    name: &str,
    role: Role,
    flip_gloss: bool,
) -> Result<(Vec<u8>, Made), String> {
    let flip_gloss = flip_gloss && role == Role::Surface;
    let dds = is_dds(bytes);
    let mut made = if dds { Made::Kept } else { Made::FromTga };
    if dds {
        let (w, h) = (u32_at(bytes, 16), u32_at(bytes, 12));
        if let Some((kind, at)) = compression(bytes) {
            let right = role.wants().is_none_or(|k| k == kind);
            if right && good_side(w) && good_side(h) && !flip_gloss {
                let declared = u32_at(bytes, 28).max(1);
                // Only the levels that are really there.
                let (mut levels, mut len) = (0, 0);
                while levels < declared.min(32 - w.max(h).leading_zeros()) {
                    let side = |n: u32| (n >> levels).max(1).div_ceil(4) as usize;
                    let next = len + side(w) * side(h) * kind.block_bytes();
                    if at + next > bytes.len() {
                        break;
                    }
                    (levels, len) = (levels + 1, next);
                }
                if levels > 0 {
                    let mut out = texture::dds_header(w, h, levels, kind);
                    out.extend_from_slice(&bytes[at..at + len]);
                    return Ok((out, Made::Kept));
                }
            }
        }
        made = Made::Recompressed;
    }
    let mut img = read(bytes, name)?;
    if !dds {
        imageops::flip_vertical_in_place(&mut img);
    }
    if (!dds && role == Role::Normal) || flip_gloss {
        for p in img.pixels_mut() {
            p.0[1] = 255 - p.0[1];
        }
    }
    let (w, h) = img.dimensions();
    if !good_side(w) || !good_side(h) {
        let (w, h) = better_size(w, h);
        img = imageops::resize(&img, w, h, FilterType::Triangle);
        made = made.max(Made::Resized);
    }
    let kind = role.wants().unwrap_or_else(|| {
        if img.pixels().any(|p| p.0[3] < 250) {
            DdsKind::Bc3
        } else {
            DdsKind::Bc1
        }
    });
    Ok((encode(img, kind), made))
}

/// How a see-through material uses its alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// All but solid: the material needn't be see-through.
    No,
    /// Holes, in or out.
    Holes,
    /// Glass.
    Glass,
}

/// Look at what the alpha of a colour texture holds. Compression leaves a few pixels
/// just below solid, so under one in a thousand doesn't count.
pub fn clearness(bytes: &[u8], name: &str) -> Result<Clear, String> {
    let img = read(bytes, name)?;
    let all = (img.width() * img.height()).max(1) as f64;
    let (mut clear, mut middle, mut solid) = (0u32, 0u32, 0u32);
    for p in img.pixels() {
        match p.0[3] {
            250..=255 => solid += 1,
            a => {
                clear += 1;
                if (16..240).contains(&a) {
                    middle += 1;
                }
            }
        }
    }
    let part = |n: u32| n as f64 / all;
    Ok(if part(clear) < 0.001 {
        Clear::No
    } else if part(middle) > 0.2 || part(solid) < 0.05 {
        Clear::Glass
    } else {
        Clear::Holes
    })
}

/// The mod's old preview picture as TPF3's cover: 1280 by 720, cropped to fit.
pub fn cover(bytes: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let img = if name.to_ascii_lowercase().ends_with(".tga") {
        read(bytes, name)?
    } else {
        image::load_from_memory(bytes)
            .map_err(|e| e.to_string())?
            .to_rgba8()
    };
    let img = image::DynamicImage::ImageRgba8(img)
        .resize_to_fill(1280, 720, FilterType::CatmullRom)
        .to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::{decode_dds, encode_tga, Rgba};

    /// Red above blue, as a picture is seen.
    fn tga(side: u32, alpha: u8) -> Vec<u8> {
        let mut pixels = Vec::new();
        for y in 0..side {
            for _ in 0..side {
                let c = if y < side / 2 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                };
                pixels.extend_from_slice(&[c[0], c[1], c[2], alpha]);
            }
        }
        encode_tga(&Rgba {
            width: side,
            height: side,
            pixels,
        })
    }

    #[test]
    fn a_tga_is_turned_over_and_compressed_for_its_map() {
        for (role, cc) in [
            (Role::Colour, b"DXT1"),
            (Role::SeeThrough, b"DXT5"),
            (Role::Normal, b"BC5U"),
        ] {
            let (dds, made) = for_game(&tga(64, 255), "a.tga", role, false).unwrap();
            assert_eq!(made, Made::FromTga);
            assert_eq!(&dds[84..88], cc);
            assert_eq!(u32_at(&dds, 28), 7, "every mip level");
            if role == Role::Colour {
                let img = decode_dds(&dds).unwrap();
                assert!(img.pixels[2] > 200, "the bottom row comes first");
            }
            if role == Role::Normal {
                // Green 0 at both ends becomes 255.
                assert!(decode_dds(&dds).unwrap().pixels[1] > 250);
            }
            // What comes out needs nothing more.
            let (again, made) = for_game(&dds, "a.dds", role, false).unwrap();
            assert_eq!((again == dds, made), (true, Made::Kept));
        }
    }

    #[test]
    fn odd_sizes_and_the_wrong_compression_are_put_right() {
        let (small, made) = for_game(&tga(4, 255), "a.tga", Role::Surface, false).unwrap();
        assert_eq!((u32_at(&small, 16), made), (64, Made::Resized));
        assert_eq!(better_size(8192, 4096), (4096, 2048));
        assert_eq!(better_size(100, 700), (128, 512));
        let (glass, _) = for_game(&tga(64, 120), "a.tga", Role::SeeThrough, false).unwrap();
        let (solid, made) = for_game(&glass, "a.dds", Role::Colour, false).unwrap();
        assert_eq!((&solid[84..88], made), (&b"DXT1"[..], Made::Recompressed));
        let (_, made) = for_game(&glass, "a.dds", Role::Other, false).unwrap();
        assert_eq!(made, Made::Kept);
        assert!(for_game(b"nonsense", "a.dds", Role::Colour, false).is_err());
    }

    #[test]
    fn alpha_tells_glass_from_solid() {
        assert_eq!(clearness(&tga(64, 255), "a.tga"), Ok(Clear::No));
        assert_eq!(clearness(&tga(64, 100), "a.tga"), Ok(Clear::Glass));
    }

    #[test]
    fn the_cover_is_full_size() {
        let png = cover(&tga(64, 255), "image_00.tga").unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (1280, 720));
    }
}
