//! The Details, Particles and All values tabs of the Edit model window: everything
//! in a `.mdl` that isn't geometry, so the file needn't be opened by hand.
//!
//! The three tabs share one draft of the file. Nothing is written until Save,
//! which backs the old file up and can be undone from the status bar.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::lua::{Node, Table};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mdl_details::{self, Details, Field, Kind, Words, AUTO};
use tpf3_formats::mdl_edit::num;
use tpf3_formats::mdl_tree::{self, Leaf, Step};
use tpf3_formats::needs;
use tpf3_formats::particles::{self, Amount, Form, Point, Shape};
use tpf3_formats::path::Resolved;
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;
use crate::view::EmitterMark;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Details,
    Particles,
    Values,
}

/// An emitter copied with **Copy**, kept while the editor runs so it can be pasted
/// into another model.
#[derive(Clone)]
struct CopiedEmitter {
    lua: String,
    from: String,
}

fn copied_id() -> egui::Id {
    egui::Id::unique("copied-emitter")
}

pub struct DetailsEditor {
    file: PathBuf,
    at: Option<Resolved>,
    root: Option<PathBuf>,
    /// Why this model can't be saved, if it can't: everything is shown greyed out.
    pub read_only: Option<String>,
    /// The file's text the draft started from.
    base: String,
    draft: Rc<Mdl>,
    details: Details,
    /// Earlier drafts, for Undo.
    undo: Vec<String>,
    /// Other models using the name's / description's translation key.
    shared: [usize; 2],
    emitter: usize,
    /// The marks for the preview, and the draft and emitter they were made for.
    marks: Option<(Rc<Mdl>, usize, Vec<EmitterMark>)>,
    filter: String,
    /// The table a value is being added to, with its name and value.
    adding: Option<(Vec<Step>, String, String)>,
    pub error: Option<String>,
}

impl DetailsEditor {
    pub fn new(
        file: &Path,
        at: Option<Resolved>,
        mdl: &Mdl,
        read_only: Option<String>,
    ) -> DetailsEditor {
        let root = mdl_details::mod_root(file);
        let details = mdl_details::load(mdl, root.as_deref());
        let shared = [&details.name, &details.description].map(|w| match (&w.key, &root) {
            (Some(k), Some(r)) => mdl_details::other_users(r, file, k).len(),
            _ => 0,
        });
        DetailsEditor {
            file: file.to_path_buf(),
            at,
            root,
            read_only,
            base: mdl.file.src.clone(),
            draft: Rc::new(mdl.clone()),
            details,
            undo: Vec::new(),
            shared,
            emitter: 0,
            marks: None,
            filter: String::new(),
            adding: None,
            error: None,
        }
    }

    /// Search the All values tab for `text`.
    pub fn find_values(&mut self, text: String) {
        self.filter = text;
    }

    pub fn is_dirty(&self) -> bool {
        self.draft.file.src != self.base || self.details.is_changed()
    }

    /// The model was read from disk again. Unsaved changes are kept.
    pub fn refresh(&mut self, mdl: &Mdl) {
        if self.is_dirty() || mdl.file.src == self.base {
            return;
        }
        let (emitter, filter) = (self.emitter, std::mem::take(&mut self.filter));
        *self = Self::new(&self.file, self.at.clone(), mdl, self.read_only.clone());
        self.emitter = emitter;
        self.filter = filter;
    }

    /// Put the changes typed on the Details page into the draft, so the other pages
    /// (and Save) see them. Texts for `strings.json` stay in `details`.
    pub fn settle(&mut self) -> bool {
        match mdl_details::plan(&self.file, &self.draft, &self.details) {
            Ok(changes) => {
                self.error = None;
                match changes.into_iter().find(|c| c.path == self.file) {
                    Some(c) => self.set_text(Ok(c.after)),
                    None => true,
                }
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }

    /// Make `text` the draft, or show why the edit failed.
    fn set_text(&mut self, text: Result<String, String>) -> bool {
        let parsed = text.and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        match parsed {
            Ok(m) => {
                self.error = None;
                if m.file.src != self.draft.file.src {
                    self.undo.push(self.draft.file.src.clone());
                    // Each step is a whole file, so don't keep them forever.
                    if self.undo.len() > 100 {
                        self.undo.remove(0);
                    }
                }
                self.details = self.details.reload(&m, self.root.as_deref());
                self.draft = Rc::new(m);
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }

    fn undo(&mut self) {
        if let Some(m) = self.undo.pop().and_then(|t| Mdl::parse(t).ok()) {
            self.details = self.details.reload(&m, self.root.as_deref());
            self.draft = Rc::new(m);
            self.error = None;
            self.adding = None;
        }
    }

    /// Drop every unsaved change.
    fn revert(&mut self) {
        // Read again: another program may have changed the file meanwhile.
        let text = std::fs::read_to_string(&self.file).unwrap_or_else(|_| self.base.clone());
        match Mdl::parse(text) {
            Ok(m) => {
                *self = Self::new(&self.file, self.at.clone(), &m, self.read_only.clone());
            }
            Err(e) => self.error = Some(format!("Couldn't read the file again: {e}")),
        }
    }

    pub fn save(
        &mut self,
        ws: &Workspace,
        backup_dir: &Path,
        protected: &[PathBuf],
    ) -> Option<Done> {
        if !self.settle() {
            return None;
        }
        match self.write(ws, backup_dir, protected) {
            Ok(done) => Some(done),
            Err(e) => {
                self.error = Some(format!("Couldn't save: {e}"));
                None
            }
        }
    }

    fn write(
        &mut self,
        ws: &Workspace,
        backup_dir: &Path,
        protected: &[PathBuf],
    ) -> Result<Done, String> {
        if let Some(why) = &self.read_only {
            return Err(why.clone());
        }
        let now = std::fs::read_to_string(&self.file).map_err(|e| e.to_string())?;
        if now != self.base {
            return Err("another program changed this file after it was opened here. Undo all changes to load that version, then make yours again".into());
        }
        let mut files = Vec::new();
        if self.draft.file.src != self.base {
            files.push((
                self.file.clone(),
                Some(self.base.clone()),
                self.draft.file.src.clone(),
            ));
        }
        // What's left after settling is strings.json.
        for c in mdl_details::plan(&self.file, &self.draft, &self.details)? {
            files.push((c.path, c.before, c.after));
        }
        let mut named: Vec<_> = files
            .iter()
            .map(|(p, _, after)| (p.clone(), Some(after.clone().into_bytes())))
            .collect();
        let had = named.len();
        let notes = needs::add_to(ws, &mut named);
        for (path, bytes) in named.split_off(had) {
            let before = std::fs::read_to_string(&path).ok();
            let after = String::from_utf8(bytes.unwrap_or_default()).map_err(|e| e.to_string())?;
            files.push((path, before, after));
        }
        let mut w = WritePlan::new();
        for (path, _, after) in &files {
            w.add(path.clone(), after.clone());
        }
        w.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup_dir.to_path_buf()),
            protected: protected.to_vec(),
        })
        .map_err(|e| e.to_string())?;
        self.base = self.draft.file.src.clone();
        self.details = mdl_details::load(&self.draft, self.root.as_deref());
        self.undo.clear();
        let name = self.file.file_name().unwrap_or_default().to_string_lossy();
        let message = [vec![format!("Saved the details of {name}")], notes].concat();
        Ok(Done::written(message.join(". "), files))
    }

    /// The emitters to mark in the preview while the Particles page is open.
    pub fn marks(&mut self) -> Vec<EmitterMark> {
        if let Some((d, i, m)) = &self.marks {
            if Rc::ptr_eq(d, &self.draft) && *i == self.emitter {
                return m.clone();
            }
        }
        let m: Vec<EmitterMark> = particles::emitters(&self.draft)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, e)| {
                let (at, velocity) = particles::place(&self.draft, e);
                EmitterMark {
                    at,
                    velocity,
                    selected: i == self.emitter,
                }
            })
            .collect();
        self.marks = Some((self.draft.clone(), self.emitter, m.clone()));
        m
    }

    /// Save, Undo and the messages, below every page. Returns true for Save.
    pub fn footer(&mut self, ui: &mut egui::Ui) -> bool {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        if let Some(why) = &self.read_only {
            ui.colored_label(theme::p().warn, format!("Read only: {why}"));
            return false;
        }
        for w in self.details.warnings() {
            ui.colored_label(theme::p().warn, w);
        }
        let dirty = self.is_dirty();
        let mut save = false;
        ui.horizontal(|ui| {
            save = theme::button_ex(ui, "Save", theme::Kind::Primary, dirty)
                .on_hover_text(
                    "The old file is backed up first, and Undo in the status bar puts it back.",
                )
                .clicked()
                && dirty;
            theme::button_group(ui, |ui| {
                let can = !self.undo.is_empty();
                if theme::button_ex(ui, "Undo", theme::Kind::Normal, can)
                    .on_hover_text("Take back the last change")
                    .clicked()
                    && can
                {
                    self.undo();
                }
                if theme::button_ex(ui, "Undo all", theme::Kind::Normal, dirty)
                    .on_hover_text("Drop every change since the last save")
                    .clicked()
                    && dirty
                {
                    self.revert();
                }
            });
            if dirty {
                ui.colored_label(theme::p().accent, "Not saved yet");
            }
        });
        save
    }

    pub fn show(&mut self, ui: &mut egui::Ui, page: Page) {
        match page {
            Page::Details => self.details_page(ui),
            Page::Particles => self.particles_page(ui),
            Page::Values => self.values_page(ui),
        }
    }

    // ---- Details ----

    fn details_page(&mut self, ui: &mut egui::Ui) {
        let locked = self.read_only.is_some();
        if let Some(e) = &self.details.strings_error {
            ui.colored_label(theme::p().warn, format!("Translations aren't shown: {e}"));
        }
        let shared = self.shared;
        let d = &mut self.details;
        ui.add_enabled_ui(!locked, |ui| {
            words(ui, &mut d.name, shared[0], false);
            words(ui, &mut d.description, shared[1], true);
            let mut engines = d.engines.as_mut();
            for (i, s) in d.sections.iter_mut().enumerate() {
                theme::section_label(ui, &s.title);
                if !s.note.is_empty() {
                    ui.weak(s.note);
                }
                egui::Grid::new(("details", i))
                    .num_columns(3)
                    .min_col_width(150.0)
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        for f in &mut s.fields {
                            ui.push_id(f.key(), |ui| {
                                ui.label(f.label).on_hover_text(f.key());
                            });
                            field(ui, f);
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                if s.title == "Speed and weight" {
                    if let Some(e) = engines.take() {
                        engine_list(ui, e);
                        ui.add_space(6.0);
                    }
                }
            }
        });
    }

    // ---- Particles ----

    fn particles_page(&mut self, ui: &mut egui::Ui) {
        ui.label("Emitters make smoke, steam, dust and flames. The preview marks each one on the model with an arrow for its speed; it doesn't draw the particles.");
        ui.add_space(4.0);
        let locked = self.read_only.is_some();
        let draft = self.draft.clone();
        let src = draft.file.src.as_str();
        let Some(list) = particles::emitters(&draft) else {
            ui.colored_label(
                theme::p().warn,
                "This file computes its emitters, so they can't be edited here.",
            );
            return;
        };
        self.emitter = self.emitter.min(list.len().max(1) - 1);
        let mut edit: Option<Result<String, String>> = None;
        let nodes: Vec<String> = node_names(&draft);

        let names: Vec<String> = list
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let id = e.get_str("particleId").filter(|s| !s.is_empty());
                let on = e.get_str("child").unwrap_or("no node");
                format!("{}. {} on {on}", i + 1, id.unwrap_or("emitter"))
            })
            .collect();
        ui.horizontal(|ui| {
            if list.is_empty() {
                ui.weak("No emitters yet.");
            } else if let Some(i) =
                theme::dropdown(ui, "emitter", 300.0, &names, Some(self.emitter), "")
            {
                self.emitter = i;
            }
        });
        let copied: Option<CopiedEmitter> = ui.data(|d| d.get_temp(copied_id()));
        let here = particles::emitter(self.emitter);
        ui.horizontal(|ui| {
            theme::button_group(ui, |ui| {
                if !locked
                    && theme::button(ui, "Add")
                        .on_hover_text("A new emitter with light grey smoke, to change as needed")
                        .clicked()
                {
                    let child = nodes.first().map_or("RootNode", |s| s);
                    edit = Some(mdl_tree::push_item(
                        src,
                        &particles::list(),
                        &particles::new_emitter(child),
                    ));
                    self.emitter = list.len();
                }
                if !list.is_empty() {
                    if !locked && theme::button(ui, "Duplicate").clicked() {
                        edit = Some(mdl_tree::duplicate_item(src, &here));
                        self.emitter += 1;
                    }
                    if theme::button(ui, "Copy")
                        .on_hover_text("Copy this emitter, to paste it into another model")
                        .clicked()
                    {
                        if let Some(n) = mdl_tree::at(&draft.file.root, &here) {
                            let lua = match &self.at {
                                Some(at) => particles::portable(src, n, at),
                                None => src[n.span.start..n.span.end].to_string(),
                            };
                            let from = self.file.file_name().unwrap_or_default().to_string_lossy();
                            let c = CopiedEmitter {
                                lua,
                                from: from.into_owned(),
                            };
                            ui.data_mut(|d| d.insert_temp(copied_id(), c));
                        }
                    }
                }
                if let Some(c) = copied.filter(|_| !locked) {
                    if theme::button(ui, "Paste")
                        .on_hover_text(format!(
                            "Add the emitter copied from {}. Then pick its node, as names differ between models.",
                            c.from
                        ))
                        .clicked()
                    {
                        edit = Some(mdl_tree::push_item(src, &particles::list(), &c.lua));
                        self.emitter = list.len();
                    }
                }
                if !locked && !list.is_empty() && theme::button(ui, "Remove").clicked() {
                    edit = Some(mdl_tree::remove(src, &here));
                    self.emitter = self.emitter.saturating_sub(1);
                }
            });
        });
        ui.add_space(4.0);

        ui.add_enabled_ui(!locked, |ui| {
            if let Some(e) = list.get(self.emitter).filter(|_| edit.is_none()) {
                ui.push_id(("emitter", self.emitter), |ui| {
                    if let Some(x) = emitter_fields(ui, src, e, &here, &nodes) {
                        edit = Some(x);
                    }
                });
                ui.add_space(6.0);
            }
            if !list.is_empty() || mdl_tree::at(&draft.file.root, &particles::system()).is_some() {
                theme::section_label(ui, "All emitters of this model");
                let sys = mdl_tree::at(&draft.file.root, &particles::system())
                    .and_then(Node::as_table);
                let path = |k: &str| [particles::system(), mdl_tree::keys(k)].concat();
                egui::Grid::new("system").num_columns(2).min_col_width(150.0).show(ui, |ui| {
                    ui.label("Drawn up to").on_hover_text("particleSystem.maxDistance");
                    ui.horizontal(|ui| {
                        let was = sys
                            .and_then(|t| t.get_number("maxDistance"))
                            .map(num)
                            .unwrap_or_default();
                        if let Some(s) = cell(ui, "maxDistance", &was, 80.0, "100") {
                            edit = Some(match (s.trim(), mdl_details::number(&s)) {
                                ("", _) => mdl_tree::set_at(src, &path("maxDistance"), None),
                                (_, Some(v)) => {
                                    mdl_tree::set_at(src, &path("maxDistance"), Some(&num(v)))
                                }
                                _ => Err(format!("\"{s}\" isn't a number")),
                            });
                        }
                        ui.weak("m from the camera");
                    });
                    ui.end_row();
                    ui.label("Keep going off screen").on_hover_text("particleSystem.animateInvisible");
                    let mut on = sys.and_then(|t| t.get("animateInvisible")).is_some_and(|n| {
                        n.value == tpf3_formats::lua::Value::Bool(true)
                    });
                    if ui
                        .checkbox(&mut on, "")
                        .on_hover_text("Only for large, long-lived particles such as a steam engine's exhaust: it costs speed.")
                        .changed()
                    {
                        edit = Some(mdl_tree::set_at(
                            src,
                            &path("animateInvisible"),
                            Some(if on { "true" } else { "false" }),
                        ));
                    }
                    ui.end_row();
                });
            }
        });
        if let Some(e) = edit {
            self.set_text(e);
        }
    }

    // ---- All values ----

    fn values_page(&mut self, ui: &mut egui::Ui) {
        ui.label("Every value in the file, under the names TPF3 uses. The other tabs explain the common ones.");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("find a name or value")
                    .desired_width(260.0),
            );
            if !self.filter.is_empty() && theme::button(ui, "Clear").clicked() {
                self.filter.clear();
            }
        });
        ui.add_space(4.0);
        let draft = self.draft.clone();
        let locked = self.read_only.is_some();
        let mut t = Tree {
            src: &draft.file.src,
            locked,
            adding: self.adding.take(),
            edit: None,
        };
        let words: Vec<String> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if words.is_empty() {
            t.table(ui, draft.table(), &mut Vec::new());
        } else {
            const MAX: usize = 200;
            let mut hits = Vec::new();
            find(
                &draft.file.src,
                draft.table(),
                &mut Vec::new(),
                &words,
                &mut hits,
            );
            if hits.is_empty() {
                ui.weak("Nothing matches.");
            }
            for (path, n) in hits.iter().take(MAX) {
                t.leaf(ui, path, n, &mdl_tree::path_text(path));
            }
            if hits.len() > MAX {
                ui.weak(format!(
                    "{} more. Type more to narrow it down.",
                    hits.len() - MAX
                ));
            }
        }
        self.adding = t.adding;
        if let Some(e) = t.edit {
            if self.set_text(e) {
                self.adding = None;
            }
        }
    }
}

fn node_names(mdl: &Mdl) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in mdl.nodes(0) {
        let name = n.node_path.rsplit('/').next().unwrap_or("").to_string();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// A one-line text box that gives its text once, when typing is finished (Enter,
/// Tab or a click elsewhere) and only if it changed.
fn cell(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    shown: &str,
    width: f32,
    hint: &str,
) -> Option<String> {
    let id = ui.make_persistent_id(("cell", salt));
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| shown.to_string());
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(width)
            .hint_text(hint),
    );
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        return (text != shown).then_some(text);
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    }
    None
}

fn words(ui: &mut egui::Ui, w: &mut Words, shared: usize, long: bool) {
    theme::section_label(ui, w.label);
    if let Some(l) = &w.locked {
        ui.weak(format!("Computed by the file: {l}"));
        return;
    }
    let edit = |ui: &mut egui::Ui, text: &mut String, salt: &str| {
        let t = if long {
            egui::TextEdit::multiline(text).desired_rows(3)
        } else {
            egui::TextEdit::singleline(text)
        };
        ui.add(
            t.id_salt((w.label, salt))
                .desired_width(ui.available_width() - 12.0),
        );
    };
    if w.own {
        edit(ui, &mut w.direct, "own");
        if w.is_unknown_key() {
            ui.weak("This is a translation key: the game looks its text up, and this mod's strings.json doesn't have it. Type over it to show your own text, in every language.");
        }
        if w.key.is_some() && theme::small_button(ui, "Use the text in strings.json").clicked() {
            w.use_key();
        }
    } else {
        for (lang, text) in &mut w.langs {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [44.0, 18.0],
                    egui::Label::new(RichText::new(&*lang).monospace()),
                );
                edit(ui, text, lang);
            });
        }
        let used = match shared {
            0 => String::new(),
            1 => " One other file uses the same text and changes with it.".into(),
            n => format!(" {n} other files use the same text and change with it."),
        };
        ui.weak(format!(
            "From this mod's strings.json ({}).{used}",
            w.key.as_deref().unwrap_or_default()
        ));
        if theme::small_button(ui, "Give this model its own text")
            .on_hover_text("Write the text in the .mdl instead. It then shows in every language, and strings.json stays as it is.")
            .clicked()
        {
            w.write_own();
        }
    }
    ui.add_space(6.0);
}

fn field(ui: &mut egui::Ui, f: &mut Field) {
    if let Some(l) = &f.locked {
        ui.weak(l).on_hover_text(
            "The file computes this value. It can be replaced on the All values tab.",
        );
        return;
    }
    let key = f.key();
    let changed = f.is_changed();
    let hint = f.hint;
    ui.push_id(key, |ui| {
        ui.horizontal(|ui| {
            if matches!(f.kind, Kind::Text | Kind::List) {
                // A grid column starts out narrow, which would squeeze the box.
                ui.set_min_width(400.0);
            }
            let mark = |r: egui::Response| {
                if !hint.is_empty() {
                    r.on_hover_text(hint);
                }
            };
            match f.kind {
                Kind::Flag => {
                    let mut on = f.is_on();
                    let r = ui.checkbox(&mut on, "");
                    if r.changed() {
                        f.set_on(on);
                    }
                    mark(r);
                }
                Kind::Choice(options) => {
                    let here = options.iter().position(|o| *o == f.edit);
                    let none = if f.edit.is_empty() {
                        "not set"
                    } else {
                        &f.edit
                    };
                    if let Some(i) = theme::dropdown(ui, "choice", 130.0, options, here, none) {
                        f.edit = options[i].to_string();
                    }
                }
                Kind::Number { auto: true, .. } => {
                    let mut auto = f.edit == AUTO;
                    if auto {
                        ui.add_enabled(
                            false,
                            egui::TextEdit::singleline(&mut String::new())
                                .hint_text("automatic")
                                .desired_width(110.0),
                        );
                    } else {
                        mark(
                            ui.add(
                                egui::TextEdit::singleline(&mut f.edit)
                                    .hint_text("not set")
                                    .desired_width(110.0),
                            ),
                        );
                    }
                    let r = ui.checkbox(&mut auto, "Auto");
                    if r.changed() {
                        f.edit = if auto { AUTO.into() } else { String::new() };
                    }
                    mark(r);
                }
                Kind::Text | Kind::List => {
                    let empty = if f.in_file { "none" } else { "not set" };
                    mark(
                        ui.add(
                            egui::TextEdit::singleline(&mut f.edit)
                                .hint_text(empty)
                                .desired_width(300.0),
                        ),
                    );
                }
                Kind::Number { .. } | Kind::Year => mark(
                    ui.add(
                        egui::TextEdit::singleline(&mut f.edit)
                            .hint_text(if f.kind == Kind::Year {
                                "no limit"
                            } else {
                                "not set"
                            })
                            .desired_width(110.0),
                    ),
                ),
            }
            if !f.unit.is_empty() {
                ui.weak(f.unit);
            }
            if changed {
                ui.colored_label(theme::p().accent, "changed");
            }
        });
    });
}

fn engine_list(ui: &mut egui::Ui, e: &mut mdl_details::Engines) {
    let title = match e.total_power() {
        Some(kw) if e.list.len() > 1 => format!("Engines ({} kW together)", num(kw)),
        _ => "Engines".into(),
    };
    theme::section_label(ui, &title);
    if let Some(l) = &e.locked {
        ui.weak(format!("Computed by the file: {l}"));
        return;
    }
    if e.list.is_empty() {
        ui.weak("None, as on wagons and coaches.");
    }
    let mut gone = None;
    for (i, en) in e.list.iter_mut().enumerate() {
        ui.push_id(("engine", i), |ui| {
            ui.horizontal(|ui| {
                field(ui, &mut en.kind);
                ui.label("Power");
                small_field(ui, &mut en.power);
                ui.label("Tractive effort");
                small_field(ui, &mut en.effort);
                if theme::small_button(ui, "Remove").clicked() {
                    gone = Some(i);
                }
            });
        });
    }
    if let Some(i) = gone {
        e.list.remove(i);
    }
    if theme::small_button(ui, "Add engine").clicked() {
        e.add();
    }
}

fn small_field(ui: &mut egui::Ui, f: &mut Field) {
    if f.locked.is_some() {
        field(ui, f);
        return;
    }
    ui.add(egui::TextEdit::singleline(&mut f.edit).desired_width(60.0));
    ui.weak(f.unit);
}

/// The fields of one emitter. Returns the file's new text after a change.
fn emitter_fields(
    ui: &mut egui::Ui,
    src: &str,
    e: &Table,
    here: &[Step],
    nodes: &[String],
) -> Option<Result<String, String>> {
    let path = |k: &str| [here.to_vec(), mdl_tree::keys(k)].concat();
    let mut out = None;
    for (gi, chunk) in particles::KEYS
        .chunk_by(|_, b| b.group.is_none())
        .enumerate()
    {
        theme::section_label(ui, chunk[0].group.unwrap_or_default());
        egui::Grid::new(("emitter-group", gi))
            .num_columns(2)
            .min_col_width(150.0)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                if gi == 0 {
                    ui.label("Node").on_hover_text("child");
                    let child = e.get_str("child").unwrap_or_default();
                    let at = nodes.iter().position(|n| n == child);
                    let unlisted = if child.is_empty() {
                        "pick a node"
                    } else {
                        child
                    };
                    ui.horizontal(|ui| {
                        if let Some(i) = theme::dropdown(ui, "child", 240.0, nodes, at, unlisted) {
                            out = Some(mdl_tree::set_at(
                                src,
                                &path("child"),
                                Some(&tpf3_formats::lua::quote(&nodes[i])),
                            ));
                        }
                        if at.is_none() && !child.is_empty() {
                            ui.colored_label(theme::p().warn, "LOD 0 has no node of this name");
                        }
                    });
                    ui.end_row();
                }
                for key in chunk {
                    let r = ui.label(key.label);
                    r.on_hover_text(if key.hint.is_empty() {
                        key.key.to_string()
                    } else {
                        format!("{}\n{}", key.key, key.hint)
                    });
                    let n = e.get(key.key);
                    ui.push_id(key.key, |ui| {
                        if let Some(v) = particle_value(ui, key, n) {
                            out =
                                Some(v.and_then(|v| {
                                    mdl_tree::set_at(src, &path(key.key), v.as_deref())
                                }));
                        }
                    });
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
    }
    out
}

/// `Some(Ok(None))` takes the key out.
type NewValue = Option<Result<Option<String>, String>>;

fn particle_value(ui: &mut egui::Ui, key: &particles::Key, n: Option<&Node>) -> NewValue {
    let odd = |ui: &mut egui::Ui| -> NewValue {
        ui.weak("Written in a form this page doesn't know. Edit it on the All values tab.");
        None
    };
    match key.shape {
        Shape::Text | Shape::File => {
            let was = match n {
                Some(n) => match n.as_str() {
                    Some(s) => s,
                    None => return odd(ui),
                },
                None => "",
            };
            let hint = if key.shape == Shape::File {
                "path to a .dds or .tga"
            } else {
                "not set"
            };
            let t = cell(ui, "text", was, 300.0, hint)?;
            let t = t.trim();
            Some(Ok((!t.is_empty()).then(|| tpf3_formats::lua::quote(t))))
        }
        Shape::Plain(count) | Shape::Amounts(count) => {
            let can_vary = matches!(key.shape, Shape::Amounts(_));
            let (mut v, form) = match n.map(particles::read_amounts) {
                Some(Some((v, f))) if v.len() == count => (v, f),
                Some(_) => return odd(ui),
                None => {
                    let v = (0..count)
                        .map(|i| Amount::Fixed(key.default.get(i).copied().unwrap_or(0.0)))
                        .collect();
                    (v, if can_vary { Form::Each } else { Form::Plain })
                }
            };
            let mut out: NewValue = None;
            ui.horizontal(|ui| {
                let mut changed = false;
                for (i, a) in v.iter_mut().enumerate() {
                    match amount(ui, i, a, n.is_none()) {
                        Some(Ok(())) => changed = true,
                        Some(Err(e)) => out = Some(Err(e)),
                        None => {}
                    }
                }
                if can_vary {
                    let mut random = v.iter().any(|a| matches!(a, Amount::Random(..)));
                    if ui
                        .checkbox(&mut random, "Random")
                        .on_hover_text("Each particle gets a value between the two")
                        .changed()
                    {
                        for a in &mut v {
                            *a = match (*a, random) {
                                (Amount::Fixed(x), true) => Amount::Random(x, x),
                                (a, true) => a,
                                (a, false) => Amount::Fixed(a.middle()),
                            };
                        }
                        changed = true;
                    }
                }
                if !key.unit.is_empty() {
                    ui.weak(key.unit);
                }
                if changed && out.is_none() {
                    out = Some(Ok(Some(particles::write_amounts(&v, form))));
                }
                if n.is_some()
                    && !key.default.is_empty()
                    && theme::small_button(ui, "Default")
                        .on_hover_text("Take this out of the file, so the game uses its default")
                        .clicked()
                {
                    out = Some(Ok(None));
                }
            });
            out
        }
        Shape::Curve(count, form) => {
            let points = match n.map(particles::read_curve) {
                Some(Some(p)) if p.iter().all(|p| p.value.len() == count) => p,
                Some(_) => return odd(ui),
                None => Vec::new(),
            };
            curve(ui, points, count, form, n.is_some())
                .map(|r| r.map(|p| p.map(|p| particles::write_curve(&p))))
        }
    }
}

/// One amount: a number, or two when it's random. `Some(Ok)` when it was changed.
fn amount(
    ui: &mut egui::Ui,
    salt: usize,
    a: &mut Amount,
    unset: bool,
) -> Option<Result<(), String>> {
    let read = |s: String| -> Result<f64, String> {
        mdl_details::number(&s).ok_or_else(|| format!("\"{s}\" isn't a number"))
    };
    let one = |ui: &mut egui::Ui, part: &str, x: &mut f64| -> Option<Result<(), String>> {
        // A default is shown greyed, as a hint.
        let text = num(*x);
        let (shown, hint) = if unset {
            ("", text.as_str())
        } else {
            (text.as_str(), "")
        };
        let s = cell(ui, (salt, part), shown, 52.0, hint)?;
        Some(read(s).map(|v| *x = v))
    };
    match a {
        Amount::Fixed(x) => one(ui, "v", x),
        Amount::Random(lo, hi) => {
            let first = one(ui, "min", lo);
            ui.label("to");
            let second = one(ui, "max", hi);
            first.or(second)
        }
    }
}

/// The points of a curve. `Some(Ok(None))` takes the whole curve out.
fn curve(
    ui: &mut egui::Ui,
    mut points: Vec<Point>,
    count: usize,
    form: Form,
    in_file: bool,
) -> Option<Result<Option<Vec<Point>>, String>> {
    let mut changed = false;
    let mut error = None;
    let mut gone = None;
    ui.vertical(|ui| {
        for (i, p) in points.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    let mut done = |r: Option<Result<(), String>>| match r {
                        Some(Ok(())) => changed = true,
                        Some(Err(e)) => error = Some(e),
                        None => {}
                    };
                    let mut time = Amount::Fixed(p.time);
                    ui.weak("at");
                    done(amount(ui, 100, &mut time, false));
                    p.time = time.middle().clamp(0.0, 1.0);
                    for (k, a) in p.value.iter_mut().enumerate() {
                        done(amount(ui, k, a, false));
                    }
                    if count == 3
                        && form == Form::Plain
                        && p.value.iter().all(|a| (0.0..=1.0).contains(&a.middle()))
                    {
                        let c = [0, 1, 2].map(|k| (p.value[k].middle() * 255.0).round() as u8);
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(r, 0.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
                    }
                    // How it gets here from the point before.
                    if i > 0 {
                        let at = particles::EASINGS.iter().position(|e| *e == p.easing);
                        let none = if p.easing.is_empty() {
                            "not set"
                        } else {
                            &p.easing
                        };
                        if let Some(e) =
                            theme::dropdown(ui, "easing", 140.0, particles::EASINGS, at, none)
                        {
                            p.easing = particles::EASINGS[e].to_string();
                            changed = true;
                        }
                    }
                    if theme::small_button(ui, "Remove").clicked() {
                        gone = Some(i);
                    }
                });
            });
        }
        if let Some(i) = gone {
            points.remove(i);
            changed = true;
        }
        ui.horizontal(|ui| {
            if theme::small_button(ui, "Add point")
                .on_hover_text("0 is when a particle appears, 1 when it disappears")
                .clicked()
            {
                let next = points.last().cloned();
                points.push(Point {
                    time: if next.is_some() { 1.0 } else { 0.0 },
                    form: next.as_ref().map_or(form, |p| p.form),
                    value: next.map_or(vec![Amount::Fixed(1.0); count], |p| p.value),
                    easing: "Linear".into(),
                });
                changed = true;
            }
            if points.is_empty() && !in_file {
                ui.weak("the game's default");
            }
        });
    });
    if let Some(e) = error {
        return Some(Err(e));
    }
    if !changed {
        return None;
    }
    points.sort_by(|a, b| a.time.total_cmp(&b.time));
    Some(Ok((!points.is_empty()).then_some(points)))
}

/// Every one-line value whose place or text has all of `words`.
fn find<'a>(
    src: &str,
    t: &'a Table,
    path: &mut Vec<Step>,
    words: &[String],
    out: &mut Vec<(Vec<Step>, &'a Node)>,
) {
    for (step, n) in mdl_tree::entries(t) {
        path.push(step);
        match (mdl_tree::leaf(src, n), n.as_table()) {
            (None, Some(t)) => find(src, t, path, words, out),
            _ => {
                let text = format!(
                    "{} {}",
                    mdl_tree::path_text(path),
                    &src[n.span.start..n.span.end]
                )
                .to_lowercase();
                if words.iter().all(|w| text.contains(w)) {
                    out.push((path.clone(), n));
                }
            }
        }
        path.pop();
    }
}

struct Tree<'a> {
    src: &'a str,
    locked: bool,
    adding: Option<(Vec<Step>, String, String)>,
    edit: Option<Result<String, String>>,
}

impl Tree<'_> {
    fn table(&mut self, ui: &mut egui::Ui, t: &Table, path: &mut Vec<Step>) {
        for (step, n) in mdl_tree::entries(t) {
            let name = match &step {
                Step::Key(k) => k.clone(),
                Step::Index(i) => format!("{}", i + 1),
            };
            path.push(step);
            match n.as_table() {
                Some(t) if mdl_tree::leaf(self.src, n).is_none() => {
                    self.branch(ui, t, path, &name);
                }
                _ => self.leaf(ui, path, n, &name),
            }
            path.pop();
        }
        self.add_row(ui, path);
    }

    fn branch(&mut self, ui: &mut egui::Ui, t: &Table, path: &mut Vec<Step>, name: &str) {
        // What a list entry is, to tell them apart while closed.
        let what = ["name", "particleId", "child", "type", "group", "meshId"]
            .iter()
            .find_map(|k| t.get_str(k).filter(|s| !s.is_empty()));
        let count = t.entries.len();
        let title = match what {
            Some(w) => format!("{name}: {w}"),
            None if count == 0 => format!("{name} (empty)"),
            None => format!("{name} ({count})"),
        };
        let id = ui.make_persistent_id(("tree", &*path));
        let open_at_start = path.len() == 1 && name == "metadata";
        egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            open_at_start,
        )
        .show_header(ui, |ui| {
            let r = ui.add(egui::Label::new(title).sense(egui::Sense::click()));
            self.menu(&r, path, true);
            self.more(ui, path, true);
        })
        .body(|ui| self.table(ui, t, path));
    }

    fn leaf(&mut self, ui: &mut egui::Ui, path: &[Step], n: &Node, name: &str) {
        let Some(leaf) = mdl_tree::leaf(self.src, n) else {
            return;
        };
        ui.push_id(path, |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::Label::new(name).sense(egui::Sense::click()));
                self.menu(&r, path, false);
                ui.add_enabled_ui(!self.locked, |ui| {
                    let typed = match &leaf {
                        Leaf::Flag(b) => {
                            let mut on = *b;
                            ui.checkbox(&mut on, "").changed().then(|| on.to_string())
                        }
                        Leaf::Text { text, .. } => cell(ui, "v", text, 300.0, "empty"),
                        Leaf::Number(s) => cell(ui, "v", s, 110.0, ""),
                        Leaf::Numbers(s) | Leaf::Lua(s) => cell(ui, "v", s, 300.0, ""),
                    };
                    if let Some(s) = typed {
                        self.edit = Some(
                            leaf.typed(&s)
                                .and_then(|v| mdl_tree::set_at(self.src, path, Some(&v)))
                                .map_err(|e| format!("{}: {e}", mdl_tree::path_text(path))),
                        );
                    }
                });
                self.more(ui, path, false);
            });
        });
    }

    /// The row's menu, also as a button at its end.
    fn more(&mut self, ui: &mut egui::Ui, path: &[Step], table: bool) {
        if self.locked {
            return;
        }
        let mut pick = None;
        theme::menu(ui, "…", |ui| pick = row_menu(ui, path, table));
        self.act(pick, path);
    }

    fn menu(&mut self, r: &egui::Response, path: &[Step], table: bool) {
        if self.locked {
            return;
        }
        let mut pick = None;
        theme::context_menu(r, |ui| pick = row_menu(ui, path, table));
        self.act(pick, path);
    }

    fn act(&mut self, pick: Option<Row>, path: &[Step]) {
        match pick {
            Some(Row::Add) => self.adding = Some((path.to_vec(), String::new(), String::new())),
            Some(Row::Duplicate) => self.edit = Some(mdl_tree::duplicate_item(self.src, path)),
            Some(Row::Remove) => self.edit = Some(mdl_tree::remove(self.src, path)),
            None => {}
        }
    }

    /// The boxes for a new value, at the end of the table it goes in.
    fn add_row(&mut self, ui: &mut egui::Ui, path: &[Step]) {
        let Some((_, name, value)) = self.adding.as_mut().filter(|(p, ..)| p == path) else {
            return;
        };
        let (mut add, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text("name (empty: list entry)")
                    .desired_width(170.0),
            );
            ui.label("=");
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text("12.5, true, text or { }")
                    .desired_width(190.0),
            );
            theme::button_group(ui, |ui| {
                add = theme::small_button(ui, "Add").clicked();
                cancel = theme::small_button(ui, "Cancel").clicked();
            });
        });
        if add {
            let (name, value) = (name.trim().to_string(), value.clone());
            let good_name = !name.starts_with(|c: char| c.is_ascii_digit())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let mut new = path.to_vec();
            new.push(Step::Key(name.clone()));
            self.edit = Some(mdl_tree::lua_value(&value).and_then(|v| {
                if name.is_empty() {
                    mdl_tree::push_item(self.src, path, &v)
                } else if !good_name {
                    Err(
                        "a name can only have letters, digits and _, and can't start with a digit"
                            .into(),
                    )
                } else {
                    let m = Mdl::parse(self.src).map_err(|e| e.to_string())?;
                    if mdl_tree::at(&m.file.root, &new).is_some() {
                        return Err(format!("\"{name}\" is already there"));
                    }
                    mdl_tree::set_at(self.src, &new, Some(&v))
                }
            }));
        } else if cancel {
            self.adding = None;
        }
    }
}

enum Row {
    Add,
    Duplicate,
    Remove,
}

fn row_menu(ui: &mut egui::Ui, path: &[Step], table: bool) -> Option<Row> {
    let mut pick = None;
    let mut item = |ui: &mut egui::Ui, text: &str, r: Row| {
        if theme::menu_item(ui, text, "").clicked() {
            pick = Some(r);
            ui.close();
        }
    };
    if table {
        item(ui, "Add a value inside", Row::Add);
    }
    if matches!(path.last(), Some(Step::Index(_))) {
        item(ui, "Duplicate", Row::Duplicate);
    }
    item(ui, "Remove", Row::Remove);
    if theme::menu_item(ui, "Copy its path", "").clicked() {
        ui.ctx().copy_text(mdl_tree::path_text(path));
        ui.close();
    }
    pick
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "function data() return { metadata = {\n\tdescription = { name = _(\"A\") },\n\tcost = { price = -1 }, -- auto\n\ttransportVehicle = { carrier = \"ROAD\" },\n} } end\n";

    fn setup(d: &Path) -> (PathBuf, DetailsEditor) {
        let file = d.join("m/content/a.mdl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(d.join("m/mod.json"), "{}").unwrap();
        std::fs::write(
            d.join("m/strings.json"),
            "{\n  \"en\": {\n    \"A\": \"Bus\"\n  }\n}\n",
        )
        .unwrap();
        std::fs::write(&file, SRC).unwrap();
        let e = DetailsEditor::new(&file, None, &Mdl::parse(SRC).unwrap(), None);
        (file, e)
    }

    #[test]
    fn one_save_for_every_page_and_undo() {
        let d = tempfile::tempdir().unwrap();
        let (file, mut e) = setup(d.path());
        let backups = d.path().join("b");
        // Details, then a value of another page, then Details again.
        e.details.field_mut("cost.price").unwrap().edit = "500".into();
        e.details.name.langs[0].1 = "Coach".into();
        assert!(e.settle());
        let src = e.draft.file.src.clone();
        assert!(e.set_text(mdl_tree::push_item(
            &src,
            &particles::list(),
            &particles::new_emitter("RootNode")
        )));
        e.details.field_mut("availability.yearFrom").unwrap().edit = "1950".into();
        assert!(e.is_dirty());
        assert_eq!(e.marks().len(), 1);
        let done = e
            .save(&Workspace::new(d.path().join("m")), &backups, &[])
            .unwrap();
        assert!(!e.is_dirty());
        let out = std::fs::read_to_string(&file).unwrap();
        assert!(out.contains("price = 500 }, -- auto"), "{out}");
        assert!(out.contains("yearFrom = 1950") && out.contains("emitters = {"));
        assert!(out.contains("_(\"A\")"));
        let strings = d.path().join("m/strings.json");
        assert!(std::fs::read_to_string(&strings).unwrap().contains("Coach"));
        tpf3_formats::fileops::undo(&done, &backups, vec![]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SRC);
        assert!(std::fs::read_to_string(&strings).unwrap().contains("Bus"));
    }

    #[test]
    fn never_overwrites_another_programs_change_or_a_read_only_model() {
        let d = tempfile::tempdir().unwrap();
        let (file, mut e) = setup(d.path());
        let b = d.path().join("b");
        e.details.field_mut("cost.price").unwrap().edit = "fast".into();
        assert!(e
            .save(&Workspace::new(d.path().join("m")), &b, &[])
            .is_none());
        e.details.field_mut("cost.price").unwrap().edit = "500".into();
        assert!(e
            .save(
                &Workspace::new(d.path().join("m")),
                &b,
                &[d.path().join("m")]
            )
            .is_none());
        let theirs = SRC.replace("ROAD", "TRAM");
        std::fs::write(&file, &theirs).unwrap();
        e.refresh(&Mdl::parse(theirs.as_str()).unwrap());
        assert!(e.is_dirty());
        assert!(e
            .save(&Workspace::new(d.path().join("m")), &b, &[])
            .is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        e.revert();
        assert!(!e.is_dirty() && e.draft.file.src == theirs);
        e.read_only = Some("it's the game's".into());
        e.details.field_mut("cost.price").unwrap().edit = "500".into();
        assert!(e
            .save(&Workspace::new(d.path().join("m")), &b, &[])
            .is_none());
    }
}
