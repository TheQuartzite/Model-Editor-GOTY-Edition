//! Copied pixels, shared with other programs through the system clipboard.
//!
//! egui can copy images too, but it multiplies colour by alpha on the way, which loses
//! the colour under transparent pixels. Textures keep data there.

use std::borrow::Cow;
use std::sync::Arc;
use std::thread::JoinHandle;

use image::RgbaImage;

#[derive(Default)]
pub struct Clipboard {
    /// What Malen copied last, or read from another program.
    image: Option<Arc<RgbaImage>>,
    /// Handing a big image to the system takes a moment, so that happens beside
    /// the window.
    copying: Option<JoinHandle<()>>,
}

impl Clipboard {
    pub fn set(&mut self, img: RgbaImage) {
        let img = Arc::new(img);
        self.image = Some(img.clone());
        // One at a time, or an older copy could end up last.
        let before = self.copying.take();
        self.copying = Some(std::thread::spawn(move || {
            if let Some(b) = before {
                let _ = b.join();
            }
            let data = arboard::ImageData {
                width: img.width() as usize,
                height: img.height() as usize,
                bytes: Cow::Borrowed(img.as_raw()),
            };
            if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_image(data)) {
                // Pasting inside Malen still works.
                crashlog::action(format!("copying to other programs failed: {e}"));
            }
        }));
    }

    /// The image to paste: the system's, or Malen's own copy when the system has none.
    pub fn get(&mut self) -> Option<Arc<RgbaImage>> {
        if self.copying.as_ref().is_some_and(|c| !c.is_finished()) {
            return self.image.clone();
        }
        let found = arboard::Clipboard::new().and_then(|mut c| c.get_image());
        if let Some(img) = found.ok().and_then(from_system) {
            // Keep our own when it's the same.
            if self.image.as_deref() != Some(&img) {
                self.image = Some(Arc::new(img));
            }
        }
        self.image.clone()
    }
}

fn from_system(d: arboard::ImageData<'_>) -> Option<RgbaImage> {
    let (w, h) = (u32::try_from(d.width).ok()?, u32::try_from(d.height).ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    RgbaImage::from_raw(w, h, d.bytes.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_whole_images() {
        let data = |width, height, n| arboard::ImageData {
            width,
            height,
            bytes: Cow::Owned(vec![7; n]),
        };
        let img = from_system(data(2, 3, 24)).unwrap();
        assert_eq!(img.dimensions(), (2, 3));
        assert!(from_system(data(2, 3, 20)).is_none());
        assert!(from_system(data(0, 0, 0)).is_none());
    }
}
