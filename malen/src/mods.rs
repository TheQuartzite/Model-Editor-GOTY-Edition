//! The Mods list: every mod the model editor knows about, grouped like the
//! editor's own list (staging area, mods folders, Mod Hub, game & DLC), with
//! the chosen mod's textures underneath. One click opens a texture, so moving
//! between mods and their textures needs no file browser.
//!
//! Folders come from the model editor's settings (`config.json`), so both
//! apps always list the same mods.

use std::path::{Path, PathBuf};

use blueprint as theme;
use eframe::egui::{self, RichText};
use tpf3_formats::workspace::Workspace;

// ------------------------------------------------------------ editor settings

/// The model editor's folder settings (game install, mods folders, Mod Hub,
/// staging area). Malen only reads them: the editor's Settings window is where
/// they're changed.
#[derive(serde::Deserialize, Default, Clone)]
#[serde(default)]
pub struct EditorConfig {
    pub game_dir: Option<PathBuf>,
    pub mods_dirs: Vec<PathBuf>,
    pub hub_dirs: Vec<PathBuf>,
    pub extra_mods: Vec<PathBuf>,
    pub staging_dir: Option<PathBuf>,
}

impl EditorConfig {
    /// Read the editor's settings (native or Flatpak), filling gaps the way
    /// the editor does on first start.
    pub fn load() -> Self {
        let home = home();
        let mut places = Vec::new();
        // The old name is there until the editor (0.5.37 or later) has run once.
        for name in [platform::MODEL_EDITOR, platform::MODEL_EDITOR_OLD] {
            let file = Path::new(name).join("config.json");
            if let Some(c) = platform::config_dir() {
                places.push(c.join(&file));
            }
            places.push(home.join(".config").join(&file));
            places.push(
                home.join(".var/app/io.github.thequartzite.TF3ModelEditor/config")
                    .join(&file),
            );
        }
        let cfg: EditorConfig = places
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        cfg.fill_gaps(&home)
    }

    fn fill_gaps(mut self, home: &Path) -> Self {
        if self.game_dir.is_none() {
            self.game_dir = tpf3_formats::modio::detect_game_dir(home);
        }
        if self.mods_dirs.is_empty() {
            self.mods_dirs = tpf3_formats::modio::detect_local_mods_dirs(home);
            if let Some(g) = &self.game_dir {
                let mods = g.join("mods");
                if mods.is_dir() {
                    self.mods_dirs.push(mods);
                }
            }
        }
        // Older editor settings kept the staging area among the mods folders.
        if self.staging_dir.is_none()
            && let Some(i) = self.mods_dirs.iter().position(|d| looks_like_staging(d))
        {
            self.staging_dir = Some(self.mods_dirs.remove(i));
        }
        if self.hub_dirs.is_empty() {
            self.hub_dirs = tpf3_formats::modio::detect_dirs(home);
        }
        self
    }

    /// Folders nothing should be saved into: the game install and the Mod Hub.
    pub fn protected_dirs(&self) -> Vec<PathBuf> {
        self.game_dir
            .iter()
            .chain(self.hub_dirs.iter())
            .cloned()
            .collect()
    }

    pub fn is_protected(&self, p: &Path) -> bool {
        tpf3_formats::write::is_protected(p, &self.protected_dirs())
    }

    /// The staging area, worked out exactly as the editor does: the one set in
    /// its Settings; else a mods folder named like one; else Steam's
    /// `userdata/<account>/3493540/local/staging_area`, if it exists.
    pub fn staging_area(&self) -> Option<PathBuf> {
        let protected = self.protected_dirs();
        let ok = |d: &PathBuf| !protected.iter().any(|p| d.starts_with(p));
        if let Some(d) = self.staging_dir.as_ref().filter(|d| ok(d)) {
            return Some(d.clone());
        }
        if let Some(d) = self
            .mods_dirs
            .iter()
            .find(|d| ok(d) && looks_like_staging(d))
        {
            return Some(d.clone());
        }
        tpf3_formats::modio::detect_staging_dirs(&home())
            .into_iter()
            .find(ok)
    }

    /// Every mod these folders hold, for finding what a model borrows from
    /// other mods. Same order as the editor: your folders win over the Mod Hub.
    pub fn workspace(&self, mod_root: Option<&Path>) -> Workspace {
        let mut ws = Workspace::new(mod_root.map(Path::to_path_buf).unwrap_or_default());
        if let Some(g) = &self.game_dir {
            ws.set_game_dir(g);
        }
        for m in &self.mods_dirs {
            ws.add_mods_dir(m);
        }
        if let Some(s) = self.staging_area().filter(|s| !self.mods_dirs.contains(s)) {
            ws.add_mods_dir(&s);
        }
        for h in &self.hub_dirs {
            ws.add_hub_dir(h);
        }
        for r in &self.extra_mods {
            ws.add_mod_root(r);
        }
        ws
    }
}

fn home() -> PathBuf {
    platform::home().unwrap_or_default()
}

fn looks_like_staging(d: &Path) -> bool {
    d.file_name()
        .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("staging"))
}

// ------------------------------------------------------------ the list

/// The list's groups, in the order shown (the same as the model editor's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModGroup {
    Staging = 0,
    Folders = 1,
    Hub = 2,
    Game = 3,
}

impl ModGroup {
    pub const ALL: [ModGroup; 4] = [Self::Staging, Self::Folders, Self::Hub, Self::Game];

    fn label(self) -> &'static str {
        match self {
            Self::Staging => "Staging area",
            Self::Folders => "Mods folders",
            Self::Hub => "Mod Hub",
            Self::Game => "Game & DLC",
        }
    }

    fn hover(self) -> &'static str {
        match self {
            Self::Staging => {
                "Mods you're working on, in the staging area set in Modular Creation Engine. Click to fold."
            }
            Self::Folders => "Mods in your other mods folders. Click to fold.",
            Self::Hub => {
                "Downloaded from the Mod Hub. Read only: Malen saves changes elsewhere. Click to fold."
            }
            Self::Game => "Inside the game install. Read only. Click to fold.",
        }
    }
}

pub struct ModRow {
    pub path: PathBuf,
    pub name: String,
    name_lc: String,
    folder_lc: String,
    /// Shown beside the name for mods folders and the game: the folder it's in.
    folder: String,
    pub group: ModGroup,
}

pub struct TexRow {
    pub path: PathBuf,
    name: String,
    /// Folder below the mod folder, e.g. `content/textures/vehicle/train`.
    folder: String,
    rel_lc: String,
}

/// What the panel asks the app to do after drawing.
pub enum ModsAction {
    Open(PathBuf),
}

#[derive(Default)]
pub struct ModsPanel {
    pub cfg: Option<EditorConfig>,
    rows: Option<Vec<ModRow>>,
    filter: String,
    folded: [bool; 4],
    /// The mod whose textures are listed.
    pub selected: Option<PathBuf>,
    textures: Option<(PathBuf, Vec<TexRow>)>,
    tex_filter: String,
    /// The open image last frame, so the list can follow a switch of tabs.
    last_current: Option<PathBuf>,
    /// The open image and where saving it goes, worked out once per file.
    target: Option<(PathBuf, SaveTarget)>,
}

/// Where Save puts an open file, for the status bar.
#[derive(Clone)]
pub struct SaveTarget {
    pub text: String,
    pub read_only: bool,
}

/// Image files Malen opens. Layered `.ora` files are left out: mods don't ship them.
const TEXTURE_EXTS: [&str; 7] = ["dds", "tga", "targa", "png", "jpg", "jpeg", "bmp"];

impl ModsPanel {
    /// Read the editor's settings and every mod again (Refresh button).
    pub fn refresh(&mut self) {
        self.cfg = None;
        self.rows = None;
        self.textures = None;
        self.target = None;
    }

    /// List the selected mod's textures again: some were made or removed.
    pub fn reread_textures(&mut self) {
        self.textures = None;
    }

    pub fn cfg(&mut self) -> &EditorConfig {
        self.cfg.get_or_insert_with(EditorConfig::load)
    }

    fn rows(&mut self) -> &Vec<ModRow> {
        if self.rows.is_none() {
            let cfg = self.cfg().clone();
            self.rows = Some(scan_mods(&cfg));
        }
        self.rows.as_ref().unwrap()
    }

    fn textures(&mut self) -> Option<&Vec<TexRow>> {
        let sel = self.selected.clone()?;
        if self.textures.as_ref().map(|(p, _)| p) != Some(&sel) {
            self.textures = Some((sel.clone(), scan_textures(&sel)));
        }
        self.textures.as_ref().map(|(_, t)| t)
    }

    /// The mod folder a file is in, if it's one of the listed mods.
    pub fn mod_of(&mut self, file: &Path) -> Option<PathBuf> {
        self.rows()
            .iter()
            .filter(|r| file.starts_with(&r.path))
            .max_by_key(|r| r.path.components().count())
            .map(|r| r.path.clone())
    }

    /// Where Save puts this file: the mod it's in and the path inside it.
    pub fn save_target(&mut self, file: &Path) -> SaveTarget {
        if let Some((f, t)) = &self.target
            && f == file
        {
            return t.clone();
        }
        let read_only = self.cfg().is_protected(file);
        let place = match self.mod_of(file) {
            Some(root) => {
                let name = self
                    .rows()
                    .iter()
                    .find(|r| r.path == root)
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                let rel = file.strip_prefix(&root).unwrap_or(file);
                format!("{name} › {}", rel.to_string_lossy().replace('\\', "/"))
            }
            None => file.display().to_string(),
        };
        let text = if read_only {
            format!("Read only: {place}")
        } else {
            format!("Saves to: {place}")
        };
        let t = SaveTarget { text, read_only };
        self.target = Some((file.to_path_buf(), t.clone()));
        t
    }

    /// The same file in mods you can change: for a texture opened from the Mod Hub,
    /// the copy in your staging area. Staging area first.
    pub fn own_copies(&mut self, file: &Path) -> Vec<PathBuf> {
        let Some(root) = self.mod_of(file) else {
            return Vec::new();
        };
        let Ok(rel) = file.strip_prefix(&root).map(Path::to_path_buf) else {
            return Vec::new();
        };
        let cfg = self.cfg().clone();
        self.rows()
            .iter()
            .filter(|r| r.path != root)
            .map(|r| r.path.join(&rel))
            .filter(|f| f.is_file() && !cfg.is_protected(f))
            .collect()
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        open_files: &[PathBuf],
        current_file: Option<&Path>,
    ) -> Option<ModsAction> {
        let mut action = None;
        let count = self.rows().len();
        let current_mod = current_file.and_then(|f| self.mod_of(f));
        // Switching to a tab from another mod shows that mod's textures.
        if current_file != self.last_current.as_deref() {
            self.last_current = current_file.map(Path::to_path_buf);
            if let Some(m) = &current_mod {
                if self.selected.as_ref() != Some(m) {
                    self.tex_filter.clear();
                }
                self.selected = Some(m.clone());
            }
        }
        ui.horizontal(|ui| {
            theme::section_label(ui, &format!("Mods ({count})"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Refresh")
                    .on_hover_text("Read Modular Creation Engine's folders and every mod again")
                    .clicked()
                {
                    self.refresh();
                }
            });
        });
        if count == 0 {
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "No mods found. Malen lists the folders set in Modular Creation Engine's Settings \
                     (game, mods folders, Mod Hub, staging area).",
                )
                .weak(),
            );
            return None;
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Filter mods")
                .desired_width(f32::INFINITY),
        );

        // ---- mods, grouped
        let q = self.filter.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let folded = self.folded;
        let rows = self.rows.as_ref().unwrap();
        let hits: Vec<&ModRow> = rows
            .iter()
            .filter(|r| {
                words
                    .iter()
                    .all(|w| r.name_lc.contains(w) || r.folder_lc.contains(w))
            })
            .collect();
        enum Item<'a> {
            Header(ModGroup, usize),
            Row(&'a ModRow),
        }
        let mut shown = Vec::new();
        for g in ModGroup::ALL {
            let n = hits.iter().filter(|r| r.group == g).count();
            if n == 0 {
                continue;
            }
            shown.push(Item::Header(g, n));
            if words.is_empty() && folded[g as usize] {
                continue;
            }
            shown.extend(hits.iter().filter(|r| r.group == g).map(|r| Item::Row(r)));
        }
        let mut fold = None;
        let mut pick = None;
        let row_h = ui.spacing().interact_size.y;
        // Mods take the top part, textures the rest.
        let mods_h = (ui.available_height() * 0.45).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("mods_list")
            .max_height(mods_h)
            .auto_shrink([false, true])
            .show_rows(ui, row_h, shown.len(), |ui, range| {
                for item in &shown[range] {
                    match item {
                        Item::Header(g, n) => {
                            let open = !words.is_empty() || !folded[*g as usize];
                            ui.horizontal(|ui| {
                                let (_, icon) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0),
                                    egui::Sense::click(),
                                );
                                egui::collapsing_header::paint_default_icon(
                                    ui,
                                    if open { 1.0 } else { 0.0 },
                                    &icon,
                                );
                                let r = ui
                                    .selectable_label(
                                        false,
                                        RichText::new(format!("{} ({n})", g.label())).strong(),
                                    )
                                    .on_hover_text(g.hover());
                                if (r.clicked() || icon.clicked()) && words.is_empty() {
                                    fold = Some(*g);
                                }
                            });
                        }
                        Item::Row(m) => {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                let sel = self.selected.as_ref() == Some(&m.path);
                                let mut text = RichText::new(&m.name);
                                if current_mod.as_ref() == Some(&m.path) {
                                    text = text.strong();
                                }
                                let r = ui
                                    .selectable_label(sel, text)
                                    .on_hover_text(m.path.display().to_string());
                                if r.clicked() {
                                    pick = Some(m.path.clone());
                                }
                                if m.group == ModGroup::Folders || m.group == ModGroup::Game {
                                    ui.label(
                                        RichText::new(&m.folder).small().color(theme::p().muted),
                                    );
                                }
                            });
                        }
                    }
                }
            });
        if let Some(g) = fold {
            self.folded[g as usize] ^= true;
        }
        if let Some(p) = pick {
            if self.selected.as_ref() != Some(&p) {
                self.tex_filter.clear();
            }
            self.selected = Some(p);
        }

        // ---- the chosen mod's textures
        ui.add_space(6.0);
        ui.separator();
        let Some(sel) = self.selected.clone() else {
            ui.label(RichText::new("Pick a mod to see its textures.").weak());
            return None;
        };
        let title = self
            .rows
            .as_ref()
            .and_then(|r| r.iter().find(|m| m.path == sel))
            .map(|m| (m.name.clone(), m.group));
        let read_only = self.cfg().is_protected(&sel);
        let n = self.textures().map_or(0, Vec::len);
        let name = title
            .as_ref()
            .map(|t| t.0.clone())
            .unwrap_or_else(|| crate::app::file_name(&sel));
        theme::section_label(ui, &format!("Textures ({n})"))
            .on_hover_text(sel.display().to_string());
        ui.label(RichText::new(&name).strong());
        if read_only {
            ui.label(
                RichText::new("Read only: saving asks where to put a copy.")
                    .small()
                    .color(theme::p().muted),
            );
        }
        if n == 0 {
            ui.label(RichText::new("No textures in this mod.").weak());
            return None;
        }
        if n > 8 {
            ui.add(
                egui::TextEdit::singleline(&mut self.tex_filter)
                    .hint_text("Filter textures (e.g. albedo body)")
                    .desired_width(f32::INFINITY),
            );
        }
        let tq = self.tex_filter.to_lowercase();
        let twords: Vec<&str> = tq.split_whitespace().collect();
        let texs = self.textures().unwrap();
        let hits: Vec<&TexRow> = texs
            .iter()
            .filter(|t| twords.iter().all(|w| t.rel_lc.contains(w)))
            .collect();
        // A folder line above each run of textures in the same folder.
        enum T<'a> {
            Folder(&'a str),
            Tex(&'a TexRow),
        }
        let mut lines = Vec::new();
        let mut last: Option<&str> = None;
        for t in &hits {
            if last != Some(t.folder.as_str()) {
                lines.push(T::Folder(&t.folder));
                last = Some(&t.folder);
            }
            lines.push(T::Tex(t));
        }
        egui::ScrollArea::vertical()
            .id_salt(("mod_textures", &sel))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, lines.len(), |ui, range| {
                for line in &lines[range] {
                    match line {
                        T::Folder(f) => {
                            // Most textures sit under content/textures/, so that part is left out.
                            let short = f
                                .strip_prefix("content/textures/")
                                .unwrap_or(if f.is_empty() { "(mod folder)" } else { f });
                            ui.horizontal(|ui| {
                                ui.set_min_height(row_h);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(short).small().color(theme::p().muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(*f);
                            });
                        }
                        T::Tex(t) => {
                            ui.horizontal(|ui| {
                                ui.add_space(10.0);
                                let here = current_file == Some(t.path.as_path());
                                let is_open = open_files.contains(&t.path);
                                let mut text = RichText::new(&t.name);
                                if is_open {
                                    text = text.strong();
                                }
                                let r = ui.selectable_label(here, text).on_hover_text(if is_open {
                                    format!("{} (open)", t.path.display())
                                } else {
                                    t.path.display().to_string()
                                });
                                if r.clicked() {
                                    action = Some(ModsAction::Open(t.path.clone()));
                                }
                            });
                        }
                    }
                }
            });
        action
    }
}

fn scan_mods(cfg: &EditorConfig) -> Vec<ModRow> {
    let ws = cfg.workspace(None);
    let staging = cfg.staging_area();
    let mut seen = std::collections::BTreeSet::new();
    let mut rows: Vec<ModRow> = ws
        .other_mods
        .values()
        .filter_map(|content| content.parent().map(Path::to_path_buf))
        .filter(|p| seen.insert(p.clone()))
        .map(|p| {
            let name = tpf3_formats::modio::display_name(&p);
            let hub = cfg.hub_dirs.iter().any(|d| p.starts_with(d));
            let group = if hub {
                ModGroup::Hub
            } else if staging.as_ref().is_some_and(|s| p.starts_with(s)) {
                ModGroup::Staging
            } else if cfg.game_dir.as_ref().is_some_and(|g| p.starts_with(g)) {
                ModGroup::Game
            } else {
                ModGroup::Folders
            };
            let folder_lc = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let folder = p
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            ModRow {
                name_lc: name.to_lowercase(),
                path: p,
                name,
                folder_lc,
                folder,
                group,
            }
        })
        .collect();
    rows.sort_by(|a, b| (a.group, &a.name_lc).cmp(&(b.group, &b.name_lc)));
    rows
}

/// Every image in a mod folder, sorted by folder then name (natural order, so
/// `body_2` comes before `body_10`).
pub fn scan_textures(root: &Path) -> Vec<TexRow> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .is_some_and(|x| TEXTURE_EXTS.contains(&x.as_str()))
            {
                let rel = p.strip_prefix(root).unwrap_or(&p);
                let folder = rel
                    .parent()
                    .map(|f| f.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let name = rel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push(TexRow {
                    rel_lc: rel.to_string_lossy().replace('\\', "/").to_lowercase(),
                    path: p,
                    name,
                    folder,
                });
            }
            if out.len() >= 50_000 {
                break;
            }
        }
    }
    out.sort_by(|a, b| {
        natural_cmp(&a.folder.to_lowercase(), &b.folder.to_lowercase())
            .then_with(|| natural_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()))
    });
    out
}

/// Compare with runs of digits taken as numbers.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let o = na
                    .trim_start_matches('0')
                    .len()
                    .cmp(&nb.trim_start_matches('0').len())
                    .then_with(|| na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn groups_mods_like_the_editor_and_lists_textures() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let mod_json = |id: &str| format!(r#"{{"modId":"{id}","version":1}}"#);
        write(
            &d.join("staging/my_livery/mod.json"),
            &mod_json("my_livery"),
        );
        write(
            &d.join("staging/my_livery/content/textures/vehicle/body_10.dds"),
            "",
        );
        write(
            &d.join("staging/my_livery/content/textures/vehicle/body_2.dds"),
            "",
        );
        write(
            &d.join("staging/my_livery/content/textures/vehicle/notes.txt"),
            "",
        );
        write(&d.join("staging/my_livery/image_00.tga"), "");
        write(&d.join("mods/other/mod.json"), &mod_json("other"));
        write(&d.join("hub/12345/mod.json"), &mod_json("hub_thing"));
        let cfg = EditorConfig {
            mods_dirs: vec![d.join("mods")],
            hub_dirs: vec![d.join("hub")],
            staging_dir: Some(d.join("staging")),
            ..Default::default()
        };
        let rows = scan_mods(&cfg);
        let got: Vec<(&str, ModGroup)> = rows.iter().map(|r| (r.name.as_str(), r.group)).collect();
        assert_eq!(
            got,
            vec![
                ("my_livery", ModGroup::Staging),
                ("other", ModGroup::Folders),
                ("hub_thing", ModGroup::Hub),
            ]
        );
        assert!(cfg.is_protected(&d.join("hub/12345/content/x.dds")));
        assert!(!cfg.is_protected(&d.join("staging/my_livery/x.dds")));

        let tex = scan_textures(&d.join("staging/my_livery"));
        let names: Vec<(&str, &str)> = tex
            .iter()
            .map(|t| (t.folder.as_str(), t.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("", "image_00.tga"),
                ("content/textures/vehicle", "body_2.dds"),
                ("content/textures/vehicle", "body_10.dds"),
            ]
        );
    }

    #[test]
    fn a_mod_hub_texture_finds_its_copy_in_the_staging_area() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let tex = "content/vehicle/train/class93/mat/tex/pb_93_alb.dds";
        for (dir, id) in [
            ("hub/1/pb", "pb_93"),
            ("staging/397_at_home", "at_home"),
            ("staging/unrelated", "unrelated"),
        ] {
            write(
                &d.join(dir).join("mod.json"),
                &format!(r#"{{"modId":"{id}","revision":1}}"#),
            );
        }
        write(&d.join("hub/1/pb").join(tex), "");
        write(&d.join("staging/397_at_home").join(tex), "");
        let mut m = ModsPanel {
            cfg: Some(EditorConfig {
                hub_dirs: vec![d.join("hub")],
                staging_dir: Some(d.join("staging")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let hub = d.join("hub/1/pb").join(tex);
        let own = d.join("staging/397_at_home").join(tex);
        assert_eq!(m.own_copies(&hub), vec![own.clone()]);
        assert!(m.save_target(&hub).read_only);
        let to = m.save_target(&own);
        assert!(!to.read_only);
        assert_eq!(to.text, format!("Saves to: 397_at_home › {tex}"));
        // Spelled another way, it's still the Mod Hub's.
        let cfg = m.cfg().clone();
        assert!(cfg.is_protected(&d.join("staging/../hub/1/pb/x.dds")));
        #[cfg(windows)]
        assert!(cfg.is_protected(&d.join("HUB/1/PB").join(tex)));
    }

    #[test]
    fn old_settings_with_staging_in_mods_dirs() {
        let t = tempfile::tempdir().unwrap();
        let cfg = EditorConfig {
            mods_dirs: vec![t.path().join("mods"), t.path().join("staging_area")],
            game_dir: Some(t.path().join("game")),
            hub_dirs: vec![t.path().join("hub")],
            ..Default::default()
        }
        .fill_gaps(t.path());
        assert_eq!(cfg.staging_dir, Some(t.path().join("staging_area")));
        assert_eq!(cfg.mods_dirs, vec![t.path().join("mods")]);
    }
}
