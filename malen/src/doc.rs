//! An open image tab: the document plus its history, file info, view, and
//! the picture of it on the GPU.

use std::path::PathBuf;
use std::sync::{Arc, Weak};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, Vec2};
use image::RgbaImage;
use rayon::prelude::*;

use crate::document::{DocState, composite_region, pixel_at, showing};
use crate::history::History;
use crate::io::FileKind;
use crate::io::dds::DdsOptions;
use crate::mixer::{Mixed, Mixer};
use crate::selection::Mask;
use crate::shapes::{Area, ShapeBox};

/// Which part of the image the canvas shows. Painting in a single-channel
/// view writes only that channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChannelView {
    /// Normal view, transparency shown as a checkerboard.
    #[default]
    All,
    /// Colour only, ignoring alpha.
    Rgb,
    Red,
    Green,
    Blue,
    Alpha,
}

impl ChannelView {
    pub const ALL: [ChannelView; 6] = [
        ChannelView::All,
        ChannelView::Rgb,
        ChannelView::Red,
        ChannelView::Green,
        ChannelView::Blue,
        ChannelView::Alpha,
    ];

    pub fn short(self) -> &'static str {
        match self {
            ChannelView::All => "RGBA",
            ChannelView::Rgb => "RGB",
            ChannelView::Red => "R",
            ChannelView::Green => "G",
            ChannelView::Blue => "B",
            ChannelView::Alpha => "A",
        }
    }

    /// The single channel index this view edits, if any.
    pub fn channel(self) -> Option<usize> {
        match self {
            ChannelView::Red => Some(0),
            ChannelView::Green => Some(1),
            ChannelView::Blue => Some(2),
            ChannelView::Alpha => Some(3),
            _ => None,
        }
    }

    /// Which channels adjustments touch in this view.
    pub fn channel_mask(self) -> [bool; 4] {
        match self.channel() {
            Some(c) => {
                let mut m = [false; 4];
                m[c] = true;
                m
            }
            None => [true, true, true, false],
        }
    }
}

pub struct View {
    pub zoom: f32,
    /// Screen offset of the image's top-left corner from the canvas area's top-left.
    pub offset: Vec2,
    /// Fit the image to the window for this many more frames. More than one
    /// because panel sizes settle over the first frames after opening.
    pub needs_fit: u8,
    /// Fit this much, from the top left corner, instead of the image: a paste
    /// that is bigger than it.
    pub fit_size: Option<(u32, u32)>,
}

pub struct Doc {
    pub state: DocState,
    pub history: History,
    pub path: Option<PathBuf>,
    pub kind: Option<FileKind>,
    pub name: String,
    saved_id: Option<u64>,
    pub labels: [String; 4],
    /// DDS options for this image (from the file it came from, or its last save).
    pub dds: Option<DdsOptions>,
    pub view: View,
    pub channel_view: ChannelView,

    /// The layers put together, for tools that read the whole image, and for the
    /// canvas when the GPU doesn't do it.
    composite: RgbaImage,
    /// Region of `composite` that is out of date; exclusive end.
    stale: Option<Region>,
    /// The canvas, put together by the GPU. Otherwise it is `texture`.
    mixed: Option<Mixed>,
    texture: Option<TextureHandle>,
    /// Region of the canvas that needs drawing again; exclusive end.
    dirty: Option<Region>,
    outline: (Weak<Mask>, Arc<Vec<[(f32, f32); 2]>>),
    /// The outline as drawn on the screen, and where that was.
    pub outline_mesh: Option<(crate::canvas::OutlineAt, Arc<egui::Mesh>)>,
    /// The bounds of the selection they were last worked out for.
    bounds: Option<(Arc<Mask>, Option<Area>)>,
    pub thumbs_dirty: bool,
    pub thumb: Option<TextureHandle>,
    pub layer_thumbs: Vec<TextureHandle>,
    /// The pixels each layer thumbnail was made from.
    layer_thumbs_of: Vec<Weak<RgbaImage>>,
    /// Unique per open image, so the wrapped view knows when you switch tabs.
    pub key: u64,
    /// Region changed since the wrapped view last took it; exclusive end.
    wrap_dirty: Option<Region>,
}

/// x0, y0, x1, y1; exclusive end.
type Region = (u32, u32, u32, u32);

/// `r` as well as what is in `to` already.
fn grow(to: &mut Option<Region>, r: Region) {
    *to = Some(match *to {
        None => r,
        Some((a, b, c, d)) => (a.min(r.0), b.min(r.1), c.max(r.2), d.max(r.3)),
    });
}

static NEXT_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Doc {
    pub fn new(state: DocState, name: String, history_name: &str) -> Self {
        let (w, h) = (state.width, state.height);
        Doc {
            history: History::new(history_name, state.clone()),
            state,
            path: None,
            kind: None,
            name,
            saved_id: None,
            labels: Default::default(),
            dds: None,
            view: View {
                zoom: 1.0,
                offset: Vec2::ZERO,
                needs_fit: 3,
                fit_size: None,
            },
            channel_view: ChannelView::All,
            composite: RgbaImage::new(w, h),
            stale: Some((0, 0, w, h)),
            mixed: None,
            texture: None,
            dirty: Some((0, 0, w, h)),
            outline: (Weak::new(), Arc::new(Vec::new())),
            outline_mesh: None,
            bounds: None,
            thumbs_dirty: true,
            thumb: None,
            layer_thumbs: Vec::new(),
            layer_thumbs_of: Vec::new(),
            key: NEXT_KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            wrap_dirty: None,
        }
    }

    pub fn mark_saved(&mut self) {
        self.saved_id = Some(self.history.current_id());
    }

    /// True when there are changes since the last save (or it was never saved).
    pub fn is_modified(&self) -> bool {
        match self.saved_id {
            Some(id) => id != self.history.current_id(),
            // A new image counts as modified once anything was done to it.
            None => self.path.is_some() || self.history.current_id() != 0,
        }
    }

    pub fn title(&self) -> String {
        if self.is_modified() {
            format!("{}*", self.name)
        } else {
            self.name.clone()
        }
    }

    /// Record the current state as a history step.
    pub fn commit(&mut self, name: &str) {
        // Something else changed those pixels, so the originals can go.
        if self.state.live_lift().is_none() {
            self.state.lift = None;
        }
        self.history.push(name, self.state.clone());
        self.thumbs_dirty = true;
    }

    /// Throw away uncommitted changes (cancelled dialog or drag).
    pub fn revert(&mut self) {
        self.state = self.history.current().clone();
        self.redraw_all();
    }

    pub fn undo(&mut self) {
        if self.history.can_undo() {
            let i = self.history.index() - 1;
            self.jump(i);
        }
    }

    pub fn redo(&mut self) {
        if self.history.can_redo() {
            let i = self.history.index() + 1;
            self.jump(i);
        }
    }

    pub fn jump(&mut self, i: usize) {
        if let Some(st) = self.history.jump(i) {
            self.state = st;
            self.redraw_all();
            self.thumbs_dirty = true;
        }
    }

    pub fn redraw_all(&mut self) {
        self.dirty = Some((0, 0, self.state.width, self.state.height));
        self.stale = self.dirty;
    }

    /// Only pixels of the active layer changed, and only inside `r`.
    pub fn redraw(&mut self, r: Region) {
        let (w, h) = (self.state.width, self.state.height);
        let r = (r.0.min(w), r.1.min(h), r.2.min(w), r.3.min(h));
        grow(&mut self.dirty, r);
        grow(&mut self.stale, r);
    }

    pub fn set_channel_view(&mut self, v: ChannelView) {
        if self.channel_view != v {
            self.channel_view = v;
            self.redraw_all();
        }
    }

    /// The layers put together.
    pub fn composite(&mut self) -> &RgbaImage {
        let (w, h) = (self.state.width, self.state.height);
        if self.composite.dimensions() != (w, h) {
            self.composite = RgbaImage::new(w, h);
            self.stale = Some((0, 0, w, h));
        }
        if let Some((x0, y0, x1, y1)) = self.stale.take().filter(|r| r.0 < r.2 && r.1 < r.3) {
            composite_region(&self.state.layers, &mut self.composite, x0, y0, x1, y1);
        }
        &self.composite
    }

    /// One pixel of the layers put together.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = y as usize * self.state.width as usize + x as usize;
        pixel_at(&showing(&self.state.layers), at)
    }

    /// Bring the picture on the canvas up to date and return it.
    pub fn texture(&mut self, ctx: &egui::Context, mixer: Option<&Mixer>) -> egui::TextureId {
        let (w, h) = (self.state.width, self.state.height);
        if let Some(mixer) = mixer {
            // The last picture was the processor's, so the GPU starts afresh.
            let dirty = self.dirty.take();
            let layers = &self.state.layers;
            if mixer.update(&mut self.mixed, (w, h), layers, self.channel_view, dirty) {
                self.texture = None;
                if let Some(r) = dirty {
                    grow(&mut self.wrap_dirty, r);
                }
                return self.mixed.as_ref().expect("updated").id();
            }
            self.dirty = dirty;
        }
        self.mixed = None;
        let full = self
            .texture
            .as_ref()
            .is_none_or(|t| t.size() != [w as usize, h as usize]);
        if full {
            self.dirty = Some((0, 0, w, h));
        }
        if let Some(r) = self.dirty.take().filter(|r| r.0 < r.2 && r.1 < r.3) {
            let (x0, y0, x1, y1) = r;
            self.composite();
            grow(&mut self.wrap_dirty, r);
            let img = self.display_region(x0, y0, x1, y1);
            let opts = TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                minification: egui::TextureFilter::Linear,
                ..TextureOptions::NEAREST
            };
            match (&mut self.texture, full) {
                (Some(t), false) => t.set_partial([x0 as usize, y0 as usize], img, opts),
                _ => self.texture = Some(ctx.load_texture("canvas", img, opts)),
            }
        }
        self.texture.as_ref().expect("made above").id()
    }

    /// The graphics memory its layers take.
    pub fn gpu_bytes(&self) -> u64 {
        self.mixed.as_ref().map_or(0, Mixed::bytes)
    }

    /// Give the graphics memory back until the image is shown again.
    pub fn leave_gpu(&mut self) {
        self.mixed = None;
    }

    /// Pixels changed since the last call (all of them with `full`), for the
    /// wrapped view. Call after [`Doc::texture`], with the same `mixer`.
    pub fn take_wrap_upload(
        &mut self,
        full: bool,
        mixer: Option<&Mixer>,
    ) -> Option<crate::wrap::gpu::CanvasUpload> {
        use crate::wrap::gpu::{CanvasPixels, CanvasUpload};
        let (w, h) = (self.state.width, self.state.height);
        let r = if full {
            self.wrap_dirty = None;
            (0, 0, w, h)
        } else {
            self.wrap_dirty.take()?
        };
        let (x0, y0, x1, y1) = (r.0.min(w), r.1.min(h), r.2.min(w), r.3.min(h));
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let upload = |pixels| CanvasUpload {
            key: self.key,
            size: [w, h],
            region: [x0, y0, x1 - x0, y1 - y0],
            pixels,
        };
        if let (Some(mixer), Some(m)) = (mixer, &self.mixed) {
            let job = mixer.straight(m, (x0, y0, x1, y1));
            return Some(upload(CanvasPixels::Layers(job)));
        }
        let src = self.composite.as_raw();
        let mut data = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
        for y in y0..y1 {
            let i = ((y * w + x0) * 4) as usize;
            data.extend_from_slice(&src[i..i + ((x1 - x0) * 4) as usize]);
        }
        Some(upload(CanvasPixels::Rgba(data)))
    }

    fn display_region(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> ColorImage {
        let (rw, rh) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let src = self.composite.as_raw();
        let w = self.composite.width() as usize;
        let view = self.channel_view;
        let mut pixels = vec![egui::Color32::TRANSPARENT; rw * rh];
        pixels
            .par_chunks_mut(rw.max(1))
            .enumerate()
            .for_each(|(row, out)| {
                let y = y0 as usize + row;
                let line = &src[(y * w + x0 as usize) * 4..(y * w + x1 as usize) * 4];
                for (o, p) in out.iter_mut().zip(line.chunks_exact(4)) {
                    *o = match view {
                        ChannelView::All => {
                            egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
                        }
                        ChannelView::Rgb => egui::Color32::from_rgb(p[0], p[1], p[2]),
                        v => egui::Color32::from_gray(p[v.channel().unwrap()]),
                    };
                }
            });
        ColorImage::new([rw, rh], pixels)
    }

    /// Selection outline segments in image coordinates, cached per selection.
    pub fn outline(&mut self) -> Arc<Vec<[(f32, f32); 2]>> {
        match &self.state.selection {
            None => Arc::new(Vec::new()),
            Some(m) => {
                let key = Arc::downgrade(m);
                if !self.outline.0.ptr_eq(&key) {
                    self.outline = (key, Arc::new(m.outline()));
                }
                self.outline.1.clone()
            }
        }
    }

    /// The box around what the Move Selected Pixels tool would move.
    pub fn lift_box(&mut self) -> Option<ShapeBox> {
        if let Some(l) = self.state.live_lift() {
            return Some(l.bx);
        }
        let (x0, y0, x1, y1) = match &self.state.selection {
            None => (0, 0, self.state.width, self.state.height),
            Some(m) => match &self.bounds {
                Some((of, b)) if Arc::ptr_eq(of, m) => (*b)?,
                _ => {
                    let b = m.bounds();
                    self.bounds = Some((m.clone(), b));
                    b?
                }
            },
        };
        Some(ShapeBox::from_corners(
            (x0 as f32, y0 as f32),
            (x1 as f32, y1 as f32),
        ))
    }

    /// Refresh tab and layer thumbnails (after a change has been committed).
    pub fn update_thumbs(&mut self, ctx: &egui::Context) {
        if !self.thumbs_dirty {
            return;
        }
        self.thumbs_dirty = false;
        let make = |(w, h): (u32, u32), size: u32, at: &(dyn Fn(usize) -> [u8; 4] + Sync)| {
            let s = size as f32 / w.max(h) as f32;
            let (tw, th) = (
                ((w as f32 * s) as u32).max(1),
                ((h as f32 * s) as u32).max(1),
            );
            shrunk((w, h), tw, th, at)
        };
        // Only the pixels it is made from are worked out, not the whole image.
        let layers = showing(&self.state.layers);
        let size = (self.state.width, self.state.height);
        let img = make(size, 48, &|i| pixel_at(&layers, i));
        match &mut self.thumb {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.thumb = Some(ctx.load_texture("tab-thumb", img, TextureOptions::LINEAR)),
        }
        // Most changes touch one layer; the others keep their thumbnails.
        let old: Vec<_> = std::mem::take(&mut self.layer_thumbs_of)
            .into_iter()
            .zip(std::mem::take(&mut self.layer_thumbs))
            .collect();
        for l in &self.state.layers {
            let of = Arc::downgrade(&l.pixels);
            let kept = old.iter().find(|(o, _)| o.ptr_eq(&of));
            self.layer_thumbs.push(match kept {
                Some((_, t)) => t.clone(),
                None => {
                    let img = make(l.pixels.dimensions(), 40, &|i| px(&l.pixels, i));
                    ctx.load_texture("layer-thumb", img, TextureOptions::LINEAR)
                }
            });
            self.layer_thumbs_of.push(of);
        }
    }

    pub fn image_to_screen(&self, canvas_min: egui::Pos2, p: (f32, f32)) -> egui::Pos2 {
        canvas_min + self.view.offset + Vec2::new(p.0, p.1) * self.view.zoom
    }

    pub fn screen_to_image(&self, canvas_min: egui::Pos2, p: egui::Pos2) -> (f32, f32) {
        let v = (p - canvas_min - self.view.offset) / self.view.zoom;
        (v.x, v.y)
    }

    pub fn fit(&mut self, area: Vec2) {
        let (w, h) = self.view.fit_size.unwrap_or((self.state.width, self.state.height));
        let (w, h) = (w as f32, h as f32);
        // Room for the handles around it.
        let edge = if self.view.fit_size.is_some() { 90.0 } else { 20.0 };
        let z = ((area.x - edge) / w)
            .min((area.y - edge) / h)
            .min(1.0)
            .max(0.01);
        self.view.zoom = z;
        self.view.offset = (area - Vec2::new(w, h) * z) / 2.0;
        self.view.needs_fit = self.view.needs_fit.saturating_sub(1);
        if self.view.needs_fit == 0 {
            self.view.fit_size = None;
        }
    }

    /// Zoom to `z`, keeping the image point under `anchor` (canvas-relative) still.
    pub fn zoom_to(&mut self, z: f32, anchor: Vec2) {
        let z = z.clamp(0.01, 64.0);
        let k = z / self.view.zoom;
        self.view.offset = anchor - (anchor - self.view.offset) * k;
        self.view.zoom = z;
    }
}

/// The `i`th pixel of `img`.
fn px(img: &RgbaImage, i: usize) -> [u8; 4] {
    let p = &img.as_raw()[i * 4..i * 4 + 4];
    [p[0], p[1], p[2], p[3]]
}

/// An image of `w` × `h` shrunk to `tw` × `th`; `at_px` gives its `i`th pixel. Each pixel is the average of the ones it stands for,
/// or of up to 16 × 16 of them spread evenly when it stands for more.
fn shrunk(
    (w, h): (u32, u32),
    tw: u32,
    th: u32,
    at_px: &(dyn Fn(usize) -> [u8; 4] + Sync),
) -> ColorImage {
    let span = |i: u32, small: u32, big: u32| {
        let at = |i: u32| (i as u64 * big as u64 / small as u64) as u32;
        let from = at(i).min(big.saturating_sub(1));
        let to = at(i + 1).clamp(from + 1, big.max(1));
        (from..to).step_by(((to - from) / 16).max(1) as usize)
    };
    let pixels = (0..th * tw)
        .into_par_iter()
        .map(|i| {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for y in span(i / tw, th, h) {
                for x in span(i % tw, tw, w) {
                    let p = at_px(y as usize * w as usize + x as usize);
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += v as u32;
                    }
                    n += 1;
                }
            }
            let [r, g, b, a] = sum.map(|s| ((s + n / 2) / n) as u8);
            egui::Color32::from_rgba_unmultiplied(r, g, b, a)
        })
        .collect();
    ColorImage::new([tw as usize, th as usize], pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_average_what_they_stand_for() {
        // Left half black, right half white, at sizes that don't divide evenly.
        for (w, h, tw, th) in [(100, 40, 4, 2), (4097, 33, 40, 1), (3, 3, 2, 2), (2, 2, 4, 4)] {
            let img = RgbaImage::from_fn(w, h, |x, _| {
                let v = if x < w / 2 { 0 } else { 255 };
                image::Rgba([v, v, v, 255])
            });
            let t = shrunk((w, h), tw, th, &|i| px(&img, i));
            assert_eq!(t.size, [tw as usize, th as usize]);
            assert_eq!(t.pixels[0], egui::Color32::BLACK, "{w}x{h}");
            assert_eq!(*t.pixels.last().unwrap(), egui::Color32::WHITE, "{w}x{h}");
        }
        let grey = RgbaImage::from_fn(8, 8, |x, y| {
            let v = if (x + y) % 2 == 0 { 0 } else { 200 };
            image::Rgba([v, v, v, 255])
        });
        assert_eq!(shrunk((8, 8), 1, 1, &|i| px(&grey, i)).pixels, [egui::Color32::from_gray(100)]);
    }
}

pub const ZOOM_STEPS: [f32; 24] = [
    0.02, 0.03, 0.05, 0.0625, 0.0833, 0.125, 0.1667, 0.25, 0.3333, 0.5, 0.6667, 1.0, 1.5, 2.0, 3.0,
    4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 24.0, 32.0,
];

pub fn zoom_step(z: f32, up: bool) -> f32 {
    if up {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > z * 1.001)
            .unwrap_or(64.0)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < z * 0.999)
            .unwrap_or(0.01)
    }
}
