//! Swap a material's texture without leaving the details panel: a small file
//! browser that opens in the folder the texture already sits in, like the
//! official model editor does. Folders and textures packed in the game's `.zip`
//! archives are listed too, as if they were plain files.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui::{self, RichText};
use tpf3_formats::mtl::Mtl;
use tpf3_formats::needs;
use tpf3_formats::path::{reference_to, Resolved, Scope};
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;

/// The file endings TPF3 reads textures from.
const TEXTURE_EXTS: &[&str] = &["dds", "tga"];
/// Longest side of the preview image, in pixels.
const PREVIEW_MAX: u32 = 256;

#[derive(Clone)]
struct Entry {
    name: String,
    name_lc: String,
    folder: bool,
    /// Where it is on disk, or where it would be if it weren't packed.
    path: PathBuf,
    /// Only inside one of the game's archives.
    packed: bool,
    size: Option<u64>,
}

enum Preview {
    Loading(mpsc::Receiver<Result<(egui::ColorImage, u32, u32), String>>),
    Ready(egui::TextureHandle, u32, u32),
    Failed(String),
}

/// What the browser asks the app to do.
pub enum BrowserEvent {
    None,
    Close,
    /// Point the texture slot at this file.
    Use(PathBuf),
}

pub struct TexBrowser {
    /// The material file on disk, and where it sits in the workspace.
    pub mtl_file: PathBuf,
    pub mtl_at: Resolved,
    /// Which slot: the parameter and sampler names.
    pub map: String,
    pub sampler: String,
    /// The path as written in the material now.
    pub written: String,
    /// The texture file now in use (if it was found), and where it is.
    pub current: Option<PathBuf>,
    /// Where the texture in use is (or would be) in its real folder.
    current_real: Option<PathBuf>,
    /// Why this material can't be changed here, if it can't.
    pub read_only: Option<String>,
    start_dir: PathBuf,
    dir: PathBuf,
    entries: Vec<Entry>,
    listing: Option<mpsc::Receiver<Vec<Entry>>>,
    filter: String,
    picked: Option<Entry>,
    preview: Option<(PathBuf, Preview)>,
    show_all: bool,
}

impl TexBrowser {
    /// Open on the texture at `current_at` (resolved from what the material says),
    /// starting in its folder, or the nearest folder that exists.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ws: &Workspace,
        mtl_file: PathBuf,
        mtl_at: Resolved,
        map: String,
        sampler: String,
        written: String,
        current: Option<PathBuf>,
        current_at: Option<Resolved>,
        read_only: Option<String>,
    ) -> Self {
        // A texture unpacked from an archive is shown in its real folder, so the
        // rest of what's there (packed or not) is listed alongside it.
        let current_real = current_at.as_ref().and_then(|r| {
            ws.content_root(&r.scope)
                .ok()
                .map(|root| root.join(&r.content_path))
        });
        let wanted = current_real
            .clone()
            .or_else(|| current.clone())
            .unwrap_or_else(|| mtl_file.clone());
        let mut start = wanted.parent().map(Path::to_path_buf).unwrap_or_default();
        // Walk up past folders that exist neither on disk nor in an archive.
        while !start.as_os_str().is_empty() && !start.is_dir() && list_packed(ws, &start).is_empty()
        {
            match start.parent() {
                Some(p) => start = p.to_path_buf(),
                None => break,
            }
        }
        if start.as_os_str().is_empty() {
            start = mtl_file.parent().map(Path::to_path_buf).unwrap_or_default();
        }
        let mut b = TexBrowser {
            mtl_file,
            mtl_at,
            map,
            sampler,
            written,
            current,
            current_real,
            read_only,
            start_dir: start.clone(),
            dir: PathBuf::new(),
            entries: Vec::new(),
            listing: None,
            filter: String::new(),
            picked: None,
            preview: None,
            show_all: false,
        };
        b.go(ws, start);
        b
    }

    /// True if this browser is for that slot of that material.
    pub fn is_for(&self, mtl_file: &Path, map: &str, sampler: &str) -> bool {
        self.mtl_file == mtl_file && self.map == map && self.sampler == sampler
    }

    fn go(&mut self, ws: &Workspace, dir: PathBuf) {
        if dir == self.dir && self.listing.is_none() && !self.entries.is_empty() {
            return;
        }
        self.dir = dir.clone();
        self.filter.clear();
        self.entries.clear();
        let ws = ws.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(list_dir(&ws, &dir));
        });
        self.listing = Some(rx);
    }

    /// Whether this entry is the texture in use now.
    fn is_current(&self, e: &Entry) -> bool {
        !e.folder
            && (Some(&e.path) == self.current.as_ref()
                || Some(&e.path) == self.current_real.as_ref())
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ws: &Workspace, label: &str) -> BrowserEvent {
        let mut ev = BrowserEvent::None;
        if let Some(rx) = &self.listing {
            match rx.try_recv() {
                Ok(v) => {
                    self.entries = v;
                    self.listing = None;
                }
                Err(mpsc::TryRecvError::Empty) => ui.ctx().request_repaint(),
                Err(mpsc::TryRecvError::Disconnected) => self.listing = None,
            }
        }
        self.poll_preview(ui.ctx());

        egui::Frame::new()
            .fill(theme::p().raised)
            .stroke(egui::Stroke::new(1.0, theme::p().line_strong))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::section_label(ui, &format!("Swap · {label}"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::button(ui, "×").on_hover_text("Close the browser (Esc)").clicked() {
                            ev = BrowserEvent::Close;
                        }
                    });
                });
                ui.label(
                    RichText::new(format!("Now: {}", self.written))
                        .monospace()
                        .small()
                        .color(theme::p().muted),
                );

                // Where we are, and quick jumps.
                ui.horizontal_wrapped(|ui| {
                    let up = self.dir.parent().map(Path::to_path_buf);
                    theme::button_group(ui, |ui| {
if theme::button_ex(ui, "‹ Up", theme::Kind::Normal, up.is_some())
                        .on_hover_text("The folder above")
                        .clicked()
                    {
                        if let Some(u) = up {
                            self.go(ws, u);
                        }
                    }
                    if self.dir != self.start_dir
                        && theme::button(ui, "Its folder").on_hover_text("Back to the folder the texture is in now").clicked()
                    {
                        self.go(ws, self.start_dir.clone());
                    }
                    for (scope, root) in ws.roots() {
                        let name = match &scope {
                            Scope::Current => "This mod".to_string(),
                            Scope::BaseGame => "Base game".to_string(),
                            // Other mods are reached by browsing; too many to list.
                            Scope::Mod(_) => continue,
                        };
                        if theme::button(ui, name).on_hover_text(root.display().to_string()).clicked() {
                            self.go(ws, root);
                        }
                    }
                    if theme::button(ui, "Elsewhere…").on_hover_text("Pick a folder anywhere on this computer").clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&self.dir).pick_folder() {
                            self.go(ws, d);
                        }
                    }
});
                });
                if let Some(to) = breadcrumb(ui, ws, &self.dir) {
                    self.go(ws, to);
                }

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter this folder")
                            .desired_width(ui.available_width() - 90.0),
                    );
                    ui.checkbox(&mut self.show_all, "All files")
                        .on_hover_text("Also list files that aren't .dds or .tga");
                });

                // The listing.
                let words: Vec<String> = self
                    .filter
                    .to_lowercase()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
                let shown: Vec<usize> = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.folder || self.show_all || is_texture(&e.name))
                    .filter(|(_, e)| words.iter().all(|w| e.name_lc.contains(w)))
                    .map(|(i, _)| i)
                    .collect();
                let mut open_dir = None;
                let mut pick = None;
                let mut use_now = None;
                // Leave room below for the preview and the Use button.
                let visible = ui.clip_rect().bottom() - ui.cursor().top();
                let reserve = if self.picked.is_some() { 150.0 } else { 10.0 };
                let list_h = (visible - reserve).clamp(110.0, 320.0);
                egui::ScrollArea::vertical()
                    .id_salt("tex-browser-list")
                    .max_height(list_h)
                    // Inside a panel that scrolls, egui would squeeze it to two rows.
                    .min_scrolled_height(list_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.listing.is_some() {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.weak("Reading the folder…");
                            });
                            return;
                        }
                        if shown.is_empty() {
                            ui.weak(if self.entries.is_empty() {
                                "Nothing in this folder."
                            } else {
                                "No textures here. Tick \"All files\" or open a folder."
                            });
                        }
                        theme::visible_rows(ui, "tex-browser-rows", shown.len(), |ui, k| {
                            let e = &self.entries[shown[k]];
                            let sel = self.picked.as_ref().is_some_and(|p| p.path == e.path);
                            let current = self.is_current(e);
                            ui.horizontal(|ui| {
                                // The UI font has no folder/picture symbols, so they're painted.
                                icon(ui, e.folder, current);
                                let mut text = RichText::new(&e.name);
                                if current {
                                    text = text.color(theme::p().accent);
                                }
                                let tag = if current {
                                    RichText::new("in use").small().color(theme::p().accent)
                                } else if e.packed {
                                    RichText::new("packed").small().color(theme::p().muted)
                                } else {
                                    RichText::new("")
                                };
                                let r = ui
                                    .add(
                                        egui::Button::selectable(sel, text)
                                            .right_text(tag)
                                            .truncate()
                                            .min_size(egui::vec2(ui.available_width(), 0.0)),
                                    )
                                    .on_hover_text(if e.folder {
                                        "Open this folder".to_string()
                                    } else if e.packed {
                                        format!(
                                            "{}\nInside one of the game's .zip archives; it still works as a texture path.\nClick to preview, double-click to use it.",
                                            e.path.display()
                                        )
                                    } else {
                                        format!(
                                            "{}\nClick to preview, double-click to use it.",
                                            e.path.display()
                                        )
                                    });
                                if r.clicked() {
                                    if e.folder {
                                        open_dir = Some(e.path.clone());
                                    } else {
                                        pick = Some(e.clone());
                                    }
                                }
                                if r.double_clicked() && !e.folder {
                                    use_now = Some(e.clone());
                                }
                            });
                        });
                    });
                if let Some(d) = open_dir {
                    self.go(ws, d);
                }
                if let Some(e) = pick {
                    self.pick(ws, e);
                }

                // Preview of the picked file, and the button that uses it.
                if let Some(e) = self.picked.clone() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        let side = 96.0;
                        match self.preview.as_ref().map(|(_, p)| p) {
                            Some(Preview::Ready(tex, w, h)) => {
                                let scale = side / (*w.max(h) as f32).max(1.0);
                                let size = egui::vec2(*w as f32 * scale, *h as f32 * scale);
                                ui.add(egui::Image::new((tex.id(), size)));
                            }
                            Some(Preview::Loading(_)) => {
                                ui.add_sized([side, side], egui::Spinner::new());
                            }
                            Some(Preview::Failed(why)) => {
                                ui.add_sized(
                                    [side, side],
                                    egui::Label::new(RichText::new("No preview").small().color(theme::p().muted)),
                                )
                                .on_hover_text(why.as_str());
                            }
                            None => {}
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&e.name).strong());
                            let mut facts = Vec::new();
                            if let Some((_, Preview::Ready(_, w, h))) = &self.preview {
                                facts.push(format!("{w} × {h}"));
                            }
                            if let Some(s) = e.size {
                                facts.push(human_size(s));
                            }
                            if e.packed {
                                facts.push("packed".into());
                            }
                            ui.weak(facts.join(" · "));
                            match where_it_goes(ws, &self.mtl_at, &e.path) {
                                Some(Target::Reference(s)) => {
                                    ui.label(RichText::new(format!("Writes: {s}")).monospace().small());
                                }
                                Some(Target::CopyInto(dir)) => {
                                    ui.label(
                                        RichText::new(format!(
                                            "Outside the game and your mods: it gets copied into {} first.",
                                            dir.display()
                                        ))
                                        .small(),
                                    );
                                }
                                None => {}
                            }
                            ui.add_space(4.0);
                            let ok = self.read_only.is_none();
                            let r = theme::button_ex(ui, "Use this texture", theme::Kind::Primary, ok)
                                .on_hover_text("Write this path into the material (Enter). The old material is kept in the editor's backups.");
                            if let Some(why) = &self.read_only {
                                ui.colored_label(theme::p().warn, why);
                            }
                            if ok
                                && (r.clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Enter)))
                            {
                                use_now = Some(e.clone());
                            }
                        });
                    });
                } else if let Some(why) = &self.read_only {
                    ui.colored_label(theme::p().warn, why);
                }
                if let Some(e) = use_now.filter(|_| self.read_only.is_none()) {
                    ev = BrowserEvent::Use(e.path);
                }
            });
        ev
    }

    fn pick(&mut self, ws: &Workspace, e: Entry) {
        if self.preview.as_ref().is_some_and(|(p, _)| *p == e.path) {
            self.picked = Some(e);
            return;
        }
        let path = e.path.clone();
        let packed = e.packed;
        let ws = ws.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let on_disk = if packed {
                ws.resolve_file(&path).and_then(|r| match ws.locate(&r) {
                    tpf3_formats::workspace::Location::Found(f) => Some(f),
                    _ => None,
                })
            } else {
                Some(path.clone())
            };
            let r = match on_disk {
                Some(f) => tpf3_formats::texture::load(&f).map(|(img, _)| thumbnail(&img)),
                None => Err("couldn't unpack it from the game's archives".into()),
            };
            let _ = tx.send(r);
        });
        self.preview = Some((e.path.clone(), Preview::Loading(rx)));
        self.picked = Some(e);
    }

    fn poll_preview(&mut self, ctx: &egui::Context) {
        let Some((path, Preview::Loading(rx))) = &self.preview else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok((img, w, h))) => {
                let tex = ctx.load_texture(
                    format!("tex-browser:{}", path.display()),
                    img,
                    egui::TextureOptions::LINEAR,
                );
                self.preview = Some((path.clone(), Preview::Ready(tex, w, h)));
            }
            Ok(Err(e)) => self.preview = Some((path.clone(), Preview::Failed(e))),
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.preview = Some((path.clone(), Preview::Failed("the preview stopped".into())))
            }
        }
    }
}

/// What picking a file means for the material.
pub enum Target {
    /// The path to write into the material.
    Reference(String),
    /// The file isn't in the game or any known mod: copy it into this folder first.
    CopyInto(PathBuf),
}

/// How the material at `mtl_at` would refer to `file`.
pub fn where_it_goes(ws: &Workspace, mtl_at: &Resolved, file: &Path) -> Option<Target> {
    match ws.resolve_file(file) {
        Some(r) => Some(Target::Reference(reference_to(mtl_at, &r))),
        None => {
            let root = ws.content_root(&mtl_at.scope).ok()?;
            let mtl_dir = mtl_at.content_path.rsplit_once('/').map_or("", |(d, _)| d);
            Some(Target::CopyInto(root.join(mtl_dir).join("tex")))
        }
    }
}

/// The result of a swap, for the status bar and for undo.
pub struct Swapped {
    pub message: String,
    /// The material as it was before, to put back with Undo.
    pub before: String,
    pub after: String,
}

/// Point the browser's slot at `file`: copy it into the mod if it's from outside,
/// then rewrite the one `fileName` in the material. The old material goes to the
/// editor's backups.
pub fn apply(
    ws: &Workspace,
    b: &TexBrowser,
    file: &Path,
    backup_dir: &Path,
    protected: Vec<PathBuf>,
) -> Result<Swapped, String> {
    let before = std::fs::read_to_string(&b.mtl_file)
        .map_err(|e| format!("can't read {}: {e}", b.mtl_file.display()))?;
    let mtl = Mtl::parse(before.clone()).map_err(|e| format!("can't read the material: {e}"))?;
    let mut plan = WritePlan::new();
    let (reference, copied) = match where_it_goes(ws, &b.mtl_at, file) {
        Some(Target::Reference(s)) => (s, None),
        Some(Target::CopyInto(dir)) => {
            let name = file.file_name().ok_or("that isn't a file")?;
            let dest = dir.join(name);
            let bytes =
                std::fs::read(file).map_err(|e| format!("can't read {}: {e}", file.display()))?;
            if dest.is_file() && std::fs::read(&dest).ok().as_deref() != Some(&bytes[..]) {
                return Err(format!(
                    "a different {} is already in {}. Rename one of them first.",
                    name.to_string_lossy(),
                    dir.display()
                ));
            }
            plan.add(dest.clone(), bytes);
            let r = ws
                .resolve_file(&dest)
                .ok_or("the mod's folder couldn't be found")?;
            (reference_to(&b.mtl_at, &r), Some(dest))
        }
        None => return Err("the mod's content folder couldn't be found".into()),
    };
    let mut hit = false;
    let after = mtl
        .rewrite_textures(|t| {
            (t.map == b.map && t.sampler == b.sampler).then(|| {
                hit = true;
                reference.clone()
            })
        })
        .map_err(|e| format!("can't change the material: {e}"))?;
    if !hit {
        return Err(
            "that texture slot isn't in the material any more (was it changed on disk?)".into(),
        );
    }
    let mut files = vec![(b.mtl_file.clone(), Some(after.clone().into_bytes()))];
    let notes = needs::add_to(ws, &mut files);
    for (path, bytes) in files {
        plan.add(path, bytes.unwrap_or_default());
    }
    plan.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup_dir.to_path_buf()),
        protected,
    })
    .map_err(|e| e.to_string())?;
    let mut message = format!("Now using {reference}");
    if let Some(d) = copied {
        message.push_str(&format!(" (copied to {})", d.display()));
    }
    for note in notes {
        message.push_str(". ");
        message.push_str(&note);
    }
    Ok(Swapped {
        message,
        before,
        after,
    })
}

/// A small folder or picture mark in front of a row.
fn icon(ui: &mut egui::Ui, folder: bool, current: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 12.0), egui::Sense::hover());
    let c = theme::p();
    let col = if current {
        c.accent
    } else if folder {
        c.text_dim
    } else {
        c.muted
    };
    let painter = ui.painter();
    if folder {
        let tab = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 1.0), egui::vec2(6.0, 3.0));
        painter.rect_filled(tab, 1.0, col);
        let body = egui::Rect::from_min_max(
            rect.min + egui::vec2(0.0, 3.0),
            rect.max - egui::vec2(0.0, 1.0),
        );
        painter.rect_filled(body, 1.0, col);
    } else {
        let r = rect.shrink2(egui::vec2(1.0, 0.5));
        painter.rect_stroke(
            r,
            1.0,
            egui::Stroke::new(1.0, col),
            egui::StrokeKind::Inside,
        );
        // A little mountain, like a picture.
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(r.left() + 2.0, r.bottom() - 2.0),
                egui::pos2(r.left() + 5.5, r.top() + 4.5),
                egui::pos2(r.right() - 2.0, r.bottom() - 2.0),
            ],
            col,
            egui::Stroke::NONE,
        ));
    }
}

fn is_texture(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| TEXTURE_EXTS.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

fn human_size(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1u64 << 20) as f64)
    } else {
        format!("{} KB", b.div_ceil(1024))
    }
}

fn thumbnail(img: &tpf3_formats::texture::Rgba) -> (egui::ColorImage, u32, u32) {
    let (w, h) = (img.width, img.height);
    let step = w.max(h).div_ceil(PREVIEW_MAX).max(1);
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let mut px = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        for x in 0..tw {
            let i = (((y * step).min(h - 1) * w + (x * step).min(w - 1)) * 4) as usize;
            px.extend_from_slice(&img.pixels[i..i + 4]);
        }
    }
    (
        egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &px),
        w,
        h,
    )
}

/// The folder's path as clickable pieces, starting at the content root it's in.
fn breadcrumb(ui: &mut egui::Ui, ws: &Workspace, dir: &Path) -> Option<PathBuf> {
    let mut to = None;
    let found = ws
        .roots()
        .into_iter()
        .filter(|(_, root)| dir.starts_with(root))
        .max_by_key(|(_, root)| root.as_os_str().len());
    let (mut at, rest, start) = match found {
        Some((scope, root)) => {
            let label = match scope {
                Scope::Current => "this mod".to_string(),
                Scope::BaseGame => "base game".to_string(),
                Scope::Mod(id) => id,
            };
            let rest = dir
                .strip_prefix(&root)
                .unwrap_or(Path::new(""))
                .to_path_buf();
            (root, rest, label)
        }
        None => {
            // "/" on Linux, the drive on Windows.
            let top = dir.ancestors().last().unwrap_or(dir);
            let rest = dir.strip_prefix(top).unwrap_or(Path::new(""));
            (
                top.to_path_buf(),
                rest.to_path_buf(),
                top.display().to_string(),
            )
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if ui.link(RichText::new(start).small()).clicked() {
            to = Some(at.clone());
        }
        for part in rest.components() {
            at.push(part);
            ui.label(RichText::new("›").small().color(theme::p().muted));
            let name = part.as_os_str().to_string_lossy();
            if ui.link(RichText::new(name.as_ref()).small()).clicked() {
                to = Some(at.clone());
            }
        }
    });
    to.filter(|t| t != dir)
}

/// Folders and files in `dir`, both on disk and packed in archives, folders first.
fn list_dir(ws: &Workspace, dir: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = e.path();
            let folder = path.is_dir();
            // Archives are listed by what's in them, not as files.
            if !folder
                && name.to_ascii_lowercase().ends_with(".zip")
                && ws.resolve_file(&path).is_some()
            {
                continue;
            }
            out.push(Entry {
                name_lc: name.to_lowercase(),
                name,
                folder,
                size: (!folder).then(|| e.metadata().map(|m| m.len()).unwrap_or(0)),
                path,
                packed: false,
            });
        }
    }
    for e in list_packed(ws, dir) {
        if !out.iter().any(|o| o.name == e.name) {
            out.push(e);
        }
    }
    out.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| crate::model_tree::natural_cmp(&a.name_lc, &b.name_lc))
    });
    out
}

/// What's directly in `dir` inside the game's (or a mod's) archives.
fn list_packed(ws: &Workspace, dir: &Path) -> Vec<Entry> {
    let Some((_, root)) = ws
        .roots()
        .into_iter()
        .filter(|(_, root)| dir.starts_with(root))
        .max_by_key(|(_, root)| root.as_os_str().len())
    else {
        return Vec::new();
    };
    let rel = dir
        .strip_prefix(&root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let prefix = if rel.is_empty() {
        String::new()
    } else {
        format!("{rel}/")
    };
    let mut out: Vec<Entry> = Vec::new();
    for f in tpf3_formats::archive::packed_files(&root, &prefix) {
        let rest = &f[prefix.len()..];
        let (name, folder) = match rest.split_once('/') {
            Some((d, _)) => (d, true),
            None => (rest, false),
        };
        if name.is_empty() || out.iter().any(|e| e.name == name) {
            continue;
        }
        out.push(Entry {
            name: name.to_string(),
            name_lc: name.to_lowercase(),
            folder,
            path: dir.join(name),
            packed: true,
            size: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mtl_src(tex: &str) -> String {
        format!(
            r#"function data()
return {{
	params = {{
		map_albedo_opacity = {{ fragmentSamplers = {{ albedoOpacityTex = {{ fileName = "{tex}", type = "TWOD" }} }} }},
		map_normal = {{ fragmentSamplers = {{ normalTex = {{ fileName = "tex/body_nrm.dds" }} }} }},
	}},
	type = "PHYSICAL_NRML_MAP",
}}
end
"#
        )
    }

    #[test]
    fn swaps_one_slot_and_copies_outside_files_in() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("my_mod_1");
        let content = root.join("content");
        let mat = content.join("vehicle/bus/mat");
        std::fs::create_dir_all(mat.join("tex")).unwrap();
        std::fs::write(root.join("mod.lua"), "").unwrap();
        let mtl_file = mat.join("body.mtl");
        std::fs::write(&mtl_file, mtl_src("tex/body_alb.dds")).unwrap();
        std::fs::write(mat.join("tex/new_alb.dds"), b"DDS x").unwrap();
        let outside = tmp.path().join("downloads/fancy.tga");
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, b"tga").unwrap();

        let ws = Workspace::new(&root);
        let mtl_at = Resolved {
            scope: Scope::Current,
            content_path: "vehicle/bus/mat/body.mtl".into(),
        };
        let b = TexBrowser::new(
            &ws,
            mtl_file.clone(),
            mtl_at,
            "map_albedo_opacity".into(),
            "albedoOpacityTex".into(),
            "tex/body_alb.dds".into(),
            None,
            Some(Resolved {
                scope: Scope::Current,
                content_path: "vehicle/bus/mat/tex/body_alb.dds".into(),
            }),
            None,
        );
        // Opens in the folder the (missing) texture would be in.
        assert_eq!(b.start_dir, mat.join("tex"));
        let backups = tmp.path().join("backups");

        let s = apply(&ws, &b, &mat.join("tex/new_alb.dds"), &backups, vec![]).unwrap();
        let now = std::fs::read_to_string(&mtl_file).unwrap();
        assert!(now.contains(r#"fileName = "tex/new_alb.dds""#), "{now}");
        assert!(now.contains("tex/body_nrm.dds"), "other slots stay");
        assert_eq!(s.after, now);
        assert!(s.before.contains("tex/body_alb.dds"));

        apply(&ws, &b, &outside, &backups, vec![]).unwrap();
        assert!(mat.join("tex/fancy.tga").is_file(), "copied into the mod");
        let now = std::fs::read_to_string(&mtl_file).unwrap();
        assert!(now.contains(r#"fileName = "tex/fancy.tga""#), "{now}");
        assert!(backups.is_dir(), "old material backed up");
    }
}
