//! The Materials panel: change a material's type with the textures and settings it
//! takes, or make a new material and put parts of the model on it.
//!
//! Everything is tried out on a draft of the `.mtl` text and written in one go.
//! What the types are and how the text is edited is in [`tpf3_formats::material`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::{self, Done};
use tpf3_formats::lua::{Node, Value};
use tpf3_formats::material::{
    self, Catalog, Field, Group, Kind, Known, Setting, Template, TypeInfo,
};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mdl_edit::{self, num};
use tpf3_formats::mtl::{friendly_map_name, type_is_skinned, type_needs_uv1, Mtl};
use tpf3_formats::needs;
use tpf3_formats::path::{reference_to, Resolved, Scope};
use tpf3_formats::scene;
use tpf3_formats::workspace::{Location, Workspace};
use tpf3_formats::write::is_protected;

use crate::tex_browser::{where_it_goes, BrowserEvent, Target, TexBrowser};
use crate::theme;
use crate::tool_icons::{
    clear_of_scroll_bar, form_row, numbers, panel_title, reset_button, step, ToolIcon, RESET,
};

pub enum MaterialEvent {
    None,
    Close,
    /// A material was picked: light it up in the 3D view.
    Picked(String),
    /// Saved. The path is how the model names the material, if it uses it.
    Saved(Done, Option<String>),
}

/// The material being worked on, as it is on disk.
struct Source {
    file: PathBuf,
    at: Resolved,
    /// It isn't this mod's, so it can only be copied.
    foreign: bool,
}

/// A texture file that saving writes along with the material.
struct NewFile {
    map: String,
    file: PathBuf,
    /// The path to it as written in the draft.
    written: String,
    bytes: Vec<u8>,
    /// Made here in one colour, so it's named after the material.
    plain: bool,
}

/// Parts of the model that go by one name and use one material, in every LOD.
struct Part {
    node: String,
    material: String,
    /// (LOD, node path, slot) of each.
    slots: Vec<(usize, String, usize)>,
}

/// What was asked for while there are unsaved changes.
enum Next {
    Close,
    Pick(String),
    New(Option<String>),
    Change,
}

type MeshInfo = HashMap<String, Vec<String>>;

/// What of a material is unfolded, kept from one save to the next.
#[derive(Clone)]
pub struct View {
    /// The settings that are open.
    open: BTreeSet<&'static str>,
    /// Its textures are listed rather than its settings.
    textures: bool,
}

pub struct MaterialWindow {
    pub file: PathBuf,
    at: Resolved,
    mdl_src: String,
    catalog: Option<Arc<Catalog>>,
    loading: Option<Receiver<(Arc<Catalog>, MeshInfo)>>,
    /// The vertex attributes of each mesh, by its path in the model.
    meshes: MeshInfo,
    new: bool,
    /// The material worked on, or that a new one starts from, as the model names it.
    pick: Option<String>,
    source: Option<Source>,
    /// The text the draft started as: the file's, or what a new material starts from.
    original: String,
    draft: String,
    group: Group,
    /// The texture whose choices are open.
    slot: Option<String>,
    view: View,
    /// The list of types is open. Always so for a new material.
    types_open: bool,
    browser: Option<TexBrowser>,
    files: Vec<NewFile>,
    name: String,
    /// Indices of the parts a new material is for.
    uses: BTreeSet<usize>,
    others: Vec<String>,
    others_rx: Option<Receiver<Vec<String>>>,
    ask: Option<Next>,
    /// What was last picked in the model's own list of materials.
    selected: Option<String>,
    error: Option<String>,
}

/// The catalogue takes a moment to read, and only depends on where the game is.
fn catalog_for(ws: &Workspace) -> Arc<Catalog> {
    type Cached = Option<(Option<PathBuf>, Arc<Catalog>)>;
    static LAST: Mutex<Cached> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((base, c)) = &*last {
        if *base == ws.base_content && base.is_some() {
            return c.clone();
        }
    }
    let c = Arc::new(Catalog::load(ws));
    *last = Some((ws.base_content.clone(), c.clone()));
    c
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn stem(path: &str) -> &str {
    let n = file_name(path);
    n.rsplit_once('.').map_or(n, |(s, _)| s)
}

impl MaterialWindow {
    pub fn new(
        ws: &Workspace,
        file: &Path,
        mut at: Resolved,
        mdl: &Mdl,
        pick: Option<String>,
        protected: &[PathBuf],
    ) -> Self {
        // Spelled the one way, so that paths inside this mod come out short.
        if ws.is_current(&at.scope) {
            at.scope = Scope::Current;
        }
        let mut w = MaterialWindow {
            file: file.to_path_buf(),
            at,
            mdl_src: mdl.file.src.clone(),
            catalog: None,
            loading: None,
            meshes: HashMap::new(),
            new: false,
            pick: None,
            source: None,
            original: String::new(),
            draft: String::new(),
            group: Group::Solid,
            slot: None,
            view: View {
                open: ["albedo_scale"].into(),
                textures: false,
            },
            types_open: false,
            browser: None,
            files: Vec::new(),
            name: String::new(),
            uses: BTreeSet::new(),
            others: Vec::new(),
            others_rx: None,
            ask: None,
            selected: None,
            error: None,
        };
        w.load(ws, mdl);
        if let Some(p) = pick.or_else(|| mdl.material_refs().into_iter().next().map(|r| r.path)) {
            w.pick(ws, &p, protected);
        }
        w
    }

    /// Read the types and what the meshes hold, off the UI thread.
    fn load(&mut self, ws: &Workspace, mdl: &Mdl) {
        self.mdl_src = mdl.file.src.clone();
        let (tx, rx) = mpsc::channel();
        let (ws, file, at) = (ws.clone(), self.file.clone(), self.at.clone());
        let meshes: BTreeSet<String> = mdl.mesh_refs().into_iter().map(|m| m.path).collect();
        std::thread::spawn(move || {
            let info = meshes
                .into_iter()
                .filter_map(|m| {
                    let f = scene::find_ref(&ws, &file, Some(&at), &m).ok()?;
                    let a = tpf3_formats::msh::vertex_attrs(&std::fs::read_to_string(f).ok()?)?;
                    Some((m, a))
                })
                .collect();
            let _ = tx.send((catalog_for(&ws), info));
        });
        self.loading = Some(rx);
    }

    /// Whether anything would be lost by leaving.
    pub fn is_dirty(&self) -> bool {
        self.draft != self.original
    }

    /// The file being changed and its text with the changes so far, for the 3D view.
    pub fn preview(&self) -> Option<(&Path, &str)> {
        let s = self.source.as_ref()?;
        (!self.new && !s.foreign).then_some((s.file.as_path(), self.draft.as_str()))
    }

    pub fn view(&self) -> View {
        self.view.clone()
    }

    pub fn set_view(&mut self, v: View) {
        self.view = v;
    }

    /// The material worked on, as the model names it.
    pub fn picked(&self) -> Option<&str> {
        self.pick.as_deref()
    }

    fn reset(&mut self) {
        self.slot = None;
        self.browser = None;
        self.files.clear();
        self.others.clear();
        self.others_rx = None;
        self.error = None;
        self.ask = None;
    }

    fn read(
        &self,
        ws: &Workspace,
        p: &str,
        protected: &[PathBuf],
    ) -> Result<(Source, String), String> {
        let file = scene::find_ref(ws, &self.file, Some(&self.at), p)?;
        let at = ws
            .resolve_file(&file)
            .ok_or("it isn't in the game or any mod the editor knows")?;
        let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        Mtl::parse(text.as_str()).map_err(|e| e.to_string())?;
        let foreign = !ws.is_current(&at.scope)
            || is_protected(&file, protected)
            || file.starts_with(tpf3_formats::archive::cache_dir());
        Ok((Source { file, at, foreign }, text))
    }

    /// Work on the material the model names `p`.
    pub fn pick(&mut self, ws: &Workspace, p: &str, protected: &[PathBuf]) {
        self.reset();
        self.new = false;
        self.types_open = false;
        self.pick = Some(p.to_string());
        self.source = None;
        self.draft.clear();
        self.original.clear();
        match self.read(ws, p, protected) {
            Ok((s, text)) => {
                if !s.foreign {
                    let (tx, rx) = mpsc::channel();
                    let (ws, me, target) =
                        (ws.clone(), self.file.clone(), s.at.content_path.clone());
                    std::thread::spawn(move || {
                        let v = fileops::find_references(&ws, &target)
                            .into_iter()
                            .filter(|r| r.file != me && r.content_path.ends_with(".mdl"))
                            .map(|r| r.content_path)
                            .collect();
                        let _ = tx.send(v);
                    });
                    self.others_rx = Some(rx);
                }
                self.source = Some(s);
                self.original = text.clone();
                self.draft = text;
            }
            Err(e) => self.error = Some(format!("Can't read this material: {e}")),
        }
        self.show_group();
    }

    /// Start a new material, as a copy of the one the model names `from` or empty.
    pub fn start_new(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        from: Option<String>,
        protected: &[PathBuf],
    ) {
        self.reset();
        self.new = true;
        self.view.textures = true;
        self.source = None;
        self.pick = from;
        self.draft = material::blank("PHYSICAL_NRML_MAP");
        let base = match &self.pick {
            Some(p) => stem(p),
            None => stem(&self.at.content_path),
        };
        self.name = self.free_name(ws, &format!("{base}_new"));
        if let Some(p) = self.pick.clone() {
            let to = self.target(ws);
            match self
                .read(ws, &p, protected)
                .and_then(|(s, t)| material::text_for_copy(&t, &s.at, &to))
            {
                Ok(t) => self.draft = t,
                Err(e) => self.error = Some(format!("Can't start from that material: {e}")),
            }
        }
        self.original = self.draft.clone();
        let parts = parts(mdl);
        self.uses = (0..parts.len())
            .filter(|i| Some(&parts[*i].material) == self.pick.as_ref())
            .collect();
        self.show_group();
    }

    /// Where new materials of this model go: beside those it has, or in `mat/`.
    fn folder(&self, ws: &Workspace) -> String {
        let dir = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_string();
        let theirs = Mdl::parse(self.mdl_src.as_str())
            .ok()
            .into_iter()
            .flat_map(|m| m.material_refs())
            .filter_map(|r| {
                let r = tpf3_formats::path::ResPath::parse(&r.path)
                    .ok()?
                    .resolve(&self.at.content_path, &self.at.scope);
                ws.is_current(&r.scope).then(|| dir(&r.content_path))
            })
            .next();
        theirs.unwrap_or_else(|| {
            format!("{}/mat", dir(&self.at.content_path))
                .trim_start_matches('/')
                .to_string()
        })
    }

    /// Where the material being worked on is, or will be.
    fn target(&self, ws: &Workspace) -> Resolved {
        match &self.source {
            Some(s) => s.at.clone(),
            None => Resolved {
                scope: Scope::Current,
                content_path: format!("{}/{}.mtl", self.folder(ws), self.name.trim())
                    .trim_start_matches('/')
                    .to_string(),
            },
        }
    }

    fn target_file(&self, ws: &Workspace) -> PathBuf {
        match &self.source {
            Some(s) => s.file.clone(),
            None => ws.current.content_dir().join(self.target(ws).content_path),
        }
    }

    fn free_name(&self, ws: &Workspace, base: &str) -> String {
        let dir = ws.current.content_dir().join(self.folder(ws));
        (1..)
            .map(|i| match i {
                1 => base.to_string(),
                i => format!("{base}_{i}"),
            })
            .find(|n| !dir.join(format!("{n}.mtl")).exists())
            .unwrap_or_else(|| base.to_string())
    }

    /// Why the new material can't have the name typed, if it can't.
    fn name_problem(&self, ws: &Workspace) -> Option<String> {
        if !self.new {
            return None;
        }
        let n = self.name.trim();
        if n.is_empty() {
            return Some("Give the material a name.".into());
        }
        if n.contains(['/', '\\', '.']) {
            return Some("The name can't have / \\ or . in it.".into());
        }
        let to = self.target(ws);
        if let Some(p) = tpf3_formats::names::content_path_problems(&to.content_path).first() {
            return Some(format!("The name {p}."));
        }
        let file = ws.current.content_dir().join(&to.content_path);
        let dir = file.parent()?;
        let want = format!("{n}.mtl").to_lowercase();
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().to_lowercase() == want)
            .then(|| format!("There is already a material called {n}."))
    }

    fn material(&self) -> Option<Mtl> {
        Mtl::parse(self.draft.as_str())
            .ok()
            .filter(|_| !self.draft.is_empty())
    }

    fn show_group(&mut self) {
        let Some(m) = self.material() else { return };
        let c = Catalog::default();
        let c = self.catalog.as_deref().unwrap_or(&c);
        if let Some(t) = m.material_type().and_then(|t| c.get(t)) {
            self.group = t.group;
        }
    }

    /// Take over a changed draft, or say why there is none.
    fn change(&mut self, r: Result<String, String>) {
        match r {
            Ok(t) => {
                self.draft = t;
                self.error = None;
                // New textures the draft no longer names aren't written.
                if let Some(m) = self.material() {
                    let maps = m.textures();
                    self.files
                        .retain(|f| maps.iter().any(|t| t.path == f.written));
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Give a texture slot the file picked in the browser.
    fn use_texture(&mut self, ws: &Workspace, cat: &Catalog, map: &str, file: &Path) {
        let at = self.target(ws);
        let (written, copy) = match where_it_goes(ws, &at, file) {
            Some(Target::Reference(r)) => (r, None),
            Some(Target::CopyInto(dir)) => {
                let name = file.file_name().unwrap_or_default();
                let dest = dir.join(name);
                let Ok(bytes) = std::fs::read(file) else {
                    self.error = Some(format!("Can't read {}.", file.display()));
                    return;
                };
                let taken = std::fs::read(&dest).is_ok_and(|b| b != bytes)
                    || self
                        .files
                        .iter()
                        .any(|f| f.file == dest && f.bytes != bytes);
                if taken {
                    self.error = Some(format!(
                        "A different {} is already in {}. Rename one of them first.",
                        name.to_string_lossy(),
                        dir.display()
                    ));
                    return;
                }
                (
                    format!("tex/{}", name.to_string_lossy()),
                    Some((dest, bytes)),
                )
            }
            None => {
                self.error = Some("The mod's content folder couldn't be found.".into());
                return;
            }
        };
        let on_disk = match ws.resolve_file(file).map(|r| ws.locate(&r)) {
            Some(Location::Found(f)) => f,
            _ => file.to_path_buf(),
        };
        let r = material::set_texture(&self.draft, map, &written, cat).and_then(|t| {
            if map.contains("normal") && material::is_two_channel(&on_disk) {
                material::set_texture_option(&t, map, "redGreen", Some("true"))
            } else {
                Ok(t)
            }
        });
        if r.is_ok() {
            if let Some((file, bytes)) = copy {
                self.files.push(NewFile {
                    map: map.into(),
                    file,
                    written: written.clone(),
                    bytes,
                    plain: false,
                });
            }
            self.browser = None;
        }
        self.change(r);
    }

    /// Give a texture slot a new picture in one colour.
    fn use_plain(&mut self, ws: &Workspace, cat: &Catalog, map: &str) {
        let Some((ext, bytes)) = material::plain_file(map) else {
            return;
        };
        let target = self.target_file(ws);
        let stem = target
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = target.parent().map(|d| d.join("tex")).unwrap_or_default();
        let suffix = material::map_suffix(map);
        let name = (1..)
            .map(|i| match i {
                1 => format!("{stem}_{suffix}.{ext}"),
                i => format!("{stem}_{suffix}_{i}.{ext}"),
            })
            .find(|n| {
                let f = dir.join(n);
                !f.exists() && !self.files.iter().any(|x| x.file == f && x.map != map)
            })
            .unwrap_or_default();
        let written = format!("tex/{name}");
        let r = material::set_texture(&self.draft, map, &written, cat).and_then(|t| {
            // Left over from the texture before, it would misread this one.
            material::set_texture_option(&t, map, "redGreen", None)
        });
        if r.is_ok() {
            self.files.retain(|f| f.map != map);
            self.files.push(NewFile {
                map: map.into(),
                file: dir.join(&name),
                written,
                bytes,
                plain: true,
            });
        }
        self.change(r);
    }

    /// Name the plain textures after the material again once its name changed.
    fn rename_plain(&mut self, ws: &Workspace, cat: &Catalog) {
        let maps: Vec<String> = self
            .files
            .iter()
            .filter(|f| f.plain)
            .map(|f| f.map.clone())
            .collect();
        for m in maps {
            self.use_plain(ws, cat, &m);
        }
    }

    fn save(
        &mut self,
        ws: &Workspace,
        mdl: &Mdl,
        protected: Vec<PathBuf>,
        backup: &Path,
    ) -> MaterialEvent {
        let file = self.target_file(ws);
        let name = file_name(&self.target(ws).content_path).to_string();
        if let Some(s) = &self.source {
            if std::fs::read_to_string(&s.file).ok().as_deref() != Some(self.original.as_str()) {
                self.error = Some("The material was changed outside this panel since it was opened. Discard your changes to read it again.".into());
                return MaterialEvent::None;
            }
        }
        let mut files: Vec<(PathBuf, Option<Vec<u8>>)> = self
            .files
            .iter()
            .map(|f| (f.file.clone(), Some(f.bytes.clone())))
            .collect();
        files.push((file, Some(self.draft.clone().into_bytes())));
        let mut select = self.pick.clone();
        let kind = self
            .material()
            .and_then(|m| m.material_type().map(str::to_string))
            .unwrap_or_default();
        let mut message = format!("Saved {name} as {kind}");
        if self.new {
            let reference = reference_to(&self.at, &self.target(ws));
            let parts = parts(mdl);
            let slots: BTreeSet<&(usize, String, usize)> = self
                .uses
                .iter()
                .filter_map(|i| parts.get(*i))
                .flat_map(|p| &p.slots)
                .collect();
            message = format!("Made {name} ({kind})");
            select = None;
            if !slots.is_empty() {
                let text = mdl.rewrite_materials(|r| {
                    slots
                        .contains(&(r.lod, r.node_path.clone(), r.slot))
                        .then(|| reference.clone())
                });
                match text {
                    // Last, so the model never names a material that isn't there yet.
                    Ok(t) => files.push((self.file.clone(), Some(t.into_bytes()))),
                    Err(e) => {
                        self.error = Some(format!("Couldn't change the model: {e}"));
                        return MaterialEvent::None;
                    }
                }
                select = Some(reference);
            }
        }
        for note in needs::add_to(ws, &mut files) {
            message.push_str(". ");
            message.push_str(&note);
        }
        crashlog::action(format!("material: {message}"));
        match fileops::write_files(message, files, backup, protected) {
            Ok(done) => MaterialEvent::Saved(done, select),
            Err(e) => {
                self.error = Some(format!("Couldn't save: {e}"));
                MaterialEvent::None
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok((c, m)) => {
                    self.catalog = Some(c);
                    self.meshes = m;
                    self.loading = None;
                    self.show_group();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.catalog = Some(Arc::new(Catalog::default()));
                }
            }
        }
        if let Some(rx) = &self.others_rx {
            match rx.try_recv() {
                Ok(v) => {
                    self.others = v;
                    self.others_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
                Err(mpsc::TryRecvError::Disconnected) => self.others_rx = None,
            }
        }
    }

    /// Do `next` now, or ask first if there are changes to lose.
    fn go(
        &mut self,
        next: Next,
        ws: &Workspace,
        mdl: &Mdl,
        protected: &[PathBuf],
        ev: &mut MaterialEvent,
    ) {
        if self.is_dirty() && self.ask.is_none() {
            self.ask = Some(next);
            return;
        }
        self.ask = None;
        match next {
            Next::Close => *ev = MaterialEvent::Close,
            Next::Pick(p) => {
                self.pick(ws, &p, protected);
                *ev = MaterialEvent::Picked(p);
            }
            Next::New(from) => self.start_new(ws, mdl, from, protected),
            Next::Change => {
                let p = self
                    .pick
                    .clone()
                    .or_else(|| mdl.material_refs().into_iter().next().map(|r| r.path));
                if let Some(p) = p {
                    self.pick(ws, &p, protected);
                    *ev = MaterialEvent::Picked(p);
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        selected: Option<&str>,
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> MaterialEvent {
        if mdl.file.src != self.mdl_src {
            self.load(ws, mdl);
            self.uses.clear();
        }
        self.poll(&ui.ctx().clone());
        let mut ev = MaterialEvent::None;
        let mut next = None;
        // Follow the model's list of materials.
        if self.selected.as_deref() != selected {
            self.selected = selected.map(str::to_string);
            if !self.new && selected != self.pick.as_deref() {
                next = selected.map(|s| Next::Pick(s.to_string()));
            }
        }
        egui::Panel::right("material-panel")
            .resizable(true)
            .default_size(400.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                if !panel_title(ui, ToolIcon::Ball, "Materials") {
                    next = Some(Next::Close);
                }
                clear_of_scroll_bar(ui);
                let Some(cat) = self.catalog.clone() else {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading the material types…");
                    });
                    return;
                };
                let mut save = false;
                egui::Panel::bottom("material-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        save = self.foot(ui, ws, mdl, &cat, &protected, &mut ev);
                    });
                egui::ScrollArea::vertical()
                    .id_salt("material-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.add_space(6.0);
                        let ways = ["Change a material", "New material"];
                        if let Some(i) =
                            theme::segments(ui, "material-way", &ways, usize::from(self.new))
                        {
                            next = Some(match i {
                                0 => Next::Change,
                                _ => Next::New(self.pick.clone()),
                            });
                        }
                        if let Some(n) = self.which(ui, ws, mdl, &cat) {
                            next = Some(n);
                        }
                        if self.source.as_ref().is_some_and(|s| s.foreign) {
                            return;
                        }
                        let Some(m) = self.material() else { return };
                        self.types(ui, mdl, &m, &cat);
                        let Some(m) = self.material() else { return };
                        let kind = m.material_type().and_then(|t| cat.get(t)).cloned();
                        step(ui, "3  Settings and textures");
                        let tabs = ["Settings", "Textures"];
                        let at = usize::from(self.view.textures);
                        if let Some(i) = theme::segments(ui, "material-tab", &tabs, at) {
                            self.view.textures = i == 1;
                        }
                        ui.add_space(4.0);
                        if self.view.textures {
                            self.textures(ui, ws, &m, kind.as_ref(), &cat);
                        } else {
                            self.settings(ui, &m, kind.as_ref());
                        }
                    });
                if save {
                    ev = self.save(ws, mdl, protected.clone(), &backup);
                }
            });
        if let Some(n) = next {
            self.go(n, ws, mdl, &protected, &mut ev);
        }
        ev
    }

    /// The bottom of the panel: what's wrong, and the button. True to save.
    fn foot(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        cat: &Catalog,
        protected: &[PathBuf],
        ev: &mut MaterialEvent,
    ) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        if self.ask.is_some() {
            ui.colored_label(
                theme::p().warn,
                "This material has changes that aren't saved.",
            );
            let mut discard = false;
            let mut stay = false;
            theme::button_group(ui, |ui| {
                ui.horizontal(|ui| {
                    discard = theme::button(ui, "Discard them").clicked();
                    stay = theme::button(ui, "Keep editing").clicked();
                });
            });
            if stay {
                self.ask = None;
            } else if discard {
                if let Some(n) = self.ask.take() {
                    self.files.clear();
                    self.draft = self.original.clone();
                    self.new = false;
                    self.go(n, ws, mdl, protected, ev);
                }
            }
            return false;
        }
        let Some(m) = self.material() else {
            return false;
        };
        if self.source.as_ref().is_some_and(|s| s.foreign) {
            return false;
        }
        let problem = self.name_problem(ws);
        if let Some(p) = &problem {
            ui.colored_label(theme::p().warn, p);
        }
        if let Some(t) = m.material_type().and_then(|t| cat.get(t)) {
            let set = m.textures();
            let missing: Vec<&str> = t
                .maps
                .iter()
                .filter(|x| !material::is_optional(x) && !set.iter().any(|s| &s.map == *x))
                .map(|x| friendly_map_name(x))
                .collect();
            if !missing.is_empty() {
                ui.colored_label(
                    theme::p().warn,
                    format!("No texture yet for: {}.", missing.join(", ")),
                );
            }
        }
        if !self.others.is_empty() && self.is_dirty() && !self.new {
            let n = self.others.len();
            ui.colored_label(
                theme::p().warn,
                format!(
                    "{n} other model{} of this mod use{} this material and will change too.",
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "s" } else { "" }
                ),
            )
            .on_hover_text(self.others.join("\n"));
        }
        if self.new && self.uses.is_empty() {
            ui.label(
                RichText::new("No part is ticked, so nothing will use it yet.")
                    .color(theme::p().text_dim),
            );
        }
        let ready = problem.is_none() && (self.new || self.is_dirty());
        let label = if self.new {
            "Make the material"
        } else {
            "Save the material"
        };
        if !self.new && self.is_dirty() {
            let undo = theme::button(ui, "Discard changes")
                .on_hover_text("Go back to the material as it is on disk")
                .clicked();
            if undo {
                if let Some(p) = self.pick.clone() {
                    self.pick(ws, &p, protected);
                }
                return false;
            }
        }
        theme::wide_primary(ui, label, ready)
            .on_hover_text("Write the .mtl and any new textures. The old file goes to the editor's backups, and Undo is in the status bar.")
            .clicked()
    }

    /// Step 1: the material to change, or what the new one is called and is for.
    fn which(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        mdl: &Mdl,
        cat: &Catalog,
    ) -> Option<Next> {
        let mut next = None;
        let mut paths: Vec<String> = Vec::new();
        for r in mdl.material_refs() {
            if !paths.contains(&r.path) {
                paths.push(r.path);
            }
        }
        let here = self
            .pick
            .as_ref()
            .and_then(|p| paths.iter().position(|x| x == p));
        if self.new {
            step(ui, "1  Name it");
            let mut from = vec!["Nothing (an empty material)".to_string()];
            from.extend(paths.iter().map(|p| file_name(p).to_string()));
            form_row(
                ui,
                "Start from",
                "Copy the textures and settings of a material of this model, or start empty",
                |ui| {
                    let w = ui.available_width();
                    let at = here.map_or(0, |i| i + 1);
                    if let Some(i) = theme::dropdown(ui, "material-from", w, &from, Some(at), "") {
                        next = Some(Next::New((i > 0).then(|| paths[i - 1].clone())));
                    }
                },
            );
            let named = form_row(ui, "Name", "The name of the .mtl file", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.name).desired_width(ui.available_width()),
                )
                .changed()
            });
            if named && self.name_problem(ws).is_none() {
                self.rename_plain(ws, cat);
            }
            ui.label(
                RichText::new(format!("Goes in {}/", self.folder(ws)))
                    .small()
                    .color(theme::p().muted),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Tick the parts of the model to put it on, in every LOD.")
                    .color(theme::p().text_dim),
            );
            egui::ScrollArea::vertical()
                .id_salt("material-parts")
                .max_height(150.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (i, p) in parts(mdl).iter().enumerate() {
                        let mut on = self.uses.contains(&i);
                        let r = ui
                            .checkbox(&mut on, format!("{} · {}", p.node, file_name(&p.material)))
                            .on_hover_text(format!(
                                "Now uses {}\nIn {} place{}",
                                p.material,
                                p.slots.len(),
                                if p.slots.len() == 1 { "" } else { "s" }
                            ));
                        if r.changed() {
                            if on {
                                self.uses.insert(i);
                            } else {
                                self.uses.remove(&i);
                            }
                        }
                    }
                });
            return next;
        }
        step(ui, "1  Pick the material");
        if paths.is_empty() {
            ui.label("This model has no materials.");
            return None;
        }
        let names: Vec<&str> = paths.iter().map(|p| file_name(p)).collect();
        let w = ui.available_width();
        if let Some(i) = theme::dropdown(ui, "material-pick", w, &names, here, "Pick one") {
            next = Some(Next::Pick(paths[i].clone()));
        }
        if let Some(s) = self.source.as_ref().filter(|s| s.foreign) {
            ui.add_space(4.0);
            ui.colored_label(
                theme::p().warn,
                format!(
                    "This material belongs to {}, so it can't be changed. A copy of it in your mod can.",
                    s.at.scope
                ),
            );
            if theme::button(ui, "Make a copy to change").clicked() {
                next = Some(Next::New(self.pick.clone()));
            }
        }
        next
    }

    /// Step 2: the type.
    fn types(&mut self, ui: &mut egui::Ui, mdl: &Mdl, m: &Mtl, cat: &Catalog) {
        let now = m.material_type().unwrap_or_default().to_string();
        let mut to = None;
        if self.new || self.types_open || cat.get(&now).is_none() {
            step(ui, "2  Choose its type");
            to = self.type_list(ui, &now, cat);
        } else {
            step(ui, "2  Its type");
        }
        let t = cat.get(&now);
        ui.add_space(4.0);
        ui.label(RichText::new(&now).strong());
        match t {
            Some(t) => {
                ui.label(RichText::new(t.about()).color(theme::p().text_dim));
                if t.is_guess() {
                    ui.colored_label(theme::p().warn, "The docs don't say which textures this type takes. Those below are judged by its name. With the game folder set in Settings, the editor reads them from the game.");
                }
                for w in self.mesh_warnings(mdl, t) {
                    ui.colored_label(theme::p().warn, w);
                }
            }
            None => {
                ui.colored_label(theme::p().warn, "The editor doesn't know this type, so it can't tell which textures it takes. Pick a type above to change it.");
            }
        }
        if !self.new && !self.types_open && t.is_some() {
            self.types_open = theme::small_button(ui, "Change type…")
                .on_hover_text("Choose another of the game's material types")
                .clicked();
        }
        if let Some(t) = to {
            crashlog::action(format!("material type: {now} -> {}", t.name));
            self.slot = None;
            self.browser = None;
            let r = material::change_type(&self.draft, &self.original, &t, cat);
            self.change(r);
        }
    }

    /// Every type, by group. Returns the one clicked.
    fn type_list(&mut self, ui: &mut egui::Ui, now: &str, cat: &Catalog) -> Option<TypeInfo> {
        let names = Group::ALL.map(Group::label);
        let at = Group::ALL.iter().position(|g| *g == self.group);
        if let Some(i) = theme::segments(ui, "material-group", &names, at.unwrap_or(0)) {
            self.group = Group::ALL[i];
        }
        ui.add_space(2.0);
        let mut to = None;
        egui::ScrollArea::vertical()
            .id_salt(("material-types", self.group.label()))
            .max_height(176.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for t in cat.types.iter().filter(|t| t.group == self.group) {
                    let r = theme::noted_row(ui, &t.name, "", t.name == now)
                        .on_hover_text(format!("{}\n{}", t.name, t.about()));
                    if r.clicked() && t.name != now {
                        to = Some(t.clone());
                    }
                }
            });
        to
    }

    /// What the type needs that the meshes using the material don't have.
    fn mesh_warnings(&self, mdl: &Mdl, t: &TypeInfo) -> Vec<String> {
        let on: BTreeSet<(usize, String)> = if self.new {
            let parts = parts(mdl);
            self.uses
                .iter()
                .filter_map(|i| parts.get(*i))
                .flat_map(|p| p.slots.iter().map(|s| (s.0, s.1.clone())))
                .collect()
        } else {
            mdl.material_refs()
                .into_iter()
                .filter(|r| Some(&r.path) == self.pick.as_ref())
                .map(|r| (r.lod, r.node_path))
                .collect()
        };
        let attrs: BTreeMap<&str, &Vec<String>> =
            self.meshes.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let used: Vec<&Vec<String>> = mdl
            .mesh_refs()
            .iter()
            .filter(|m| on.contains(&(m.lod, m.node_path.clone())))
            .filter_map(|m| attrs.get(m.path.as_str()).copied())
            .collect();
        let without = |a: &str| used.iter().filter(|v| !v.iter().any(|x| x == a)).count();
        let mut out = Vec::new();
        let mut need = |attr: &str, what: &str| {
            let n = without(attr);
            if n > 0 {
                let of = used.len();
                out.push(format!(
                    "This type needs {what}, which {n} of the {of} mesh{} using it {} have.",
                    if of == 1 { "" } else { "es" },
                    if n == 1 { "doesn't" } else { "don't" }
                ));
            }
        };
        if type_needs_uv1(&t.name) {
            need("uv1", "a second UV set (uv1)");
        }
        if type_is_skinned(&t.name) {
            need("jointWeights", "joint weights (a skinned mesh)");
        }
        if t.needs_tangent.unwrap_or(t.takes("map_normal")) {
            need("tangent", "tangents");
        }
        if !type_is_skinned(&t.name) && !used.is_empty() && without("jointWeights") < used.len() {
            out.push("Some meshes using it are skinned, and need a type from Skinned.".into());
        }
        out
    }

    /// A texture for each slot of the type.
    fn textures(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        m: &Mtl,
        kind: Option<&TypeInfo>,
        cat: &Catalog,
    ) {
        let set = m.textures();
        let mut maps: Vec<String> = kind.map(|t| t.maps.clone()).unwrap_or_default();
        for t in &set {
            if !maps.contains(&t.map) {
                maps.push(t.map.clone());
            }
        }
        let c = theme::p();
        let before = Mtl::parse(self.original.as_str()).ok();
        for map in &maps {
            let t = set.iter().find(|t| &t.map == map);
            let used = kind.is_none_or(|k| k.takes(map));
            let open = self.slot.as_ref() == Some(map);
            let side = match t {
                Some(t) if used => file_name(&t.path).to_string(),
                Some(_) => "not used by this type".into(),
                None if material::is_optional(map) => "none".into(),
                None => "needed".into(),
            };
            let changed = !self.new
                && before
                    .as_ref()
                    .is_some_and(|b| !material::same_param(b, m, map));
            let (r, reset) = row_with_reset(
                ui,
                friendly_map_name(map),
                &side,
                open,
                changed,
                "Put back what is saved in the material",
            );
            if reset {
                self.browser = None;
                let r = material::restore_param(&self.draft, &self.original, map);
                self.change(r);
                return;
            }
            let r = r.on_hover_text(format!(
                "{map}\n{}{}",
                material::map_about(map),
                t.map(|t| format!("\n{}", t.path)).unwrap_or_default()
            ));
            if r.clicked() {
                self.slot = (!open).then(|| map.clone());
                self.browser = None;
            }
            if !open {
                continue;
            }
            ui.indent(("material-slot", map), |ui| {
                ui.label(RichText::new(map).monospace().color(c.muted));
                ui.label(RichText::new(material::map_about(map)).color(c.text_dim));
                if let Some(t) = t {
                    ui.label(RichText::new(&t.path).monospace());
                }
                self.slot_buttons(ui, ws, map, t.map(|t| t.path.clone()), used, cat);
                if t.is_some() {
                    self.slot_options(ui, m, map);
                }
                let guess = t.is_some_and(|t| !t.sampler.is_empty() && t.sampler == cat.sampler(map).0)
                    && cat.sampler(map).1 == Known::Guess;
                if guess {
                    ui.colored_label(c.warn, format!("The name the game uses inside {map} isn't in the docs or in any file here, so {} was made up after the pattern of the others. If the texture doesn't show in the game, that's why. With the game folder set in Settings, the editor looks it up.", cat.sampler(map).0));
                }
            });
        }
        if maps.is_empty() {
            ui.label("This type takes no textures.");
        }
    }

    fn slot_buttons(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        map: &str,
        written: Option<String>,
        used: bool,
        cat: &Catalog,
    ) {
        let (mut choose, mut plain, mut clear) = (false, false, false);
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if used {
                    choose = theme::button(ui, "Choose…")
                        .on_hover_text("Pick a texture file, starting in the folder of the one in use")
                        .clicked();
                    if material::plain_colour(map).is_some() {
                        plain = theme::button(ui, "Plain one")
                            .on_hover_text("Make a new texture in one neutral colour, saved along with the material. You can paint on it in Malen")
                            .clicked();
                    }
                }
                if written.is_some() {
                    clear = theme::button(ui, "Take out")
                        .on_hover_text("Leave this texture out of the material. The file itself stays")
                        .clicked();
                }
            });
        });
        if clear {
            self.browser = None;
            let r = material::remove_param(&self.draft, map);
            self.change(r);
        } else if plain {
            self.browser = None;
            self.use_plain(ws, cat, map);
        } else if choose {
            let at = self.target(ws);
            let here = written.as_deref().and_then(|w| {
                Some(
                    tpf3_formats::path::ResPath::parse(w)
                        .ok()?
                        .resolve(&at.content_path, &at.scope),
                )
            });
            let file = here.as_ref().and_then(|r| match ws.locate(r) {
                Location::Found(f) => Some(f),
                _ => None,
            });
            self.browser = Some(TexBrowser::new(
                ws,
                self.target_file(ws),
                at,
                map.to_string(),
                String::new(),
                written.unwrap_or_default(),
                file,
                here,
                None,
            ));
        }
        let event = match self.browser.as_mut() {
            Some(b) => b.show(ui, ws, friendly_map_name(map)),
            None => BrowserEvent::None,
        };
        match event {
            BrowserEvent::None => {}
            BrowserEvent::Close => self.browser = None,
            BrowserEvent::Use(f) => self.use_texture(ws, cat, map, &f),
        }
    }

    fn slot_options(&mut self, ui: &mut egui::Ui, m: &Mtl, map: &str) {
        if map.contains("normal") {
            let on = material::texture_option(m, map, "redGreen").as_deref() == Some("true");
            let mut v = on;
            ui.checkbox(&mut v, "Red and green only").on_hover_text(
                "For normal maps with two channels, such as BC5 .dds files (redGreen)",
            );
            if v != on {
                let r =
                    material::set_texture_option(&self.draft, map, "redGreen", v.then_some("true"));
                self.change(r);
            }
        }
        if map == "map_id" {
            return;
        }
        let on = material::texture_option(m, map, "wrapS").as_deref() != Some("\"CLAMP_TO_EDGE\"");
        let mut v = on;
        ui.checkbox(&mut v, "Repeats past its edges").on_hover_text(
            "On: the texture tiles (REPEAT). Off: its edge pixels stretch on (CLAMP_TO_EDGE)",
        );
        if v != on {
            let to = if v { "\"REPEAT\"" } else { "\"CLAMP_TO_EDGE\"" };
            let r = material::set_texture_option(&self.draft, map, "wrapS", Some(to))
                .and_then(|t| material::set_texture_option(&t, map, "wrapT", Some(to)));
            self.change(r);
        }
    }

    /// Everything else the type can be told.
    fn settings(&mut self, ui: &mut egui::Ui, m: &Mtl, kind: Option<&TypeInfo>) {
        let mut order = mdl_edit::material_order(m);
        let turned = form_row(
            ui,
            "Draw order",
            "Materials of the same type with a higher number are drawn later. For example -1 for an interior, so that it is drawn before the windows",
            |ui| {
                ui.add(egui::DragValue::new(&mut order).speed(0.1).max_decimals(0))
                    .changed()
            },
        );
        if turned {
            let r = mdl_edit::set_material_order(m, order.round()).map_err(|e| e.to_string());
            self.change(r);
            return;
        }
        let params: Vec<&str> = m
            .table()
            .get_table("params")
            .map(|p| p.named().map(|(n, _)| n).collect())
            .unwrap_or_default();
        for s in material::SETTINGS {
            let written = params.contains(&s.name);
            let takes = kind.is_none_or(|k| k.takes_setting(s.name));
            if !takes && !written {
                continue;
            }
            let open = self.view.open.contains(s.name);
            let side = match (takes, written) {
                (false, _) => "not used by this type",
                (_, true) => "set",
                _ => "",
            };
            let (r, reset) = row_with_reset(
                ui,
                s.label,
                side,
                open,
                written,
                "Take it out of the material, so the game uses its own values",
            );
            if reset {
                let r = material::remove_param(&self.draft, s.name);
                self.change(r);
                return;
            }
            if r.on_hover_text(s.name).clicked() {
                if open {
                    self.view.open.remove(s.name);
                } else {
                    self.view.open.insert(s.name);
                }
            }
            if !open {
                continue;
            }
            ui.indent(("material-setting", s.name), |ui| {
                let masks = kind.map_or(1, TypeInfo::masks);
                if let Some(r) = templates(ui, &self.draft, m, s) {
                    self.change(r);
                }
                for f in s.fields {
                    // Types with four masks take a list, `colors`, the others one `color`.
                    let other = if masks == 4 { "color" } else { "colors" };
                    if f.key == other && material::value(m, s.name, f.key).is_none() {
                        continue;
                    }
                    if let Some(r) = field(ui, &self.draft, m, s, f, masks) {
                        self.change(r);
                    }
                }
            });
        }
        let other: Vec<&str> = params
            .into_iter()
            .filter(|p| !p.starts_with("map_") && material::setting(p).is_none())
            .collect();
        if !other.is_empty() {
            ui.label(
                RichText::new(format!(
                    "Also in the file, and kept as it is: {}",
                    other.join(", ")
                ))
                .small()
                .color(theme::p().muted),
            );
        }
        ui.add_space(8.0);
    }
}

fn parts(mdl: &Mdl) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for r in mdl.material_refs() {
        let node = file_name(&r.node_path).to_string();
        let slot = (r.lod, r.node_path, r.slot);
        match out
            .iter_mut()
            .find(|p| p.node == node && p.material == r.path)
        {
            Some(p) => p.slots.push(slot),
            None => out.push(Part {
                node,
                material: r.path,
                slots: vec![slot],
            }),
        }
    }
    out
}

/// A row of a list with a reset arrow after it. Returns the row, and whether the
/// arrow was clicked.
fn row_with_reset(
    ui: &mut egui::Ui,
    text: &str,
    side: &str,
    open: bool,
    can_reset: bool,
    hint: &str,
) -> (egui::Response, bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let r = ui
            .scope(|ui| {
                ui.set_max_width(ui.available_width() - RESET);
                theme::noted_row(ui, text, side, open)
            })
            .inner;
        (r, reset_button(ui, can_reset, hint))
    })
    .inner
}

fn colours_text(v: &[[f64; 3]]) -> String {
    let v: Vec<String> = v.iter().map(|c| numbers_text(c)).collect();
    format!("{{ {}, }}", v.join(", "))
}

/// A colour to click and change. True if it was changed.
fn swatch(ui: &mut egui::Ui, c: &mut [f64; 3]) -> bool {
    let old = c.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    let mut rgb = old;
    ui.color_edit_button_srgb(&mut rgb);
    if rgb != old {
        *c = rgb.map(|c| f64::from(c) / 255.0);
    }
    rgb != old
}

/// A slider from 0 to `top`, and a box where up to `max` can be typed. True if changed.
fn slider(ui: &mut egui::Ui, v: &mut f64, top: f64, max: f64) -> bool {
    // A long slider still needs room for the small numbers.
    let long = top > 50.0;
    let bar = egui::Slider::new(v, 0.0..=top)
        .show_value(false)
        .step_by(0.01)
        .logarithmic(long)
        .smallest_positive(0.1)
        .clamping(egui::SliderClamping::Never);
    ui.spacing_mut().slider_width = (ui.available_width() - 74.0).max(40.0);
    let moved = ui.add(bar).changed();
    numbers(ui, &mut [("", v, 0.01, 0.0..=max, "")]) || moved
}

/// Red, green and blue, each with a slider, and a tick that keeps them the same.
fn scales(ui: &mut egui::Ui, id: (&str, &str), v: &mut [f64], top: f64) -> bool {
    let id = egui::Id::unique(("material-lock", id));
    let mut lock = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    if ui
        .checkbox(&mut lock, "Lock values")
        .on_hover_text("Moving one moves all three to the same value")
        .changed()
    {
        ui.data_mut(|d| d.insert_temp(id, lock));
    }
    let mut moved = None;
    for (i, name) in ["R", "G", "B"].into_iter().enumerate() {
        ui.horizontal(|ui| {
            let size = egui::vec2(14.0, ui.spacing().interact_size.y);
            ui.add_sized(size, egui::Label::new(name));
            if slider(ui, &mut v[i], top, 1000.0) {
                moved = Some(v[i]);
            }
        });
    }
    if let (true, Some(x)) = (lock, moved) {
        v.fill(x);
    }
    moved.is_some()
}

fn numbers_text(v: &[f64]) -> String {
    let v: Vec<String> = v.iter().map(|v| num((v * 1e4).round() / 1e4)).collect();
    format!("{{ {}, }}", v.join(", "))
}

/// The game's templates for a setting. Returns the draft with one filled in.
fn templates(ui: &mut egui::Ui, src: &str, m: &Mtl, s: &Setting) -> Option<Result<String, String>> {
    let all = Template::of(s.name);
    if all.is_empty() {
        return None;
    }
    let names: Vec<&str> = all.iter().map(|t| t.name).collect();
    let here = all.iter().position(|t| t.matches(m));
    let hint = "Values that go together, from the game's own Materials Editor";
    form_row(ui, "Template", hint, |ui| {
        let w = ui.available_width() - RESET - ui.spacing().item_spacing.x;
        let salt = ("material-template", s.name);
        theme::dropdown(ui, salt, w, &names, here, "None")
    })
    .map(|i| all[i].apply(src))
}

/// One value of a setting. Returns the draft with a new value, if it was changed.
fn field(
    ui: &mut egui::Ui,
    src: &str,
    m: &Mtl,
    s: &Setting,
    f: &Field,
    masks: usize,
) -> Option<Result<String, String>> {
    let now = material::value(m, s.name, f.key);
    let write = |v: Option<String>| material::set_value(src, s, f.key, v.as_deref());
    let hint = format!("{}\n{}", f.about, f.key);
    if f.kind == Kind::Flag {
        let on = matches!(now.map(|n| &n.value), Some(Value::Bool(true)));
        let mut v = on;
        ui.checkbox(&mut v, f.label).on_hover_text(hint);
        return (v != on).then(|| write(v.then(|| "true".to_string())));
    }
    let values = material::numbers(m, s.name, f.key);
    if let (Kind::Scales(top), Some(mut v)) = (f.kind, values.clone().filter(|v| v.len() == 3)) {
        let changed = scales(ui, (s.name, f.key), &mut v, top);
        return changed.then(|| write(Some(numbers_text(&v))));
    }
    form_row(ui, f.label, &hint, |ui| {
        let row = egui::vec2(
            ui.available_width() - RESET - ui.spacing().item_spacing.x,
            ui.spacing().interact_size.y,
        );
        let inner = ui.allocate_ui_with_layout(row, *ui.layout(), |ui| {
            ui.set_width(row.x);
            value_box(ui, m, s, f, masks, values, &write)
        });
        if reset_button(
            ui,
            now.is_some(),
            "Take this value out, so the game uses its own",
        ) {
            return Some(write(None));
        }
        inner.inner
    })
}

/// What a value is changed with.
fn value_box(
    ui: &mut egui::Ui,
    m: &Mtl,
    s: &Setting,
    f: &Field,
    masks: usize,
    values: Option<Vec<f64>>,
    write: &dyn Fn(Option<String>) -> Result<String, String>,
) -> Option<Result<String, String>> {
    let now = material::value(m, s.name, f.key);
    let mut out = None;
    match f.kind {
        Kind::Flag => {}
        Kind::Choice(options) => {
            let text = now.and_then(Node::as_str);
            let here = options.iter().position(|o| Some(*o) == text);
            let w = ui.available_width();
            let salt = ("material-choice", s.name, f.key);
            if let Some(i) = theme::dropdown(ui, salt, w, options, here, text.unwrap_or("Not set"))
            {
                out = Some(write(Some(format!("\"{}\"", options[i]))));
            }
        }
        Kind::Colours if material::colours(m, s.name, f.key).is_some_and(|c| !c.is_empty()) => {
            let mut all = material::colours(m, s.name, f.key).unwrap_or_default();
            let mut changed = false;
            for c in &mut all {
                changed |= swatch(ui, c);
            }
            if changed {
                out = Some(write(Some(colours_text(&all))));
            }
        }
        Kind::LightMask => {
            let masks = [2.0, 32.0, 34.0];
            let names = ["Exterior", "Interior", "Both, as for people"];
            let v = values.as_ref().and_then(|v| v.first().copied());
            let here = masks.iter().position(|x| Some(*x) == v);
            let other = v.map_or("Not set".to_string(), |v| format!("Mask {}", num(v)));
            let w = ui.available_width();
            if let Some(i) = theme::dropdown(ui, "material-mask", w, &names, here, &other) {
                out = Some(write(Some(num(masks[i]))));
            }
        }
        _ => {
            let Some(mut v) = values.filter(|v| !v.is_empty()) else {
                let (text, start) = match now {
                    Some(n) => (m.file.text(n.span).to_string(), "Replace"),
                    None => ("not set".to_string(), "Set"),
                };
                if theme::small_button(ui, start).clicked() {
                    let like = material::example(s.name, f.key);
                    out = Some(write(Some(match f.kind {
                        _ if f.key == "albedoScales" => numbers_text(&vec![1.0; masks]),
                        _ if like.is_some() => like.unwrap_or_default().to_string(),
                        Kind::Number(..) | Kind::Slider(..) => "1".into(),
                        Kind::Scales(_) => numbers_text(&[1.0; 3]),
                        Kind::Colours => {
                            colours_text(&vec![[50.0 / 255.0, 85.0 / 255.0, 38.0 / 255.0]; masks])
                        }
                        Kind::Numbers(n) => numbers_text(&vec![1.0; n]),
                        _ => numbers_text(&[0.5; 3]),
                    })));
                }
                ui.label(RichText::new(text).color(theme::p().muted));
                return out;
            };
            match f.kind {
                Kind::Colour if v.len() == 3 => {
                    let mut c = [v[0], v[1], v[2]];
                    if swatch(ui, &mut c) {
                        out = Some(write(Some(numbers_text(&c))));
                    }
                }
                Kind::Number(speed, lo, hi) => {
                    if numbers(ui, &mut [("", &mut v[0], speed, lo..=hi, "")]) {
                        out = Some(write(Some(num((v[0] * 1e4).round() / 1e4))));
                    }
                }
                Kind::Slider(top, max) => {
                    if slider(ui, &mut v[0], top, max) {
                        out = Some(write(Some(num((v[0] * 1e4).round() / 1e4))));
                    }
                }
                _ => {
                    let mut row: Vec<_> = v
                        .iter_mut()
                        .map(|v| ("", v, 0.01, -1e6..=1e6, ""))
                        .collect();
                    if numbers(ui, &mut row) {
                        out = Some(write(Some(numbers_text(&v))));
                    }
                }
            }
        }
    }
    out
}
