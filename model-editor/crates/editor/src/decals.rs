//! Decals: put an image anywhere on the open model as a thin mesh that takes the
//! shape of the surface behind it.
//!
//! [`DecalTool`] is both halves: the panel on the right (the model's decals, and
//! the settings of the one being placed) and the handles drawn over the 3D
//! preview. Drag the decal to move it over the model, a corner to scale it, the
//! round handle to turn it. Dragging anywhere else still turns the model.
//!
//! The image can be a sheet with many decals on it: each decal shows one part, picked
//! in [`crate::decal_sheet`].
//!
//! A decal can also be a raised plate: a nameplate, a depot plaque or a badge, made
//! from an image or from text ([`crate::nameplate`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use tpf3_formats::decal::art::Art;
use tpf3_formats::decal::files::{self, Saved};
use tpf3_formats::decal::geom::{self, Frame, Tri, V3};
use tpf3_formats::decal::plate::{self, Finish, Plate, Raised, Shape};
use tpf3_formats::decal::sheet::Area;
use tpf3_formats::decal::{test_sheet, Decal, Fit, Lettering, Outline};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::scene::{self, ModelLocation};
use tpf3_formats::texture::Rgba;
use tpf3_formats::workspace::Workspace;

use crate::decal_sheet::{SheetEvent, SheetWindow};
use crate::tool_icons::{form_row, numbers};
use crate::{nameplate, theme};

/// Longest side of the picture the preview shows while placing.
const PREVIEW_SIDE: u32 = 2048;
/// How many decal sheets are remembered.
const SHEETS_KEPT: usize = 8;
/// A decal's smallest and largest side in metres.
const SIDES: std::ops::RangeInclusive<f32> = 0.02..=40.0;

pub enum DecalEvent {
    None,
    Close,
    /// Write these files; the text says what was done.
    Write(String, files::Changes),
}

/// What the renderer needs to draw the decal being placed.
#[derive(Clone)]
pub struct Drawn {
    /// Position, normal, uv per vertex.
    pub verts: Arc<Vec<f32>>,
    /// The node each run of vertices lies on (so it moves with doors), and its length.
    pub runs: Arc<Vec<(usize, usize)>>,
    pub picture: Arc<Rgba>,
    /// Metal, gloss and AO of a raised plate, which is drawn as a solid.
    /// `None` for a flat picture.
    pub finish: Option<Arc<Rgba>>,
    /// How shiny a flat picture is.
    pub gloss: f32,
    /// Changes whenever a picture does.
    pub picture_id: u64,
}

/// What happens once the decal in hand is written.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Back to the list.
    Done,
    /// It stays in hand, for a copy at the next spot.
    Again,
    /// A second one beside it.
    Beside,
}

/// How a saved decal is taken in hand.
#[derive(Clone, Copy, PartialEq)]
enum Take {
    Change,
    /// A new one like it, beside it.
    Duplicate,
    /// A new one like it, in the middle of the view.
    CopyHere,
}

struct Editing {
    decal: Decal,
    /// The decal this replaces, when an existing one is being changed.
    old: Option<Saved>,
    art: Art,
    picture: Arc<Rgba>,
    picture_id: u64,
    finish: Option<Arc<Rgba>>,
    /// The mirroring and plate `picture` and `finish` were made with.
    pictured: Option<(bool, Option<Plate>)>,
    /// A plate's outlines, and what they were traced for.
    shape: Option<(ShapeKey, Shape)>,
    /// Letter size as a share of the picture's height, for a plate made from text.
    letter_share: f32,
    /// The decal the vertices below were made for.
    pressed: Option<Decal>,
    verts: Arc<Vec<f32>>,
    runs: Arc<Vec<(usize, usize)>>,
    /// A new decal waiting to be put where the camera looks.
    unplaced: bool,
    /// Waiting to be put beside where it is now.
    beside: bool,
    /// The saved one this is a copy of.
    copied: Option<Decal>,
    /// It was saved from here, and this is the next one.
    went_on: bool,
    keep_shape: bool,
}

impl Editing {
    /// Show another picture.
    fn set_art(&mut self, art: Art) {
        if let Some(p) = &mut self.decal.plate {
            let new = Plate::for_art(&art);
            (p.raised, p.level) = (new.raised, new.level);
        }
        self.art = art;
        self.pictured = None;
        self.pressed = None;
    }

    /// Whether a saved one like it is in the same place already.
    fn over_its_copy(&self) -> bool {
        let same = |o: &Decal| {
            let place = |d: &Decal| (d.center, d.normal, d.angle, d.width, d.height);
            place(o) == place(&self.decal)
        };
        self.copied.as_ref().is_some_and(same) || self.old.as_ref().is_some_and(|o| same(&o.decal))
    }
}

/// `name` with a number behind it that none of `used` has.
fn next_name<'a>(name: &str, used: impl Iterator<Item = &'a str>) -> String {
    let digits = |c: char| c.is_ascii_digit();
    let base = match name.trim_end_matches(digits) {
        b if b.len() < name.len() && b.trim_end().len() < b.len() => b.trim_end(),
        _ => name.trim_end(),
    };
    let used: HashSet<&str> = used.collect();
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !used.contains(n.as_str()))
        .unwrap_or_default()
}

/// The first free spot beside a decal with surface to lie on: to its right, else to
/// its left, under it or over it, else further along. The middle and the way it faces.
fn beside(tris: &[Tri], d: &Decal, taken: &[V3], square: bool) -> Option<(V3, V3)> {
    let f = d.frames()[0];
    let gap = d.width.min(d.height) * 0.1;
    let (right, up) = (d.width + gap, d.height + gap);
    (1..=4)
        .flat_map(|k| [(k, 0), (-k, 0), (0, -k), (0, k)])
        .find_map(|(x, y)| {
            let by = geom::add(
                geom::scale(f.right, x as f32 * right),
                geom::scale(f.up, y as f32 * up),
            );
            let out = geom::scale(f.normal, d.reach);
            let from = geom::add(geom::add(d.center, by), out);
            let (away, i) = geom::pick(tris, from, geom::scale(f.normal, -1.0))?;
            if away > d.reach * 2.0 {
                return None;
            }
            let p = geom::sub(from, geom::scale(f.normal, away));
            let on = |o: &V3| {
                let by = geom::sub(*o, p);
                geom::dot(by, f.right).abs() < d.width * 0.9
                    && geom::dot(by, f.up).abs() < d.height * 0.9
                    && geom::dot(by, f.normal).abs() < d.reach
            };
            if taken.iter().any(on) {
                return None;
            }
            let n = tris[i].face;
            let n = geom::scale(n, geom::dot(n, f.normal).signum());
            Some((p, if square { geom::square_to_side(n) } else { n }))
        })
}

/// The size a picture starts at: a metre and a half long, but no taller than a metre.
fn first_size(art: &Art) -> (f32, f32) {
    let width = 1.5f32.min(art.aspect());
    (width, width / art.aspect())
}

/// The size of `art` at the scale that decal `d` shows `other` in.
fn size_like(art: &Art, other: &Art, d: &Decal) -> (f32, f32) {
    let (w, h) = art.image.dimensions();
    let (ow, oh) = other.image.dimensions();
    let w = w as f32 * d.width / ow as f32;
    let h = h as f32 * d.height / oh as f32;
    let k = 1f32
        .max(SIDES.start() / w.min(h))
        .min(SIDES.end() / w.max(h));
    (w * k, h * k)
}

/// The sheets to list in the panel.
fn offered(recent: &[PathBuf], saved: &[Saved]) -> Vec<PathBuf> {
    let used = saved.iter().filter(|s| s.decal.area.is_some());
    let mut out: Vec<PathBuf> = Vec::new();
    for p in used.map(|s| &s.decal.image).chain(recent) {
        if !out.contains(p) && p.is_file() {
            out.push(p.clone());
        }
    }
    out
}

/// What a plate's outlines depend on besides the picture: its mirroring, which parts
/// stand out and from what level, how closely they're followed, and the proportions.
/// Not the size: they scale along.
type ShapeKey = (bool, Raised, u32, u32, i32);

fn shape_key(d: &Decal, p: &Plate) -> ShapeKey {
    let aspect = (d.width / d.height).ln() * 200.0;
    let level = (p.level * 1000.0).round() as u32;
    let fidelity = (p.fidelity * 100.0).round() as u32;
    (d.mirror, p.raised, level, fidelity, aspect.round() as i32)
}

/// The model's triangles for one LOD, read in the background.
struct Surface {
    lod: usize,
    hidden: HashSet<String>,
    tris: Arc<Vec<Tri>>,
}

#[derive(Clone, Copy)]
enum Drag {
    /// From the point under the pointer to the decal's middle.
    Move(V3),
    /// Pointer distance from the middle at the start, and the size then.
    Scale(f32, f32, f32),
    /// Pointer angle at the start, and the decal's angle then (degrees).
    Turn(f32, f32),
}

pub struct DecalTool {
    ws: Workspace,
    model: ModelLocation,
    mdl: Mdl,
    saved: Vec<Saved>,
    editing: Option<Editing>,
    surface: Option<Surface>,
    loading: Option<(usize, HashSet<String>, Receiver<Vec<Tri>>)>,
    saving: Option<Receiver<Result<files::Plan, String>>>,
    /// `saving` is a test sheet, not the decal itself.
    testing: bool,
    then: Then,
    drag: Option<Drag>,
    /// Face straight sideways (or up, or along) on nearly flat surfaces.
    square: bool,
    message: Option<(bool, String)>,
    next_picture: u64,
    /// The open decal sheet. It stays open after a save, for the next decal.
    sheet: Option<SheetWindow>,
    /// Sheets opened lately, newest first. The app keeps them in its settings.
    pub sheets: Vec<PathBuf>,
    /// The ones offered in the panel: those and the sheets this model's decals are
    /// from, as far as their files are still there.
    offered: Vec<PathBuf>,
}

impl DecalTool {
    pub fn new(ws: Workspace, file: &Path, mdl: Mdl, sheets: Vec<PathBuf>) -> Self {
        let model = ModelLocation::find(&ws, file);
        let saved = files::list(&ws, &model, &mdl);
        let offered = offered(&sheets, &saved);
        DecalTool {
            ws,
            model,
            mdl,
            saved,
            editing: None,
            surface: None,
            loading: None,
            saving: None,
            testing: false,
            then: Then::Done,
            drag: None,
            square: true,
            message: None,
            next_picture: 1,
            sheet: None,
            sheets,
            offered,
        }
    }

    pub fn file(&self) -> &Path {
        &self.model.file
    }

    /// The model changed on disk (a save, an undo, another edit).
    pub fn refresh(&mut self, ws: Workspace, mdl: Mdl) {
        let file = self.model.file.clone();
        self.model = ModelLocation::find(&ws, &file);
        self.saved = files::list(&ws, &self.model, &mdl);
        self.offered = offered(&self.sheets, &self.saved);
        self.ws = ws;
        self.mdl = mdl;
        self.surface = None;
        self.loading = None;
        // The decal being changed may be gone (undo): then it's a new one.
        if let Some(e) = &mut self.editing {
            if let Some(o) = &e.old {
                e.old = self
                    .saved
                    .iter()
                    .find(|s| s.material == o.material)
                    .cloned();
            }
        }
    }

    /// The files were written: back to the list, or on to the next copy.
    pub fn written(&mut self) {
        self.drag = None;
        match std::mem::replace(&mut self.then, Then::Done) {
            Then::Done => self.editing = None,
            then => {
                self.next_copy(then == Then::Beside, true);
                if let Some(e) = &mut self.editing {
                    e.went_on = true;
                }
            }
        }
    }

    /// From now on the decal in hand is another one like it. `saved`: it was just
    /// written, so its name is taken.
    fn next_copy(&mut self, beside: bool, saved: bool) {
        let Some(e) = &mut self.editing else { return };
        let used = self.saved.iter().map(|s| s.decal.name.as_str());
        e.copied = Some(e.decal.clone());
        if saved || used.clone().any(|n| n == e.decal.name) {
            e.decal.name = next_name(&e.decal.name, used.chain([e.decal.name.as_str()]));
        }
        e.old = None;
        e.beside = beside;
    }

    pub fn fail(&mut self, e: String) {
        self.then = Then::Done;
        self.message = Some((false, e));
    }

    /// Meshes the preview leaves out because the decal is being changed.
    pub fn replaced_meshes(&self) -> &[String] {
        self.editing
            .as_ref()
            .and_then(|e| e.old.as_ref())
            .map_or(&[], |s| &s.meshes)
    }

    /// Start a new decal from an image file.
    pub fn start(&mut self, image: &Path) {
        crashlog::action(format!("decal: image {}", image.display()));
        self.message = None;
        let art = match Art::load(image, None) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't use that image: {e}")),
        };
        let (width, height) = first_size(&art);
        let decal = Decal {
            name: image
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "decal".into()),
            image: image.to_path_buf(),
            width,
            height,
            ..Default::default()
        };
        self.edit(decal, art, None);
    }

    /// Open a decal sheet to pick from.
    pub fn open_sheet(&mut self, image: &Path) {
        crashlog::action(format!("decal: sheet {}", image.display()));
        match SheetWindow::open(image) {
            Ok(s) => {
                self.message = None;
                self.sheet = Some(s);
                self.sheets.retain(|p| p != image);
                self.sheets.insert(0, image.to_path_buf());
                self.sheets.truncate(SHEETS_KEPT);
                self.offered = offered(&self.sheets, &self.saved);
            }
            Err(e) => self.fail(format!("Can't open that sheet: {e}.")),
        }
    }

    /// The sheet's window, and what is picked there.
    fn show_sheet(&mut self, ctx: &egui::Context) {
        // Only for the decal that uses it.
        let placing = self.editing.as_ref().map(|e| &e.decal);
        let other =
            |s: &SheetWindow| placing.is_some_and(|d| d.lettering.is_some() || d.image != s.path);
        if self.sheet.as_ref().is_some_and(other) {
            self.sheet = None;
        }
        let Some(s) = &mut self.sheet else { return };
        match s.show(ctx, placing.and_then(|d| d.area), placing.is_some()) {
            SheetEvent::None => {}
            SheetEvent::Close => self.sheet = None,
            SheetEvent::Pick(_) if self.saving.is_some() => {}
            SheetEvent::Pick(area) => self.pick(area),
        }
    }

    /// Show this part of the open sheet: on the decal being placed, or on a new one.
    fn pick(&mut self, area: Option<Area>) {
        let Some(s) = &self.sheet else { return };
        let get = |area: Option<Area>| match area {
            Some(a) => Art::from_sheet(&s.image, a),
            None => Art::new(s.image.clone()),
        };
        let art = match get(area) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't use that part: {e}.")),
        };
        self.message = None;
        if let Some(e) = &mut self.editing {
            let size = match (e.decal.area, area) {
                (Some(_), Some(_)) => size_like(&art, &e.art, &e.decal),
                _ => first_size(&art),
            };
            (e.decal.width, e.decal.height) = size;
            e.decal.area = area;
            e.set_art(art);
            return;
        }
        // As big as the last one from this sheet, so the figures of a number match.
        let last = self
            .saved
            .iter()
            .rev()
            .map(|s| &s.decal)
            .find(|d| d.image == s.path && d.area.is_some())
            .filter(|_| area.is_some());
        let size = last
            .and_then(|d| Some(size_like(&art, &get(d.area).ok()?, d)))
            .unwrap_or_else(|| first_size(&art));
        let base = s.path.file_stem().unwrap_or_default().to_string_lossy();
        let name = (1..)
            .map(|i| format!("{base} {i}"))
            .find(|n| self.saved.iter().all(|s| s.decal.name != *n))
            .unwrap_or_default();
        let decal = Decal {
            name,
            image: s.path.clone(),
            area,
            width: size.0,
            height: size.1,
            ..Default::default()
        };
        self.edit(decal, art, None);
    }

    /// Start a nameplate with this text.
    pub fn start_nameplate(&mut self, text: &str) {
        crashlog::action("decal: nameplate");
        self.message = None;
        let lettering = Lettering {
            text: text.into(),
            font: nameplate::fonts().default_name().into(),
            ..Default::default()
        };
        let (art, share) = match nameplate::draw(&lettering) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't draw the nameplate: {e}.")),
        };
        // Letters 15 cm big.
        let height = 0.15 / share;
        let decal = Decal {
            name: "nameplate".into(),
            width: height * art.aspect(),
            height,
            plate: Some(Plate::default()),
            lettering: Some(lettering),
            ..Default::default()
        };
        self.edit(decal, art, None);
        if let Some(e) = &mut self.editing {
            e.letter_share = share;
        }
    }

    /// Draw a nameplate's picture again after its text or colours changed. The
    /// letters keep their size on the model.
    fn redraw_lettering(&mut self) {
        let Some(e) = &mut self.editing else { return };
        let Some(l) = &e.decal.lettering else { return };
        match nameplate::draw(l) {
            Ok((art, share)) => {
                let letter = e.decal.height * e.letter_share;
                let stretch = e.decal.width / e.decal.height / e.art.aspect();
                e.decal.height = (letter / share).clamp(0.02, 40.0);
                e.decal.width = (e.decal.height * art.aspect() * stretch).clamp(0.02, 40.0);
                e.letter_share = share;
                e.art = art;
                e.pictured = None;
                e.pressed = None;
                self.message = None;
            }
            Err(err) => self.fail(format!("Can't draw the nameplate: {err}.")),
        }
    }

    /// Swap the image of the decal being placed, keeping its place and width.
    fn swap_image(&mut self, image: &Path) {
        let art = match Art::load(image, None) {
            Ok(a) => a,
            Err(e) => return self.fail(format!("Can't use that image: {e}")),
        };
        self.message = None;
        let Some(e) = &mut self.editing else { return };
        e.decal.height = e.decal.width / art.aspect();
        e.decal.image = image.to_path_buf();
        e.decal.lettering = None;
        let was_part = e.decal.area.take().is_some();
        e.set_art(art);
        if was_part {
            // Another sheet, most likely.
            self.open_sheet(image);
        }
    }

    /// Take a decal that's already on the model in hand, to change it or for a new one
    /// like it.
    fn take(&mut self, s: Saved, how: Take) {
        self.change(s);
        if how == Take::Change {
            return;
        }
        crashlog::action(match how {
            Take::Duplicate => "decal: duplicate",
            _ => "decal: copy here",
        });
        self.next_copy(how == Take::Duplicate, false);
        if let Some(e) = &mut self.editing {
            e.unplaced = how == Take::CopyHere;
        }
    }

    /// Change a decal that's already on the model.
    fn change(&mut self, s: Saved) {
        // The original picture, or if that's gone, the texture made from it.
        let mut decal = s.decal.clone();
        if let Some(l) = &decal.lettering {
            match nameplate::draw(l) {
                Ok((art, share)) => {
                    let missing = !nameplate::fonts().names.contains(&l.font);
                    let font = l.font.clone();
                    self.message = None;
                    self.edit(decal, art, Some(s));
                    if let Some(e) = &mut self.editing {
                        e.letter_share = share;
                    }
                    if missing {
                        self.fail(format!("The font \"{font}\" isn't on this computer, so another one is shown. Cancel to keep the plate as it is."));
                    }
                }
                Err(e) => self.fail(format!("Can't draw this nameplate: {e}.")),
            }
            return;
        }
        let art: Result<Art, String> = Art::load(&decal.image, decal.area).or_else(|first| {
            if decal.plate.is_some() {
                // The texture of a plate doesn't keep its outline.
                return Err(first);
            }
            let stem = s.mtl_file.file_stem().unwrap_or_default().to_string_lossy();
            let tex = s.mtl_file.with_file_name(format!("tex/{stem}_alb.dds"));
            let mut a = Art::load(&tex, None).map_err(|_| first)?;
            // That one was mirrored and turned over when it was written.
            a.turn_over(decal.mirror, decal.flip_v);
            decal.image = tex;
            decal.area = None;
            Ok(a)
        });
        match art {
            Ok(a) => {
                self.message = None;
                self.edit(decal, a, Some(s));
            }
            Err(e) => self.fail(format!("Can't read this decal's image: {e}")),
        }
    }

    fn edit(&mut self, decal: Decal, art: Art, old: Option<Saved>) {
        self.editing = Some(Editing {
            picture: Arc::new(Rgba {
                width: 1,
                height: 1,
                pixels: vec![0; 4],
            }),
            picture_id: 0,
            finish: None,
            pictured: None,
            shape: None,
            letter_share: 1.0,
            art,
            unplaced: old.is_none(),
            beside: false,
            copied: None,
            went_on: false,
            old,
            decal,
            pressed: None,
            verts: Default::default(),
            runs: Default::default(),
            keep_shape: true,
        });
        self.drag = None;
    }

    /// Keep the surface and the pressed mesh up to date with the settings.
    fn update(&mut self, ctx: &egui::Context, lod: usize, hidden: &HashSet<String>) {
        if self.editing.is_none() {
            return;
        }
        if let Some((l, h, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(tris) => {
                    self.surface = Some(Surface {
                        lod: *l,
                        hidden: h.clone(),
                        tris: Arc::new(tris),
                    });
                    self.loading = None;
                    if let Some(e) = &mut self.editing {
                        e.pressed = None;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.surface = Some(Surface {
                        lod,
                        hidden: hidden.clone(),
                        tris: Default::default(),
                    });
                    self.fail("Reading the model's surface failed; see the crash log.".into());
                }
            }
        }
        let current = self
            .surface
            .as_ref()
            .is_some_and(|s| s.lod == lod && s.hidden == *hidden);
        if !current && self.loading.is_none() {
            let (tx, rx) = mpsc::channel();
            let (ws, model, mdl) = (self.ws.clone(), self.model.clone(), self.mdl.clone());
            let mut skip = hidden.clone();
            skip.extend(self.saved.iter().flat_map(|s| s.meshes.clone()));
            skip.extend(test_sheet::meshes(&self.mdl));
            std::thread::spawn(move || {
                let (tris, problems) = files::surface(&ws, &model, &mdl, lod, &skip);
                for p in problems {
                    crashlog::action(format!("decal surface: {p}"));
                }
                let _ = tx.send(tris);
            });
            self.loading = Some((lod, hidden.clone(), rx));
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let (Some(e), Some(s)) = (&mut self.editing, &self.surface) else {
            return;
        };
        if std::mem::take(&mut e.beside) {
            let taken: Vec<V3> = self.saved.iter().map(|s| s.decal.center).collect();
            match beside(&s.tris, &e.decal, &taken, self.square) {
                Some(to) => (e.decal.center, e.decal.normal) = to,
                None => {
                    let m = "There's no room beside it. Drag it to where you want it.";
                    self.message = Some((true, m.into()));
                }
            }
        }
        let pictured = e.pictured.as_ref();
        if pictured.is_none_or(|(m, p)| *m != e.decal.mirror || *p != e.decal.plate) {
            let mirror = e.decal.mirror;
            if pictured.is_none_or(|(m, _)| *m != mirror) {
                e.picture = rgba(e.art.texture(mirror, PREVIEW_SIDE));
                e.shape = None;
            }
            let plate = e.decal.plate.as_ref();
            e.finish = plate.map(|p| rgba(e.art.plate_finish(p, mirror, 256, 256)));
            e.pictured = Some((mirror, e.decal.plate.clone()));
            e.picture_id = self.next_picture;
            self.next_picture += 1;
        }
        if !e.unplaced && e.pressed.as_ref() != Some(&e.decal) {
            let cover = e.art.cover_for(e.decal.mirror);
            let mut v = Vec::new();
            let mut runs = Vec::new();
            if let Some(p) = &e.decal.plate {
                let key = shape_key(&e.decal, p);
                if e.shape.as_ref().is_none_or(|(k, _)| *k != key) {
                    let [near, _] = plate::shapes(&e.art, p, &e.decal);
                    e.shape = Some((key, near));
                }
            }
            for f in e.decal.frames() {
                let pieces = match (&e.decal.plate, &e.shape) {
                    (Some(p), Some((_, shape))) => {
                        plate::press(&s.tris, &e.decal, p, &f, shape, &cover)
                            .into_iter()
                            .collect()
                    }
                    _ => geom::press(&s.tris, &e.decal, &f, &cover),
                };
                for p in pieces {
                    for i in 0..p.positions.len() {
                        v.extend(p.positions[i]);
                        v.extend(p.normals[i]);
                        v.extend(p.uvs[i]);
                    }
                    runs.push((p.node, p.positions.len()));
                }
            }
            e.verts = Arc::new(v);
            e.runs = Arc::new(runs);
            e.pressed = Some(e.decal.clone());
        }
    }

    /// The decal being placed, for the renderer.
    pub fn drawn(&self) -> Option<Drawn> {
        let e = self.editing.as_ref().filter(|e| !e.verts.is_empty())?;
        Some(Drawn {
            verts: e.verts.clone(),
            runs: e.runs.clone(),
            picture: e.picture.clone(),
            finish: e.finish.clone(),
            gloss: e.decal.gloss,
            picture_id: e.picture_id,
        })
    }

    /// Handle the mouse over the preview, before the camera does. True when the
    /// decal is using the drag, so the model shouldn't turn.
    pub fn interact(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        view: &View,
        lod: usize,
        hidden: &HashSet<String>,
        animated: bool,
    ) -> bool {
        self.update(ctx, lod, hidden);
        // The surface is known at rest only, so doors have to be shut to move a decal.
        if animated && self.editing.as_ref().is_some_and(|e| !e.unplaced) {
            self.drag = None;
            return false;
        }
        let square = self.square;
        let (Some(e), Some(s)) = (&mut self.editing, &self.surface) else {
            return false;
        };
        let hit = |at: Pos2| -> Option<(V3, V3)> {
            let (from, dir) = view.ray(at)?;
            let (d, i) = geom::pick(&s.tris, from, dir)?;
            // The side that's being looked at.
            let n = s.tris[i].face;
            let n = if geom::dot(n, dir) > 0.0 {
                geom::scale(n, -1.0)
            } else {
                n
            };
            let n = if square { geom::square_to_side(n) } else { n };
            Some((geom::add(from, geom::scale(dir, d)), n))
        };
        if e.unplaced {
            if let Some((p, n)) = hit(view.visible.center()) {
                (e.decal.center, e.decal.normal) = (p, n);
                e.unplaced = false;
                ctx.request_repaint();
            }
        }
        let frame = e.decal.frames()[0];
        let handles = Handles::new(&frame, view);
        let ptr = response.hover_pos().or(response.interact_pointer_pos());
        if response.drag_started_by(egui::PointerButton::Primary) {
            // Where the button went down, not where the drag was noticed.
            let at = ctx.input(|i| i.pointer.press_origin()).or(ptr);
            self.drag = at.zip(handles.as_ref()).and_then(|(at, h)| match h.at(at) {
                Some(Grab::Corner) => Some(Drag::Scale(
                    at.distance(h.middle).max(4.0),
                    e.decal.width,
                    e.decal.height,
                )),
                Some(Grab::Turn) => Some(Drag::Turn(h.angle(at), e.decal.angle)),
                Some(Grab::Body) => {
                    let (p, _) = hit(at)?;
                    let off = geom::sub(e.decal.center, p);
                    // Only along the surface: the depth comes from the model.
                    let n = e.decal.normal;
                    Some(Drag::Move(geom::sub(
                        off,
                        geom::scale(n, geom::dot(off, n)),
                    )))
                }
                None => None,
            });
        }
        if let (Some(d), Some(at), Some(h)) = (self.drag, response.interact_pointer_pos(), &handles)
        {
            match d {
                Drag::Move(off) => {
                    if let Some((p, n)) = hit(at) {
                        let turned = geom::dot(n, e.decal.normal) < 0.9;
                        // Round a corner the old offset means nothing.
                        let off = if turned { [0.0; 3] } else { off };
                        if turned {
                            self.drag = Some(Drag::Move(off));
                        }
                        e.decal.center = geom::add(p, off);
                        e.decal.normal = n;
                    }
                }
                Drag::Scale(from, w, hgt) => {
                    let k = (at.distance(h.middle) / from).clamp(0.01, 100.0);
                    let k = k.clamp(0.02 / w.min(hgt), 40.0 / w.max(hgt));
                    (e.decal.width, e.decal.height) = (w * k, hgt * k);
                }
                Drag::Turn(from, angle) => {
                    let mut a = angle + (h.angle(at) - from);
                    // Snap to the nearest 15° with Shift, and to level when close.
                    if ctx.input(|i| i.modifiers.shift) {
                        a = (a / 15.0).round() * 15.0;
                    } else if ((a / 90.0).round() * 90.0 - a).abs() < 2.0 {
                        a = (a / 90.0).round() * 90.0;
                    }
                    e.decal.angle = (a + 180.0).rem_euclid(360.0) - 180.0;
                }
            }
        }
        let busy = self.drag.is_some();
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.clicked() {
            // No handles: part of the decal is behind the camera.
            if let Some(at) = response.interact_pointer_pos() {
                if handles.as_ref().is_none_or(|h| h.at(at).is_none()) {
                    if let Some((p, n)) = hit(at) {
                        (e.decal.center, e.decal.normal) = (p, n);
                    }
                }
            }
        }
        if let (Some(at), Some(h)) = (ptr, &handles) {
            let icon = match (self.drag, h.at(at)) {
                (Some(Drag::Move(_)), _) => Some(egui::CursorIcon::Grabbing),
                (Some(Drag::Scale(..)), _) | (None, Some(Grab::Corner)) => {
                    Some(egui::CursorIcon::ResizeNwSe)
                }
                (Some(Drag::Turn(..)), _) | (None, Some(Grab::Turn)) => {
                    Some(egui::CursorIcon::Alias)
                }
                (None, Some(Grab::Body)) => Some(egui::CursorIcon::Grab),
                _ => None,
            };
            if let Some(i) = icon {
                ctx.set_cursor_icon(i);
            }
        }
        // Show this frame's change straight away.
        self.update(ctx, lod, hidden);
        busy
    }

    /// The outline and handles, over the preview.
    pub fn paint_handles(&self, ui: &egui::Ui, view: &View, animated: bool) {
        let Some(e) = self.editing.as_ref().filter(|e| !e.unplaced) else {
            return;
        };
        if animated {
            hint(
                ui,
                view,
                "Set Animation to None (at rest) to move the decal",
            );
            return;
        }
        let painter = ui.painter().with_clip_rect(view.rect);
        let accent = theme::p().accent;
        for (i, f) in e.decal.frames().iter().enumerate() {
            let Some(h) = Handles::new(f, view) else {
                continue;
            };
            let col = if i == 0 {
                accent
            } else {
                accent.gamma_multiply(0.45)
            };
            let mut line = h.corners.to_vec();
            line.push(h.corners[0]);
            painter.add(egui::Shape::line(line, Stroke::new(1.5, col)));
            if i > 0 || !h.facing {
                continue;
            }
            painter.line_segment([h.top, h.turn], Stroke::new(1.5, col));
            painter.circle(h.turn, 6.0, theme::p().viewport, Stroke::new(2.0, col));
            for c in h.corners {
                let r = Rect::from_center_size(c, egui::vec2(9.0, 9.0));
                painter.rect(
                    r,
                    0.0,
                    col,
                    Stroke::new(1.0, Color32::BLACK),
                    egui::StrokeKind::Outside,
                );
            }
        }
        let behind = Handles::new(&e.decal.frames()[0], view).is_some_and(|h| !h.facing);
        let text = if self.surface.is_none() {
            "Reading the model's surface…"
        } else if e.verts.is_empty() {
            "No surface behind the decal here. Click the model to put it there."
        } else if behind {
            "The decal is on the far side. Turn the model to it, or click the model to bring it here."
        } else {
            "Drag to move · corner to scale · round handle to turn · click the model to put it there"
        };
        hint(ui, view, text);
    }

    /// The panel.
    pub fn show(&mut self, ui: &mut egui::Ui, hidden: &HashSet<String>) -> DecalEvent {
        let mut ev = DecalEvent::None;
        ui.horizontal(|ui| {
            theme::section_label(ui, "Decals");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("×")
                    .on_hover_text("Close the Decals panel")
                    .clicked()
                {
                    ev = DecalEvent::Close;
                }
            });
        });
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        // An image dropped on the window starts a decal.
        let dropped = ui
            .ctx()
            .input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(f) = dropped {
            match self.editing {
                Some(_) => self.swap_image(&f),
                None if self.sheet.is_some() => self.open_sheet(&f),
                None => self.start(&f),
            }
        }
        if let Some(rx) = &self.saving {
            match rx.try_recv() {
                Ok(Ok(plan)) => {
                    self.saving = None;
                    let name = self.editing.as_ref().map_or("", |e| &e.decal.name);
                    let mut m = if self.testing {
                        "Saved the test sheet".to_string()
                    } else if self.then == Then::Again {
                        format!("Saved a copy of the decal \"{name}\"")
                    } else {
                        format!("Saved decal \"{name}\" ({} triangles)", plan.triangles)
                    };
                    for n in &plan.notes {
                        crashlog::action(format!("decal: {n}"));
                    }
                    let next = match self.then {
                        Then::Done => "Saved. Undo is in the status bar below.",
                        Then::Again => {
                            "Copied. Move it to the next spot, then press Copy here again."
                        }
                        Then::Beside => "Saved. This is a second one: drag it into place.",
                    };
                    self.message = Some((true, next.into()));
                    if let Some(n) = plan
                        .notes
                        .iter()
                        .find(|n| n.starts_with("LOD") && n.contains("no surface"))
                    {
                        m += &format!(". {n}");
                        self.message = Some((true, format!("{next} {n}.")));
                    }
                    ev = DecalEvent::Write(m, plan.changes);
                }
                Ok(Err(e)) => {
                    self.saving = None;
                    self.fail(format!("Couldn't make the decal: {e}."));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.saving = None;
                    self.fail("Making the decal failed; see the crash log.".into());
                }
            }
        }
        self.show_sheet(ui.ctx());
        if self.editing.is_some() {
            ui.add_enabled_ui(self.saving.is_none(), |ui| self.settings(ui, hidden));
        } else if let Some(e) = self.saved_list(ui) {
            ev = e;
        }
        if let (Some((ok, m)), None) = (&self.message, &self.editing) {
            ui.add_space(6.0);
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
        }
        ev
    }

    fn saved_list(&mut self, ui: &mut egui::Ui) -> Option<DecalEvent> {
        ui.label("Put a logo, number or any picture on the model. It becomes a thin mesh that takes the shape of the bodyside.");
        ui.add_space(6.0);
        if theme::primary(ui, "Add an image…").clicked() {
            if let Some(f) = pick_image() {
                self.start(&f);
            }
        }
        ui.weak("PNG, JPG, WebP, BMP, TGA or DDS. See-through parts stay see-through. You can also drop a file here.");
        ui.add_space(6.0);
        if theme::button(ui, "Use a decal sheet…")
            .on_hover_text("Open one image with many decals on it")
            .clicked()
        {
            if let Some(f) = pick_image() {
                self.open_sheet(&f);
            }
        }
        ui.weak("One image with many logos or numbers. Pick which part of it each decal shows.");
        let mut sheet = None;
        for p in &self.offered {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Open").clicked() {
                        sheet = Some(p.clone());
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let n = p.file_name().unwrap_or_default().to_string_lossy();
                        ui.add(egui::Label::new(n).truncate())
                            .on_hover_text(p.display().to_string());
                    });
                });
            });
        }
        if let Some(p) = sheet {
            self.open_sheet(&p);
        }
        ui.add_space(6.0);
        if theme::button(ui, "Make a nameplate…")
            .on_hover_text("Type a name and get a plate with raised letters")
            .clicked()
        {
            self.start_nameplate("NAMEPLATE");
        }
        ui.weak("A solid plate with raised letters. For a plaque or badge from an image, add the image and pick Raised plate.");
        let content = self.ws.current.content_dir();
        if content.with_file_name("_content.json").is_file() {
            ui.colored_label(theme::p().warn, "This mod has a _content.json, a list of its files that packed mods come with. New files aren't on it, so the game may not show new decals.");
        }
        ui.add_space(10.0);
        let mut event = None;
        if !test_sheet::meshes(&self.mdl).is_empty() {
            ui.horizontal(|ui| {
                ui.strong("Test sheet");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "Remove")
                        .on_hover_text("Take the numbered squares and the copy over the roof off the model, with their files")
                        .clicked()
                    {
                        event = Some(
                            test_sheet::remove(&self.model, &self.mdl)
                                .map(|c| DecalEvent::Write("Removed the test sheet".into(), c))
                                .map_err(|e| format!("Couldn't remove it: {e}")),
                        );
                    }
                });
            });
            ui.label("Look at them close up in the game. Note which have a clean soft edge, without the scenery behind the train in it:");
            ui.label("Over the roof: a copy of the model's biggest part. If it's missing, the game isn't reading this file.");
            for (i, (_, what)) in test_sheet::TILES.iter().enumerate() {
                ui.label(format!("{}: {what}", i + 1));
            }
            ui.add_space(10.0);
        }
        if self.saved.is_empty() {
            ui.weak("This model has no decals yet.");
        } else {
            ui.strong(format!("On this model ({})", self.saved.len()));
        }
        let mut take = None;
        for s in &self.saved {
            ui.add_space(4.0);
            ui.add(egui::Label::new(&s.decal.name).truncate())
                .on_hover_text(&s.material);
            ui.horizontal(|ui| {
                for (name, how, hint) in [
                    ("Change…", Take::Change, "Move it, or change any of its settings"),
                    (
                        "Duplicate",
                        Take::Duplicate,
                        "A second one beside it with the same settings, to drag into place",
                    ),
                    (
                        "Copy here",
                        Take::CopyHere,
                        "A copy with the same settings in the middle of the view: look at the new spot first",
                    ),
                ] {
                    if theme::button(ui, name).on_hover_text(hint).clicked() {
                        take = Some((s.clone(), how));
                    }
                }
                if theme::button(ui, "Remove")
                    .on_hover_text("Take it off the model and delete its files (Undo puts it back)")
                    .clicked()
                {
                    event = Some(
                        files::remove(&self.ws, &self.model, &self.mdl, s)
                            .map(|c| {
                                DecalEvent::Write(format!("Removed decal \"{}\"", s.decal.name), c)
                            })
                            .map_err(|e| format!("Couldn't remove it: {e}")),
                    );
                }
            });
        }
        if let Some((s, how)) = take {
            self.take(s, how);
        }
        match event? {
            Ok(e) => {
                self.message = None;
                Some(e)
            }
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui, hidden: &HashSet<String>) {
        let mut new_image = None;
        let mut sheet = None;
        let mut test = false;
        let square_before = self.square;
        let Some(e) = &mut self.editing else { return };
        let aspect = e.art.aspect();
        let lettering_before = e.decal.lettering.clone();
        let d = &mut e.decal;
        let now = d.plate.is_some() as usize;
        match theme::segments(ui, "decal-kind", &["Flat picture", "Raised plate"], now) {
            Some(0) => d.plate = None,
            Some(_) if d.lettering.is_some() => d.plate = Some(Plate::default()),
            Some(_) => d.plate = Some(Plate::for_art(&e.art)),
            None => {}
        }
        ui.add_space(6.0);
        if let Some(l) = &mut d.lettering {
            lettering_rows(ui, l, &mut d.plate);
            ui.add_space(8.0);
        }
        if let Some(p) = &mut d.plate {
            plate_rows(ui, p, d.lettering.as_ref(), e.verts.len() / 24);
            ui.add_space(8.0);
        }
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        egui::Grid::new("decal")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(170.0));
                ui.end_row();
                if d.lettering.is_none() {
                    ui.label("Image");
                    ui.horizontal(|ui| {
                        if theme::button(ui, "Swap…").clicked() {
                            new_image = pick_image();
                        }
                        let n = d
                            .image
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let n = RichText::new(n).color(theme::p().muted);
                        ui.add(egui::Label::new(n).truncate())
                            .on_hover_text(d.image.display().to_string());
                    });
                    ui.end_row();
                    ui.label("Shows")
                        .on_hover_text("Which part of the image this decal shows");
                    ui.horizontal(|ui| {
                        if theme::button(ui, "Pick…")
                            .on_hover_text("Open the image as a sheet and pick the part to show")
                            .clicked()
                        {
                            sheet = Some(d.image.clone());
                        }
                        ui.weak(match d.area {
                            Some([_, _, w, h]) => format!("{w} × {h} px of it"),
                            None => "all of it".into(),
                        });
                    });
                    ui.end_row();
                }
                ui.label("Width");
                let mut w = d.width;
                if ui.add(metres(&mut w, SIDES)).changed() {
                    if e.keep_shape {
                        d.height *= w / d.width;
                    }
                    d.width = w;
                }
                ui.end_row();
                ui.label("Height");
                let mut h = d.height;
                if ui.add(metres(&mut h, SIDES)).changed() {
                    if e.keep_shape {
                        d.width *= h / d.height;
                    }
                    d.height = h;
                }
                ui.end_row();
                ui.label("");
                if ui.checkbox(&mut e.keep_shape, "Keep proportions").changed() && e.keep_shape {
                    d.height = d.width / aspect;
                }
                ui.end_row();
                ui.label("Turn");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut d.angle)
                            .suffix("°")
                            .speed(0.5)
                            .range(-180.0..=180.0)
                            .max_decimals(1),
                    );
                    if theme::button(ui, "Level").clicked() {
                        d.angle = 0.0;
                    }
                });
                ui.end_row();
                ui.label("Position")
                    .on_hover_text("Along, across and above the ground");
                ui.horizontal(|ui| {
                    for v in &mut d.center {
                        ui.add(egui::DragValue::new(v).speed(0.005).max_decimals(3));
                    }
                });
                ui.end_row();
            });
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.add_space(6.0);
        ui.checkbox(&mut d.both_sides, "Also on the other side")
            .on_hover_text(
            "A second one at the same place across the vehicle, still reading the right way round",
        );
        ui.checkbox(&mut d.mirror, "Mirror the image");
        ui.checkbox(&mut self.square, "Straight from the side")
            .on_hover_text("Lay it on as seen squarely from the side, so lines stay level on a curved bodyside. Off: face the way the surface leans.");
        ui.add_space(8.0);
        if d.plate.is_none() {
            ui.strong("Fit");
            ui.radio_value(&mut d.fit, Fit::Surface, "Follow every panel and rib")
            .on_hover_text("Cut from the model's own surface, so it can't sink in. Doors take their part of it along when they open.");
            ui.radio_value(&mut d.fit, Fit::Sheet, "One smooth sheet")
                .on_hover_text("Bridges door gaps and grooves up to about 6 cm wide");
        }
        egui::CollapsingHeader::new("More").id_salt("decal-more").show(ui, |ui| {
            egui::Grid::new("decal-more-grid").num_columns(2).show(ui, |ui| {
                if d.plate.is_none() {
                ui.label("Gap").on_hover_text("How far it floats off the surface. Raise it if the decal flickers in game.");
                let mut mm = d.offset * 1000.0;
                if ui.add(egui::Slider::new(&mut mm, 0.5..=30.0).suffix(" mm").max_decimals(1)).changed() {
                    d.offset = mm / 1000.0;
                }
                ui.end_row();
                }
                ui.label("Reach").on_hover_text("How deep it looks for surface. Raise it for a big decal on a strongly curved side.");
                ui.add(egui::Slider::new(&mut d.reach, 0.02..=2.0).suffix(" m").max_decimals(2));
                ui.end_row();
                if d.plate.is_none() {
                    ui.label("Shine");
                    ui.add(egui::Slider::new(&mut d.gloss, 0.0..=1.0).max_decimals(2));
                    ui.end_row();
                }
            });
            ui.checkbox(&mut d.flip_v, "Store the texture upside down")
                .on_hover_text("Looks the same here. Tick it only if the decal is upside down in game.");
            ui.add_space(4.0);
            let ready = !e.verts.is_empty();
            test = ui
                .add_enabled_ui(ready, |ui| theme::button(ui, "Save a test sheet here"))
                .inner
                .on_hover_text("For when decals don't show in the game, or show with a rim. Puts eight numbered discs in this decal's place, each made another way, and a copy of the model's biggest part over the roof. The numbers that look right tell what works. The Decals panel takes it all off again.")
                .clicked();
        });
        ui.add_space(4.0);
        ui.weak(format!("{} triangles", e.verts.len() / 24));
        if let Some(lod) = self.surface.as_ref().map(|s| s.lod) {
            let nodes = self.mdl.nodes(lod);
            let mut on: Vec<&str> = e
                .runs
                .iter()
                .filter_map(|(n, _)| nodes.get(*n)?.node_path.rsplit('/').next())
                .collect();
            on.sort_unstable();
            on.dedup();
            if !on.is_empty() {
                ui.weak(format!("On: {}", on.join(", ")))
                    .on_hover_text("The model's parts it sticks to. Hide a mesh in the model tree to leave it out.");
            }
        }
        if !hidden.is_empty() {
            ui.weak("Meshes hidden in the model tree don't take the decal.");
        }
        if self.square != square_before && self.square {
            e.decal.normal = geom::square_to_side(e.decal.normal);
        }
        let redraw = e.decal.lettering != lettering_before;
        if let Some(f) = sheet {
            self.open_sheet(&f);
        } else if let Some(f) = new_image {
            self.swap_image(&f);
        } else if redraw {
            self.redraw_lettering();
        }
        if test {
            self.save(hidden, true, Then::Done);
        }
    }

    /// The buttons at the foot of the panel while a decal is being placed, and how
    /// the last thing went.
    pub fn foot(&mut self, ui: &mut egui::Ui, hidden: &HashSet<String>) {
        let Some(e) = &self.editing else { return };
        if let Some((ok, m)) = &self.message {
            ui.colored_label(if *ok { theme::p().ok } else { theme::p().err }, m);
            ui.add_space(4.0);
        }
        let ready = !e.verts.is_empty() && !e.decal.name.trim().is_empty();
        let saving = self.saving.is_some();
        // One of its copies lies right here: another would only hide in it.
        let over = e.over_its_copy();
        let on_copy = over && e.old.is_none();
        let went_on = e.went_on;
        let as_saved = e.old.as_ref().is_some_and(|o| o.decal == e.decal);
        let (mut save, mut cancel) = (None, false);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready && !saving && !on_copy, |ui| {
                if theme::primary(ui, "Save to the model").clicked() {
                    save = Some(Then::Done);
                }
            });
            ui.add_enabled_ui(!saving, |ui| {
                cancel = if went_on {
                    theme::button(ui, "Done")
                        .on_hover_text("Back to the list, without the one in hand")
                } else {
                    theme::button(ui, "Cancel")
                }
                .clicked();
            });
            if saving {
                ui.spinner();
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready && !saving, |ui| {
                if theme::button(ui, "Duplicate")
                    .on_hover_text("Save this one, and go on with a second one beside it")
                    .clicked()
                {
                    save = Some(Then::Beside);
                }
            });
            ui.add_enabled_ui(ready && !saving && !over, |ui| {
                if theme::button(ui, "Copy here")
                    .on_hover_text("Save a copy at this spot and keep the decal in hand for the next. A decal you were changing stays where it was.")
                    .on_disabled_hover_text("Move the decal to where the copy goes first")
                    .clicked()
                {
                    save = Some(Then::Again);
                }
            });
        });
        if cancel {
            self.editing = None;
            self.drag = None;
            self.message = None;
        } else if save == Some(Then::Beside) && (on_copy || as_saved) {
            // It's saved like this already.
            self.message = None;
            self.next_copy(true, false);
        } else if let Some(then) = save {
            self.save(hidden, false, then);
        }
    }

    fn save(&mut self, hidden: &HashSet<String>, test: bool, then: Then) {
        let Some(e) = &mut self.editing else { return };
        if then == Then::Again && e.old.is_some() {
            // The one it was made from stays as it is, so the copy gets its own name.
            let used = self.saved.iter().map(|s| s.decal.name.as_str());
            if used.clone().any(|n| n == e.decal.name) {
                e.decal.name = next_name(&e.decal.name, used);
            }
        }
        let what = if test { "test sheet" } else { "save" };
        crashlog::action(format!("decal: {what} {:?}", e.decal));
        self.testing = test;
        self.then = then;
        self.message = None;
        let (tx, rx) = mpsc::channel();
        let (ws, model, mdl) = (self.ws.clone(), self.model.clone(), self.mdl.clone());
        let (decal, art, old, hidden) = (
            e.decal.clone(),
            e.art.clone(),
            e.old.clone().filter(|_| then != Then::Again),
            hidden.clone(),
        );
        std::thread::spawn(move || {
            let _ = tx.send(if test {
                test_sheet::save(&ws, &model, &mdl, &decal, &hidden)
            } else {
                files::save(&ws, &model, &mdl, &decal, &art, old.as_ref(), &hidden)
            });
        });
        self.saving = Some(rx);
    }
}

fn metres(v: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::DragValue<'_> {
    egui::DragValue::new(v)
        .suffix(" m")
        .speed(0.005)
        .range(range)
        .max_decimals(3)
}

/// A line at the bottom of the preview.
fn hint(ui: &egui::Ui, view: &View, text: &str) {
    ui.painter().with_clip_rect(view.rect).text(
        view.visible.center_bottom() - egui::vec2(0.0, 12.0),
        egui::Align2::CENTER_BOTTOM,
        text,
        egui::FontId::proportional(12.5),
        theme::p().text_dim,
    );
}

/// The text of a nameplate and how it's drawn.
fn lettering_rows(ui: &mut egui::Ui, l: &mut Lettering, plate: &mut Option<Plate>) {
    ui.add(
        egui::TextEdit::multiline(&mut l.text)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Name, then smaller lines under it"),
    );
    let fonts = nameplate::fonts();
    form_row(ui, "Font", "Every font on this computer", |ui| {
        let now = fonts.names.iter().position(|n| *n == l.font);
        let w = ui.available_width();
        if let Some(i) = theme::dropdown(ui, "plate-font", w, &fonts.names, now, &l.font) {
            l.font = fonts.names[i].clone();
        }
    });
    let outlines = [
        Outline::Square,
        Outline::Rounded,
        Outline::Oval,
        Outline::LettersOnly,
    ];
    let now = outlines.iter().position(|o| *o == l.outline).unwrap_or(0);
    let names = ["Square", "Rounded", "Oval", "Letters only"];
    form_row(
        ui,
        "Outline",
        "The plate's shape. Letters only leaves the plate out: each letter is a piece of its own.",
        |ui| {
            let w = ui.available_width();
            if let Some(i) = theme::dropdown(ui, "plate-outline", w, &names, Some(now), "") {
                l.outline = outlines[i];
                if let Some(p) = plate {
                    // The letters are the plate then, so they keep their metal.
                    p.plate_finish = match l.outline {
                        Outline::LettersOnly => p.raised_finish,
                        _ if outlines[now] == Outline::LettersOnly => Plate::default().plate_finish,
                        _ => p.plate_finish,
                    };
                }
            }
        },
    );
    let alone = l.outline == Outline::LettersOnly;
    form_row(ui, "Colours", "", |ui| {
        ui.color_edit_button_srgb(&mut l.letter_colour);
        ui.label("letters");
        if !alone {
            ui.add_space(8.0);
            ui.color_edit_button_srgb(&mut l.plate_colour);
            ui.label("plate");
        }
    });
    let hint = "All as a share of the first line's letter size";
    form_row(ui, "Spacing", hint, |ui| {
        let (mut gap, mut rim) = (l.spacing as f64 * 100.0, l.rim as f64 * 100.0);
        let mut fields = vec![("letters  ", &mut gap, 0.5, -20.0..=100.0, " %")];
        if !alone {
            fields.push(("rim  ", &mut rim, 0.5, 0.0..=50.0, " %"));
        }
        if numbers(ui, &mut fields) {
            (l.spacing, l.rim) = (gap as f32 / 100.0, rim as f32 / 100.0);
        }
    });
    if l.text.trim_end().lines().count() > 1 {
        form_row(ui, "Other lines", hint, |ui| {
            let mut small = l.small as f64 * 100.0;
            if numbers(ui, &mut [("size  ", &mut small, 0.5, 10.0..=200.0, " %")]) {
                l.small = small as f32 / 100.0;
            }
        });
    }
}

/// How deep a plate is, what stands out on it and what it's made of.
fn plate_rows(ui: &mut egui::Ui, p: &mut Plate, lettering: Option<&Lettering>, triangles: usize) {
    let alone = lettering.is_some_and(|l| l.outline == Outline::LettersOnly);
    if !alone {
        ui.strong("Stands out");
        let kinds = [Raised::Light, Raised::Dark, Raised::Nothing];
        let now = kinds.iter().position(|k| *k == p.raised).unwrap_or(0);
        let names = match lettering {
            Some(_) => ["Letters", "Around letters", "Nothing"],
            None => ["Light parts", "Dark parts", "Nothing"],
        };
        if let Some(i) = theme::segments(ui, "plate-raised", &names, now) {
            p.raised = kinds[i];
        }
        ui.add_space(4.0);
    }
    let raised = !alone && p.raised != Raised::Nothing;
    if raised && lettering.is_none() {
        form_row(ui, "Level", "How light a part has to be to count as light. Move it until the right parts stand out.", |ui| {
            ui.add(egui::Slider::new(&mut p.level, 0.02..=0.98).max_decimals(2));
        });
    }
    form_row(
        ui,
        "Depth",
        "How far the plate stands off the bodyside, and the raised parts off the plate",
        |ui| {
            let (mut t, mut h) = (p.thickness as f64 * 1000.0, p.height as f64 * 1000.0);
            let mut fields = vec![("plate  ", &mut t, 0.1, 1.0..=200.0, " mm")];
            if raised {
                fields.push(("raised  ", &mut h, 0.1, 0.5..=100.0, " mm"));
            }
            if numbers(ui, &mut fields) {
                (p.thickness, p.height) = (t as f32 / 1000.0, h as f32 / 1000.0);
            }
        },
    );
    let hint = "Metal: 0 % is paint, 100 % is bare metal. Shine: 0 % is matte.";
    let mut finish = |name: &str, f: &mut Finish| {
        form_row(ui, name, hint, |ui| {
            let (mut m, mut g) = (f.metal as f64 * 100.0, f.gloss as f64 * 100.0);
            let changed = numbers(
                ui,
                &mut [
                    ("metal  ", &mut m, 1.0, 0.0..=100.0, " %"),
                    ("shine  ", &mut g, 1.0, 0.0..=100.0, " %"),
                ],
            );
            if changed {
                (f.metal, f.gloss) = (m as f32 / 100.0, g as f32 / 100.0);
            }
        });
    };
    finish(if alone { "Letters" } else { "Plate" }, &mut p.plate_finish);
    if raised {
        finish("Raised parts", &mut p.raised_finish);
    }
    let hint = "Lower it for fewer triangles: curves get coarser corners, letters stay readable.";
    form_row(ui, "Fidelity", hint, |ui| {
        let mut percent = (p.fidelity * 100.0).round();
        let slider = egui::Slider::new(&mut percent, 0.0..=100.0)
            .integer()
            .suffix(" %");
        if ui.add(slider).changed() {
            p.fidelity = percent / 100.0;
        }
    });
    form_row(ui, "", "", |ui| {
        ui.weak(format!("{triangles} triangles"));
    });
    ui.checkbox(&mut p.bend, "Bend with the bodyside")
        .on_hover_text("Off: the plate stays flat, and its edges reach back to the side where that curves away. On: it curves evenly along.");
}

fn rgba(t: image::RgbaImage) -> Arc<Rgba> {
    Arc::new(Rgba {
        width: t.width(),
        height: t.height(),
        pixels: t.into_raw(),
    })
}

fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Image for the decal")
        .add_filter(
            "Images",
            &["png", "jpg", "jpeg", "webp", "bmp", "tga", "dds"],
        )
        .pick_file()
}

/// The preview's camera, for turning pointer positions into rays and back.
pub struct View {
    pub rect: Rect,
    /// The part of `rect` that isn't behind a panel.
    visible: Rect,
    view_proj: [f32; 16],
    inverse: Option<[f64; 16]>,
    eye: V3,
}

impl View {
    pub fn new(rect: Rect, clip: Rect, view_proj: [f32; 16], eye: V3) -> Self {
        View {
            rect,
            visible: rect.intersect(clip),
            inverse: scene::invert(&view_proj.map(f64::from)),
            view_proj,
            eye,
        }
    }

    /// From the eye through a point on screen.
    fn ray(&self, at: Pos2) -> Option<(V3, V3)> {
        let m = self.inverse.as_ref()?;
        let x = ((at.x - self.rect.left()) / self.rect.width() * 2.0 - 1.0) as f64;
        let y = (1.0 - (at.y - self.rect.top()) / self.rect.height() * 2.0) as f64;
        let v = [x, y, 0.5, 1.0];
        let p: Vec<f64> = (0..4)
            .map(|r| (0..4).map(|k| m[k * 4 + r] * v[k]).sum())
            .collect();
        let far = [0, 1, 2].map(|k| (p[k] / p[3]) as f32);
        Some((self.eye, geom::unit(geom::sub(far, self.eye))))
    }

    fn project(&self, p: V3) -> Option<Pos2> {
        crate::viewport::project(&self.view_proj, p, self.rect)
    }
}

enum Grab {
    Corner,
    Turn,
    Body,
}

/// The decal's outline and handles on screen.
struct Handles {
    corners: [Pos2; 4],
    middle: Pos2,
    top: Pos2,
    turn: Pos2,
    /// Seen from the front, so it can be taken hold of.
    facing: bool,
}

impl Handles {
    fn new(f: &Frame, v: &View) -> Option<Handles> {
        let c = f.corners();
        let corners = [
            v.project(c[0])?,
            v.project(c[1])?,
            v.project(c[2])?,
            v.project(c[3])?,
        ];
        let middle = v.project(f.center)?;
        let top = corners[0] + (corners[1] - corners[0]) * 0.5;
        // The handle stands a fixed distance off the top edge.
        let out = (top - middle).normalized();
        let out = if out.is_finite() && out != egui::Vec2::ZERO {
            out
        } else {
            egui::vec2(0.0, -1.0)
        };
        Some(Handles {
            corners,
            middle,
            top,
            turn: top + out * 26.0,
            facing: geom::dot(f.normal, geom::sub(v.eye, f.center)) > 0.0,
        })
    }

    fn at(&self, p: Pos2) -> Option<Grab> {
        if !self.facing {
            return None;
        }
        if p.distance(self.turn) < theme::touch::reach(11.0) {
            return Some(Grab::Turn);
        }
        if self
            .corners
            .iter()
            .any(|c| theme::touch::grabs(p, *c, 10.0, self.middle))
        {
            return Some(Grab::Corner);
        }
        // Inside the outline: on the same side of all four edges.
        let side = |i: usize| {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            (b - a).x * (p - a).y - (b - a).y * (p - a).x
        };
        let s: Vec<f32> = (0..4).map(side).collect();
        (s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0)).then_some(Grab::Body)
    }

    /// Direction of `p` from the middle, anticlockwise degrees.
    fn angle(&self, p: Pos2) -> f32 {
        let d = p - self.middle;
        (-d.y).atan2(d.x).to_degrees()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rays_come_back_to_where_they_were_pointed() {
        let rect = Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(800.0, 600.0));
        let eye = [6.0, -14.0, 5.0];
        let vp = crate::viewport::camera_for_tests(eye, [1.0, 0.0, 1.0], 800.0 / 600.0);
        let v = View::new(rect, rect, vp, eye);
        let target = [2.0, -1.5, 1.8];
        let at = v.project(target).unwrap();
        let (from, dir) = v.ray(at).unwrap();
        let want = geom::unit(geom::sub(target, from));
        assert!(geom::dot(dir, want) > 0.999_99, "{dir:?} {want:?}");
    }

    #[test]
    fn parts_of_a_sheet_keep_their_scale() {
        let art = |w, h| {
            let px = image::Rgba([1, 2, 3, 255]);
            Art::new(image::RgbaImage::from_pixel(w, h, px)).unwrap()
        };
        let d = Decal {
            width: 0.5,
            height: 0.25,
            ..Default::default()
        };
        // 200 pixels were half a metre.
        assert_eq!(size_like(&art(40, 80), &art(200, 100), &d), (0.1, 0.2));
        // Too small to see: both sides grow alike.
        let (w, h) = size_like(&art(4, 8), &art(200, 100), &d);
        assert!((w - 0.02).abs() < 1e-6 && (h - 0.04).abs() < 1e-6);
        assert_eq!(first_size(&art(400, 100)), (1.5, 0.375));
        assert_eq!(first_size(&art(100, 200)), (0.5, 1.0));
    }

    #[test]
    fn copies_get_the_next_free_name() {
        let next = |n: &str, used: &[&str]| next_name(n, used.iter().copied());
        assert_eq!(next("logo", &["logo"]), "logo 2");
        assert_eq!(next("logo 2", &["logo", "logo 2", "logo 3"]), "logo 4");
        // The number is part of the name here.
        assert_eq!(next("class37", &["class37"]), "class37 2");
        assert_eq!(next("37", &["37"]), "37 2");
    }

    #[test]
    fn duplicates_go_to_the_first_free_spot_beside() {
        // A side facing -y, 4 m long.
        let p = [
            [-2.0, -1.5, 0.0],
            [2.0, -1.5, 0.0],
            [2.0, -1.5, 3.0],
            [-2.0, -1.5, 3.0],
        ];
        let tris: Vec<Tri> = [[0, 1, 2], [0, 2, 3]]
            .iter()
            .filter_map(|t| Tri::new(t.map(|i| p[i]), None, 1))
            .collect();
        let at = |x: f32| Decal {
            center: [x, -1.5, 1.0],
            width: 1.0,
            height: 0.5,
            ..Default::default()
        };
        let to = |x: f32, taken: &[V3]| beside(&tris, &at(x), taken, true).unwrap();
        let (c, n) = to(0.0, &[[0.0, -1.5, 1.0]]);
        assert!(
            (c[0] - 1.05).abs() < 1e-4 && (c[1] + 1.5).abs() < 1e-4,
            "{c:?}"
        );
        assert_eq!(n, [0.0, -1.0, 0.0]);
        // The next one doesn't land on the first, nor off the end of the vehicle.
        let (c, _) = to(0.0, &[[1.05, -1.5, 1.0]]);
        assert!((c[0] + 1.05).abs() < 1e-4, "{c:?}");
        let (c, _) = to(1.5, &[]);
        assert!((c[0] - 0.45).abs() < 1e-4, "{c:?}");
        assert!(beside(&[], &at(0.0), &[], true).is_none());
    }

    #[test]
    fn handles_are_found_in_order() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let eye = [0.0, -12.0, 1.0];
        let vp = crate::viewport::camera_for_tests(eye, [0.0, 0.0, 1.0], 800.0 / 600.0);
        let v = View::new(rect, rect, vp, eye);
        let d = Decal {
            center: [0.0, -1.5, 1.0],
            width: 3.0,
            height: 1.5,
            ..Default::default()
        };
        let h = Handles::new(&d.frames()[0], &v).unwrap();
        // The top left corner is up and to the left on screen.
        assert!(h.corners[0].x < h.middle.x && h.corners[0].y < h.middle.y);
        assert!(matches!(h.at(h.middle), Some(Grab::Body)));
        assert!(matches!(h.at(h.corners[2]), Some(Grab::Corner)));
        assert!(matches!(h.at(h.turn), Some(Grab::Turn)));
        assert!(h.at(egui::pos2(5.0, 5.0)).is_none());
        // From behind it can't be grabbed.
        let back = Decal {
            normal: [0.0, 1.0, 0.0],
            ..d
        };
        let h = Handles::new(&back.frames()[0], &v).unwrap();
        assert!(h.at(h.middle).is_none());
    }
}
