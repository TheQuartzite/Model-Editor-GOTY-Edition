//! The Import FBX panel: turn an `.fbx` into a new model, or into parts of the open
//! one. The conversion itself is in [`tpf3_formats::fbx`].
//!
//! What would be written is shown in the 3D view first: its files go into a mod of
//! their own in the temp folder until Import is pressed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, RichText};
use tpf3_formats::fbx::build::{self, Choice, Import, Spec, Target};
use tpf3_formats::fbx::textures::Cache;
use tpf3_formats::fbx::{self, names, Files};
use tpf3_formats::fileops::Done;
use tpf3_formats::material::Catalog;
use tpf3_formats::mdl::Mdl;
use tpf3_formats::modjson::{suggest_mod_id, Author, ModInfo, ModJson, MAX_NAME_LEN};
use tpf3_formats::names::content_path_problems;
use tpf3_formats::parts::leaf;
use tpf3_formats::path::{ResPath, Resolved};
use tpf3_formats::publish::Audience;
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;
use crate::tool_icons::{
    clear_of_scroll_bar, form_row, meant_for_row, numbers, panel_title, step, ToolIcon,
};
use crate::viewport::Viewport;

/// The mod id that a preview's files are under.
const PREVIEW: &str = "fbx_preview";

pub enum FbxEvent {
    None,
    Close,
    /// A mod was made here to import into.
    NewMod(PathBuf),
    /// It's written; the model is at this path.
    Saved(Done, PathBuf),
}

/// The open model, if parts can go into it.
#[derive(Clone, Copy)]
pub struct Host<'a> {
    pub file: &'a Path,
    pub at: &'a Resolved,
    pub mdl: &'a Mdl,
}

/// What `show` needs to know of the rest of the app.
pub struct Around<'a> {
    pub ws: &'a Workspace,
    /// A mod is open and may be written to.
    pub has_mod: bool,
    /// Bumped whenever the files of the mod may have changed.
    pub gen: u64,
    pub host: Option<Host<'a>>,
    pub author: &'a str,
    /// What a new mod is meant for unless chosen otherwise.
    pub meant_for: Audience,
    /// Where a new mod would go.
    pub mods_dir: Option<PathBuf>,
    pub protected: Vec<PathBuf>,
    pub backup: PathBuf,
}

/// Everything that can be set.
#[derive(Clone, PartialEq, Default)]
struct Options {
    /// Add to the open model rather than make a new one.
    into: bool,
    path: String,
    title: String,
    parent: String,
    position: [f64; 3],
    lods: Vec<bool>,
    replace: bool,
    turn: f64,
    scale: f64,
    skip: BTreeSet<String>,
    materials: BTreeMap<String, Choice>,
    /// Animation → its event, and whether it comes along.
    clips: BTreeMap<String, (String, bool)>,
    ranges: Vec<(f64, f64)>,
    overwrite: bool,
}

struct Loaded {
    files: Arc<Files>,
    parts: Vec<(String, usize)>,
}

type Loading = Receiver<(Result<Files, String>, Catalog)>;
/// The import, and the workspace in which its files can be seen.
type Built = Result<(Import, Workspace), String>;
/// What a preview was made from: the options, the state of the mod, the model.
type Key = (Options, u64, Option<PathBuf>);

pub struct FbxWindow {
    file: Option<PathBuf>,
    loading: Option<Loading>,
    loaded: Option<Loaded>,
    cat: Catalog,
    cache: Cache,
    opts: Options,
    job: Option<(Key, Receiver<Built>)>,
    /// What the preview shows, and what it was made from.
    built: Option<(Key, Result<Import, String>)>,
    /// When the options last changed, so that a drag isn't followed step by step.
    changed: (Key, f64),
    mod_name: String,
    pub meant_for: Option<Audience>,
    error: Option<String>,
    temp: PathBuf,
    /// The 3D view shows the preview and not the open model.
    pub shows: bool,
}

impl Drop for FbxWindow {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

impl FbxWindow {
    pub fn new() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        FbxWindow {
            file: None,
            loading: None,
            loaded: None,
            cat: Catalog::default(),
            cache: Cache::default(),
            opts: Options {
                scale: 1.0,
                ..Default::default()
            },
            job: None,
            built: None,
            changed: Default::default(),
            mod_name: String::new(),
            meant_for: None,
            error: None,
            temp: std::env::temp_dir().join(format!("tpf3me-fbx-{}-{n}", std::process::id())),
            shows: false,
        }
    }

    /// Whether the preview is a model of its own, not the open one with more parts.
    pub fn shows_new_model(&self) -> bool {
        self.shows && matches!(&self.built, Some((k, _)) if !k.0.into)
    }

    /// Read `file`. Settings are kept if it's the one that was open.
    pub fn open(&mut self, ctx: &egui::Context, ws: &Workspace, file: &Path) {
        crashlog::action(format!("import fbx: {}", file.display()));
        if self.file.as_deref() != Some(file) {
            self.opts = Options {
                scale: 1.0,
                into: self.opts.into,
                ..Default::default()
            };
            self.loaded = None;
        }
        self.file = Some(file.to_path_buf());
        self.error = None;
        self.cache = Cache::default();
        self.built = None;
        self.job = None;
        let (tx, rx) = mpsc::channel();
        let (ws, file, ctx) = (ws.clone(), file.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let cat = Catalog::load(&ws);
            let _ = tx.send((fbx::open(&file, &cat), cat));
            ctx.request_repaint();
        });
        self.loading = Some(rx);
    }

    /// Fill in what isn't set yet from what's in the file.
    fn fill_in(&mut self, files: &Files, host: Option<Host>) {
        let o = &mut self.opts;
        let file = self.file.clone().unwrap_or_default();
        let stem = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let stem = names::file(names::lod(&stem).0);
        if o.path.is_empty() {
            o.path = build::official_place(&file)
                .unwrap_or_else(|| format!("vehicle/train/{stem}/{stem}.mdl"));
            let name = o.path.rsplit('/').next().unwrap_or(&stem);
            o.title = build::title_of(name.trim_end_matches(".mdl"));
        }
        if o.ranges.len() != files.lods.len() {
            o.ranges = build::default_ranges(files.lods.len());
        }
        for c in &files.clips {
            o.clips
                .entry(c.clone())
                .or_insert_with(|| (build::event_name(c), true));
        }
        for (name, found) in &files.materials {
            if names::path(name, ".mtl").is_none() && !found.type_name.is_empty() {
                o.materials
                    .entry(name.clone())
                    .or_insert_with(|| Choice::New(found.type_name.clone()));
            }
        }
        if let Some(h) = host {
            let n = h.mdl.lods().len();
            if o.lods.len() != n {
                // One shape for every distance is too heavy for the far ones.
                o.lods = (0..n).map(|l| l < files.lods.len().max(1)).collect();
            }
        }
    }

    fn key(&self, a: &Around) -> Key {
        let host = a.host.filter(|_| self.opts.into);
        (self.opts.clone(), a.gen, host.map(|h| h.file.to_path_buf()))
    }

    /// Why it can't be imported as it's set, if it can't.
    fn problem(&self, a: &Around) -> Option<String> {
        if !a.has_mod {
            return Some("Make or open a mod to import into first.".into());
        }
        let o = &self.opts;
        if let Some((_, (e, _))) = o.clips.iter().find(|(_, (e, on))| {
            *on && (e.is_empty() || !e.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        }) {
            return Some(format!(
                "The event \"{e}\" can only have letters, digits and _ in its name."
            ));
        }
        if o.into {
            return a
                .host
                .is_none()
                .then(|| "Open the model to add it to, in a mod of your own.".into());
        }
        if !o.path.ends_with(".mdl") || o.path.ends_with("/.mdl") || o.path.starts_with(['/', '.'])
        {
            return Some("The file has to be a path in the mod that ends in .mdl.".into());
        }
        if o.path.split('/').any(|p| p.is_empty() || p == "..") {
            return Some("The file isn't a proper path.".into());
        }
        let p = content_path_problems(&o.path);
        (!p.is_empty()).then(|| format!("The file {}.", p.join(", ")))
    }

    /// Start working the preview out again if something has changed, and show it.
    fn follow(&mut self, ctx: &egui::Context, a: &Around, view: &mut Viewport) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok((r, cat)) => {
                    self.loading = None;
                    self.cat = cat;
                    match r {
                        Ok(files) => {
                            self.fill_in(&files, a.host);
                            self.loaded = Some(Loaded {
                                parts: files.parts(),
                                files: Arc::new(files),
                            });
                        }
                        Err(e) => {
                            crashlog::action(format!("fbx not read: {e}"));
                            self.loaded = None;
                            self.error = Some(format!("Couldn't read it: {e}."));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.loaded = None;
                    self.error = Some("Couldn't read it: the file isn't a proper .fbx.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some((key, rx)) = &self.job {
            match rx.try_recv() {
                Ok(r) => {
                    let key = key.clone();
                    self.job = None;
                    let r = r.map(|(i, ws)| {
                        self.display(&i, ws, a, &key, view);
                        i
                    });
                    self.built = Some((key, r));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let key = key.clone();
                    self.job = None;
                    let e = "something went wrong; the crash log has the details".to_string();
                    self.built = Some((key, Err(e)));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(l) = &self.loaded else { return };
        if self.loading.is_some() || self.job.is_some() || self.problem(a).is_some() {
            return;
        }
        let key = self.key(a);
        if self.built.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let now = ctx.input(|i| i.time);
        if self.changed.0 != key {
            self.changed = (key.clone(), now);
        }
        let wait = 0.25 - (now - self.changed.1);
        if wait > 0.0 && self.built.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let dir = self
            .temp
            .join(COUNT.fetch_add(1, Ordering::Relaxed).to_string());
        let (tx, rx) = mpsc::channel();
        let (ws, cat, cache) = (a.ws.clone(), self.cat.clone(), self.cache.clone());
        let (files, opts, ctx) = (l.files.clone(), self.opts.clone(), ctx.clone());
        let host = a.host.filter(|_| opts.into);
        let host = host.map(|h| (h.file.to_path_buf(), h.at.clone(), h.mdl.clone()));
        std::thread::spawn(move || {
            let host = host.as_ref().map(|(file, at, mdl)| Host { file, at, mdl });
            let r = work_out(&ws, &cat, &cache, &files, &opts, host, true)
                .and_then(|i| Ok((write_preview(&i, &dir)?, i)))
                .map(|(content, i)| {
                    let mut ws = ws;
                    ws.other_mods.insert(PREVIEW.into(), content);
                    (i, ws)
                });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.job = Some((key, rx));
    }

    fn display(&mut self, i: &Import, ws: Workspace, a: &Around, key: &Key, view: &mut Viewport) {
        let Ok(mdl) = Mdl::parse(i.text.clone()) else {
            return;
        };
        let file = match &key.2 {
            Some(f) => f.clone(),
            None => a.ws.current.content_dir().join(&i.model),
        };
        view.set_model(ws, file, Some(mdl));
        self.shows = true;
    }

    fn write(&mut self, a: &Around) -> FbxEvent {
        let Some(l) = &self.loaded else {
            return FbxEvent::None;
        };
        let host = a.host;
        let r = work_out(
            a.ws,
            &self.cat,
            &self.cache,
            &l.files,
            &self.opts,
            host,
            false,
        )
        .and_then(|i| {
            for n in &i.notes {
                crashlog::action(format!("import fbx: {n}"));
            }
            let file = a.ws.current.content_dir().join(&i.model);
            let before = host
                .filter(|_| self.opts.into)
                .map(|h| h.mdl.file.src.as_str());
            let done = i.commit(a.ws, before, &a.backup, a.protected.clone())?;
            Ok((done, file))
        });
        match r {
            Ok((done, file)) => FbxEvent::Saved(done, file),
            Err(e) => {
                crashlog::action(format!("import fbx failed: {e}"));
                self.error = Some(format!("Nothing was imported: {e}."));
                FbxEvent::None
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, a: &Around, view: &mut Viewport) -> FbxEvent {
        if a.host.is_none() {
            self.opts.into = false;
        }
        if let (Some(l), Some(_)) = (&self.loaded, a.host) {
            let files = l.files.clone();
            self.fill_in(&files, a.host);
        }
        self.follow(ui.ctx(), a, view);
        let mut event = FbxEvent::None;
        let (mut open, mut save) = (true, false);
        egui::Panel::right("fbx-panel")
            .resizable(true)
            .default_size(390.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                open = panel_title(ui, ToolIcon::Import, "Import FBX");
                clear_of_scroll_bar(ui);
                if self.loaded.is_some() {
                    egui::Panel::bottom("fbx-foot")
                        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                        .show_separator_line(false)
                        .show(ui, |ui| save = self.foot(ui, a));
                }
                egui::ScrollArea::vertical()
                    .id_salt("fbx-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        event = self.body(ui, a);
                    });
            });
        if save {
            return self.write(a);
        }
        if open {
            event
        } else {
            FbxEvent::Close
        }
    }

    fn body(&mut self, ui: &mut egui::Ui, a: &Around) -> FbxEvent {
        ui.add_space(4.0);
        self.pick_file(ui, a);
        if self.loaded.is_none() {
            return FbxEvent::None;
        }
        let event = self.place(ui, a);
        self.size(ui);
        self.parts(ui);
        self.materials(ui, a);
        self.animations(ui);
        if !self.opts.into {
            self.distances(ui);
        }
        ui.add_space(8.0);
        event
    }

    fn pick_file(&mut self, ui: &mut egui::Ui, a: &Around) {
        let mut pick = None;
        ui.horizontal(|ui| {
            if theme::button(ui, "Choose an .fbx…").clicked() {
                pick = rfd::FileDialog::new()
                    .add_filter("FBX model", &["fbx", "FBX"])
                    .pick_file();
            }
            if let Some(f) = self.file.clone() {
                if theme::button(ui, "Read again")
                    .on_hover_text(
                        "Read the file again after exporting it anew. What is set here stays.",
                    )
                    .clicked()
                {
                    pick = Some(f);
                }
            }
        });
        if let Some(f) = pick {
            self.open(ui.ctx(), a.ws, &f);
        }
        if let Some(f) = &self.file {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            ui.label(RichText::new(name).strong())
                .on_hover_text(f.display().to_string());
        } else {
            ui.label(dim("Reads .fbx files from Blender and other 3D programs: parts, UVs, materials with their textures, animations and lights. Files that end in _lod0, _lod1 and so on are read together."));
        }
        if self.loading.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(dim("Reading it…"));
            });
        } else if self.loaded.is_none() {
            if let Some(e) = &self.error {
                ui.colored_label(theme::p().err, e);
            }
        }
    }

    /// The mod, and the model in it, that the import goes to.
    fn place(&mut self, ui: &mut egui::Ui, a: &Around) -> FbxEvent {
        step(ui, "1  Choose where it goes");
        if !a.has_mod {
            return self.new_mod(ui, a);
        }
        let open = a.host.map(|h| {
            let f = h.file.file_stem().unwrap_or_default();
            format!("Add to {}", f.to_string_lossy())
        });
        if let Some(open) = &open {
            let now = self.opts.into as usize;
            if let Some(i) = theme::segments(ui, "fbx-into", &["New model", open], now) {
                self.opts.into = i == 1;
            }
            ui.add_space(4.0);
        }
        match a.host.filter(|_| self.opts.into) {
            Some(h) => self.host_model(ui, h),
            None => {
                let o = &mut self.opts;
                form_row(
                    ui,
                    "File",
                    "Where the model goes in the mod's content folder. Its meshes, materials and textures go beside it.",
                    |ui| ui.add(egui::TextEdit::singleline(&mut o.path).desired_width(f32::INFINITY)),
                );
                let there = a.ws.current.content_dir().join(&o.path).is_file();
                if there {
                    ui.label(dim("This model is there already. It gets the new parts and keeps its details, lights and materials."));
                } else {
                    form_row(ui, "Name", "The name shown in the game", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut o.title).desired_width(f32::INFINITY),
                        )
                    });
                }
            }
        }
        FbxEvent::None
    }

    /// Without a mod open there's nowhere to put it: offer to make one.
    fn new_mod(&mut self, ui: &mut egui::Ui, a: &Around) -> FbxEvent {
        ui.label(dim(
            "No mod of your own is open. Open one, or make a new one for it.",
        ));
        let Some(dir) = &a.mods_dir else {
            ui.colored_label(
                theme::p().warn,
                "Set your staging area in Settings to make a new mod here.",
            );
            return FbxEvent::None;
        };
        if self.mod_name.is_empty() {
            self.mod_name = self.opts.title.chars().take(MAX_NAME_LEN).collect();
        }
        form_row(ui, "Mod name", "The name shown in the mod list", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.mod_name)
                    .char_limit(MAX_NAME_LEN)
                    .desired_width(f32::INFINITY),
            )
        });
        meant_for_row(ui, &mut self.meant_for, a.meant_for);
        let mut id = suggest_mod_id(&self.mod_name);
        if !a.author.is_empty() {
            id = format!("{}_{id}", suggest_mod_id(a.author));
        }
        let root = dir.join(format!("{id}_1"));
        ui.label(dim(&root.display().to_string()));
        if root.exists() {
            ui.colored_label(theme::p().warn, "There is a mod with that name already.");
        }
        let ok = !root.exists() && !self.mod_name.trim().is_empty();
        if theme::button_ex(ui, "Make the mod", theme::Kind::Normal, ok).clicked() {
            match make_mod(&root, &id, self.mod_name.trim(), a) {
                Ok(()) => return FbxEvent::NewMod(root),
                Err(e) => self.error = Some(format!("Couldn't make the mod: {e}.")),
            }
        }
        FbxEvent::None
    }

    fn host_model(&mut self, ui: &mut egui::Ui, h: Host) {
        let o = &mut self.opts;
        ui.checkbox(&mut o.replace, "Replace parts of the same name")
            .on_hover_text("A part that the model has already gets the new shape, and stays where it is with its materials. Unticked, it is added beside the old one under a new name.");
        let mut names = vec!["The model itself".to_string()];
        for n in h.mdl.nodes(0).iter().skip(1) {
            let n = leaf(&n.node_path).to_string();
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let now = match o.parent.is_empty() {
            true => Some(0),
            false => names.iter().position(|n| *n == o.parent),
        };
        form_row(
            ui,
            "Attach to",
            "New parts move with this part when it moves",
            |ui| {
                let w = ui.available_width();
                if let Some(i) = theme::dropdown(ui, "fbx-parent", w, &names, now, &o.parent) {
                    o.parent = match i {
                        0 => String::new(),
                        i => names[i].clone(),
                    };
                }
            },
        );
        let [x, y, z] = &mut o.position;
        form_row(
            ui,
            "Position",
            "Where the middle point (origin) of the .fbx goes on the model, in metres. X points forward, Y to the left and Z up.",
            |ui| {
                numbers(
                    ui,
                    &mut [
                        ("x ", x, 0.01, -1000.0..=1000.0, ""),
                        ("y ", y, 0.01, -1000.0..=1000.0, ""),
                        ("z ", z, 0.01, -1000.0..=1000.0, ""),
                    ],
                )
            },
        );
        if o.lods.len() > 1 {
            form_row(
                ui,
                "LODs",
                "The model's versions for different distances that get it. LOD 0 is the nearest.",
                |ui| {
                    for (i, on) in o.lods.iter_mut().enumerate() {
                        ui.checkbox(on, i.to_string());
                    }
                },
            );
        }
    }

    fn size(&mut self, ui: &mut egui::Ui) {
        step(ui, "2  Check size and direction");
        let size = match &self.built {
            Some((_, Ok(i))) => i.size.map(|(lo, hi)| [0, 1, 2].map(|k| hi[k] - lo[k])),
            _ => None,
        };
        if let Some([l, w, h]) = size {
            ui.label(format!("{l:.2} m long, {w:.2} m wide, {h:.2} m high"));
            let long = l.max(w).max(h);
            if !(0.02..=150.0).contains(&long) {
                ui.colored_label(theme::p().warn, "That is an unlikely size. The scale below corrects it. In Blender, 1 unit is 1 m.");
            }
            if !self.opts.into && w > l * 1.5 && w > 4.0 {
                ui.colored_label(
                    theme::p().warn,
                    "It is longer sideways than forwards. Vehicles in TPF3 point along X.",
                );
                if theme::button(ui, "Turn it a quarter").clicked() {
                    self.opts.turn = (self.opts.turn + 90.0).rem_euclid(360.0);
                }
            }
        }
        let o = &mut self.opts;
        form_row(ui, "Scale", "1 keeps the size it has in the file", |ui| {
            numbers(ui, &mut [("", &mut o.scale, 0.01, 0.0001..=10000.0, " ×")])
        });
        form_row(
            ui,
            "Turn",
            "Turns all of it about its origin, seen from above and anticlockwise",
            |ui| numbers(ui, &mut [("", &mut o.turn, 1.0, -360.0..=360.0, "°")]),
        );
    }

    fn parts(&mut self, ui: &mut egui::Ui) {
        let Some(l) = &self.loaded else { return };
        step(ui, "3  Tick the parts to import");
        for (name, tris) in &l.parts {
            let mut on = !self.opts.skip.contains(name);
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, name).changed() {
                    if on {
                        self.opts.skip.remove(name);
                    } else {
                        self.opts.skip.insert(name.clone());
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(dim(&triangles(*tris)));
                });
            });
        }
    }

    fn materials(&mut self, ui: &mut egui::Ui, a: &Around) {
        let Some(l) = &self.loaded else { return };
        if l.files.materials.is_empty() {
            return;
        }
        step(ui, "4  Choose the materials");
        // Those of the open model come first, then the types for a new one.
        let mut options: Vec<(String, Choice)> = Vec::new();
        if let Some(h) = a.host {
            for r in h.mdl.material_refs() {
                let Ok(p) = ResPath::parse(&r.path) else {
                    continue;
                };
                let at = p.resolve(&h.at.content_path, &h.at.scope);
                let name = at.content_path.rsplit('/').next().unwrap_or(&r.path);
                let entry = (format!("Use {name}"), Choice::Existing(at.clone()));
                if !options.contains(&entry) {
                    options.push(entry);
                }
            }
        }
        for t in &self.cat.types {
            options.push((format!("New: {}", t.name), Choice::New(t.name.clone())));
        }
        let shown: Vec<&str> = options.iter().map(|(n, _)| n.as_str()).collect();
        for (name, found) in &l.files.materials {
            let now = self.opts.materials.get(name).cloned();
            let at = options.iter().position(|(_, c)| Some(c) == now.as_ref());
            form_row(ui, name, name, |ui| {
                let w = ui.available_width();
                let salt = ("fbx-material", name);
                if let Some(i) = theme::dropdown(ui, salt, w, &shown, at, "As named in the file") {
                    self.opts
                        .materials
                        .insert(name.clone(), options[i].1.clone());
                }
            });
            if let Some(Choice::New(_)) = now {
                let mut list: Vec<String> = Vec::new();
                for m in found.maps.values().filter(|s| !s.is_plain()) {
                    let d = m.describe();
                    if !list.contains(&d) {
                        list.push(d);
                    }
                }
                let text = match list.is_empty() {
                    true => "No pictures, so it gets its plain colour".to_string(),
                    false => list.join(", "),
                };
                ui.indent(("fbx-maps", name), |ui| ui.label(dim(&text).small()));
            }
        }
        ui.checkbox(&mut self.opts.overwrite, "Overwrite materials that are there already")
            .on_hover_text("Materials and textures of the same name that the mod has already are written anew. Unticked, they stay as they are. Files that are replaced are backed up.");
    }

    fn animations(&mut self, ui: &mut egui::Ui) {
        if self.opts.clips.is_empty()
            || self
                .loaded
                .as_ref()
                .is_some_and(|l| l.files.clips.is_empty())
        {
            return;
        }
        step(ui, "5  Name the animations");
        ui.label(dim(
            "Each plays when the game sends the event of that name, such as open_doors_left.",
        ));
        for (clip, (event, on)) in &mut self.opts.clips {
            ui.horizontal(|ui| {
                ui.checkbox(on, "").on_hover_text("Import this animation");
                ui.add_enabled(
                    *on,
                    egui::TextEdit::singleline(event).desired_width(f32::INFINITY),
                )
                .on_hover_text(format!("\"{clip}\" in the file"));
            });
        }
    }

    fn distances(&mut self, ui: &mut egui::Ui) {
        let n = self.opts.ranges.len();
        if n < 2 {
            return;
        }
        step(ui, "Distances");
        let counts = match &self.built {
            Some((_, Ok(i))) => i.lods.clone(),
            _ => Vec::new(),
        };
        for i in 0..n {
            let note = counts
                .get(i)
                .map(|(t, _)| triangles(*t))
                .unwrap_or_default();
            let mut to = self.opts.ranges[i].1;
            form_row(
                ui,
                &format!("LOD {i} to"),
                "How far from the camera this version is shown. The next one takes over from there.",
                |ui| {
                    if numbers(ui, &mut [("", &mut to, 5.0, 1.0..=100_000.0, " m")]) {
                        self.opts.ranges[i].1 = to;
                        if let Some(next) = self.opts.ranges.get_mut(i + 1) {
                            next.0 = to;
                        }
                    }
                },
            )
            ;
            ui.label(dim(&note).small());
        }
    }

    /// The bottom of the panel. True if Import was clicked.
    fn foot(&mut self, ui: &mut egui::Ui, a: &Around) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let problem = self.problem(a);
        let mut ready = false;
        if let Some(p) = &problem {
            ui.colored_label(theme::p().warn, p);
        } else {
            match &self.built {
                Some((_, Err(e))) => {
                    ui.colored_label(theme::p().err, format!("Can't import this: {e}."));
                }
                Some((k, Ok(i))) => {
                    if !i.notes.is_empty() {
                        egui::ScrollArea::vertical()
                            .id_salt("fbx-notes")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                for n in &i.notes {
                                    ui.label(RichText::new(format!("• {n}")).small());
                                }
                            });
                    }
                    ready = *k == self.key(a);
                }
                None => {}
            }
        }
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        let label = match self.opts.into {
            true => "Add to the model",
            false => "Import the model",
        };
        theme::wide_primary(ui, label, ready)
            .on_hover_text("Writes the files into the open mod. Undo is in the status bar.")
            .clicked()
    }
}

fn dim(t: &str) -> RichText {
    RichText::new(t).color(theme::p().text_dim)
}

fn triangles(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + if n == 1 { " triangle" } else { " triangles" }
}

fn work_out(
    ws: &Workspace,
    cat: &Catalog,
    cache: &Cache,
    files: &Files,
    o: &Options,
    host: Option<Host>,
    preview: bool,
) -> Result<Import, String> {
    let clips = o
        .clips
        .iter()
        .filter(|(_, (_, on))| *on)
        .map(|(c, (e, _))| (c.clone(), e.clone()))
        .collect();
    let lods: Vec<usize> = (0..o.lods.len()).filter(|i| o.lods[*i]).collect();
    let target = match host.filter(|_| o.into) {
        Some(h) => Target::Parts {
            at: h.at,
            mdl: h.mdl,
            parent: &o.parent,
            position: o.position,
            lods: &lods,
            replace: o.replace,
        },
        None => Target::Model {
            path: &o.path,
            title: &o.title,
            ranges: &o.ranges,
        },
    };
    let spec = Spec {
        files,
        target,
        turn: o.turn,
        scale: o.scale,
        skip: &o.skip,
        materials: &o.materials,
        clips: &clips,
        overwrite_materials: o.overwrite,
        preview: preview.then_some(PREVIEW),
    };
    build::build(ws, cat, cache, &spec)
}

/// Put the files of a preview below `dir`. Returns their content folder.
fn write_preview(i: &Import, dir: &Path) -> Result<PathBuf, String> {
    let content = dir.join("content");
    for (p, b) in &i.files {
        let f = content.join(p);
        let made = f.parent().map_or(Ok(()), std::fs::create_dir_all);
        made.and_then(|_| std::fs::write(&f, b))
            .map_err(|e| format!("can't write the preview to {}: {e}", f.display()))?;
    }
    Ok(content)
}

fn make_mod(root: &Path, id: &str, name: &str, a: &Around) -> Result<(), String> {
    let info = ModInfo {
        name: name.to_string(),
        summary: None,
        description: None,
        authors: match a.author.is_empty() {
            true => Vec::new(),
            false => vec![Author {
                name: a.author.to_string(),
                role: None,
                extra: Default::default(),
            }],
        },
        tags: Vec::new(),
        extra: Default::default(),
    };
    let mut w = WritePlan::new();
    w.add(
        root.join("mod.json"),
        ModJson::new(id).to_json().into_bytes(),
    );
    w.add(
        root.join("_metadata/modinfo.json"),
        info.to_json().into_bytes(),
    );
    w.commit(&CommitOptions {
        allow_overwrite: false,
        backup_dir: None,
        protected: a.protected.clone(),
    })
    .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("content")).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_are_easy_to_read() {
        assert_eq!(super::triangles(1), "1 triangle");
        assert_eq!(super::triangles(1234567), "1,234,567 triangles");
        assert_eq!(super::triangles(120), "120 triangles");
    }
}
