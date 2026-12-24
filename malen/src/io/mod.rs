//! Opening and saving files.

pub mod dds;
pub mod ora;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use image::{ImageEncoder, RgbaImage};

use crate::document::{DocState, Layer};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FileKind {
    Dds,
    Tga,
    Png,
    Jpg,
    Bmp,
    Ora,
}

impl FileKind {
    /// Save-dialog order: DDS first because it is the default for TPF3.
    pub const ALL: [FileKind; 6] = [
        FileKind::Dds,
        FileKind::Tga,
        FileKind::Png,
        FileKind::Ora,
        FileKind::Jpg,
        FileKind::Bmp,
    ];

    pub fn from_path(p: &Path) -> Option<FileKind> {
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "dds" => FileKind::Dds,
            "tga" | "targa" => FileKind::Tga,
            "png" => FileKind::Png,
            "jpg" | "jpeg" => FileKind::Jpg,
            "bmp" => FileKind::Bmp,
            "ora" => FileKind::Ora,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            FileKind::Dds => "DDS texture",
            FileKind::Tga => "TGA (Targa)",
            FileKind::Png => "PNG",
            FileKind::Jpg => "JPEG",
            FileKind::Bmp => "BMP",
            FileKind::Ora => "OpenRaster (layers)",
        }
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            FileKind::Dds => &["dds"],
            FileKind::Tga => &["tga"],
            FileKind::Png => &["png"],
            FileKind::Jpg => &["jpg", "jpeg"],
            FileKind::Bmp => &["bmp"],
            FileKind::Ora => &["ora"],
        }
    }

    pub fn keeps_layers(self) -> bool {
        self == FileKind::Ora
    }

    pub fn has_options(self) -> bool {
        matches!(self, FileKind::Dds | FileKind::Tga | FileKind::Jpg)
    }
}

pub const ALL_EXTENSIONS: [&str; 8] = ["dds", "tga", "targa", "png", "jpg", "jpeg", "bmp", "ora"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TgaOptions {
    pub rle: bool,
}

impl Default for TgaOptions {
    fn default() -> Self {
        // Uncompressed is the safest choice for game loaders.
        TgaOptions { rle: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JpgOptions {
    pub quality: u8,
}

impl Default for JpgOptions {
    fn default() -> Self {
        JpgOptions { quality: 95 }
    }
}

/// Per-format save options. Remembered between sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SaveOptions {
    pub dds: dds::DdsOptions,
    pub tga: TgaOptions,
    pub jpg: JpgOptions,
}

/// What came out of a file: layers plus anything else we keep with it.
pub struct Loaded {
    pub state: DocState,
    pub channel_labels: [String; 4],
    /// For DDS: the compression it was stored with, to offer it again on save.
    pub dds_format: Option<dds::DdsFormat>,
}

pub fn load(path: &Path) -> Result<Loaded> {
    let kind = FileKind::from_path(path);
    let name = layer_name(path);
    match kind {
        Some(FileKind::Ora) => ora::load(path),
        Some(FileKind::Dds) => {
            let (img, fmt) = dds::load(path)?;
            Ok(Loaded {
                state: DocState::new(Layer::new(name, img)),
                channel_labels: Default::default(),
                dds_format: fmt,
            })
        }
        _ => {
            let img =
                image::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
            Ok(Loaded {
                state: DocState::new(Layer::new(name, img.to_rgba8())),
                channel_labels: Default::default(),
                dds_format: None,
            })
        }
    }
}

/// Load a single flat image (used for "import as layer"); layered files are flattened.
pub fn load_flat(path: &Path) -> Result<RgbaImage> {
    Ok(load(path)?.state.flatten())
}

pub fn layer_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Layer")
        .to_string()
}

pub fn save(
    path: &Path,
    kind: FileKind,
    state: &DocState,
    opts: &SaveOptions,
    labels: &[String; 4],
) -> Result<()> {
    // Write to a temporary file first so a failed save never destroys the original.
    let tmp = path.with_extension(format!(
        "{}.malen-tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    let res = save_inner(&tmp, kind, state, opts, labels).and_then(|()| {
        // On the disk before the old file goes, so a power cut can't lose both.
        File::options()
            .write(true)
            .open(&tmp)
            .and_then(|f| f.sync_all())
            .and_then(|()| replace(&tmp, path))
            .map_err(|e| {
                format!(
                    "Could not replace {}: {e}. The file there is unchanged. Another program may have it open.",
                    path.display()
                )
            })
    });
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Rename over `to`. Windows refuses while another program (the game, the model
/// editor, a virus scanner) has the file open, usually for a moment, so try again
/// for up to half a second.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if tries < 10 && e.kind() == std::io::ErrorKind::PermissionDenied => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

/// Whether two paths are the same file, however they're spelled (`m:\Mod` and
/// `M:/mod` on Windows, or through a link).
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn save_inner(
    path: &Path,
    kind: FileKind,
    state: &DocState,
    opts: &SaveOptions,
    labels: &[String; 4],
) -> Result<()> {
    if kind == FileKind::Ora {
        return ora::save(path, state, labels);
    }
    let img = state.flatten();
    let err = |e: &dyn std::fmt::Display| format!("Could not save {}: {e}", path.display());
    match kind {
        FileKind::Dds => dds::save(path, &img, &opts.dds),
        FileKind::Tga => {
            let f = BufWriter::new(File::create(path).map_err(|e| err(&e))?);
            let mut enc = image::codecs::tga::TgaEncoder::new(f);
            if !opts.tga.rle {
                enc = enc.disable_rle();
            }
            enc.write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| err(&e))
        }
        FileKind::Png => img
            .save_with_format(path, image::ImageFormat::Png)
            .map_err(|e| err(&e)),
        FileKind::Bmp => img
            .save_with_format(path, image::ImageFormat::Bmp)
            .map_err(|e| err(&e)),
        FileKind::Jpg => {
            let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
            let f = BufWriter::new(File::create(path).map_err(|e| err(&e))?);
            image::codecs::jpeg::JpegEncoder::new_with_quality(f, opts.jpg.quality)
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| err(&e))
        }
        FileKind::Ora => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RgbaImage {
        let mut img = RgbaImage::new(8, 8);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 30) as u8, (y * 30) as u8, 77, (x * y * 4) as u8]);
        }
        img
    }

    fn tmpdir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("malen-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn tga_roundtrip_keeps_alpha() {
        for rle in [false, true] {
            let st = DocState::new(Layer::new("t", sample()));
            let p = tmpdir().join(format!("t{rle}.tga"));
            let opts = SaveOptions {
                tga: TgaOptions { rle },
                ..Default::default()
            };
            save(&p, FileKind::Tga, &st, &opts, &Default::default()).unwrap();
            let back = load(&p).unwrap().state.flatten();
            assert_eq!(back, sample());
        }
    }

    #[test]
    fn png_roundtrip() {
        let st = DocState::new(Layer::new("t", sample()));
        let p = tmpdir().join("t.png");
        save(
            &p,
            FileKind::Png,
            &st,
            &SaveOptions::default(),
            &Default::default(),
        )
        .unwrap();
        assert_eq!(load(&p).unwrap().state.flatten(), sample());
    }

    /// Saving a texture changes that texture and nothing else in the mod.
    #[test]
    fn saving_leaves_the_rest_of_the_mod_alone() {
        let t = tempfile::tempdir().unwrap();
        let mat = t.path().join("content/vehicle/train/class93/mat");
        let tex = mat.join("tex");
        std::fs::create_dir_all(&tex).unwrap();
        let others = [
            t.path().join("mod.json"),
            mat.join("pb_93_pup_mat.mtl"),
            tex.join("pb_93_pup_nrm.dds"),
            // Same name as the saved files, other ending.
            tex.join("pb_93_pup_alb.mtl"),
        ];
        for f in &others {
            std::fs::write(f, b"keep me").unwrap();
        }
        let state = DocState::new(Layer::new("a", sample()));
        let mut saved = Vec::new();
        for kind in FileKind::ALL {
            let f = tex.join(format!("pb_93_pup_alb.{}", kind.extensions()[0]));
            // Twice: a new file, then over the old one.
            for _ in 0..2 {
                save(
                    &f,
                    kind,
                    &state,
                    &SaveOptions::default(),
                    &Default::default(),
                )
                .unwrap();
            }
            saved.push(f);
        }
        for f in &others {
            assert_eq!(std::fs::read(f).unwrap(), b"keep me", "{}", f.display());
        }
        let left = std::fs::read_dir(&tex).unwrap().count();
        assert_eq!(left, saved.len() + 2, "no temporary files left behind");
    }

    #[test]
    fn a_save_that_fails_keeps_the_old_file_and_leaves_nothing_behind() {
        let t = tempfile::tempdir().unwrap();
        // A folder in the way can't be replaced by a file.
        let f = t.path().join("a.dds");
        std::fs::create_dir_all(f.join("inside")).unwrap();
        let state = DocState::new(Layer::new("a", sample()));
        let r = save(
            &f,
            FileKind::Dds,
            &state,
            &SaveOptions::default(),
            &Default::default(),
        );
        assert!(r.is_err());
        assert!(f.join("inside").is_dir());
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }

    #[test]
    fn knows_a_file_by_another_spelling() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("sub")).unwrap();
        let f = t.path().join("Body.dds");
        std::fs::write(&f, b"x").unwrap();
        assert!(same_file(&f, &t.path().join("sub/../Body.dds")));
        assert!(!same_file(&f, &t.path().join("other.dds")));
        #[cfg(windows)]
        assert!(same_file(&f, &t.path().join("BODY.DDS")));
    }
}
