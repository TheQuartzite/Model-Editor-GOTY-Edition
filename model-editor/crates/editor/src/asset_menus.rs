//! The Asset menus window: what the open mod adds to the build bar's menus
//! (Landscaping › Vehicles and the like). Entries can be changed and made, with the
//! choices of their Settings panel, and so can tabs and filters of the mod's own.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use eframe::egui::{self, vec2, RichText, Sense, TextureHandle};
use tpf3_formats::asset_lights::{self as lamps, Light};
use tpf3_formats::asset_menu::{
    self as menu, Choice, Choices, Entry, Filter, Found, Kind, Place, Tab,
};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::names::content_path_problems;
use tpf3_formats::path::{Resolved, Scope};
use tpf3_formats::soundset::plain_name;
use tpf3_formats::texture::{encode_tga, Rgba};
use tpf3_formats::workspace::{Location, Workspace};

use crate::theme;
use crate::tool_icons::form_row;

pub enum MenuEvent {
    None,
    Close,
    Write(Write),
}

/// Files to write, for the app to do (so that Undo can take it back).
pub struct Write {
    pub message: String,
    pub files: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// The entry to show afterwards.
    pub show: Option<Resolved>,
}

/// What's wanted of the app's side.
pub struct Around {
    /// The open model, to start a new entry with.
    pub model: Option<Resolved>,
    /// A model file with unsaved changes in another window.
    pub busy: Option<PathBuf>,
}

/// A picture chosen here but not saved yet.
struct Drawn {
    image: Rgba,
    shown: Option<TextureHandle>,
}

/// The entry being looked at or made.
struct Open {
    /// Where it is, or `None` for a new one.
    saved: Option<(Resolved, PathBuf, String, Entry)>,
    entry: Entry,
    picture: Option<Drawn>,
    /// A new entry's picture follows its models until one is chosen.
    follow: bool,
    file_name: String,
    /// Follows the name until it's typed.
    own_file_name: bool,
    /// Copies of models with other lights, written along with the entry.
    copies: Vec<LitCopy>,
}

/// A copy of a model that isn't saved yet. The entry names it by [`LitCopy::path`].
struct LitCopy {
    id: usize,
    stem: String,
    text: String,
}

impl LitCopy {
    /// Stands in for the path until it's known where the entry goes.
    fn path(&self) -> String {
        format!("/unsaved/{}/{}.mdl", self.id, self.stem)
    }
}

/// Choosing which lights of a model a copy has lit.
struct LightPicker {
    model: Resolved,
    src: String,
    /// The name and picture of the model it starts from.
    from: Choice,
    lights: Vec<Light>,
    lit: BTreeSet<String>,
    name: String,
    /// Follows the choice of lights until it's typed.
    own_name: bool,
}

/// A tab or filter being made.
struct NewTab {
    filter: bool,
    name: String,
    menu: usize,
    picture: Option<Drawn>,
}

/// Models to pick from.
struct Picker {
    list: Vec<Resolved>,
    scan: Option<Receiver<Vec<Resolved>>>,
    filter: String,
}

/// Something that has to wait until unsaved changes are dealt with.
enum Want {
    Close,
    Show(Resolved),
    New,
    NewTab,
}

type Scan = (Vec<Found>, Vec<Tab>, Vec<Filter>);

pub struct AssetMenusWindow {
    ws: Workspace,
    /// Why the open mod can't be written to, if it can't.
    locked: Option<String>,
    entries: Vec<Found>,
    tabs: Vec<Tab>,
    filters: Vec<Filter>,
    scan: Option<Receiver<Scan>>,
    /// To show once the list has been read.
    then_show: Option<Resolved>,
    search: String,
    open: Option<Open>,
    new_tab: Option<NewTab>,
    picker: Option<Picker>,
    light_picker: Option<LightPicker>,
    /// The model whose Lights button was pressed.
    ask_lights: Option<Choice>,
    want: Option<Want>,
    error: Option<String>,
    note: Option<String>,
    pictures: HashMap<Resolved, Option<TextureHandle>>,
}

impl AssetMenusWindow {
    pub fn new(ws: Workspace, locked: Option<String>) -> Self {
        let mut w = AssetMenusWindow {
            ws,
            locked,
            entries: Vec::new(),
            tabs: menu::game_tabs(),
            filters: menu::game_filters(),
            scan: None,
            then_show: None,
            search: String::new(),
            open: None,
            new_tab: None,
            picker: None,
            light_picker: None,
            ask_lights: None,
            want: None,
            error: None,
            note: None,
            pictures: HashMap::new(),
        };
        w.look();
        w
    }

    /// Reading a big mod takes a moment, so it happens aside.
    fn look(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ws = self.ws.clone();
        std::thread::spawn(move || {
            let (tabs, filters) = menu::find_tabs(&ws);
            tx.send((menu::find_entries(&ws), tabs, filters))
        });
        self.scan = Some(rx);
    }

    fn take_scan(&mut self, (entries, tabs, filters): Scan) {
        self.entries = entries;
        self.tabs = tabs;
        self.filters = filters;
        self.scan = None;
        if let Some(at) = self.then_show.take() {
            self.show_entry(&at);
        }
    }

    /// Files or folders changed: look again, keeping unsaved changes.
    pub fn refresh(&mut self, ws: Workspace, locked: Option<String>) {
        let moved = ws.current.root != self.ws.current.root;
        self.ws = ws;
        self.locked = locked;
        self.pictures.clear();
        self.picker = None;
        self.light_picker = None;
        if moved {
            self.open = None;
            self.new_tab = None;
            self.want = None;
            self.entries.clear();
        } else if !self.is_dirty() {
            self.then_show = self.shown().cloned();
        }
        self.look();
    }

    /// The write asked for has been done.
    pub fn written(&mut self, ws: Workspace, locked: Option<String>, show: Option<Resolved>) {
        self.open = None;
        self.new_tab = None;
        self.error = None;
        self.refresh(ws, locked);
        self.then_show = show;
    }

    pub fn fail(&mut self, why: String) {
        self.error = Some(why);
    }

    fn shown(&self) -> Option<&Resolved> {
        self.open.as_ref()?.saved.as_ref().map(|s| &s.0)
    }

    pub fn is_dirty(&self) -> bool {
        self.open.as_ref().is_some_and(|o| match &o.saved {
            Some((_, _, _, was)) => o.entry != *was || o.picture.is_some(),
            None => {
                !o.entry.name.is_empty()
                    || o.entry.choices.as_ref().is_ok_and(|c| !c.list.is_empty())
            }
        }) || self
            .new_tab
            .as_ref()
            .is_some_and(|t| !t.name.is_empty() || t.picture.is_some())
    }

    fn show_entry(&mut self, at: &Resolved) {
        self.open = None;
        self.new_tab = None;
        self.picker = None;
        self.light_picker = None;
        self.error = None;
        let Some(f) = self.entries.iter().find(|f| f.at == *at) else {
            return;
        };
        let read = std::fs::read_to_string(&f.file).map_err(|e| e.to_string());
        let kind = menu::kind_of(&at.content_path).unwrap_or(Kind::Construction);
        match read.and_then(|src| Ok((Entry::parse(&src, kind)?, src))) {
            Ok((Some(e), src)) => {
                self.open = Some(Open {
                    entry: e.clone(),
                    saved: Some((f.at.clone(), f.file.clone(), src, e)),
                    picture: None,
                    follow: false,
                    file_name: String::new(),
                    own_file_name: true,
                    copies: Vec::new(),
                })
            }
            Ok((None, _)) => self.error = Some(format!("{at} isn't in a menu any more")),
            Err(why) => {
                self.error = Some(format!(
                    "{at} can't be shown here: {why}. Open it in a text editor to change it."
                ))
            }
        }
    }

    fn start_new(&mut self, around: &Around) {
        self.error = None;
        self.note = None;
        self.new_tab = None;
        self.picker = None;
        self.light_picker = None;
        self.open = Some(Open {
            saved: None,
            entry: Entry {
                kind: Kind::Construction,
                name: String::new(),
                about: String::new(),
                icon: String::new(),
                places: vec![Place {
                    tab: "landscaping_vehicles".into(),
                    filters: Vec::new(),
                    order: Some(1000.0),
                }],
                on_track: Some(false),
                year_from: 0.0,
                year_to: 0.0,
                choices: Ok(Choices {
                    label: String::new(),
                    list: Vec::new(),
                    any_number: true,
                }),
            },
            picture: None,
            follow: true,
            file_name: String::new(),
            own_file_name: false,
            copies: Vec::new(),
        });
        match &around.model {
            Some(m) => self.add_model(m),
            None => self.open_picker(),
        }
    }

    // ----- Models -----

    fn open_picker(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ws = self.ws.clone();
        std::thread::spawn(move || tx.send(menu::find_models(&ws)));
        self.picker = Some(Picker {
            list: Vec::new(),
            scan: Some(rx),
            filter: String::new(),
        });
    }

    fn add_model(&mut self, model: &Resolved) {
        let name = menu::model_name(&self.ws, model);
        let picture = menu::side_icon(&self.ws, model);
        let Some(o) = self.open.as_mut() else { return };
        let Ok(c) = o.entry.choices.as_mut() else {
            return;
        };
        c.list.push(Choice {
            model: menu::written(model),
            name: name.clone(),
            picture: picture.as_ref().map(menu::written).unwrap_or_default(),
        });
        if c.list.len() == 2 && c.label.is_empty() {
            c.label = "Livery".into();
        }
        // The first model says what kind of thing it is.
        if o.saved.is_none() && c.list.len() == 1 {
            let (place, track) = menu::guess(&self.ws, model);
            o.entry.places = vec![place];
            o.entry.on_track = Some(track);
            if o.entry.name.is_empty() {
                o.entry.name = name;
            }
        }
        self.follow_models();
    }

    // ----- Lights -----

    fn open_lights(&mut self, choice: &Choice) {
        self.error = None;
        let Some(model) = self
            .open
            .as_ref()
            .and_then(home)
            .and_then(|f| menu::target(&f, &choice.model))
        else {
            return;
        };
        let read = || {
            let Location::Found(f) = self.ws.locate(&model) else {
                return Err(format!("{model} can't be found"));
            };
            let src = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
            let lights = lamps::lights(&Mdl::parse(src.clone()).map_err(|e| e.to_string())?);
            Ok((src, lights))
        };
        match read() {
            Ok((_, l)) if l.is_empty() => {
                self.error = Some(format!(
                    "No lights that can be switched were found in {}. Lights are parts with an animation such as front_forward_parts_on, door lights, and parts with an emissive material.",
                    menu::model_stem(&model.content_path)
                ));
            }
            Ok((src, lights)) => {
                let mut p = LightPicker {
                    from: choice.clone(),
                    model,
                    src,
                    lit: BTreeSet::new(),
                    lights,
                    name: String::new(),
                    own_name: false,
                };
                if p.from.name.is_empty() {
                    p.from.name = menu::model_name(&self.ws, &p.model);
                }
                p.dead();
                self.light_picker = Some(p);
            }
            Err(why) => self.error = Some(why),
        }
    }

    /// Put a copy with the chosen lights in the entry.
    fn add_lit(&mut self) {
        let (Some(p), Some(o)) = (&self.light_picker, self.open.as_mut()) else {
            return;
        };
        match lamps::lit_copy(&self.ws, &p.model, &p.src, &p.lit) {
            Ok((text, notes)) => {
                let copy = LitCopy {
                    id: o.copies.len(),
                    stem: format!("{}_{}", menu::model_stem(&p.model.content_path), p.word()),
                    text,
                };
                if let Ok(c) = o.entry.choices.as_mut() {
                    // A lone model had no name of its own.
                    if let [only] = c.list.as_mut_slice() {
                        if only.name.is_empty() {
                            only.name.clone_from(&p.from.name);
                        }
                        if only.picture.is_empty() {
                            only.picture = menu::side_icon(&self.ws, &p.model)
                                .map(|r| menu::written(&r))
                                .unwrap_or_default();
                        }
                    }
                    let picture = c
                        .list
                        .iter()
                        .find(|x| x.model == p.from.model)
                        .map_or(String::new(), |x| x.picture.clone());
                    c.list.push(Choice {
                        model: copy.path(),
                        name: p.name.trim().to_string(),
                        picture,
                    });
                    if c.label.is_empty() {
                        c.label = "Variant".into();
                    }
                }
                o.copies.push(copy);
                self.note = notes.into_iter().next();
                self.light_picker = None;
            }
            Err(why) => self.error = Some(format!("Couldn't make the copy: {why}")),
        }
    }

    fn pick_lights(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.light_picker.as_mut() else {
            return;
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::section_label(ui, "Variant with other lights");
        ui.label(format!(
            "Makes a copy of {} for this menu, with the lights you tick always lit and the others dark. The copy shares the original's meshes and textures, and isn't for sale in the Vehicle Store.",
            menu::model_stem(&p.model.content_path)
        ));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if theme::button(ui, "Tail lights only")
                .on_hover_text("Dead, at the back of a train")
                .clicked()
            {
                p.dead();
            }
            if theme::button(ui, "Head and BIL lights")
                .on_hover_text("Live, with the doors unlocked")
                .clicked()
            {
                p.live();
            }
            if theme::button(ui, "All dark").clicked() {
                p.lit.clear();
            }
        });
        ui.add_space(6.0);
        let room = (ui.available_height() - 120.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("asset-menu-lights")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for l in &p.lights {
                    let mut on = p.lit.contains(&l.name);
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut on, l.kind.label()).changed() {
                            if on {
                                p.lit.insert(l.name.clone());
                            } else {
                                p.lit.remove(&l.name);
                            }
                        }
                        ui.weak(&l.name);
                    });
                }
            });
        if let Some(none) = p.lacks() {
            ui.weak(format!("No {none} that can be switched were found in it."));
        }
        if !p.own_name {
            p.name = format!("{}, {}", p.from.name, p.words());
        }
        ui.add_space(6.0);
        form_row(ui, "Name", "Shown when its button is pointed at", |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(f32::INFINITY));
            p.own_name |= r.changed();
        });
        ui.add_space(6.0);
        let ok = !p.name.trim().is_empty();
        let (mut add, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            add =
                theme::button_ex(ui, "Add this variant", theme::Kind::Primary, ok).clicked() && ok;
            cancel = theme::button(ui, "Cancel").clicked();
        });
        if add {
            self.add_lit();
        } else if cancel {
            self.light_picker = None;
        }
    }

    /// Draw a new entry's picture from its models' side icons again.
    fn follow_models(&mut self) {
        if let Some(o) = self.open.as_mut().filter(|o| o.follow) {
            o.picture = stacked(&self.ws, home(o).as_ref(), &o.entry);
        }
    }

    // ----- Writing -----

    fn save(&self, around: &Around) -> Result<Write, String> {
        if let Some(why) = &self.locked {
            return Err(why.clone());
        }
        let o = self.open.as_ref().ok_or("no entry is open")?;
        if let Some(why) = o.entry.problem() {
            return Err(why);
        }
        let mut e = o.entry.clone();
        let mut files = Vec::new();
        let (at, file) = match &o.saved {
            Some((at, file, _, _)) => (at.clone(), file.clone()),
            None => {
                let at = new_file(&o.file_name)?;
                let file = self.ws.current.content_dir().join(&at.content_path);
                if file.exists() {
                    return Err(format!("{} already exists", at.content_path));
                }
                (at, file)
            }
        };
        let stem = entry_stem(&at.content_path);
        // Copies that are still wanted go beside the entry.
        let mut lit = Vec::new();
        let dir = at.content_path.rsplit_once('/').map_or("", |(d, _)| d);
        for c in &o.copies {
            let Some(x) = e
                .choices
                .iter_mut()
                .flat_map(|x| &mut x.list)
                .find(|x| x.model == c.path())
            else {
                continue;
            };
            let to = (1..)
                .map(|n| match n {
                    1 => format!("{}.mdl", c.stem),
                    n => format!("{}_{n}.mdl", c.stem),
                })
                .map(|name| file.with_file_name(name))
                .find(|p| !p.exists() && !files.iter().any(|(q, _)| q == p))
                .expect("one of endless names is free");
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            x.model = format!("/{dir}/{name}").replace("//", "/");
            files.push((to, Some(c.text.clone().into_bytes())));
            lit.push(c);
        }
        if let Some(d) = &o.picture {
            let name = format!("{stem}_menu");
            e.icon = format!("{name}.tga");
            files.push((
                file.with_file_name(format!("{name}@2x.tga")),
                Some(encode_tga(&d.image)),
            ));
        }
        let text = match &o.saved {
            Some((_, _, src, _)) => {
                if around.busy.as_ref() == Some(&file) {
                    return Err(
                        "Save or undo your changes in the Model details window first".into(),
                    );
                }
                let now = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                if now != *src {
                    return Err("another program changed this file after it was opened here. Undo all changes to load that version, then make yours again".into());
                }
                e.apply_to(src)?
            }
            None => {
                files.push((
                    file.with_file_name(format!("{stem}.script.lua")),
                    Some(menu::SCRIPT.as_bytes().to_vec()),
                ));
                let id = self.ws.current.mod_id().unwrap_or_default();
                menu::new_con(&e, stem, &format!("{id}_{stem}"))?
            }
        };
        files.push((file, Some(text.into_bytes())));
        let texts: Vec<&str> = lit.iter().map(|c| c.text.as_str()).collect();
        let (mod_files, notes) = menu::with_dependencies(&self.ws, &e, &texts)?;
        files.extend((mod_files.into_iter()).map(|(p, t)| (p, Some(t.into_bytes()))));
        let mut message = match &o.saved {
            Some(_) => format!("Saved the menu entry {}", e.name),
            None => format!("Made the menu entry {}", e.name),
        };
        for n in notes {
            message.push_str(&format!(". {n}"));
        }
        Ok(Write {
            message,
            files,
            show: Some(at),
        })
    }

    fn make_tab(&self) -> Result<Write, String> {
        if let Some(why) = &self.locked {
            return Err(why.clone());
        }
        let t = self.new_tab.as_ref().ok_or("nothing to make")?;
        let short = plain_name(&t.name);
        if short.is_empty() {
            return Err("Give it a name with letters or digits in it.".into());
        }
        // The mod's id keeps it apart from every other mod's.
        let id = format!("{}_{short}", self.ws.current.mod_id().unwrap_or_default());
        let taken = if t.filter {
            self.filters.iter().any(|f| f.id == id)
        } else {
            self.tabs.iter().any(|x| x.id == id)
        };
        let dir = self.ws.current.content_dir().join("gui/asset_menu");
        let what = if t.filter { "filter" } else { "tab" };
        let file = dir.join(format!("{what}_{short}.res.lua"));
        if taken || file.exists() {
            return Err(format!("This mod already has a {what} of that name."));
        }
        let picture = match &t.picture {
            Some(d) => encode_tga(&d.image),
            None => encode_tga(&menu::plain_tab_picture()),
        };
        let menu_id = (!t.filter).then(|| menu::MENUS[t.menu].0);
        let text = menu::new_tab(
            &id,
            &t.name,
            menu_id,
            9000.0,
            &format!("{what}_{short}.tga"),
        );
        Ok(Write {
            message: format!("Made the {what} {}", t.name),
            files: vec![
                (file, Some(text.into_bytes())),
                (dir.join(format!("{what}_{short}@2x.tga")), Some(picture)),
            ],
            show: None,
        })
    }

    // ----- Drawing -----

    pub fn show(&mut self, ctx: &egui::Context, around: &Around) -> MenuEvent {
        if let Some(found) = self.scan.as_ref().and_then(|r| r.try_recv().ok()) {
            self.take_scan(found);
        }
        if let Some(p) = self.picker.as_mut() {
            if let Some(list) = p.scan.as_ref().and_then(|r| r.try_recv().ok()) {
                p.list = list;
                p.scan = None;
            }
        }
        if self.scan.is_some() || self.picker.as_ref().is_some_and(|p| p.scan.is_some()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let mut open = true;
        let mut event = MenuEvent::None;
        let room = ctx.content_rect().size();
        egui::Window::new("Asset menus")
            .open(&mut open)
            .default_size(vec2(
                (room.x - 80.0).min(980.0),
                (room.y - 100.0).min(700.0),
            ))
            .min_width(680.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                egui::Panel::left("asset-menu-list")
                    .resizable(true)
                    .default_size(250.0)
                    .size_range(200.0..=400.0)
                    .show(ui, |ui| self.list_side(ui));
                egui::CentralPanel::default().show(ui, |ui| {
                    event = if self.new_tab.is_some() {
                        self.tab_side(ui)
                    } else {
                        self.entry_side(ui, around)
                    };
                });
            });
        if !open {
            self.want = Some(Want::Close);
        }
        if matches!(event, MenuEvent::None) && !self.is_dirty() {
            match self.want.take() {
                Some(Want::Close) => return MenuEvent::Close,
                Some(Want::Show(at)) => self.show_entry(&at),
                Some(Want::New) => self.start_new(around),
                Some(Want::NewTab) => {
                    self.open = None;
                    self.picker = None;
                    self.light_picker = None;
                    self.error = None;
                    self.new_tab = Some(NewTab {
                        filter: false,
                        name: String::new(),
                        menu: 0,
                        picture: None,
                    });
                }
                None => {}
            }
        }
        event
    }

    fn tab_title(&self, id: &str) -> String {
        self.tabs
            .iter()
            .find(|t| t.id == id)
            .map_or_else(|| id.to_string(), Tab::title)
    }

    fn list_side(&mut self, ui: &mut egui::Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .desired_width(f32::INFINITY)
                .hint_text("Filter this mod's entries"),
        );
        let can = self.locked.is_none();
        let why = self.locked.clone().unwrap_or_default();
        ui.horizontal(|ui| {
            for (text, hint, want) in [
                (
                    "New entry…",
                    "Put models in an asset menu, to be placed in the game",
                    Want::New,
                ),
                (
                    "New tab…",
                    "Make a tab or a filter of your own",
                    Want::NewTab,
                ),
            ] {
                let r = theme::button_ex(ui, text, theme::Kind::Normal, can)
                    .on_hover_text(if can { hint } else { &why });
                if r.clicked() && can {
                    self.want = Some(want);
                }
            }
        });
        ui.add_space(4.0);
        let search = self.search.to_lowercase();
        // Grouped by the tab they show up in; an entry in two tabs is listed twice.
        let mut rows: Vec<(String, f64, String, &Found)> = Vec::new();
        for f in &self.entries {
            let stem = entry_stem(&f.at.content_path);
            match &f.entry {
                Ok(e) => {
                    let name = if e.name.is_empty() { stem } else { &e.name };
                    if e.places.is_empty() {
                        rows.push(("In no tab".into(), 0.0, name.into(), f));
                    }
                    for p in &e.places {
                        let order = p.order.unwrap_or(f64::MAX);
                        rows.push((self.tab_title(&p.tab), order, name.into(), f));
                    }
                }
                Err(_) => rows.push(("Can't be read".into(), 0.0, stem.into(), f)),
            }
        }
        rows.retain(|r| {
            search
                .split_whitespace()
                .all(|w| r.2.to_lowercase().contains(w) || r.0.to_lowercase().contains(w))
        });
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        let shown = self.shown();
        let mut pick = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                crate::tool_icons::clear_of_scroll_bar(ui);
                let mut group = "";
                for (tab, _, name, f) in &rows {
                    if tab != group {
                        group = tab;
                        ui.add_space(4.0);
                        theme::section_label(ui, tab);
                    }
                    let count = match f.entry.as_ref().map(|e| &e.choices) {
                        Ok(Ok(c)) if c.list.len() > 1 => format!("{} models", c.list.len()),
                        _ => String::new(),
                    };
                    let chosen = shown == Some(&f.at);
                    let r =
                        theme::noted_row(ui, name, &count, chosen).on_hover_text(f.at.to_string());
                    if r.clicked() && !chosen {
                        pick = Some(f.at.clone());
                    }
                }
                if rows.is_empty() {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.weak(if self.scan.is_some() {
                        "Looking through the mod…"
                    } else if !self.search.is_empty() {
                        "Nothing matches the filter."
                    } else {
                        "This mod has nothing in the asset menus yet."
                    });
                }
            });
        if let Some(at) = pick {
            self.want = Some(Want::Show(at));
        }
    }

    fn messages(&self, ui: &mut egui::Ui) {
        if let Some(e) = &self.error {
            ui.colored_label(theme::p().err, e);
        }
        if let Some(n) = &self.note {
            ui.colored_label(theme::p().text_dim, n);
        }
    }

    /// A menu picture, read once.
    fn picture(&mut self, ctx: &egui::Context, at: &Resolved) -> Option<TextureHandle> {
        if let Some(t) = self.pictures.get(at) {
            return t.clone();
        }
        let t = menu::picture_file(&self.ws, at)
            .and_then(|f| tpf3_formats::texture::load(&f).ok())
            .map(|(img, _)| upload(ctx, &at.to_string(), &img));
        self.pictures.insert(at.clone(), t.clone());
        t
    }

    /// The tab as the game lays it out, with the entry being edited lit.
    fn strip(&mut self, ui: &mut egui::Ui, tab: &str) {
        let shown = self.shown().cloned();
        let mut cells: Vec<(f64, String, Option<TextureHandle>, Option<Resolved>)> = Vec::new();
        let order = |e: &Entry| {
            e.places
                .iter()
                .find(|p| p.tab == tab)
                .map(|p| p.order.unwrap_or(f64::MAX))
        };
        let others: Vec<(f64, Entry, Resolved)> = self
            .entries
            .iter()
            .filter(|f| shown.as_ref() != Some(&f.at))
            .filter_map(|f| {
                let e = f.entry.as_ref().ok()?;
                Some((order(e)?, e.clone(), f.at.clone()))
            })
            .collect();
        let ctx = ui.ctx().clone();
        for (o, e, at) in others {
            let pic = menu::target(&at, &e.icon).and_then(|r| self.picture(&ctx, &r));
            cells.push((o, e.name, pic, Some(at)));
        }
        if let Some(o) = &self.open {
            let e = o.entry.clone();
            let drawn = o.picture.as_ref().and_then(|d| d.shown.clone());
            let has_new = o.picture.is_some();
            let saved = if has_new {
                None
            } else {
                shown
                    .as_ref()
                    .and_then(|at| menu::target(at, &e.icon))
                    .and_then(|r| self.picture(&ctx, &r))
            };
            cells.push((order(&e).unwrap_or(f64::MAX), e.name, drawn.or(saved), None));
        }
        cells.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        theme::section_label(ui, &self.tab_title(tab));
        egui::ScrollArea::horizontal()
            .id_salt("strip")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (_, name, pic, at) in cells {
                        let (rect, r) = ui.allocate_exact_size(vec2(120.0, 75.0), Sense::click());
                        let p = theme::p();
                        let fill = if at.is_none() {
                            p.accent.gamma_multiply(0.35)
                        } else if r.hovered() {
                            p.accent.gamma_multiply(0.15)
                        } else {
                            ui.visuals().extreme_bg_color
                        };
                        ui.painter().rect_filled(rect, 5.0, fill);
                        match &pic {
                            Some(t) => {
                                egui::Image::new((t.id(), t.size_vec2()))
                                    .paint_at(ui, fit(t.size_vec2(), rect.shrink(3.0)));
                            }
                            None => {
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "No picture",
                                    egui::TextStyle::Small.resolve(ui.style()),
                                    p.muted,
                                );
                            }
                        }
                        if r.on_hover_text(name).clicked() {
                            self.want = at.map(Want::Show).or(self.want.take());
                        }
                    }
                });
            });
    }

    fn entry_side(&mut self, ui: &mut egui::Ui, around: &Around) -> MenuEvent {
        let mut event = MenuEvent::None;
        let Some(o) = &self.open else {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.add_space(12.0);
            ui.label("The asset menus are where the game keeps things to place by hand: parked trains and buses, lamps, trees and so on. Select an entry on the left, or make a new one.");
            ui.add_space(6.0);
            if let Some(why) = &self.locked {
                ui.colored_label(theme::p().warn, why);
            }
            self.messages(ui);
            return event;
        };
        let is_new = o.saved.is_none();
        let file = o.saved.as_ref().map(|s| s.1.clone());
        let title = match &o.saved {
            Some((_, _, _, was)) if !was.name.is_empty() => was.name.clone(),
            Some((at, ..)) => entry_stem(&at.content_path).to_string(),
            None => "New entry".into(),
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(title)
                    .family(theme::semibold())
                    .size(18.0)
                    .color(theme::p().text),
            );
            if let Some(f) = &file {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::small_button(ui, "Open the file")
                        .on_hover_text(f.display().to_string())
                        .clicked()
                    {
                        platform::open(f);
                    }
                });
            }
        });
        // The pickers have buttons of their own.
        if self.picker.is_none() && self.light_picker.is_none() {
            egui::Panel::bottom("asset-menu-foot")
                .resizable(false)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.add_space(6.0);
                    if let Some(e) = self.foot(ui, around, is_new) {
                        event = e;
                    }
                });
        } else {
            self.messages(ui);
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.picker.is_some() {
                self.pick_models(ui);
                return;
            }
            if self.light_picker.is_some() {
                self.pick_lights(ui);
                return;
            }
            crate::tool_icons::clear_of_scroll_bar(ui);
            egui::ScrollArea::vertical()
                .id_salt("asset-menu-entry")
                .auto_shrink(false)
                .show(ui, |ui| {
                    let tab = self
                        .open
                        .as_ref()
                        .and_then(|o| o.entry.places.first())
                        .map(|p| p.tab.clone());
                    if let Some(t) = tab {
                        self.strip(ui, &t);
                    }
                    let can = self.locked.is_none();
                    ui.add_enabled_ui(can, |ui| self.form(ui));
                });
        });
        event
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        let tabs: Vec<String> = self.tabs.iter().map(Tab::title).collect();
        let Some(mut o) = self.open.take() else {
            return;
        };
        let e = &mut o.entry;
        crate::tool_icons::step(ui, "Entry");
        form_row(
            ui,
            "Name",
            "Shown when the entry is pointed at. At most 32 characters",
            |ui| {
                ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(f32::INFINITY));
            },
        );
        form_row(ui, "Description", "At most 320 characters", |ui| {
            ui.add(egui::TextEdit::singleline(&mut e.about).desired_width(f32::INFINITY));
        });
        let long = |s: &str, most| s.chars().count() > most;
        if long(&e.name, 32) || long(&e.about, 320) {
            ui.colored_label(
                theme::p().warn,
                "The game asks for names of up to 32 characters and descriptions of up to 320.",
            );
        }
        if o.saved.is_none() {
            if !o.own_file_name {
                o.file_name = match plain_name(&e.name) {
                    n if n.is_empty() => n,
                    n => format!("asset/{n}/{n}"),
                };
            }
            form_row(
                ui,
                "File",
                "Below the mod's content folder, without .con.lua",
                |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut o.file_name).desired_width(f32::INFINITY),
                    );
                    o.own_file_name |= r.changed();
                },
            );
        }
        form_row(
            ui,
            "Picture",
            "240 × 150 pixels. Other sizes are made to fit",
            |ui| {
                if theme::button(ui, "From a file…").clicked() {
                    match choose_picture(ui.ctx(), menu::PICTURE) {
                        Some(Ok(d)) => {
                            o.picture = Some(d);
                            o.follow = false;
                        }
                        Some(Err(why)) => self.error = Some(why),
                        None => {}
                    }
                }
                let has = o.entry.choices.is_ok();
                if has
                    && theme::button(ui, "From the side icons")
                        .on_hover_text("Stacks the side icons of the first three models")
                        .clicked()
                {
                    match stacked(&self.ws, home(&o).as_ref(), &o.entry) {
                        Some(d) => {
                            o.picture = Some(d);
                            self.error = None;
                        }
                        None => {
                            self.error = Some("None of the models has a side icon. Open them one by one and use the Icon Maker, or choose a file.".into())
                        }
                    }
                }
            },
        );
        let e = &mut o.entry;
        if let Some(track) = e.on_track.as_mut() {
            form_row(ui, "Placing", "", |ui| {
                theme::switch(ui, track, "Snaps to nearby tracks")
                    .on_hover_text("In the game, hold Shift to place it freely");
            });
        }
        form_row(
            ui,
            "Years",
            "When it's in the menu. 0 means no limit",
            |ui| {
                for (v, before) in [(&mut e.year_from, "from "), (&mut e.year_to, "to ")] {
                    ui.add(
                        egui::DragValue::new(v)
                            .speed(1.0)
                            .range(0.0..=9999.0)
                            .max_decimals(0)
                            .prefix(before)
                            .custom_formatter(|v, _| {
                                if v == 0.0 {
                                    "any year".into()
                                } else {
                                    format!("{v:.0}")
                                }
                            }),
                    );
                }
            },
        );

        crate::tool_icons::step(ui, "Shown in");
        let mut gone = None;
        for (i, p) in e.places.iter_mut().enumerate() {
            ui.push_id(("place", i), |ui| {
                form_row(
                    ui,
                    "Tab",
                    "The button of the build bar, and the tab above it",
                    |ui| {
                        let now = self.tabs.iter().position(|t| t.id == p.tab);
                        if let Some(n) = theme::dropdown(ui, "tab", 230.0, &tabs, now, &p.tab) {
                            p.tab = self.tabs[n].id.clone();
                        }
                        let mut order = p.order.unwrap_or(0.0);
                        let r = ui
                            .add(
                                egui::DragValue::new(&mut order)
                                    .speed(10.0)
                                    .max_decimals(0)
                                    .prefix("order "),
                            )
                            .on_hover_text("Entries with a lower number come first");
                        if r.changed() {
                            p.order = Some(order);
                        }
                        if theme::small_button(ui, "Remove").clicked() {
                            gone = Some(i);
                        }
                    },
                );
                form_row(
                    ui,
                    "Filters",
                    "The buttons in the tab that narrow it down",
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let mut off = None;
                            for (n, f) in p.filters.iter().enumerate() {
                                let known = self.filters.iter().find(|x| x.id == *f);
                                let name = known.map_or(f.as_str(), |x| &x.name);
                                if theme::small_button(ui, format!("{name}  ×"))
                                    .on_hover_text("Take this filter off")
                                    .clicked()
                                {
                                    off = Some(n);
                                }
                            }
                            if let Some(n) = off {
                                p.filters.remove(n);
                            }
                            let free: Vec<&Filter> = self
                                .filters
                                .iter()
                                .filter(|x| !p.filters.contains(&x.id))
                                .collect();
                            let names: Vec<&str> = free.iter().map(|x| x.name.as_str()).collect();
                            if let Some(n) = theme::pick_list(ui, "Add a filter", &names, None) {
                                p.filters.push(free[n].id.clone());
                            }
                        });
                    },
                );
            });
            ui.add_space(4.0);
        }
        if let Some(i) = gone {
            e.places.remove(i);
        }
        if theme::small_button(ui, "Add another tab").clicked() {
            let free = self.tabs.iter().find(|t| !e.tabs().any(|x| x == t.id));
            if let Some(t) = free {
                e.places.push(Place {
                    tab: t.id.clone(),
                    filters: Vec::new(),
                    order: Some(1000.0),
                });
            }
        }

        let from = home(&o);
        let mut changed = false;
        match o.entry.choices.as_mut() {
            Err(why) => {
                if o.entry.kind == Kind::Construction {
                    crate::tool_icons::step(ui, "Models");
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.weak(why.as_str());
                }
            }
            Ok(c) => {
                crate::tool_icons::step(ui, "Models");
                changed = self.choices(ui, from.as_ref(), c);
            }
        }
        self.open = Some(o);
        if changed {
            self.follow_models();
        }
        if let Some(x) = self.ask_lights.take() {
            self.open_lights(&x);
        }
    }

    /// The models to pick from in the game's Settings panel. True if one was moved
    /// or taken out.
    fn choices(&mut self, ui: &mut egui::Ui, from: Option<&Resolved>, c: &mut Choices) -> bool {
        let many = c.list.len() > 1;
        if many {
            form_row(
                ui,
                "Heading",
                "Above the buttons in the game's Settings panel",
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.label).desired_width(f32::INFINITY));
                },
            );
        }
        let ctx = ui.ctx().clone();
        let at = |p: &str| from.and_then(|f| menu::target(f, p));
        let last = c.list.len().saturating_sub(1);
        let (mut swap, mut gone, mut lights) = (None, None, None);
        for (i, x) in c.list.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(96.0, 30.0), Sense::hover());
                ui.painter()
                    .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
                match at(&x.picture).and_then(|r| self.picture(&ctx, &r)) {
                    Some(t) => egui::Image::new((t.id(), t.size_vec2()))
                        .paint_at(ui, fit(t.size_vec2(), rect.shrink(3.0))),
                    None => {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "No side icon",
                            egui::TextStyle::Small.resolve(ui.style()),
                            theme::p().muted,
                        );
                    }
                }
                let buttons = 220.0;
                let room = (ui.available_width() - buttons).max(80.0);
                if many {
                    ui.add(egui::TextEdit::singleline(&mut x.name).desired_width(room - 8.0))
                        .on_hover_text(&x.model);
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(room, rect.height()),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(room);
                            ui.add(egui::Label::new(&x.model).truncate())
                        },
                    );
                }
                // Unsaved copies have their lights already.
                let can = !x.model.starts_with("/unsaved/");
                if theme::small_button_ex(ui, "Lights…", can)
                    .on_hover_text(
                        "Add a variant with only the tail lights lit, or the head and BIL lights",
                    )
                    .clicked()
                    && can
                {
                    lights = Some(x.clone());
                }
                theme::button_group(ui, |ui| {
                    if theme::small_button_ex(ui, "Up", i > 0).clicked() && i > 0 {
                        swap = Some((i, i - 1));
                    }
                    if theme::small_button_ex(ui, "Down", i < last).clicked() && i < last {
                        swap = Some((i, i + 1));
                    }
                    let can = c.any_number || last > 1;
                    let r = theme::small_button_ex(ui, "×", can).on_hover_text(if can {
                        "Take it out of this entry. The model's file stays"
                    } else {
                        "This entry's own script expects a choice of at least two"
                    });
                    if r.clicked() && can {
                        gone = Some(i);
                    }
                });
            });
        }
        let changed = swap.is_some() || gone.is_some();
        if let Some((a, b)) = swap {
            c.list.swap(a, b);
        }
        if let Some(i) = gone {
            c.list.remove(i);
        }
        if let Some(x) = lights {
            self.ask_lights = Some(x);
        }
        let bare = c.list.iter().filter(|x| x.picture.is_empty()).count();
        if many && bare > 0 {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.colored_label(
                theme::p().warn,
                format!("{bare} of {} have no side icon, so the game will list their names instead of pictures.", c.list.len()),
            );
            if theme::small_button(ui, "Look for side icons again")
                .on_hover_text("After making them with the Icon Maker")
                .clicked()
            {
                for x in c.list.iter_mut().filter(|x| x.picture.is_empty()) {
                    x.picture = at(&x.model)
                        .and_then(|m| menu::side_icon(&self.ws, &m))
                        .map(|r| menu::written(&r))
                        .unwrap_or_default();
                }
            }
        }
        if theme::button(ui, "Add models…").clicked() {
            self.open_picker();
        }
        changed
    }

    fn pick_models(&mut self, ui: &mut egui::Ui) {
        let mut have: Vec<Resolved> = Vec::new();
        if let Some(o) = &self.open {
            let from = home(o);
            for c in o.entry.choices.iter().flat_map(|c| &c.list) {
                have.extend(from.as_ref().and_then(|f| menu::target(f, &c.model)));
            }
        }
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let mut done = false;
        ui.horizontal(|ui| {
            theme::section_label(ui, "Add models");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                done = theme::button_ex(ui, "Done", theme::Kind::Primary, true).clicked();
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut p.filter)
                .desired_width(f32::INFINITY)
                .hint_text("Filter, e.g. class 99"),
        );
        let words: Vec<String> = p
            .filter
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let rows: Vec<&Resolved> = p
            .list
            .iter()
            .filter(|m| {
                let t = m.content_path.to_lowercase();
                words.iter().all(|w| t.contains(w))
            })
            .collect();
        let mut add = None;
        egui::ScrollArea::vertical()
            .id_salt("asset-menu-models")
            .auto_shrink(false)
            .show(ui, |ui| {
                crate::tool_icons::clear_of_scroll_bar(ui);
                if rows.is_empty() {
                    ui.weak(if p.scan.is_some() {
                        "Looking for models…"
                    } else {
                        "No models found."
                    });
                }
                theme::visible_rows(ui, "models", rows.len(), |ui, i| {
                    let m = rows[i];
                    let on = have.contains(m);
                    let whose = match &m.scope {
                        Scope::Current => "this mod",
                        Scope::BaseGame => "the game",
                        Scope::Mod(id) => id,
                    };
                    let name = menu::model_stem(&m.content_path);
                    let r = theme::noted_row(ui, name, if on { "added" } else { whose }, on)
                        .on_hover_text(m.to_string());
                    if r.clicked() && !on {
                        add = Some(m.clone());
                    }
                });
            });
        if let Some(m) = add {
            self.add_model(&m);
        }
        if done {
            self.picker = None;
            self.light_picker = None;
        }
    }

    /// Saving, below the entry.
    fn foot(&mut self, ui: &mut egui::Ui, around: &Around, is_new: bool) -> Option<MenuEvent> {
        let mut event = None;
        self.messages(ui);
        if let Some(why) = &self.locked {
            ui.colored_label(theme::p().warn, why);
        }
        let dirty = self.is_dirty();
        let problem = self.open.as_ref().and_then(|o| o.entry.problem());
        if let Some(p) = problem.as_ref().filter(|_| dirty) {
            ui.colored_label(theme::p().warn, p);
        }
        ui.horizontal(|ui| {
            if dirty && self.want.is_some() {
                self.unsaved(ui);
                return;
            }
            let ok = self.locked.is_none() && problem.is_none() && (dirty || is_new);
            let label = if is_new { "Make it" } else { "Save" };
            let r = theme::button_ex(ui, label, theme::Kind::Primary, ok).on_hover_text(
                "Files that change are backed up first, and Undo in the status bar puts them back.",
            );
            if r.clicked() && ok {
                match self.save(around) {
                    Ok(w) => event = Some(MenuEvent::Write(w)),
                    Err(e) => self.error = Some(format!("Couldn't save: {e}")),
                }
            }
            let (label, on) = if is_new {
                ("Cancel", true)
            } else {
                ("Undo all", dirty)
            };
            if theme::button_ex(ui, label, theme::Kind::Normal, on).clicked() && on {
                self.discard();
            }
        });
        event
    }

    fn unsaved(&mut self, ui: &mut egui::Ui) {
        ui.colored_label(theme::p().warn, "You have unsaved changes.");
        theme::button_group(ui, |ui| {
            if theme::button(ui, "Discard changes").clicked() {
                self.discard();
            }
            if theme::button(ui, "Keep editing").clicked() {
                self.want = None;
            }
        });
    }

    fn discard(&mut self) {
        self.new_tab = None;
        self.picker = None;
        self.light_picker = None;
        match self.shown().cloned() {
            Some(at) => self.show_entry(&at),
            None => self.open = None,
        }
        self.error = None;
    }

    fn tab_side(&mut self, ui: &mut egui::Ui) -> MenuEvent {
        let mut event = MenuEvent::None;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let Some(t) = self.new_tab.as_mut() else {
            return event;
        };
        ui.label(
            RichText::new(if t.filter { "New filter" } else { "New tab" })
                .family(theme::semibold())
                .size(18.0)
                .color(theme::p().text),
        );
        ui.add_space(6.0);
        if let Some(i) = theme::segments(
            ui,
            "tab-or-filter",
            &["Tab", "Filter"],
            usize::from(t.filter),
        ) {
            t.filter = i == 1;
        }
        ui.add_space(6.0);
        ui.label(if t.filter {
            "A button that narrows a tab down to the entries that carry it."
        } else {
            "A tab beside the game's own, for example beside Vegetation and Vehicles under Landscaping. The game shows it once an entry is in it."
        });
        ui.add_space(6.0);
        form_row(ui, "Name", "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(f32::INFINITY));
        });
        if !t.filter {
            form_row(ui, "Under", "The button of the build bar", |ui| {
                let names: Vec<&str> = menu::MENUS.iter().map(|(_, n)| *n).collect();
                if let Some(i) = theme::dropdown(ui, "under", 200.0, &names, Some(t.menu), "") {
                    t.menu = i;
                }
            });
        }
        form_row(
            ui,
            "Picture",
            "White on see-through looks like the game's own",
            |ui| {
                if let Some(h) = t.picture.as_ref().and_then(|d| d.shown.as_ref()) {
                    ui.add(egui::Image::new((h.id(), vec2(24.0, 24.0))));
                }
                if theme::button(ui, "From a file…").clicked() {
                    match choose_picture(ui.ctx(), menu::TAB_PICTURE) {
                        Some(Ok(d)) => t.picture = Some(d),
                        Some(Err(why)) => self.error = Some(why),
                        None => {}
                    }
                }
                if t.picture.is_none() {
                    ui.weak("Four plain squares until you choose one");
                }
            },
        );
        ui.add_space(6.0);
        ui.weak("The game's makers ask modders to use the game's own tabs where one fits.");
        ui.add_space(10.0);
        let ok = !t.name.trim().is_empty();
        self.messages(ui);
        ui.horizontal(|ui| {
            if self.want.is_some() && self.is_dirty() {
                self.unsaved(ui);
                return;
            }
            if theme::button_ex(ui, "Make it", theme::Kind::Primary, ok).clicked() && ok {
                match self.make_tab() {
                    Ok(w) => event = MenuEvent::Write(w),
                    Err(e) => self.error = Some(e),
                }
            }
            if theme::button(ui, "Cancel").clicked() {
                self.discard();
            }
        });
        event
    }
}

impl LightPicker {
    fn has(&self, kinds: &[lamps::Kind]) -> bool {
        self.lights
            .iter()
            .any(|l| kinds.contains(&l.kind) && self.lit.contains(&l.name))
    }

    /// The tail lights of the back, or of the front if there are no others.
    fn dead(&mut self) {
        use lamps::Kind::*;
        self.lit = lamps::of_kinds(&self.lights, &[TailRear]);
        if self.lit.is_empty() {
            self.lit = lamps::of_kinds(&self.lights, &[TailFront]);
        }
    }

    /// The head lights of the front, and the door lights.
    fn live(&mut self) {
        use lamps::Kind::*;
        self.lit = lamps::of_kinds(&self.lights, &[HeadFront]);
        if self.lit.is_empty() {
            self.lit = lamps::of_kinds(&self.lights, &[HeadRear]);
        }
        self.lit.extend(lamps::of_kinds(&self.lights, &[Doors]));
    }

    /// The kinds of light that the model doesn't have, in words.
    fn lacks(&self) -> Option<String> {
        use lamps::Kind::*;
        let missing: Vec<&str> = [
            (&[HeadFront, HeadRear][..], "head lights"),
            (&[TailFront, TailRear], "tail lights"),
            (&[Doors], "BIL lights"),
        ]
        .into_iter()
        .filter(|(k, _)| lamps::of_kinds(&self.lights, k).is_empty())
        .map(|(_, word)| word)
        .collect();
        let (last, first) = missing.split_last()?;
        Some(if first.is_empty() {
            last.to_string()
        } else {
            format!("{} or {last}", first.join(", "))
        })
    }

    /// What is lit, in words.
    fn words(&self) -> String {
        use lamps::Kind::*;
        let mut on = Vec::new();
        for (kinds, word) in [
            (&[HeadFront, HeadRear][..], "head"),
            (&[TailFront, TailRear], "tail"),
            (&[Doors], "BIL"),
            (&[Brake, Indicator, Always], "other"),
        ] {
            if self.has(kinds) {
                on.push(word);
            }
        }
        match on.as_slice() {
            [] => "lights off".into(),
            [one] => format!("{one} lights"),
            [first @ .., last] => format!("{} and {last} lights", first.join(", ")),
        }
    }

    /// The same for a file name.
    fn word(&self) -> &'static str {
        use lamps::Kind::*;
        match (
            self.lit.is_empty(),
            self.has(&[HeadFront, HeadRear]),
            self.has(&[TailFront, TailRear]),
        ) {
            (true, ..) => "dark",
            (_, true, false) => "live",
            (_, false, true) => "tail",
            _ => "lit",
        }
    }
}

/// The file that an entry's paths are read from. A new one writes them all from
/// the mod's root, so any place will do.
fn home(o: &Open) -> Option<Resolved> {
    Some(match &o.saved {
        Some((at, ..)) => at.clone(),
        None => Resolved {
            scope: Scope::Current,
            content_path: "new.con.lua".into(),
        },
    })
}

/// A menu picture made of the side icons of an entry's first three models.
fn stacked(ws: &Workspace, from: Option<&Resolved>, e: &Entry) -> Option<Drawn> {
    let c = e.choices.as_ref().ok()?;
    let icons: Vec<Rgba> = c
        .list
        .iter()
        .filter_map(|x| {
            let m = menu::target(from?, &x.model)?;
            let f = menu::picture_file(ws, &menu::side_icon(ws, &m)?)?;
            Some(tpf3_formats::texture::load(&f).ok()?.0)
        })
        .take(3)
        .collect();
    (!icons.is_empty()).then(|| Drawn {
        image: menu::stack(&icons, menu::PICTURE),
        shown: None,
    })
}

fn choose_picture(ctx: &egui::Context, size: (u32, u32)) -> Option<Result<Drawn, String>> {
    let f = rfd::FileDialog::new()
        .add_filter(
            "Pictures",
            &["png", "tga", "dds", "jpg", "jpeg", "webp", "bmp"],
        )
        .pick_file()?;
    Some(menu::picture_from(&f, size).map(|image| Drawn {
        shown: Some(upload(ctx, "menu-picture", &image)),
        image,
    }))
}

fn upload(ctx: &egui::Context, name: &str, img: &Rgba) -> TextureHandle {
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(
            [img.width as usize, img.height as usize],
            &img.pixels,
        ),
        egui::TextureOptions::LINEAR,
    )
}

/// The biggest box of `size`'s shape in the middle of `room`.
fn fit(size: egui::Vec2, room: egui::Rect) -> egui::Rect {
    let k = (room.width() / size.x).min(room.height() / size.y);
    egui::Rect::from_center_size(room.center(), size * k)
}

/// `a/lamp.con.lua` is called `lamp`.
fn entry_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".con.lua")
        .or_else(|| name.strip_suffix(".mdl"))
        .unwrap_or(name)
}

/// Where a new entry goes.
fn new_file(typed: &str) -> Result<Resolved, String> {
    let t = typed.trim().replace('\\', "/");
    let t = t.trim_matches('/').trim_end_matches(".con.lua");
    if t.is_empty() || t.split('/').any(|p| p.is_empty() || p == "..") {
        return Err("give it a file name inside the mod".into());
    }
    let path = format!("{t}.con.lua");
    match content_path_problems(&path).first() {
        Some(p) => Err(format!("the file name {p}")),
        None => Ok(Resolved {
            scope: Scope::Current,
            content_path: path,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpf3_formats::fileops;

    fn put(p: PathBuf, b: impl AsRef<[u8]>) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }

    fn loaded(w: &mut AssetMenusWindow) {
        let s = w.scan.take().unwrap().recv().unwrap();
        w.take_scan(s);
    }

    #[test]
    fn makes_an_entry_from_vehicles_and_changes_it() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("mod");
        put(root.join("mod.json"), r#"{"modId":"me_x","revision":1}"#);
        let icon = Rgba {
            width: 300,
            height: 112,
            pixels: vec![200; 300 * 112 * 4],
        };
        let mut models = Vec::new();
        for n in ["a", "b", "c"] {
            let dir = root.join("content/vehicle/train/c99");
            put(
                dir.join(format!("c99_{n}.mdl")),
                format!("function data()\nreturn {{ version = 2, metadata = {{ description = {{ name = _(\"Class 99 {n}\") }}, transportVehicle = {{ carrier = \"RAIL\" }} }} }}\nend\n"),
            );
            put(
                dir.join(format!("icons/c99_{n}_icon_small@2x.tga")),
                encode_tga(&icon),
            );
            models.push(Resolved {
                scope: Scope::Current,
                content_path: format!("vehicle/train/c99/c99_{n}.mdl"),
            });
        }
        let ws = Workspace::new(&root);
        let mut w = AssetMenusWindow::new(ws.clone(), None);
        loaded(&mut w);
        let around = Around {
            model: Some(models[0].clone()),
            busy: None,
        };
        w.start_new(&around);
        w.add_model(&models[1]);
        let o = w.open.as_mut().unwrap();
        assert_eq!(o.entry.name, "Class 99 a");
        assert_eq!(o.entry.places[0].filters, ["train"]);
        assert_eq!(o.entry.on_track, Some(true));
        assert!(o.picture.is_some(), "stacked from the side icons");
        o.file_name = "asset/c99/c99".into();
        let x = w.save(&around).unwrap();
        assert_eq!(x.files.len(), 3);
        let at = x.show.clone();
        let write = |x: Write| {
            fileops::write_files(x.message, x.files, &d.path().join("backup"), vec![]).unwrap()
        };
        write(x);
        w.written(ws.clone(), None, at);
        loaded(&mut w);
        assert!(!w.is_dirty() && w.shown().is_some(), "{:?}", w.error);
        assert!(root.join("content/asset/c99/c99_menu@2x.tga").is_file());

        // The mod checks out, new files and all.
        let report = tpf3_formats::validate::validate(&ws);
        assert!(
            !report
                .issues
                .iter()
                .any(|i| i.file.as_deref().is_some_and(|f| f.contains("asset/"))),
            "{:?}",
            report.issues
        );

        w.add_model(&models[2]);
        assert!(w.is_dirty());
        write(w.save(&around).unwrap());
        w.written(ws, None, None);
        loaded(&mut w);
        let c = w.entries[0]
            .entry
            .as_ref()
            .unwrap()
            .choices
            .as_ref()
            .unwrap();
        assert_eq!(c.list.len(), 3);
        assert_eq!(c.list[2].name, "Class 99 c");
    }

    #[test]
    fn adds_a_variant_with_only_the_tail_lights() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path().join("mod.json"),
            r#"{"modId":"me_x","revision":1}"#,
        );
        let lamp = |n: &str, e: &str| {
            format!("{{ name = \"{n}\", mesh = \"l.msh\", materials = {{ \"l.mtl\" }}, animations = {{ {e}_parts_on = {{ type = \"FILE_REF\", params = {{ id = \"::/on.ani\" }} }} }} }}")
        };
        put(
            d.path().join("content/vehicle/a/a.mdl"),
            format!(
                "function data()\nreturn {{ version = 2, lods = {{ {{ node = {{ name = \"RootNode\", children = {{ {}, {} }} }} }} }}, metadata = {{ transportVehicle = {{ carrier = \"RAIL\" }} }} }}\nend\n",
                lamp("h", "front_forward"),
                lamp("t", "back_forward")
            ),
        );
        let ws = Workspace::new(d.path());
        let mut w = AssetMenusWindow::new(ws.clone(), None);
        loaded(&mut w);
        let around = Around {
            model: Some(Resolved {
                scope: Scope::Current,
                content_path: "vehicle/a/a.mdl".into(),
            }),
            busy: None,
        };
        w.start_new(&around);
        let o = w.open.as_mut().unwrap();
        o.file_name = "asset/a/a".into();
        let x = o.entry.choices.as_ref().unwrap().list[0].clone();
        w.open_lights(&x);
        let p = w.light_picker.as_mut().unwrap();
        assert_eq!((p.words().as_str(), p.word()), ("tail lights", "tail"));
        assert_eq!(p.lacks().as_deref(), Some("BIL lights"));
        p.live();
        assert_eq!(p.words(), "head lights");
        p.dead();
        p.name = "Dead".into();
        w.add_lit();
        let saved = w.save(&around).unwrap();
        for (p, b) in saved.files {
            put(p, b.unwrap());
        }
        let copy = std::fs::read_to_string(d.path().join("content/asset/a/a_tail.mdl")).unwrap();
        assert!(copy.contains("\"t\"") && !copy.contains("\"h\""), "{copy}");
        let found = menu::find_entries(&ws);
        let c = found[0].entry.as_ref().unwrap().choices.as_ref().unwrap();
        assert_eq!(c.list[1].model, "/asset/a/a_tail.mdl");
        assert_eq!(c.list[1].name, "Dead");
    }

    #[test]
    fn makes_a_tab_and_checks_file_names() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path().join("mod.json"),
            r#"{"modId":"me_x","revision":1}"#,
        );
        std::fs::create_dir(d.path().join("content")).unwrap();
        let mut w = AssetMenusWindow::new(Workspace::new(d.path()), None);
        w.new_tab = Some(NewTab {
            filter: false,
            name: "My Depot".into(),
            menu: 0,
            picture: None,
        });
        for (p, b) in w.make_tab().unwrap().files {
            put(p, b.unwrap());
        }
        let (tabs, _) = menu::find_tabs(&w.ws);
        let t = tabs.last().unwrap();
        assert_eq!(
            (t.id.as_str(), t.name.as_str()),
            ("me_x_my_depot", "My Depot")
        );
        assert!(w.make_tab().is_err(), "it's there already");

        assert_eq!(
            new_file("/a/b.con.lua").unwrap().content_path,
            "a/b.con.lua"
        );
        assert!(new_file("").is_err() && new_file("../a").is_err() && new_file("My A").is_err());
    }
}
