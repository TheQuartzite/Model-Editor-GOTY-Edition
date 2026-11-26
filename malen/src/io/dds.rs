//! DDS textures, via the `image_dds` crate.
//!
//! Which compression types Transport Fever 3 accepts is not documented, so
//! every common one is offered, along with both header styles (old "DX9"
//! headers that older engines expect, and the newer "DX10" header).

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

use image::RgbaImage;
use image_dds::ddsfile::{D3DFormat, Dds, NewD3dParams};
use image_dds::{ImageFormat, Mipmaps, Quality, SurfaceRgba8};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DdsFormat {
    /// DXT1. Smallest; alpha is on/off only.
    Bc1,
    /// DXT5. Colour plus smooth alpha; the usual choice for game textures.
    #[default]
    Bc3,
    /// Two channels (red and green), typically normal maps.
    Bc5,
    /// High quality colour plus alpha. Needs a DX10 header.
    Bc7,
    /// Uncompressed 32-bit, red-green-blue-alpha byte order.
    Rgba8,
    /// Uncompressed 32-bit, blue-green-red-alpha byte order (classic A8R8G8B8).
    Bgra8,
}

impl DdsFormat {
    pub const ALL: [DdsFormat; 6] = [
        DdsFormat::Bc1,
        DdsFormat::Bc3,
        DdsFormat::Bc5,
        DdsFormat::Bc7,
        DdsFormat::Rgba8,
        DdsFormat::Bgra8,
    ];

    pub fn name(self) -> &'static str {
        match self {
            DdsFormat::Bc1 => "BC1 / DXT1 (no smooth alpha)",
            DdsFormat::Bc3 => "BC3 / DXT5 (with alpha)",
            DdsFormat::Bc5 => "BC5 (two channels, normal maps)",
            DdsFormat::Bc7 => "BC7 (high quality)",
            DdsFormat::Rgba8 => "Uncompressed RGBA 8.8.8.8",
            DdsFormat::Bgra8 => "Uncompressed BGRA 8.8.8.8",
        }
    }

    fn image_format(self) -> ImageFormat {
        match self {
            DdsFormat::Bc1 => ImageFormat::BC1RgbaUnorm,
            DdsFormat::Bc3 => ImageFormat::BC3RgbaUnorm,
            DdsFormat::Bc5 => ImageFormat::BC5RgUnorm,
            DdsFormat::Bc7 => ImageFormat::BC7RgbaUnorm,
            DdsFormat::Rgba8 => ImageFormat::Rgba8Unorm,
            DdsFormat::Bgra8 => ImageFormat::Bgra8Unorm,
        }
    }

    /// The old-style header format, if this compression has one.
    fn legacy(self) -> Option<D3DFormat> {
        match self {
            DdsFormat::Bc1 => Some(D3DFormat::DXT1),
            DdsFormat::Bc3 => Some(D3DFormat::DXT5),
            DdsFormat::Rgba8 => Some(D3DFormat::A8B8G8R8),
            DdsFormat::Bgra8 => Some(D3DFormat::A8R8G8B8),
            DdsFormat::Bc5 | DdsFormat::Bc7 => None,
        }
    }

    fn from_image_format(f: ImageFormat) -> Option<DdsFormat> {
        Some(match f {
            ImageFormat::BC1RgbaUnorm | ImageFormat::BC1RgbaUnormSrgb => DdsFormat::Bc1,
            ImageFormat::BC3RgbaUnorm | ImageFormat::BC3RgbaUnormSrgb => DdsFormat::Bc3,
            ImageFormat::BC5RgUnorm => DdsFormat::Bc5,
            ImageFormat::BC7RgbaUnorm | ImageFormat::BC7RgbaUnormSrgb => DdsFormat::Bc7,
            ImageFormat::Rgba8Unorm | ImageFormat::Rgba8UnormSrgb => DdsFormat::Rgba8,
            ImageFormat::Bgra8Unorm | ImageFormat::Bgra8UnormSrgb => DdsFormat::Bgra8,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DdsQuality {
    Fast,
    #[default]
    Normal,
    Best,
}

impl DdsQuality {
    pub const ALL: [DdsQuality; 3] = [DdsQuality::Fast, DdsQuality::Normal, DdsQuality::Best];
    pub fn name(self) -> &'static str {
        match self {
            DdsQuality::Fast => "Fast",
            DdsQuality::Normal => "Normal",
            DdsQuality::Best => "Best (slow)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DdsOptions {
    pub format: DdsFormat,
    pub mipmaps: bool,
    pub quality: DdsQuality,
    /// Write an old-style (DX9) header when the format allows it.
    pub legacy_header: bool,
}

impl Default for DdsOptions {
    fn default() -> Self {
        DdsOptions {
            format: DdsFormat::Bc3,
            mipmaps: true,
            quality: DdsQuality::Normal,
            legacy_header: true,
        }
    }
}

pub fn load(path: &Path) -> super::Result<(RgbaImage, Option<DdsFormat>)> {
    let f = File::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let dds = Dds::read(BufReader::new(f))
        .map_err(|e| format!("{} is not a readable DDS file: {e}", path.display()))?;
    let fmt = image_dds::dds_image_format(&dds)
        .ok()
        .and_then(DdsFormat::from_image_format);
    let img = image_dds::image_from_dds(&dds, 0)
        .map_err(|e| format!("Could not decode {}: {e}", path.display()))?;
    Ok((img, fmt))
}

pub fn encode(img: &RgbaImage, opts: &DdsOptions) -> super::Result<Dds> {
    let quality = match opts.quality {
        DdsQuality::Fast => Quality::Fast,
        DdsQuality::Normal => Quality::Normal,
        DdsQuality::Best => Quality::Slow,
    };
    let mipmaps = if opts.mipmaps {
        Mipmaps::GeneratedAutomatic
    } else {
        Mipmaps::Disabled
    };
    let surface = SurfaceRgba8::from_image(img)
        .encode(opts.format.image_format(), quality, mipmaps)
        .map_err(|e| format!("DDS compression failed: {e}"))?;

    match opts.format.legacy().filter(|_| opts.legacy_header) {
        Some(d3d) => {
            let mut dds = Dds::new_d3d(NewD3dParams {
                height: surface.height,
                width: surface.width,
                depth: None,
                format: d3d,
                mipmap_levels: (surface.mipmaps > 1).then_some(surface.mipmaps),
                caps2: None,
            })
            .map_err(|e| format!("Could not build DDS header: {e}"))?;
            dds.data = surface.data;
            Ok(dds)
        }
        None => surface
            .to_dds()
            .map_err(|e| format!("Could not build DDS header: {e}")),
    }
}

pub fn save(path: &Path, img: &RgbaImage, opts: &DdsOptions) -> super::Result<()> {
    let dds = encode(img, opts)?;
    let f = File::create(path).map_err(|e| format!("Could not create {}: {e}", path.display()))?;
    dds.write(&mut BufWriter::new(f))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_and_header_roundtrips() {
        let mut img = RgbaImage::new(64, 32);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 4) as u8, (y * 8) as u8, 128, 255 - (x * 4) as u8]);
        }
        let dir = std::env::temp_dir().join(format!("malen-dds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for format in DdsFormat::ALL {
            for legacy_header in [true, false] {
                let opts = DdsOptions {
                    format,
                    mipmaps: true,
                    quality: DdsQuality::Fast,
                    legacy_header,
                };
                let p = dir.join(format!("{format:?}-{legacy_header}.dds"));
                save(&p, &img, &opts).unwrap();
                let (back, fmt) = load(&p).unwrap();
                assert_eq!(back.dimensions(), img.dimensions(), "{format:?}");
                assert_eq!(fmt, Some(format), "{format:?} legacy={legacy_header}");
                if matches!(format, DdsFormat::Rgba8 | DdsFormat::Bgra8) {
                    assert_eq!(back, img, "{format:?} must be lossless");
                }
            }
        }
    }
}
