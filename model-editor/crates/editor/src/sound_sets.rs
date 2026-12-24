//! The Sound sets window: what vehicles, stations and industries sound like
//! (`.snd.lua`). Sets of the game and other mods can be listened to and copied into
//! the open mod; sets of the open mod can be changed, and put on the open model.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use eframe::egui::{self, pos2, vec2, RichText};
use tpf3_formats::audio::{self, Clip, WavInfo};
use tpf3_formats::lua::quote;
use tpf3_formats::mdl_tree;
use tpf3_formats::names::content_path_problems;
use tpf3_formats::path::{reference_to, Resolved, Scope};
use tpf3_formats::soundset::{
    self, plain_name, sample_curve, Arg, Kind, Param, Sound, SoundSet, EVENTS, HELPERS, INPUTS,
};
use tpf3_formats::workspace::{Location, Workspace};

use crate::theme;

pub enum SoundEvent {
    None,
    Close,
    Write(Write),
}

/// Files to write, for the app to do (so that Undo can take it back).
pub struct Write {
    pub message: String,
    pub files: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// The open model is one of them.
    pub model: bool,
    /// The set to show afterwards.
    pub show: Option<Resolved>,
}

/// The model that's open in the editor.
pub struct OpenModel {
    pub file: PathBuf,
    pub at: Resolved,
    /// Its `soundSet.name`, as written.
    pub set: Option<String>,
    /// Why it can't be changed, if it can't.
    pub locked: Option<&'static str>,
}

impl OpenModel {
    fn uses(&self) -> Option<Resolved> {
        soundset::set_named(&self.at, self.set.as_deref()?)
    }
}

struct OpenSet {
    at: Resolved,
    file: PathBuf,
    src: String,
    set: Result<Edited, String>,
}

struct Edited {
    saved: SoundSet,
    edit: SoundSet,
}

/// A sound file chosen here but not saved yet.
struct Added {
    dest: PathBuf,
    bytes: Vec<u8>,
}

/// What's known about a sound file that a set names.
#[derive(Clone)]
struct FileState {
    path: Option<PathBuf>,
    info: Option<WavInfo>,
    /// What's wrong with it, and whether that keeps it from playing.
    problem: Option<String>,
}

struct NewSet {
    /// The set to copy, or `None` for an empty one.
    from: Option<Resolved>,
    name: String,
    folder: String,
    on_model: bool,
}

/// Something that has to wait until unsaved changes are dealt with.
enum Want {
    Close,
    Show(Resolved),
}

/// What was asked for while drawing the sounds.
enum Act {
    Play(String),
    Choose {
        sound: usize,
        arg: usize,
        at: Option<usize>,
    },
    Remove(usize),
    Duplicate(usize),
}

pub struct SoundSetsWindow {
    ws: Workspace,
    /// Why the open mod can't be written to, if it can't.
    locked: Option<String>,
    list: Vec<Resolved>,
    scan: Option<Receiver<Vec<Resolved>>>,
    filter: String,
    open: Option<OpenSet>,
    added: BTreeMap<String, Added>,
    files: HashMap<String, FileState>,
    new: Option<NewSet>,
    want: Option<Want>,
    error: Option<String>,
    note: Option<String>,
    /// What is playing, and what it's called here.
    playing: Option<(platform::Playing, String)>,
    /// Header to open and scroll to, for a sound that was just added.
    reveal: Option<usize>,
}

const DRIVE: &str = "\0drive";

impl SoundSetsWindow {
    pub fn new(ws: Workspace, locked: Option<String>, model: Option<&OpenModel>) -> Self {
        let mut w = SoundSetsWindow {
            ws,
            locked,
            list: Vec::new(),
            scan: None,
            filter: String::new(),
            open: None,
            added: BTreeMap::new(),
            files: HashMap::new(),
            new: None,
            want: None,
            error: None,
            note: None,
            playing: None,
            reveal: None,
        };
        w.scan_sets();
        if let Some(at) = model.and_then(OpenModel::uses) {
            if matches!(w.ws.locate(&at), Location::Found(_)) {
                w.show_set(at);
            }
        }
        w
    }

    /// Looking through the whole game takes a moment, so it happens aside.
    fn scan_sets(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ws = self.ws.clone();
        std::thread::spawn(move || tx.send(soundset::find_all(&ws)));
        self.scan = Some(rx);
    }

    /// Files or folders changed: look again, keeping unsaved changes.
    pub fn refresh(&mut self, ws: Workspace, locked: Option<String>) {
        let moved = ws.current.root != self.ws.current.root;
        self.ws = ws;
        self.locked = locked;
        self.files.clear();
        self.scan_sets();
        if moved {
            // Another mod: "this mod" now means something else.
            self.close_set();
            self.new = None;
        } else if !self.is_dirty() {
            if let Some(at) = self.open.take().map(|o| o.at) {
                if matches!(self.ws.locate(&at), Location::Found(_)) {
                    self.show_set(at);
                }
            }
        }
    }

    /// The write asked for has been done.
    pub fn written(&mut self, ws: Workspace, locked: Option<String>, show: Resolved) {
        self.close_set();
        self.new = None;
        self.refresh(ws, locked);
        self.show_set(show);
    }

    /// Show a set once unsaved changes are dealt with.
    pub fn ask_for(&mut self, at: Resolved) {
        self.want = Some(Want::Show(at));
    }

    pub fn fail(&mut self, why: String) {
        self.error = Some(why);
    }

    fn close_set(&mut self) {
        self.open = None;
        self.added.clear();
        self.files.clear();
        self.playing = None;
    }

    pub fn is_dirty(&self) -> bool {
        self.open
            .as_ref()
            .and_then(|o| o.set.as_ref().ok())
            .is_some_and(|e| e.edit != e.saved)
    }

    pub fn show_set(&mut self, at: Resolved) {
        self.close_set();
        self.error = None;
        self.note = None;
        self.new = None;
        let file = match self.ws.locate(&at) {
            Location::Found(p) => p,
            Location::Missing(p) => {
                self.error = Some(format!("{} isn't there any more", p.display()));
                return;
            }
            Location::Unknown(why) => {
                self.error = Some(format!("{at} can't be opened: {why}"));
                return;
            }
        };
        let src = match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => {
                self.error = Some(format!("{at} can't be read: {e}"));
                return;
            }
        };
        let set = SoundSet::parse(&src)
            .map(|s| Edited {
                edit: s.clone(),
                saved: s,
            })
            .map_err(|e| e.to_string());
        self.open = Some(OpenSet { at, file, src, set });
    }

    fn is_mine(&self, at: &Resolved) -> bool {
        self.ws.is_current(&at.scope)
    }

    // ----- Files and playing -----

    fn state(&mut self, name: &str) -> FileState {
        if let Some(s) = self.files.get(name) {
            return s.clone();
        }
        let s = self.look_up(name);
        self.files.insert(name.to_string(), s.clone());
        s
    }

    fn look_up(&self, name: &str) -> FileState {
        let bad = |why: String| FileState {
            path: None,
            info: None,
            problem: Some(why),
        };
        if name.trim().is_empty() {
            return bad("No file chosen yet".into());
        }
        if let Some(a) = self.added.get(name) {
            return FileState {
                path: None,
                info: WavInfo::read(&a.bytes),
                problem: None,
            };
        }
        let Some(at) = self
            .open
            .as_ref()
            .and_then(|o| soundset::file_named(&o.at, name))
        else {
            return bad("This isn't a path TPF3 can read".into());
        };
        match self.ws.locate(&at) {
            Location::Found(path) => {
                let info = std::fs::read(&path).ok().and_then(|b| WavInfo::read(&b));
                let problem = match &info {
                    None => Some("It isn't a readable .wav".into()),
                    Some(i) if i.problems().is_empty() => None,
                    Some(i) => Some(format!(
                        "It {}. Choose it again to convert it",
                        i.problems().join(", ")
                    )),
                };
                FileState {
                    path: Some(path),
                    info,
                    problem,
                }
            }
            Location::Missing(_) => bad(format!("Not found: {at}")),
            Location::Unknown(why) => bad(format!("Can't be checked: {why}")),
        }
    }

    fn clip(&self, name: &str) -> Option<Clip> {
        let bytes = match self.added.get(name) {
            Some(a) => a.bytes.clone(),
            None => std::fs::read(self.files.get(name)?.path.as_ref()?).ok()?,
        };
        audio::read(bytes, "wav").ok()
    }

    fn play_bytes(&mut self, bytes: &[u8], seconds: f32, called: String) {
        let file = tpf3_formats::archive::cache_dir().with_file_name("listen.wav");
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, bytes));
        match written {
            Ok(()) => self.start(&file, seconds, called),
            Err(e) => self.error = Some(format!("Couldn't play it: {e}")),
        }
    }

    fn start(&mut self, file: &Path, seconds: f32, called: String) {
        match platform::play_wav(file, seconds) {
            Ok(p) => self.playing = Some((p, called)),
            Err(e) => self.error = Some(format!("Couldn't play it: {e}")),
        }
    }

    /// Play a sound file, or stop it if it's the one playing.
    fn play(&mut self, name: String) {
        // Windows can't write a file that is still being played.
        let was = self.playing.take().map(|(_, n)| n);
        self.error = None;
        if was.as_ref() == Some(&name) {
            return;
        }
        let s = self.state(&name);
        let seconds = s.info.map_or(0.0, |i| i.seconds);
        if let Some(bytes) = self.added.get(&name).map(|a| a.bytes.clone()) {
            self.play_bytes(&bytes, seconds, name);
        } else if let Some(p) = s.path {
            self.start(&p, seconds, name);
        }
    }

    fn play_drive(&mut self) {
        let was = self.playing.take().map(|(_, n)| n);
        self.error = None;
        if was.as_deref() == Some(DRIVE) {
            return;
        }
        let Some(edit) = self
            .open
            .as_ref()
            .and_then(|o| Some(o.set.as_ref().ok()?.edit.clone()))
        else {
            return;
        };
        for f in edit.files() {
            self.state(f);
        }
        let (mix, left_out) = soundset::drive(&edit, |f| self.clip(f));
        self.note = (!left_out.is_empty()).then(|| {
            format!(
                "Not in the test drive, because only the game works them out: {}.",
                left_out.join(", ").to_lowercase()
            )
        });
        self.play_bytes(&mix.to_wav(), mix.seconds(), DRIVE.into());
    }

    /// Ask for sound files, and take them into the set.
    fn choose(&mut self, sound: usize, arg: usize, at: Option<usize>) {
        let dialog = rfd::FileDialog::new().add_filter("Sounds", audio::READABLE);
        // A new line of a list may take several files at once.
        let list = self
            .edited()
            .and_then(|e| e.edit.sounds.get(sound)?.args.get(arg))
            .and_then(|a| match a {
                Arg::Texts(v) => Some(v.len()),
                _ => None,
            });
        let many = matches!((list, at), (Some(n), Some(i)) if i >= n);
        let picked = if many {
            dialog.pick_files().unwrap_or_default()
        } else {
            dialog.pick_file().into_iter().collect()
        };
        self.take_files(sound, arg, at, &picked);
    }

    fn take_files(&mut self, sound: usize, arg: usize, at: Option<usize>, picked: &[PathBuf]) {
        let mut at = at;
        for p in picked {
            match self.take(p) {
                Ok(name) => {
                    self.files.remove(&name);
                    let slot = self
                        .edited_mut()
                        .and_then(|e| e.edit.sounds.get_mut(sound)?.args.get_mut(arg));
                    match (slot, at) {
                        (Some(Arg::Texts(v)), Some(i)) if i < v.len() => v[i] = name,
                        (Some(Arg::Texts(v)), _) => v.push(name),
                        (Some(a), _) => *a = Arg::Text(name),
                        _ => {}
                    }
                    at = at.map(|i| i + 1);
                }
                Err(e) => {
                    self.error = Some(format!("{} can't be used: {e}", p.display()));
                    return;
                }
            }
        }
    }

    /// Get a sound file ready to be saved with the set, and return the path the set
    /// names it by. A file that is already in the mod is used where it is.
    fn take(&mut self, file: &Path) -> Result<String, String> {
        let o = self.open.as_ref().ok_or("no sound set is open")?;
        let (bytes, converted) = audio::for_game(file)?;
        if !converted {
            if let Some(at) = self.ws.resolve_file(file).filter(|r| self.is_mine(r)) {
                return Ok(reference_to(&o.at, &at));
            }
        }
        let stem = plain_name(&file.file_stem().unwrap_or_default().to_string_lossy());
        let stem = if stem.is_empty() {
            "sound".into()
        } else {
            stem
        };
        let folder = set_stem(&o.at.content_path).to_string();
        let dir = o
            .file
            .parent()
            .ok_or("the set has no folder")?
            .join(&folder);
        // A different sound of the same name keeps its file.
        let (name, dest) = (1..)
            .map(|n| match n {
                1 => format!("{stem}.wav"),
                n => format!("{stem}_{n}.wav"),
            })
            .map(|f| (format!("{folder}/{f}"), dir.join(f)))
            .find(|(name, dest)| match self.added.get(name) {
                Some(a) => a.bytes == bytes,
                None => std::fs::read(dest).map_or(!dest.exists(), |b| b == bytes),
            })
            .expect("one of endless names is free");
        self.note = converted.then(|| {
            format!(
                "{} was converted to mono, 16 bit, 48,000 Hz, which is what the game plays.",
                file.file_name().unwrap_or_default().to_string_lossy()
            )
        });
        if !dest.exists() {
            self.added.insert(name.clone(), Added { dest, bytes });
        }
        Ok(name)
    }

    fn edited(&self) -> Option<&Edited> {
        self.open.as_ref()?.set.as_ref().ok()
    }

    fn edited_mut(&mut self) -> Option<&mut Edited> {
        self.open.as_mut()?.set.as_mut().ok()
    }

    // ----- Writing -----

    fn save(&mut self) -> Result<Write, String> {
        let o = self.open.as_ref().ok_or("no sound set is open")?;
        let e = o.set.as_ref().map_err(String::clone)?;
        let now = std::fs::read_to_string(&o.file).map_err(|e| e.to_string())?;
        if now != o.src {
            return Err("another program changed this file after it was opened here. Undo all changes to load that version, then make yours again".into());
        }
        let text = e.edit.apply_to(&o.src)?;
        let mut files = vec![(o.file.clone(), Some(text.into_bytes()))];
        // Only the sounds still named; the rest were chosen and dropped again.
        for f in e.edit.files() {
            if let Some(a) = self.added.get(f) {
                files.push((a.dest.clone(), Some(a.bytes.clone())));
            }
        }
        Ok(Write {
            message: format!("Saved the sound set {}", set_stem(&o.at.content_path)),
            files,
            model: false,
            show: Some(o.at.clone()),
        })
    }

    /// The model's file with this set on it.
    fn on_model(
        &self,
        model: &OpenModel,
        set: &Resolved,
    ) -> Result<(PathBuf, Option<Vec<u8>>), String> {
        if let Some(why) = model.locked {
            return Err(why.into());
        }
        let src = std::fs::read_to_string(&model.file).map_err(|e| e.to_string())?;
        let text = mdl_tree::set_at(
            &src,
            &mdl_tree::keys("metadata.soundConfig.soundSet.name"),
            Some(&quote(&soundset::name_for(&model.at, set))),
        )?;
        Ok((model.file.clone(), Some(text.into_bytes())))
    }

    fn create(&self, model: Option<&OpenModel>) -> Result<Write, String> {
        let n = self.new.as_ref().ok_or("nothing to make")?;
        if let Some(why) = &self.locked {
            return Err(why.clone());
        }
        let at = n.target()?;
        let file = self.ws.current.content_dir().join(&at.content_path);
        if file.exists() {
            return Err(format!("{} already exists", at.content_path));
        }
        let text = match &n.from {
            None => SoundSet::empty_file(),
            Some(from) => {
                let Location::Found(p) = self.ws.locate(from) else {
                    return Err(format!("{from} can't be read any more"));
                };
                let src = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
                soundset::copy_text(&src, from)?
            }
        };
        let mut files = vec![(file, Some(text.into_bytes()))];
        let on = model.filter(|m| n.on_model && m.locked.is_none());
        if let Some(m) = on {
            files.push(self.on_model(m, &at)?);
        }
        Ok(Write {
            message: format!("Made the sound set {}", set_stem(&at.content_path)),
            files,
            model: on.is_some(),
            show: Some(at),
        })
    }

    fn start_new(&mut self, from: Option<Resolved>, model: Option<&OpenModel>) {
        // Beside the sets the mod already has, else in a folder of their own.
        let folder = self
            .list
            .iter()
            .find(|r| self.is_mine(r))
            .and_then(|r| r.content_path.rsplit_once('/'))
            .map_or("sound_set", |(d, _)| d);
        let name = match (&from, model) {
            (_, Some(m)) => file_stem(&m.at.content_path).to_string(),
            (Some(f), None) => set_stem(&f.content_path).to_string(),
            (None, None) => String::new(),
        };
        self.new = Some(NewSet {
            from,
            name: plain_name(&name),
            folder: folder.to_string(),
            on_model: true,
        });
        self.note = None;
        self.error = None;
    }

    // ----- Drawing -----

    pub fn show(&mut self, ctx: &egui::Context, model: Option<&OpenModel>) -> SoundEvent {
        if let Some(found) = self.scan.as_ref().and_then(|r| r.try_recv().ok()) {
            self.list = found;
            self.scan = None;
        }
        if self.scan.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        match self.playing.as_mut().map(|(p, _)| p.finished()) {
            Some(Ok(false)) => ctx.request_repaint_after(std::time::Duration::from_millis(60)),
            Some(Ok(true)) => self.playing = None,
            Some(Err(e)) => {
                self.playing = None;
                self.error = Some(format!("Couldn't play it: {e}"));
            }
            None => {}
        }

        let mut open = true;
        let mut event = SoundEvent::None;
        let room = ctx.content_rect().size();
        egui::Window::new("Sound sets")
            .open(&mut open)
            .default_size(vec2(
                (room.x - 80.0).min(960.0),
                (room.y - 120.0).min(660.0),
            ))
            .min_width(640.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                egui::Panel::left("sound-set-list")
                    .resizable(true)
                    .default_size(270.0)
                    .size_range(200.0..=420.0)
                    .show(ui, |ui| self.list_side(ui, model));
                egui::CentralPanel::default().show(ui, |ui| {
                    event = if self.new.is_some() {
                        self.new_side(ui, model)
                    } else {
                        self.set_side(ui, model)
                    };
                });
            });
        if !open {
            self.go(Want::Close);
        }
        if matches!(event, SoundEvent::None) && !self.is_dirty() {
            match self.want.take() {
                Some(Want::Close) => return SoundEvent::Close,
                Some(Want::Show(at)) => self.show_set(at),
                None => {}
            }
        }
        event
    }

    fn go(&mut self, to: Want) {
        self.want = Some(to);
    }

    fn list_side(&mut self, ui: &mut egui::Ui, model: Option<&OpenModel>) {
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .desired_width(f32::INFINITY)
                .hint_text("Filter, e.g. train diesel"),
        );
        let can = self.locked.is_none();
        let r = theme::button_ex(ui, "New sound set…", theme::Kind::Normal, can);
        let r = match &self.locked {
            Some(why) => r.on_hover_text(why),
            None => r.on_hover_text("Start with an empty set. To start from one of the game's, select it and press Copy into this mod"),
        };
        if r.clicked() && can {
            if self.is_dirty() {
                self.error = Some("Save or undo your changes first.".into());
            } else {
                self.start_new(None, model);
            }
        }
        ui.add_space(4.0);
        let words: Vec<String> = self
            .filter
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let used = model.and_then(OpenModel::uses);
        let mut pick = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                crate::tool_icons::clear_of_scroll_bar(ui);
                let mut group: Option<&Scope> = None;
                let mut shown = 0;
                for at in &self.list {
                    let text = at.content_path.to_lowercase();
                    if !words.iter().all(|w| text.contains(w)) {
                        continue;
                    }
                    shown += 1;
                    if group != Some(&at.scope) {
                        group = Some(&at.scope);
                        ui.add_space(4.0);
                        theme::section_label(
                            ui,
                            &match &at.scope {
                                Scope::Current => "This mod".to_string(),
                                Scope::BaseGame => "The game".to_string(),
                                Scope::Mod(id) => id.clone(),
                            },
                        );
                    }
                    let chosen =
                        self.new.is_none() && self.open.as_ref().is_some_and(|o| o.at == *at);
                    let side = if used.as_ref() == Some(at) {
                        "this model"
                    } else {
                        ""
                    };
                    let row = theme::noted_row(ui, set_stem(&at.content_path), side, chosen)
                        .on_hover_text(at.to_string());
                    if row.clicked() && !chosen {
                        pick = Some(at.clone());
                    }
                }
                if self.scan.is_some() && self.list.is_empty() {
                    ui.weak("Looking for sound sets…");
                } else if shown == 0 {
                    ui.weak(if words.is_empty() {
                        "No sound sets found. Set the game folder in Settings to see the game's."
                    } else {
                        "Nothing matches the filter."
                    });
                }
            });
        if let Some(at) = pick {
            self.new = None;
            self.go(Want::Show(at));
        }
    }

    fn messages(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        if let Some(n) = &self.note {
            ui.colored_label(theme::p().text_dim, n);
        }
    }

    fn new_side(&mut self, ui: &mut egui::Ui, model: Option<&OpenModel>) -> SoundEvent {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let mut event = SoundEvent::None;
        let mut cancel = false;
        let Some(n) = self.new.as_mut() else {
            return event;
        };
        match &n.from {
            Some(f) => {
                ui.heading("Copy into this mod");
                ui.label(format!(
                    "Makes a set you can change, from {f}. It plays the original's sound files until you choose others."
                ));
            }
            None => {
                ui.heading("New sound set");
                ui.label("Makes an empty set in this mod, to add sounds to.");
            }
        }
        ui.add_space(8.0);
        egui::Grid::new("new-set")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut n.name).desired_width(280.0));
                ui.end_row();
                ui.label("Folder");
                ui.add(egui::TextEdit::singleline(&mut n.folder).desired_width(280.0))
                    .on_hover_text("Below the mod's content folder");
                ui.end_row();
            });
        let target = n.target();
        match &target {
            Ok(t) => ui.weak(format!("content/{}", t.content_path)),
            Err(e) => ui.colored_label(theme::p().warn, e),
        };
        if let Some(m) = model.filter(|m| m.locked.is_none()) {
            ui.add_space(4.0);
            let label = format!("Use it on {}", file_name(&m.file));
            theme::switch(ui, &mut n.on_model, &label);
        }
        ui.add_space(10.0);
        self.messages(ui);
        ui.horizontal(|ui| {
            if theme::button_ex(ui, "Make it", theme::Kind::Primary, target.is_ok()).clicked()
                && target.is_ok()
            {
                match self.create(model) {
                    Ok(w) => event = SoundEvent::Write(w),
                    Err(e) => self.error = Some(e),
                }
            }
            cancel = theme::button(ui, "Cancel").clicked();
        });
        if cancel {
            self.new = None;
            self.error = None;
        }
        event
    }

    fn set_side(&mut self, ui: &mut egui::Ui, model: Option<&OpenModel>) -> SoundEvent {
        let mut event = SoundEvent::None;
        let Some(o) = &self.open else {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.add_space(12.0);
            ui.label("A sound set holds every sound of a vehicle, station or industry: its engine, horn, doors and so on. Select one on the left.");
            if let Some(name) = model.and_then(|m| m.set.as_ref()) {
                ui.label(format!("The open model names \"{name}\"."));
            }
            ui.add_space(6.0);
            self.messages(ui);
            return event;
        };
        let at = o.at.clone();
        let mine = self.is_mine(&at);
        let read_only = if !mine {
            Some(format!(
                "This set belongs to {}. Copy it into this mod to change it.",
                at.scope
            ))
        } else {
            self.locked.clone()
        };
        let edit = o
            .set
            .as_ref()
            .map(|e| e.edit.clone())
            .map_err(String::clone);

        // Title, and what can be done with the whole set.
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(set_stem(&at.content_path))
                    .family(theme::semibold())
                    .size(18.0)
                    .color(theme::p().text),
            )
            .on_hover_text(at.to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(m) = model {
                    if m.uses().as_ref() == Some(&at) {
                        ui.colored_label(theme::p().accent, "Used by this model")
                            .on_hover_text(file_name(&m.file));
                    } else {
                        let can = m.locked.is_none();
                        let r = theme::button_ex(ui, "Use on this model", theme::Kind::Normal, can);
                        let r = match m.locked {
                            Some(why) => r.on_hover_text(why),
                            None => r.on_hover_text(format!(
                                "Make {} sound like this set",
                                file_name(&m.file)
                            )),
                        };
                        if r.clicked() && can {
                            match self.on_model(m, &at) {
                                Ok(f) => {
                                    event = SoundEvent::Write(Write {
                                        message: format!(
                                            "{} now uses the sound set {}",
                                            file_name(&m.file),
                                            set_stem(&at.content_path)
                                        ),
                                        files: vec![f],
                                        model: true,
                                        show: None,
                                    })
                                }
                                Err(e) => self.error = Some(e),
                            }
                        }
                    }
                }
                let can = self.locked.is_none();
                if theme::button_ex(ui, "Copy into this mod…", theme::Kind::Normal, can)
                    .on_hover_text(self.locked.clone().unwrap_or_else(|| {
                        "Make a set of your own that starts out the same".into()
                    }))
                    .clicked()
                    && can
                {
                    if self.is_dirty() {
                        self.error = Some("Save or undo your changes first.".into());
                    } else {
                        self.start_new(Some(at.clone()), model);
                    }
                }
            });
        });

        let edit = match edit {
            Ok(e) => e,
            Err(why) => {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.add_space(8.0);
                ui.label(format!(
                    "This set can't be shown as a list of sounds: {why}."
                ));
                if theme::button(ui, "Open the file").clicked() {
                    if let Some(o) = &self.open {
                        platform::open(&o.file);
                    }
                }
                self.messages(ui);
                return event;
            }
        };

        egui::Panel::bottom("sound-set-foot")
            .resizable(false)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.add_space(6.0);
                if let Some(e) = self.foot(ui, &edit, read_only.as_deref()) {
                    event = e;
                }
            });
        let mut sounds = edit.sounds.clone();
        let mut acts = Vec::new();
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(&at.content_path)
                .auto_shrink(false)
                .show(ui, |ui| {
                    crate::tool_icons::clear_of_scroll_bar(ui);
                    if sounds.is_empty() && edit.hidden == 0 {
                        ui.weak("This set has no sounds yet.");
                    }
                    for (i, s) in sounds.iter_mut().enumerate() {
                        ui.push_id(i, |ui| self.sound(ui, i, s, read_only.is_none(), &mut acts));
                    }
                    if edit.hidden > 0 {
                        ui.add_space(6.0);
                        ui.weak(format!(
                            "The file adds {} more in its own code (in a loop, or with a function the editor doesn't know). They stay as they are.",
                            edit.hidden
                        ));
                    }
                });
        });
        self.reveal = None;
        if read_only.is_none() {
            if let Some(e) = self.edited_mut() {
                // Added in the footer meanwhile, perhaps.
                for (new, old) in e.edit.sounds.iter_mut().zip(sounds) {
                    *new = old;
                }
            }
        }
        for a in acts {
            match a {
                Act::Play(f) => self.play(f),
                Act::Choose { sound, arg, at } => self.choose(sound, arg, at),
                Act::Remove(i) => {
                    if let Some(e) = self.edited_mut() {
                        e.edit.sounds.remove(i);
                    }
                }
                Act::Duplicate(i) => {
                    if let Some(e) = self.edited_mut() {
                        let s = e.edit.sounds[i].duplicate();
                        e.edit.sounds.push(s);
                        self.reveal = self.edited().map(|e| e.edit.sounds.len() - 1);
                    }
                }
            }
        }
        event
    }

    /// Adding, listening and saving, below the list of sounds.
    fn foot(
        &mut self,
        ui: &mut egui::Ui,
        edit: &SoundSet,
        read_only: Option<&str>,
    ) -> Option<SoundEvent> {
        let mut event = None;
        self.messages(ui);
        if let Some(why) = read_only {
            ui.colored_label(theme::p().warn, why);
        }
        let dirty = self.is_dirty();
        if dirty && self.want.is_some() {
            ui.colored_label(theme::p().warn, "You have unsaved changes.");
        }
        ui.horizontal(|ui| {
            if read_only.is_none() {
                if dirty && self.want.is_some() {
                    theme::button_group(ui, |ui| {
                        if theme::button(ui, "Discard changes").clicked() {
                            self.revert();
                        }
                        if theme::button(ui, "Keep editing").clicked() {
                            self.want = None;
                        }
                    });
                } else {
                    let save = theme::button_ex(ui, "Save", theme::Kind::Primary, dirty)
                        .on_hover_text(
                            "The old file is backed up first, and Undo in the status bar puts it back.",
                        );
                    if save.clicked() && dirty {
                        match self.save() {
                            Ok(w) => event = Some(SoundEvent::Write(w)),
                            Err(e) => self.error = Some(format!("Couldn't save: {e}")),
                        }
                    }
                    if theme::button_ex(ui, "Undo all", theme::Kind::Normal, dirty)
                        .on_hover_text("Drop every change since the last save")
                        .clicked()
                        && dirty
                    {
                        self.revert();
                    }
                }
                let labels: Vec<&str> = HELPERS.iter().map(|h| h.label).collect();
                if let Some(i) = theme::pick_list(ui, "Add a sound", &labels, None) {
                    if let Some(e) = self.edited_mut() {
                        e.edit.sounds.push(Sound::new(&HELPERS[i]));
                    }
                    self.reveal = Some(edit.sounds.len());
                    self.note = Some(HELPERS[i].about.to_string());
                }
            }
            if soundset::can_drive(edit) {
                let on = matches!(&self.playing, Some((_, n)) if n == DRIVE);
                let text = if on { "Stop" } else { "Test drive" };
                if theme::button(ui, text)
                    .on_hover_text(format!(
                        "Hear the loops, doors and horn together as the vehicle sets off, speeds up, brakes and stops ({} seconds)",
                        soundset::DRIVE_SECONDS
                    ))
                    .clicked()
                {
                    self.play_drive();
                }
            }
        });
        event
    }

    fn revert(&mut self) {
        // Read again: another program may have changed the file meanwhile.
        if let Some(at) = self.open.as_ref().map(|o| o.at.clone()) {
            self.show_set(at);
        }
    }

    /// One sound: a line that opens to show its settings.
    fn sound(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        s: &mut Sound,
        can_edit: bool,
        acts: &mut Vec<Act>,
    ) {
        let files: Vec<String> = s.files().into_iter().map(String::from).collect();
        let mut problems = s.problems();
        for f in files.iter().filter(|f| !f.trim().is_empty()) {
            if let Some(p) = self.state(f).problem {
                problems.push(format!("{}: {p}", short(f)));
            }
        }
        let id = ui.make_persistent_id("sound");
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let reveal = self.reveal == Some(i);
        if reveal {
            state.set_open(true);
        }
        let mut toggled = false;
        let header = state.show_header(ui, |ui| {
            let title = match s.arg("key") {
                Some(Arg::Text(k)) => event_label(k),
                _ => s.helper.label.to_string(),
            };
            let col = if problems.is_empty() {
                theme::p().text
            } else {
                theme::p().warn
            };
            let r = ui.add(
                egui::Label::new(RichText::new(title).family(theme::semibold()).color(col))
                    .sense(egui::Sense::click())
                    .selectable(false),
            );
            toggled |= r.on_hover_text(s.helper.about).clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if can_edit {
                    if theme::small_button(ui, "Remove")
                        .on_hover_text("Take this sound out of the set. Its files stay in the mod")
                        .clicked()
                    {
                        acts.push(Act::Remove(i));
                    }
                    if theme::small_button(ui, "Duplicate").clicked() {
                        acts.push(Act::Duplicate(i));
                    }
                }
                if let Some(f) = files.iter().find(|f| self.can_play(f)) {
                    self.play_button(ui, f, acts);
                }
                let names: Vec<&str> = files.iter().map(|f| short(f)).collect();
                let r = ui.add(
                    egui::Label::new(RichText::new(names.join(", ")).color(theme::p().muted))
                        .truncate()
                        .sense(egui::Sense::click())
                        .selectable(false),
                );
                toggled |= r.clicked();
            });
        });
        let (button, head, _) = header.body(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for p in &problems {
                ui.colored_label(theme::p().warn, p);
            }
            let helper = s.helper;
            for (a, p) in helper.params.iter().enumerate() {
                ui.push_id(p.id, |ui| {
                    self.param(ui, p, &mut s.args[a], (i, a), can_edit, acts)
                });
            }
            ui.add_space(6.0);
        });
        let _ = button;
        if toggled {
            let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            );
            st.toggle(ui);
            st.store(ui.ctx());
        }
        if reveal {
            head.response.scroll_to_me(Some(egui::Align::Min));
        }
    }

    fn can_play(&mut self, f: &str) -> bool {
        self.state(f).info.is_some()
    }

    fn play_button(&self, ui: &mut egui::Ui, f: &str, acts: &mut Vec<Act>) {
        let on = matches!(&self.playing, Some((_, n)) if n == f);
        if theme::small_button(ui, if on { "Stop" } else { "Play" })
            .on_hover_text(f)
            .clicked()
        {
            acts.push(Act::Play(f.to_string()));
        }
    }

    fn param(
        &mut self,
        ui: &mut egui::Ui,
        p: &Param,
        arg: &mut Arg,
        (sound, index): (usize, usize),
        can_edit: bool,
        acts: &mut Vec<Act>,
    ) {
        ui.horizontal_top(|ui| {
            let (rect, r) = ui.allocate_exact_size(
                vec2(150.0, ui.spacing().interact_size.y),
                egui::Sense::hover(),
            );
            let font = egui::TextStyle::Body.resolve(ui.style());
            let text = ui
                .painter()
                .layout(p.label.into(), font, theme::p().text_dim, rect.width());
            ui.painter().galley(
                pos2(rect.left(), rect.top() + 3.0),
                text,
                theme::p().text_dim,
            );
            r.on_hover_text(p.about);
            ui.vertical(|ui| {
                if let Arg::Code(code) = &*arg {
                    let code = code.clone();
                    ui.horizontal(|ui| {
                        ui.monospace(code.as_str())
                            .on_hover_text("The file works this value out in code");
                        if can_edit && theme::small_button(ui, "Set a value").clicked() {
                            *arg = Arg::default_for(p);
                        }
                    });
                    return;
                }
                if *arg == Arg::Missing {
                    ui.horizontal(|ui| {
                        ui.weak(if p.id == "infoPitch" {
                            "The same as the volume"
                        } else {
                            "Not set"
                        });
                        if can_edit && theme::small_button(ui, "Change").clicked() {
                            *arg = match p.kind {
                                Kind::Input => Arg::Pair("vehicle".into(), "speed01".into()),
                                _ => Arg::default_for(p),
                            };
                        }
                    });
                    return;
                }
                match (p.kind, &mut *arg) {
                    (Kind::File, Arg::Text(f)) => {
                        ui.horizontal(|ui| {
                            self.file(ui, f, can_edit, acts);
                            if can_edit && theme::small_button(ui, "Choose…").clicked() {
                                acts.push(Act::Choose {
                                    sound,
                                    arg: index,
                                    at: None,
                                });
                            }
                        });
                    }
                    (Kind::Files, Arg::Texts(v)) => {
                        let mut drop = None;
                        for (n, f) in v.iter_mut().enumerate() {
                            ui.push_id(n, |ui| {
                                ui.horizontal(|ui| {
                                    self.file(ui, f, can_edit, acts);
                                    if can_edit {
                                        if theme::small_button(ui, "Choose…").clicked() {
                                            acts.push(Act::Choose {
                                                sound,
                                                arg: index,
                                                at: Some(n),
                                            });
                                        }
                                        if theme::small_button(ui, "×")
                                            .on_hover_text("Take this file off the list")
                                            .clicked()
                                        {
                                            drop = Some(n);
                                        }
                                    }
                                });
                            });
                        }
                        if let Some(n) = drop {
                            v.remove(n);
                        }
                        if can_edit && theme::small_button(ui, "Add files…").clicked() {
                            acts.push(Act::Choose {
                                sound,
                                arg: index,
                                at: Some(v.len()),
                            });
                        }
                    }
                    (Kind::Number, Arg::Number(v)) => {
                        ui.add_enabled(can_edit, number(v));
                    }
                    (Kind::Three, Arg::Numbers(v)) => {
                        ui.horizontal(|ui| {
                            for v in v {
                                ui.add_enabled(can_edit, number(v));
                            }
                        });
                    }
                    (Kind::Event, Arg::Text(k)) => {
                        ui.add_enabled_ui(can_edit, |ui| event_key(ui, k));
                    }
                    (Kind::Input, Arg::Pair(a, b)) => {
                        let mut clear = false;
                        ui.add_enabled_ui(can_edit, |ui| {
                            ui.horizontal(|ui| {
                                input(ui, a, b);
                                clear = p.id == "infoPitch"
                                    && theme::small_button(ui, "Same as the volume").clicked();
                            });
                        });
                        if clear {
                            *arg = Arg::Missing;
                        }
                    }
                    (Kind::Curve, Arg::Curve(c)) => {
                        curve(ui, c, can_edit, p.id == "pitchCurve");
                    }
                    (_, Arg::Text(t)) => {
                        ui.add_enabled(
                            can_edit,
                            egui::TextEdit::singleline(t)
                                .desired_width(f32::INFINITY)
                                .hint_text("::/vehicle/shared/sound/x.script@updateFn"),
                        );
                    }
                    _ => {}
                }
            });
        });
        ui.add_space(3.0);
    }

    /// The path of one sound file, how long it is, and a button to hear it.
    fn file(&mut self, ui: &mut egui::Ui, f: &mut String, can_edit: bool, acts: &mut Vec<Act>) {
        let state = self.state(f);
        let r = ui.add_enabled(
            can_edit,
            egui::TextEdit::singleline(f)
                .desired_width((ui.available_width() - 210.0).max(120.0))
                .text_color_opt(state.problem.is_some().then_some(theme::p().warn))
                .hint_text("No file chosen"),
        );
        // The box is often too short for the whole path.
        match &state.problem {
            Some(p) => r.on_hover_text(p),
            None => r.on_hover_text(f.as_str()),
        };
        if let Some(i) = state.info {
            ui.weak(format!("{:.1} s", i.seconds));
            self.play_button(ui, f, acts);
        }
    }
}

impl NewSet {
    /// Where it will go.
    fn target(&self) -> Result<Resolved, String> {
        let name = self.name.trim();
        let name = name
            .strip_suffix(".lua")
            .unwrap_or(name)
            .trim_end_matches(".snd");
        if name.is_empty() {
            return Err("Give it a name.".into());
        }
        if name.contains('/') {
            return Err("Put the folder in its own field, not in the name.".into());
        }
        let folder = self.folder.trim().replace('\\', "/");
        let folder = folder.trim_matches('/');
        if folder.split('/').any(|p| p == "..") {
            return Err("The folder has to be inside the mod.".into());
        }
        let path = if folder.is_empty() {
            format!("{name}.snd.lua")
        } else {
            format!("{folder}/{name}.snd.lua")
        };
        match content_path_problems(&path).first() {
            Some(p) => Err(format!("The path {p}.")),
            None => Ok(Resolved {
                scope: Scope::Current,
                content_path: path,
            }),
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn file_stem(path: &str) -> &str {
    let name = short(path);
    name.split_once('.').map_or(name, |(s, _)| s)
}

/// `a/b/train_diesel.snd.lua` is called `train_diesel`.
fn set_stem(path: &str) -> &str {
    let name = short(path);
    name.get(..name.len().saturating_sub(".snd.lua".len()))
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}

fn event_label(key: &str) -> String {
    match EVENTS.iter().find(|(k, _)| *k == key) {
        Some((_, l)) => l.to_string(),
        None => format!("Event \"{key}\""),
    }
}

fn number(v: &mut f64) -> egui::DragValue<'_> {
    let speed = (v.abs() * 0.01).max(0.005);
    egui::DragValue::new(v).speed(speed).max_decimals(3)
}

const OTHER: &str = "Another…";

fn event_key(ui: &mut egui::Ui, key: &mut String) {
    ui.horizontal(|ui| {
        let here = EVENTS.iter().position(|(k, _)| k == key);
        let mut labels: Vec<&str> = EVENTS.iter().map(|(_, l)| *l).collect();
        labels.push(OTHER);
        let now = here.or(Some(EVENTS.len()));
        if let Some(i) = theme::dropdown(ui, "event", 290.0, &labels, now, OTHER) {
            *key = EVENTS.get(i).map_or(String::new(), |(k, _)| k.to_string());
        }
        if here.is_none() {
            ui.add(
                egui::TextEdit::singleline(key)
                    .desired_width(120.0)
                    .hint_text("key"),
            );
        }
    });
}

fn input(ui: &mut egui::Ui, a: &mut String, b: &mut String) {
    let here = INPUTS.iter().position(|(x, y, _)| x == a && y == b);
    let mut labels: Vec<&str> = INPUTS.iter().map(|(_, _, l)| *l).collect();
    labels.push(OTHER);
    let now = here.or(Some(INPUTS.len()));
    if let Some(i) = theme::dropdown(ui, "input", 230.0, &labels, now, OTHER) {
        (*a, *b) = match INPUTS.get(i) {
            Some((x, y, _)) => (x.to_string(), y.to_string()),
            None => ("vehicle".into(), String::new()),
        };
    }
    if here.is_none() {
        for (t, hint) in [(a, "vehicle"), (b, "speed")] {
            ui.add(
                egui::TextEdit::singleline(t)
                    .desired_width(80.0)
                    .hint_text(hint),
            );
        }
    }
}

/// A curve as a picture whose points can be dragged, with their numbers below.
fn curve(ui: &mut egui::Ui, c: &mut Vec<[f64; 2]>, can_edit: bool, pitch: bool) {
    let p = theme::p();
    let size = vec2(ui.available_width().min(460.0), 96.0);
    let sense = if can_edit {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, back) = ui.allocate_exact_size(size, sense);
    let plot = rect.shrink2(vec2(10.0, 10.0));
    // The scale stays put while a point is being dragged.
    let id = back.id.with("scale");
    let fresh = {
        let most = |k: usize, least: f64| c.iter().map(|p| p[k]).fold(least, f64::max);
        [most(0, 1.0), most(1, if pitch { 2.0 } else { 1.0 })]
    };
    let dragging = (0..c.len()).any(|i| ui.ctx().is_being_dragged(back.id.with(i)));
    let [mx, my] = if dragging {
        ui.data(|d| d.get_temp(id)).unwrap_or(fresh)
    } else {
        ui.data_mut(|d| d.insert_temp(id, fresh));
        fresh
    };
    let to = |x: f64, y: f64| {
        pos2(
            plot.left() + plot.width() * (x / mx) as f32,
            plot.bottom() - plot.height() * (y / my) as f32,
        )
    };
    let from = |q: egui::Pos2| {
        let round = |v: f64| (v.max(0.0) * 100.0).round() / 100.0;
        [
            round(((q.x - plot.left()) / plot.width()) as f64 * mx),
            round(((plot.bottom() - q.y) / plot.height()) as f64 * my),
        ]
    };
    let paint = ui.painter().with_clip_rect(rect);
    paint.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
    // A line where the file plays as it is.
    paint.hline(
        plot.x_range(),
        to(0.0, 1.0).y,
        egui::Stroke::new(1.0, p.line),
    );
    if !c.is_empty() {
        let mut line = vec![to(0.0, sample_curve(c, 0.0))];
        line.extend(c.iter().map(|q| to(q[0], q[1])));
        line.push(to(mx, sample_curve(c, mx)));
        paint.add(egui::Shape::line(line, egui::Stroke::new(2.0, p.accent)));
    }
    let mut remove = None;
    for i in 0..c.len() {
        let at = to(c[i][0], c[i][1]);
        let r = ui.interact(
            egui::Rect::from_center_size(at, vec2(16.0, 16.0)),
            back.id.with(i),
            if can_edit {
                egui::Sense::click_and_drag()
            } else {
                egui::Sense::hover()
            },
        );
        let hot = r.hovered() || r.dragged();
        paint.circle_filled(at, if hot { 6.0 } else { 4.5 }, p.accent);
        if let Some(q) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            let [x, y] = from(q);
            let least = if i > 0 { c[i - 1][0] } else { 0.0 };
            let most = c.get(i + 1).map_or(mx, |n| n[0]);
            c[i] = [x.clamp(least, most.max(least)), y.min(my)];
        }
        if r.secondary_clicked() && c.len() > 1 {
            remove = Some(i);
        }
    }
    if can_edit {
        if let Some(q) = back
            .interact_pointer_pos()
            .filter(|_| back.double_clicked())
        {
            add_point(c, from(q));
        }
        back.on_hover_text(
            "Drag a point to move it. Double-click to add one, right-click a point to remove it",
        );
    }
    ui.horizontal_wrapped(|ui| {
        for q in c.iter_mut() {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.spacing_mut().interact_size.x = 34.0;
            ui.add_enabled(can_edit, number(&mut q[0]))
                .on_hover_text("Input");
            ui.weak(":");
            ui.add_enabled(can_edit, number(&mut q[1]))
                .on_hover_text(if pitch { "Pitch" } else { "Volume" });
            ui.add_space(10.0);
        }
    });
    if let Some(i) = remove {
        c.remove(i);
    }
}

fn add_point(c: &mut Vec<[f64; 2]>, p: [f64; 2]) {
    let i = c.iter().position(|q| q[0] > p[0]).unwrap_or(c.len());
    c.insert(i, p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpf3_formats::fileops;

    const GAME_SET: &str = "local soundsetutil = require \"/scripts/soundsetutil.lua\"\n\nfunction data()\n\nlocal data = soundsetutil.makeSoundSet()\n\nsoundsetutil.addSimpleTrackParam01(data, \"diesel/run.wav\", 25.0, {\"vehicle\", \"speed01\"})\nsoundsetutil.addEvent(data, \"horn\", { \"diesel/horn.wav\" }, 60.0)\n\nreturn data\n\nend\n";
    const MODEL: &str = "function data()\nreturn {\n\tversion = 2,\n\tmetadata = {\n\t\tsoundConfig = { soundSet = { name = \"::/vehicle/train/shared/sound/diesel.snd\", }, },\n\t},\n}\nend\n";

    fn put(p: PathBuf, b: impl AsRef<[u8]>) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }

    fn tone(rate: u32) -> Vec<u8> {
        let samples = (0..rate / 10).map(|i| (i as f32 * 0.05).sin()).collect();
        Clip { rate, samples }.to_wav()
    }

    fn commit(w: Write, dir: &Path) -> fileops::Done {
        fileops::write_files(w.message, w.files, &dir.join("backup"), vec![]).unwrap()
    }

    #[test]
    fn copies_a_game_set_onto_the_model_and_changes_it() {
        let d = tempfile::tempdir().unwrap();
        let d = d.path();
        let sound = d.join("game/base/content/vehicle/train/shared/sound");
        put(sound.join("diesel.snd.lua"), GAME_SET);
        put(sound.join("diesel/run.wav"), tone(audio::RATE));
        put(sound.join("diesel/horn.wav"), tone(audio::RATE));
        let root = d.join("mod");
        put(root.join("mod.json"), r#"{"modId":"me_x","revision":1}"#);
        let mdl = root.join("content/vehicle/train/x/x.mdl");
        put(mdl.clone(), MODEL);
        let mut ws = Workspace::new(&root);
        assert!(ws.set_game_dir(&d.join("game")));
        let model = OpenModel {
            file: mdl.clone(),
            at: ws.resolve_file(&mdl).unwrap(),
            set: Some("::/vehicle/train/shared/sound/diesel.snd".into()),
            locked: None,
        };

        // It opens on the set the model uses, and every file is found.
        let mut w = SoundSetsWindow::new(ws.clone(), None, Some(&model));
        let game = w.open.as_ref().unwrap().at.clone();
        assert_eq!(game.scope, Scope::BaseGame);
        assert!(w.state("diesel/run.wav").problem.is_none());

        // A copy goes into the mod and onto the model.
        w.start_new(Some(game), Some(&model));
        let made = w.create(Some(&model)).unwrap();
        assert!(made.model);
        let at = made.show.clone().unwrap();
        assert_eq!(at.content_path, "sound_set/x.snd.lua");
        commit(made, d);
        let text = std::fs::read_to_string(&mdl).unwrap();
        assert!(text.contains("name = \"/sound_set/x.snd\""), "{text}");
        w.written(ws.clone(), None, at.clone());
        assert!(w
            .state("::/vehicle/train/shared/sound/diesel/run.wav")
            .problem
            .is_none());

        // A horn of one's own, at the wrong rate, is converted and saved beside it.
        let horn = d.join("My Horn.wav");
        put(horn.clone(), tone(44_100));
        w.take_files(1, 1, Some(0), std::slice::from_ref(&horn));
        w.take_files(1, 1, Some(1), &[horn]);
        assert!(w.is_dirty() && w.error.is_none(), "{:?}", w.error);
        let done = commit(w.save().unwrap(), d);
        let set = root.join("content/sound_set/x.snd.lua");
        let text = std::fs::read_to_string(&set).unwrap();
        assert!(
            text.contains("\"horn\", { \"x/my_horn.wav\", \"x/my_horn.wav\" }, 60.0"),
            "{text}"
        );
        let wav = std::fs::read(root.join("content/sound_set/x/my_horn.wav")).unwrap();
        assert!(WavInfo::read(&wav).unwrap().problems().is_empty());
        w.written(ws.clone(), None, at);
        assert!(!w.is_dirty());

        // Undo takes both files back, and the window follows.
        fileops::undo(&done, &d.join("backup"), vec![]).unwrap();
        assert!(!root.join("content/sound_set/x").exists());
        w.refresh(ws, None);
        assert_eq!(w.edited().unwrap().edit.sounds[1].files().len(), 1);
    }

    #[test]
    fn names_of_new_sets_are_checked() {
        let n = |name: &str, folder: &str| {
            NewSet {
                from: None,
                name: name.into(),
                folder: folder.into(),
                on_model: false,
            }
            .target()
            .map(|r| r.content_path)
        };
        assert_eq!(n("a.snd.lua", "/s/").unwrap(), "s/a.snd.lua");
        assert_eq!(n("a", "").unwrap(), "a.snd.lua");
        assert!(n("", "s").is_err() && n("My Set", "s").is_err() && n("a", "../b").is_err());
    }
}
