//! Loading `.dds` and `.tga` textures into plain RGBA8 pixels for the 3D preview.
//!
//! Formats seen in the base game: DDS BC1, BC2, BC3, BC4, BC5, BC7, uncompressed
//! BGRA8/RGBA8/R8, and TGA types 2, 3, 10 and 11. Older (TPF2-era) files also use
//! 24-bit RGB, 16-bit (565, 1555, 4444), luminance and alpha-only DDS, which are
//! read from their bit masks. Only the top mip level is read.
//! Rows come out top row first, exactly as stored.

use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA, top row first.
    pub pixels: Vec<u8>,
}

impl fmt::Debug for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rgba({}x{})", self.width, self.height)
    }
}

/// What a DDS file holds, in words a crash log reader can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DdsFormat {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc7,
    /// Uncompressed: bits per pixel and the red, green, blue and alpha masks.
    /// A luminance format has green and blue masks equal to its red one.
    Masked {
        bits: u32,
        masks: [u32; 4],
    },
}

const BGRA8: DdsFormat = DdsFormat::Masked {
    bits: 32,
    masks: [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000],
};
const BGRX8: DdsFormat = DdsFormat::Masked {
    bits: 32,
    masks: [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0],
};
const RGBA8: DdsFormat = DdsFormat::Masked {
    bits: 32,
    masks: [0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0xff00_0000],
};
const R8: DdsFormat = DdsFormat::Masked {
    bits: 8,
    masks: [0xff, 0xff, 0xff, 0],
};

/// Pull the bits under `mask` out of `v`, scaled to 0..=255.
fn channel(v: u32, mask: u32) -> Option<u8> {
    if mask == 0 {
        return None;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let x = (v & mask) >> shift;
    Some(((x as u64 * 255 + max as u64 / 2) / max as u64) as u8)
}

fn fourcc_format(fourcc: &[u8]) -> Option<DdsFormat> {
    Some(match fourcc {
        b"DXT1" => DdsFormat::Bc1,
        b"DXT2" | b"DXT3" => DdsFormat::Bc2,
        b"DXT4" | b"DXT5" => DdsFormat::Bc3,
        b"ATI1" | b"BC4U" | b"BC4S" => DdsFormat::Bc4,
        b"ATI2" | b"BC5U" | b"BC5S" | b"A2XY" => DdsFormat::Bc5,
        _ => return None,
    })
}

/// Block-compressed formats a GPU can take as they are, skipping the decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BcFormat {
    Bc1,
    Bc2,
    Bc3,
    /// Red and green only: normal maps.
    Bc5,
    Bc7,
}

impl BcFormat {
    pub fn block_bytes(self) -> usize {
        match self {
            BcFormat::Bc1 => 8,
            _ => 16,
        }
    }
}

/// Which [`BcFormat`]s the GPU takes directly. With none, every texture is decoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuFormats {
    /// BC1, BC2, BC3 (S3TC / DXT).
    pub s3tc: bool,
    /// BC7 (BPTC).
    pub bptc: bool,
    /// BC5 (RGTC, also called 3Dc).
    pub rgtc: bool,
}

impl GpuFormats {
    fn takes(self, f: BcFormat) -> bool {
        match f {
            BcFormat::Bc7 => self.bptc,
            BcFormat::Bc5 => self.rgtc,
            _ => self.s3tc,
        }
    }
}

/// A DDS texture kept block-compressed, with its mip levels as stored.
#[derive(Clone)]
pub struct Compressed {
    pub format: BcFormat,
    pub width: u32,
    pub height: u32,
    /// Level 0 first; each the blocks of that level.
    pub levels: Vec<Vec<u8>>,
}

impl fmt::Debug for Compressed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Compressed({:?} {}x{}, {} levels)",
            self.format,
            self.width,
            self.height,
            self.levels.len()
        )
    }
}

/// A texture ready for the GPU: plain pixels, or blocks it can take as they are.
#[derive(Debug, Clone)]
pub enum GpuTexture {
    Pixels(Rgba),
    Blocks(Compressed),
}

/// The DDS's blocks and mip levels, if it is BC1/2/3/5/7 that `gpu` takes, sized in
/// whole blocks and with more than one level stored. Anything else is `None`: the
/// caller decodes it instead (and the GPU makes the mip levels).
pub fn dds_blocks(b: &[u8], gpu: GpuFormats) -> Option<Compressed> {
    if b.len() < 128 || &b[0..4] != b"DDS " {
        return None;
    }
    let height = u32_at(b, 12);
    let width = u32_at(b, 16);
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return None;
    }
    if !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        return None;
    }
    let mips = if u32_at(b, 8) & 0x20000 != 0 {
        u32_at(b, 28).max(1)
    } else {
        1
    };
    if u32_at(b, 80) & 0x4 == 0 {
        return None;
    }
    let (format, data_at) = match &b[84..88] {
        b"DXT1" => (BcFormat::Bc1, 128),
        b"DXT2" | b"DXT3" => (BcFormat::Bc2, 128),
        b"DXT4" | b"DXT5" => (BcFormat::Bc3, 128),
        b"ATI2" | b"BC5U" => (BcFormat::Bc5, 128),
        b"DX10" if b.len() >= 148 => match u32_at(b, 128) {
            70..=72 => (BcFormat::Bc1, 148),
            73..=75 => (BcFormat::Bc2, 148),
            76..=78 => (BcFormat::Bc3, 148),
            82 | 83 => (BcFormat::Bc5, 148),
            97..=99 => (BcFormat::Bc7, 148),
            _ => return None,
        },
        _ => return None,
    };
    if !gpu.takes(format) {
        return None;
    }
    let mut levels = Vec::new();
    let mut at = data_at;
    for i in 0..mips.min(16) {
        let (w, h) = ((width >> i).max(1) as usize, (height >> i).max(1) as usize);
        let n = w.div_ceil(4) * h.div_ceil(4) * format.block_bytes();
        let Some(level) = b.get(at..at + n) else {
            break;
        };
        levels.push(level.to_vec());
        at += n;
        if w == 1 && h == 1 {
            break;
        }
    }
    // A single level would shimmer without mip maps; decoding lets the GPU make them.
    (levels.len() > 1).then_some(Compressed {
        format,
        width,
        height,
        levels,
    })
}

/// Like [`load`], but keeps DDS blocks the GPU can take as they are.
pub fn load_for_gpu(path: &Path, gpu: GpuFormats) -> Result<(GpuTexture, PathBuf), String> {
    let actual = existing(path)?;
    let bytes =
        std::fs::read(&actual).map_err(|e| format!("can't read {}: {e}", actual.display()))?;
    if let Some(c) = dds_blocks(&bytes, gpu) {
        return Ok((GpuTexture::Blocks(c), actual));
    }
    let img = decode(&actual, &bytes)?;
    Ok((GpuTexture::Pixels(img), actual))
}

/// Load many textures at once, spread over the CPU's cores. Results are in the
/// same order as `paths`.
pub fn load_many(paths: &[PathBuf], gpu: GpuFormats) -> Vec<Result<(GpuTexture, PathBuf), String>> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(paths.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    type Slot = std::sync::Mutex<Option<Result<(GpuTexture, PathBuf), String>>>;
    let slots: Vec<Slot> = paths.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(p) = paths.get(i) else { break };
                let r = std::panic::catch_unwind(|| load_for_gpu(p, gpu))
                    .unwrap_or_else(|_| Err(format!("{}: decoding crashed", p.display())));
                *slots[i].lock().unwrap() = Some(r);
            });
        }
    });
    slots
        .into_iter()
        .map(|m| m.into_inner().unwrap().unwrap())
        .collect()
}

fn existing(path: &Path) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path.to_path_buf())
    } else {
        match crate::validate::swap_texture_ext(path).filter(|p| p.is_file()) {
            Some(p) => Ok(p),
            None => Err(format!("{} doesn't exist", path.display())),
        }
    }
}

pub fn decode(actual: &Path, bytes: &[u8]) -> Result<Rgba, String> {
    let ext = actual
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "dds" => decode_dds(bytes),
        "tga" => decode_tga(bytes),
        _ => {
            if bytes.starts_with(b"DDS ") {
                decode_dds(bytes)
            } else {
                decode_tga(bytes)
            }
        }
    }
    .map_err(|e| format!("{}: {e}", actual.display()))
}

/// Load a texture. If `path` is missing but the same name with the other
/// extension (`.dds` ↔ `.tga`) exists, that one is used and its path returned.
pub fn load(path: &Path) -> Result<(Rgba, PathBuf), String> {
    let actual = existing(path)?;
    let bytes =
        std::fs::read(&actual).map_err(|e| format!("can't read {}: {e}", actual.display()))?;
    let img = decode(&actual, &bytes)?;
    Ok((img, actual))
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

/// The compressions TPF3 asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DdsKind {
    /// DXT1: colour without alpha.
    Bc1,
    /// DXT5: colour with smooth alpha.
    Bc3,
    /// Red and green only, for normal maps.
    Bc5,
}

impl DdsKind {
    pub fn four_cc(self) -> &'static [u8; 4] {
        match self {
            DdsKind::Bc1 => b"DXT1",
            DdsKind::Bc3 => b"DXT5",
            DdsKind::Bc5 => b"BC5U",
        }
    }

    pub fn block_bytes(self) -> usize {
        match self {
            DdsKind::Bc1 => 8,
            _ => 16,
        }
    }
}

/// A `.dds` of an image and its mip levels, largest first.
pub fn encode_dds(levels: &[image::RgbaImage], kind: DdsKind) -> Vec<u8> {
    let (w, h) = levels.first().map_or((0, 0), |l| l.dimensions());
    let format = match kind {
        DdsKind::Bc1 => texpresso::Format::Bc1,
        DdsKind::Bc3 => texpresso::Format::Bc3,
        DdsKind::Bc5 => texpresso::Format::Bc5,
    };
    // The best search takes many seconds for a very large picture.
    let algorithm = if w * h > 2048 * 2048 {
        texpresso::Algorithm::RangeFit
    } else {
        texpresso::Algorithm::ClusterFit
    };
    let params = texpresso::Params {
        algorithm,
        ..Default::default()
    };
    let mut data = Vec::new();
    for level in levels {
        let (w, h) = (level.width() as usize, level.height() as usize);
        let at = data.len();
        data.resize(at + format.compressed_size(w, h), 0);
        format.compress(level.as_raw(), w, h, params, &mut data[at..]);
    }
    let mut out = dds_header(w, h, levels.len() as u32, kind);
    out.extend(data);
    out
}

/// The classic 128-byte header, with every field the game reads.
pub fn dds_header(w: u32, h: u32, levels: u32, kind: DdsKind) -> Vec<u8> {
    let mut head = [0u32; 32];
    head[0] = u32::from_le_bytes(*b"DDS ");
    head[1] = 124;
    // Caps, height, width, pixel format, mip count and size are all given.
    head[2] = 0x1 | 0x2 | 0x4 | 0x1000 | 0x2_0000 | 0x8_0000;
    head[3] = h;
    head[4] = w;
    head[5] = w.div_ceil(4) * h.div_ceil(4) * kind.block_bytes() as u32;
    head[7] = levels;
    head[19] = 32;
    head[20] = 0x4;
    head[21] = u32::from_le_bytes(*kind.four_cc());
    // Texture, complex, mipmaps.
    head[27] = 0x1000 | 0x8 | 0x40_0000;
    head.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Half the size, each channel on its own: alpha may hold something else than opacity.
pub fn half(img: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    image::RgbaImage::from_fn(nw, nh, |x, y| {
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

/// Mip levels down to a single pixel, the picture itself included.
pub fn levels_for(w: u32, h: u32) -> u32 {
    32 - w.max(h).max(1).leading_zeros()
}

/// The compression a `.dds` has, if it's one the game asks for, and where its
/// picture starts.
pub fn dds_kind(b: &[u8]) -> Option<(DdsKind, usize)> {
    Some(match b.get(84..88)? {
        b"DXT1" => (DdsKind::Bc1, 128),
        b"DXT5" => (DdsKind::Bc3, 128),
        b"ATI2" | b"BC5U" => (DdsKind::Bc5, 128),
        b"DX10" if b.len() >= 148 => match u32_at(b, 128) {
            70..=72 => (DdsKind::Bc1, 148),
            76..=78 => (DdsKind::Bc3, 148),
            82 | 83 => (DdsKind::Bc5, 148),
            _ => return None,
        },
        _ => return None,
    })
}

/// The size and the number of mip levels that the header of a `.dds` gives.
pub fn dds_levels(b: &[u8]) -> Option<(u32, u32, u32)> {
    if b.len() < 128 || &b[..4] != b"DDS " {
        return None;
    }
    Some((u32_at(b, 16), u32_at(b, 12), u32_at(b, 28).max(1)))
}

/// The `.dds` with the mip levels it lacks. Those it has stay as they are. `None` if
/// nothing is missing.
pub fn with_all_levels(b: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let (w, h, declared) = dds_levels(b).ok_or("not a DDS file (no 'DDS ' header)")?;
    let want = levels_for(w, h);
    let Some((kind, at)) = dds_kind(b) else {
        if declared >= want {
            return Ok(None);
        }
        // Made anew, in a compression the game asks for.
        let img = decode_dds(b)?;
        let img = image::RgbaImage::from_raw(img.width, img.height, img.pixels)
            .ok_or("it's cut short")?;
        let kind = if img.pixels().any(|p| p.0[3] < 250) {
            DdsKind::Bc3
        } else {
            DdsKind::Bc1
        };
        return Ok(Some(encode_dds(&all_levels(img), kind)));
    };
    // Only the levels that are really there.
    let (mut have, mut len) = (0, 0);
    while have < declared.min(want) {
        let side = |n: u32| (n >> have).max(1).div_ceil(4) as usize;
        let next = len + side(w) * side(h) * kind.block_bytes();
        if at + next > b.len() {
            break;
        }
        (have, len) = (have + 1, next);
    }
    if have == 0 {
        return Err("it's cut short".into());
    }
    if have == want && declared == want {
        return Ok(None);
    }
    let mut out = dds_header(w, h, want, kind);
    out.extend_from_slice(&b[at..at + len]);
    if have < want {
        let img = decode_dds(b)?;
        let img = image::RgbaImage::from_raw(img.width, img.height, img.pixels)
            .ok_or("it's cut short")?;
        let rest = &all_levels(img)[have as usize..];
        out.extend_from_slice(&encode_dds(rest, kind)[128..]);
    }
    Ok(Some(out))
}

/// A picture and its mip levels, largest first.
pub fn all_levels(img: image::RgbaImage) -> Vec<image::RgbaImage> {
    let mut levels = vec![img];
    while levels[levels.len() - 1]
        .width()
        .max(levels[levels.len() - 1].height())
        > 1
    {
        levels.push(half(&levels[levels.len() - 1]));
    }
    levels
}

pub fn decode_tga(bytes: &[u8]) -> Result<Rgba, String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Tga)
        .map_err(|e| format!("not a readable TGA ({e})"))?
        .to_rgba8();
    Ok(Rgba {
        width: img.width(),
        height: img.height(),
        pixels: img.into_raw(),
    })
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub fn decode_dds(b: &[u8]) -> Result<Rgba, String> {
    if b.len() < 128 || &b[0..4] != b"DDS " {
        return Err("not a DDS file (no 'DDS ' header)".into());
    }
    let height = u32_at(b, 12);
    let width = u32_at(b, 16);
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(format!("odd DDS size {width}x{height}"));
    }
    let pf_flags = u32_at(b, 80);
    let fourcc = &b[84..88];
    let bits = u32_at(b, 88);
    let (rmask, amask) = (u32_at(b, 92), u32_at(b, 104));
    let mut data_at = 128;
    // Some old exporters set a FourCC but forget the flag that says so.
    let has_fourcc = pf_flags & 0x4 != 0 || fourcc_format(fourcc).is_some() || fourcc == b"DX10";
    let fmt = if has_fourcc {
        match fourcc {
            b"DX10" => {
                if b.len() < 148 {
                    return Err("DDS DX10 header is cut short".into());
                }
                data_at = 148;
                let dxgi = u32_at(b, 128);
                match dxgi {
                    70..=72 => DdsFormat::Bc1,
                    73..=75 => DdsFormat::Bc2,
                    76..=78 => DdsFormat::Bc3,
                    79..=81 => DdsFormat::Bc4,
                    82..=84 => DdsFormat::Bc5,
                    97..=99 => DdsFormat::Bc7,
                    27..=32 => RGBA8,
                    87 | 90 | 91 => BGRA8,
                    88 | 92 | 93 => BGRX8,
                    60..=65 => R8,
                    85 => DdsFormat::Masked {
                        bits: 16,
                        masks: [0xf800, 0x07e0, 0x001f, 0],
                    },
                    86 => DdsFormat::Masked {
                        bits: 16,
                        masks: [0x7c00, 0x03e0, 0x001f, 0x8000],
                    },
                    115 => DdsFormat::Masked {
                        bits: 16,
                        masks: [0x0f00, 0x00f0, 0x000f, 0xf000],
                    },
                    other => {
                        return Err(format!(
                            "DDS uses DXGI format {other}, which the preview can't decode yet"
                        ))
                    }
                }
            }
            other => match fourcc_format(other) {
                Some(f) => f,
                None => {
                    let name = if other.iter().all(|c| c.is_ascii_graphic()) {
                        format!("FourCC '{}'", String::from_utf8_lossy(other))
                    } else {
                        format!("format code {}", u32_at(b, 84))
                    };
                    return Err(format!(
                        "DDS uses {name}, which the preview can't decode yet"
                    ));
                }
            },
        }
    } else {
        let (mut gmask, mut bmask) = (u32_at(b, 96), u32_at(b, 100));
        // A few writers only fill in the red and alpha masks.
        if bits == 32 && gmask == 0 && bmask == 0 {
            match rmask {
                0x00ff_0000 => (gmask, bmask) = (0x0000_ff00, 0x0000_00ff),
                0x0000_00ff => (gmask, bmask) = (0x0000_ff00, 0x00ff_0000),
                _ => {}
            }
        }
        let masks = if pf_flags & 0x2_0000 != 0 {
            // Luminance (L8, L16, A8L8): grey from the red mask.
            [
                rmask,
                rmask,
                rmask,
                if pf_flags & 0x1 != 0 { amask } else { 0 },
            ]
        } else if pf_flags & 0x40 == 0 && pf_flags & 0x2 != 0 {
            // Alpha only (A8): white with that alpha.
            [0, 0, 0, amask]
        } else if rmask == 0 && gmask == 0 && bmask == 0 && amask == 0 && bits == 8 {
            [0xff, 0xff, 0xff, 0]
        } else {
            [rmask, gmask, bmask, amask]
        };
        if !matches!(bits, 8 | 16 | 24 | 32) || masks.iter().all(|m| *m == 0) {
            return Err(format!(
                "uncompressed DDS with {bits} bits per pixel (red mask {rmask:#x}) isn't supported yet"
            ));
        }
        DdsFormat::Masked { bits, masks }
    };
    let data = &b[data_at..];
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];
    let block_bytes = match fmt {
        DdsFormat::Bc1 | DdsFormat::Bc4 => 8,
        DdsFormat::Bc2 | DdsFormat::Bc3 | DdsFormat::Bc5 | DdsFormat::Bc7 => 16,
        _ => 0,
    };
    if block_bytes > 0 {
        let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
        let need = bw * bh * block_bytes;
        if data.len() < need {
            return Err(format!(
                "DDS {fmt:?} {width}x{height} needs {need} bytes of pixel data but has {}",
                data.len()
            ));
        }
        let mut block = [0u8; 64];
        for by in 0..bh {
            for bx in 0..bw {
                let src = &data[(by * bw + bx) * block_bytes..][..block_bytes];
                block.fill(0);
                match fmt {
                    DdsFormat::Bc1 => bcdec_rs::bc1(src, &mut block, 16),
                    DdsFormat::Bc2 => bcdec_rs::bc2(src, &mut block, 16),
                    DdsFormat::Bc3 => bcdec_rs::bc3(src, &mut block, 16),
                    DdsFormat::Bc7 => bcdec_rs::bc7(src, &mut block, 16),
                    DdsFormat::Bc4 => {
                        let mut one = [0u8; 16];
                        bcdec_rs::bc4(src, &mut one, 4, false);
                        for (i, v) in one.iter().enumerate() {
                            block[i * 4..i * 4 + 4].copy_from_slice(&[*v, *v, *v, 255]);
                        }
                    }
                    DdsFormat::Bc5 => {
                        let mut two = [0u8; 32];
                        bcdec_rs::bc5(src, &mut two, 8, false);
                        for i in 0..16 {
                            block[i * 4..i * 4 + 4].copy_from_slice(&[
                                two[i * 2],
                                two[i * 2 + 1],
                                255,
                                255,
                            ]);
                        }
                    }
                    _ => unreachable!(),
                }
                for py in 0..4 {
                    let y = by * 4 + py;
                    if y >= h {
                        break;
                    }
                    for px in 0..4 {
                        let x = bx * 4 + px;
                        if x >= w {
                            break;
                        }
                        let s = (py * 4 + px) * 4;
                        out[(y * w + x) * 4..][..4].copy_from_slice(&block[s..s + 4]);
                    }
                }
            }
        }
    } else {
        let DdsFormat::Masked { bits, masks } = fmt else {
            unreachable!()
        };
        let bpp = bits as usize / 8;
        if data.len() < w * h * bpp {
            return Err(format!(
                "uncompressed DDS {width}x{height} at {bits} bits needs {} bytes of pixel data but has {}",
                w * h * bpp,
                data.len()
            ));
        }
        for i in 0..w * h {
            let p = &data[i * bpp..i * bpp + bpp];
            let mut v = 0u32;
            for (k, byte) in p.iter().enumerate() {
                v |= (*byte as u32) << (8 * k);
            }
            let px = [
                channel(v, masks[0]).unwrap_or(255),
                channel(v, masks[1]).unwrap_or(255),
                channel(v, masks[2]).unwrap_or(255),
                channel(v, masks[3]).unwrap_or(255),
            ];
            out[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
    }
    Ok(Rgba {
        width,
        height,
        pixels: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(
        w: u32,
        h: u32,
        flags: u32,
        fourcc: &[u8; 4],
        bits: u32,
        rmask: u32,
        amask: u32,
    ) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[0..4].copy_from_slice(b"DDS ");
        b[4..8].copy_from_slice(&124u32.to_le_bytes());
        b[12..16].copy_from_slice(&h.to_le_bytes());
        b[16..20].copy_from_slice(&w.to_le_bytes());
        b[76..80].copy_from_slice(&32u32.to_le_bytes());
        b[80..84].copy_from_slice(&flags.to_le_bytes());
        b[84..88].copy_from_slice(fourcc);
        b[88..92].copy_from_slice(&bits.to_le_bytes());
        b[92..96].copy_from_slice(&rmask.to_le_bytes());
        b[104..108].copy_from_slice(&amask.to_le_bytes());
        b
    }

    #[test]
    fn decodes_bc1_solid_red() {
        // One 4x4 block: both endpoints pure red (RGB565 0xF800), all indices 0.
        let mut b = header(4, 4, 0x4, b"DXT1", 0, 0, 0);
        b.extend_from_slice(&[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]);
        let img = decode_dds(&b).unwrap();
        assert_eq!((img.width, img.height), (4, 4));
        assert_eq!(&img.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&img.pixels[60..64], &[255, 0, 0, 255]);
    }

    #[test]
    fn decodes_uncompressed_bgra_and_odd_sizes() {
        let mut b = header(2, 1, 0x41, b"\0\0\0\0", 32, 0x00ff_0000, 0xff00_0000);
        b.extend_from_slice(&[10, 20, 30, 40, 1, 2, 3, 4]);
        let img = decode_dds(&b).unwrap();
        assert_eq!(img.pixels, vec![30, 20, 10, 40, 3, 2, 1, 4]);

        // A 6x2 BC1 texture covers 2x1 blocks; the extra columns are dropped.
        let mut b = header(6, 2, 0x4, b"DXT1", 0, 0, 0);
        b.extend_from_slice(&[0x1F, 0, 0x1F, 0, 0, 0, 0, 0].repeat(2));
        let img = decode_dds(&b).unwrap();
        assert_eq!(img.pixels.len(), 6 * 2 * 4);
        assert_eq!(&img.pixels[20..24], &[0, 0, 255, 255]);
    }

    #[test]
    fn decodes_old_uncompressed_layouts() {
        // 24-bit BGR, as old Paint.NET / GIMP exports wrote it.
        let mut b = header(2, 1, 0x40, b"\0\0\0\0", 24, 0x00ff_0000, 0);
        b[96..100].copy_from_slice(&0x0000_ff00u32.to_le_bytes());
        b[100..104].copy_from_slice(&0x0000_00ffu32.to_le_bytes());
        b.extend_from_slice(&[10, 20, 30, 1, 2, 3]);
        assert_eq!(
            decode_dds(&b).unwrap().pixels,
            vec![30, 20, 10, 255, 3, 2, 1, 255]
        );

        // 16-bit R5G6B5: pure red and pure blue.
        let mut b = header(2, 1, 0x40, b"\0\0\0\0", 16, 0xf800, 0);
        b[96..100].copy_from_slice(&0x07e0u32.to_le_bytes());
        b[100..104].copy_from_slice(&0x001fu32.to_le_bytes());
        b.extend_from_slice(&[0x00, 0xf8, 0x1f, 0x00]);
        assert_eq!(
            decode_dds(&b).unwrap().pixels,
            vec![255, 0, 0, 255, 0, 0, 255, 255]
        );

        // A8L8 luminance with alpha.
        let mut b = header(1, 1, 0x2_0001, b"\0\0\0\0", 16, 0x00ff, 0xff00);
        b.extend_from_slice(&[100, 50]);
        assert_eq!(decode_dds(&b).unwrap().pixels, vec![100, 100, 100, 50]);

        // DXT5 with the FourCC flag missing.
        let mut b = header(4, 4, 0, b"DXT5", 0, 0, 0);
        b.extend_from_slice(&[
            255, 255, 0, 0, 0, 0, 0, 0, 0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0,
        ]);
        assert_eq!(&decode_dds(&b).unwrap().pixels[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn explains_what_it_cannot_read() {
        let b = header(4, 4, 0x4, b"BC6H", 0, 0, 0);
        assert!(decode_dds(&b).unwrap_err().contains("BC6H"));
        assert!(decode_dds(b"nope").is_err());
        let short = header(8, 8, 0x4, b"DXT5", 0, 0, 0);
        assert!(decode_dds(&short).unwrap_err().contains("needs 64 bytes"));
    }

    /// A DX10 DDS of `w`×`w` BC1 with `levels` mip levels (each block's first byte
    /// is its level, so they can be told apart).
    fn bc1_with_mips(w: u32, levels: u32) -> Vec<u8> {
        let mut b = vec![0u8; 148];
        b[0..4].copy_from_slice(b"DDS ");
        b[8..12].copy_from_slice(&0x20000u32.to_le_bytes());
        b[12..16].copy_from_slice(&w.to_le_bytes());
        b[16..20].copy_from_slice(&w.to_le_bytes());
        b[28..32].copy_from_slice(&levels.to_le_bytes());
        b[80..84].copy_from_slice(&4u32.to_le_bytes());
        b[84..88].copy_from_slice(b"DX10");
        b[128..132].copy_from_slice(&71u32.to_le_bytes());
        for i in 0..levels {
            let blocks = ((w >> i).max(1) as usize).div_ceil(4).pow(2);
            for _ in 0..blocks {
                b.extend_from_slice(&[i as u8, 0, 0, 0, 0, 0, 0, 0]);
            }
        }
        b
    }

    #[test]
    fn keeps_compressed_levels_the_gpu_takes() {
        let all = GpuFormats {
            rgtc: true,
            s3tc: true,
            bptc: true,
        };
        let c = dds_blocks(&bc1_with_mips(16, 5), all).unwrap();
        assert_eq!(c.format, BcFormat::Bc1);
        // 16, 8, 4 (one block each from 4 down), 2, 1.
        let sizes: Vec<usize> = c.levels.iter().map(Vec::len).collect();
        assert_eq!(sizes, [128, 32, 8, 8, 8]);
        assert_eq!(c.levels[3][0], 3);
        // A chain cut short keeps the levels that are all there.
        let mut cut = bc1_with_mips(16, 5);
        cut.truncate(cut.len() - 12);
        assert_eq!(dds_blocks(&cut, all).unwrap().levels.len(), 3);
    }

    #[test]
    fn decodes_what_the_gpu_cant_take() {
        let all = GpuFormats {
            rgtc: true,
            s3tc: true,
            bptc: true,
        };
        // No S3TC on this GPU; one level only; not a multiple of 4 wide.
        assert!(dds_blocks(&bc1_with_mips(16, 5), GpuFormats::default()).is_none());
        assert!(dds_blocks(&bc1_with_mips(16, 1), all).is_none());
        assert!(dds_blocks(&bc1_with_mips(6, 3), all).is_none());

        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.dds");
        let b = tmp.path().join("b.dds");
        std::fs::write(&a, bc1_with_mips(16, 5)).unwrap();
        std::fs::write(&b, bc1_with_mips(16, 1)).unwrap();
        let gone = tmp.path().join("gone.dds");
        let r = load_many(&[a.clone(), gone, b.clone()], all);
        assert!(matches!(&r[0], Ok((GpuTexture::Blocks(_), p)) if *p == a));
        assert!(r[1].is_err());
        assert!(matches!(&r[2], Ok((GpuTexture::Pixels(img), p)) if *p == b && img.width == 16));
    }
}
