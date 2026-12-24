//! The asset menus of the build bar: which tab a placeable thing is in, under which
//! filters and in what order, and the choices its Settings panel offers.
//!
//! An entry is a construction (`.con.lua`) with a `menuCategory`, or a model with
//! one in its metadata (trees and rocks). Entries made here list their models in
//! the `.con.lua`, and a small script beside it places the one that was picked.
//! Tabs and filters of a mod's own are generic resources (`.res.lua`).
//!
//! Sources: the "Construction Menu", "Construction Basics" and "Construction Types"
//! pages of the TPF3 wiki, and the "Constructions" guide of tf3-docs.

use std::path::{Path, PathBuf};

use image::imageops::{self, FilterType};
use image::RgbaImage;

use crate::lua::{quote, LuaFile, Node, Table, Value};
use crate::mdl_tree::{self, keys, Step};
use crate::path::{absolute_form, ResPath, Resolved, Scope};
use crate::texture::{self, Rgba};
use crate::workspace::{Location, ModFolder, Workspace};

/// A tab of the build menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// What entries name it by, such as `landscaping_vehicles`.
    pub id: String,
    /// The button of the build bar it's under, such as `LANDSCAPING`.
    pub menu: String,
    pub name: String,
    /// The mod file that adds it. `None` for the game's own.
    pub file: Option<Resolved>,
}

/// A filter button within a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub id: String,
    pub name: String,
    pub file: Option<Resolved>,
}

/// The buttons of the build bar that tabs can be under.
pub const MENUS: &[(&str, &str)] = &[
    ("LANDSCAPING", "Landscaping"),
    ("ROAD", "Road"),
    ("RAIL", "Rail"),
    ("WATER", "Water"),
    ("AIR", "Air"),
    ("ROADS", "Streets"),
    ("TRACKS", "Tracks"),
    ("WAREHOUSE", "Warehouses"),
    ("PERKS", "Perks"),
    ("TOWN", "Town"),
    ("INDUSTRY", "Industry"),
];

/// The game's own tabs that things can be placed from.
const TABS: &[(&str, &str, &str)] = &[
    ("LANDSCAPING", "landscaping_vehicles", "Vehicles"),
    ("LANDSCAPING", "landscaping_assets", "Assets"),
    ("LANDSCAPING", "landscaping_vegetation", "Vegetation"),
    ("LANDSCAPING", "landscaping_ground", "Ground"),
    ("LANDSCAPING", "landscaping_terrain", "Terrain"),
    ("LANDSCAPING", "landscaping_animals", "Animals"),
    ("LANDSCAPING", "landscaping_people", "People"),
    ("LANDSCAPING", "town_buildings_res", "Homes"),
    ("LANDSCAPING", "town_buildings_com", "Shops"),
    ("LANDSCAPING", "town_buildings_ind", "Works"),
    ("LANDSCAPING", "town_buildings_other", "Other buildings"),
    ("ROAD", "road_assets", "Assets"),
    ("ROAD", "road_buildings", "Buildings"),
    ("ROAD", "road_tools", "Tools"),
    ("RAIL", "rail_assets", "Assets"),
    ("RAIL", "rail_buildings", "Buildings"),
    ("TRACKS", "rail_constructions", "Constructions"),
    ("TRACKS", "rail_signals", "Signals"),
    ("TRACKS", "rail_tools", "Tools"),
    ("TRACKS", "tracks", "Tracks"),
    ("WATER", "water_assets", "Assets"),
    ("WATER", "water_buildings", "Buildings"),
    ("WATER", "water_tools", "Tools"),
    ("AIR", "air_assets", "Assets"),
    ("AIR", "air_buildings", "Buildings"),
    ("AIR", "air_tools", "Tools"),
    ("ROADS", "roads_small", "Small"),
    ("ROADS", "roads_medium", "Medium"),
    ("ROADS", "roads_large", "Large"),
    ("ROADS", "roads_country", "Country"),
    ("ROADS", "roads_highway", "Highway"),
    ("ROADS", "roads_tools", "Tools"),
    ("ROADS", "street_constructions", "Constructions"),
    ("WAREHOUSE", "warehouses", "Warehouses"),
    ("PERKS", "landmarks", "Landmarks"),
    ("PERKS", "prospections", "Prospections"),
    ("PERKS", "perks_mechanics", "Mechanics"),
    ("TOWN", "town_tools", "Tools"),
    ("INDUSTRY", "industries_assets", "Assets"),
    ("INDUSTRY", "industries", "Industries"),
];

/// The game's own filters, in the groups the wiki lists them in.
const FILTERS: &[&str] = &[
    "bike",
    "car",
    "bus",
    "truck",
    "tram",
    "train",
    "passenger_wagon",
    "cargo_wagon",
    "plane",
    "helicopter",
    "ship",
    "lamp",
    "sign",
    "barrier",
    "building",
    "construction",
    "spline",
    "cargo",
    "passenger",
    "tools",
    "misc",
    "asphalt",
    "ground",
    "gravel",
    "grass",
    "plant",
    "rock",
    "sand",
    "tree",
    "bush",
    "flower",
    "bird",
    "land",
    "fish",
    "residential",
    "worker",
    "culture",
    "sport",
    "public",
    "emergency",
    "tower",
    "lvl_1",
    "lvl_2",
    "lvl_3",
    "lvl_4",
    "farm",
    "mine",
    "factory",
    "water",
    "stop",
    "station",
    "depot",
    "tracks",
    "bridge",
    "tunnel",
    "intersection",
    "600mm",
    "750mm",
    "1000mm",
    "1435mm",
    "1500mm",
    "3rd_rail",
    "catenary",
    "cogwheel",
    "high_speed",
    "wood",
    "concrete",
    "bridge_viaduct",
    "bridge_arch",
    "bridge_beam",
    "bridge_truss",
    "bridge_suspension",
    "tunnel_round",
    "tunnel_rectangular",
];

pub fn menu_name(menu: &str) -> &str {
    MENUS
        .iter()
        .find(|(id, _)| *id == menu)
        .map_or(menu, |(_, n)| n)
}

impl Tab {
    /// `Landscaping › Vehicles`.
    pub fn title(&self) -> String {
        format!("{} › {}", menu_name(&self.menu), self.name)
    }
}

pub fn game_tabs() -> Vec<Tab> {
    TABS.iter()
        .map(|(menu, id, name)| Tab {
            id: id.to_string(),
            menu: menu.to_string(),
            name: name.to_string(),
            file: None,
        })
        .collect()
}

pub fn game_filters() -> Vec<Filter> {
    FILTERS
        .iter()
        .map(|id| {
            let words = id.replace('_', " ");
            let mut c = words.chars();
            let name = c
                .next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default();
            Filter {
                id: id.to_string(),
                name,
                file: None,
            }
        })
        .collect()
}

/// Every tab and filter there is: the game's, and those that mods add.
pub fn find_tabs(ws: &Workspace) -> (Vec<Tab>, Vec<Filter>) {
    let (mut tabs, mut filters) = (game_tabs(), game_filters());
    for (scope, root) in ws.roots() {
        if scope == Scope::BaseGame || (scope != Scope::Current && ws.is_current(&scope)) {
            continue;
        }
        for f in ModFolder::files_in(&root) {
            if !f.to_ascii_lowercase().ends_with(".res.lua") {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(root.join(&f)) else {
                continue;
            };
            let Ok(lua) = LuaFile::parse(src) else {
                continue;
            };
            let Some(data) = lua.table().get_table("data") else {
                continue;
            };
            let text = |k: &str| data.get(k).and_then(Node::as_text).map(String::from);
            let Some(id) = text("category") else { continue };
            let file = Some(Resolved {
                scope: scope.clone(),
                content_path: f,
            });
            let name = text("name").unwrap_or_else(|| id.clone());
            match lua.table().get_str("type") {
                Some("menu_category") if !tabs.iter().any(|t| t.id == id) => tabs.push(Tab {
                    id,
                    menu: text("menu").unwrap_or_default(),
                    name,
                    file,
                }),
                Some("menu_filter_category") if !filters.iter().any(|t| t.id == id) => {
                    filters.push(Filter { id, name, file })
                }
                _ => {}
            }
        }
    }
    (tabs, filters)
}

/// One tab that an entry is in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Place {
    pub tab: String,
    pub filters: Vec<String>,
    /// Entries with a lower number come first.
    pub order: Option<f64>,
}

/// One thing the Settings panel lets the player pick.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    /// The model, as the file writes its path.
    pub model: String,
    pub name: String,
    /// The picture on its button, as the file writes its path.
    pub picture: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A `.con.lua`.
    Construction,
    /// A model that is in the menu itself, such as a tree.
    Model,
}

/// The models of an entry, for entries that list them in the `.con.lua`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choices {
    /// The heading above the buttons.
    pub label: String,
    pub list: Vec<Choice>,
    /// The script copes with one model as well as with many.
    pub any_number: bool,
}

/// What a menu entry says, as far as it can be changed here.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub about: String,
    pub icon: String,
    pub places: Vec<Place>,
    /// Snaps to tracks while it's placed. `None` for models and other constructions.
    pub on_track: Option<bool>,
    pub year_from: f64,
    pub year_to: f64,
    /// Why the models can't be changed here, if they can't.
    pub choices: Result<Choices, String>,
}

/// Where the parts of [`Choices`] are in the file.
struct Spots {
    models: Vec<Step>,
    /// Place in `params` of the one that picks.
    param: Option<usize>,
    any_number: bool,
}

const MODELS_ELSEWHERE: &str =
    "The models of this entry are chosen in its script, so they can only be changed there.";

/// The path in `"a.mdl"` or `resolve("a.mdl")`.
fn path_text(n: &Node) -> Option<&str> {
    match &n.value {
        Value::Str(s) => Some(s),
        Value::Call { func, args } if func == "resolve" && args.len() == 1 => args[0].as_str(),
        _ => None,
    }
}

fn is_model_list(t: &Table) -> bool {
    !t.entries.is_empty()
        && t.array().count() == t.entries.len()
        && t.array()
            .all(|n| path_text(n).is_some_and(|p| p.to_ascii_lowercase().ends_with(".mdl")))
}

fn model_lists(n: &Node, at: Vec<Step>, out: &mut Vec<Vec<Step>>) {
    let Some(t) = n.as_table() else { return };
    if is_model_list(t) {
        out.push(at);
        return;
    }
    for (step, child) in mdl_tree::entries(t) {
        let mut here = at.clone();
        here.push(step);
        model_lists(child, here, out);
    }
}

fn spots(root: &Node) -> Result<Spots, String> {
    let captured = keys("updateScript.params");
    let elsewhere = || MODELS_ELSEWHERE.to_string();
    let node = mdl_tree::at(root, &captured).ok_or_else(elsewhere)?;
    let mut lists = Vec::new();
    model_lists(node, captured, &mut lists);
    let [models] = lists.as_slice() else {
        return Err(elsewhere());
    };
    let count = mdl_tree::at(root, models)
        .and_then(Node::as_table)
        .map_or(0, |t| t.array().count());
    let picker = node.as_table().and_then(|t| t.get_str("picker"));
    let params: Vec<&Table> = root
        .as_table()
        .and_then(|t| t.get_table("params"))
        .map(|t| t.array().filter_map(Node::as_table).collect())
        .unwrap_or_default();
    let options = |p: &Table| p.get_table("values").map_or(0, |v| v.array().count());
    let param = match picker {
        Some(k) => params.iter().position(|p| p.get_str("key") == Some(k)),
        None => {
            let same: Vec<usize> = (0..params.len())
                .filter(|&i| count > 1 && options(params[i]) == count)
                .collect();
            match same.as_slice() {
                [i] => Some(*i),
                _ => return Err(elsewhere()),
            }
        }
    };
    if param.is_some_and(|i| options(params[i]) != count || params[i].get("numbers").is_some()) {
        return Err(elsewhere());
    }
    Ok(Spots {
        models: models.clone(),
        param,
        any_number: picker.is_some(),
    })
}

/// The field that says what a construction is. The documentation calls it `type`, the
/// official example asset `constructionType`.
fn type_field(root: &Table) -> &'static str {
    if root.get("type").is_none() && root.get("constructionType").is_some() {
        "constructionType"
    } else {
        "type"
    }
}

fn is_asset(root: &Table) -> bool {
    root.get_str(type_field(root))
        .is_some_and(|t| t.starts_with("ASSET"))
}

impl Entry {
    /// `Ok(None)` if the file isn't in a menu.
    pub fn parse(src: &str, kind: Kind) -> Result<Option<Entry>, String> {
        let lua = LuaFile::parse(src).map_err(|e| {
            let (line, _) = lua_line(src, e.offset);
            format!("line {line}: {}", e.message)
        })?;
        let empty = Table::default();
        let t = match kind {
            Kind::Construction => lua.table(),
            Kind::Model => lua.table().get_table("metadata").unwrap_or(&empty),
        };
        let Some(menu) = t.get("menuCategory") else {
            return Ok(None);
        };
        let list = menu
            .as_table()
            .and_then(|m| m.get_table("categories"))
            .ok_or("its menuCategory is worked out in code")?;
        let places = list
            .array()
            .map(|n| {
                let p = n.as_table()?;
                Some(Place {
                    tab: p.get_str("category")?.to_string(),
                    filters: match p.get("filterCategories") {
                        None => Vec::new(),
                        Some(f) => f
                            .as_table()?
                            .array()
                            .map(|s| s.as_str().map(String::from))
                            .collect::<Option<_>>()?,
                    },
                    order: match p.get("order") {
                        None => None,
                        Some(o) => Some(o.as_number()?),
                    },
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("its menuCategory is worked out in code")?;
        let text = |block: &str, k: &str| {
            t.get_table(block)
                .and_then(|d| d.get(k))
                .and_then(path_or_text)
                .unwrap_or_default()
        };
        let year = |k: &str| {
            t.get_table("availability")
                .and_then(|a| a.get_number(k))
                .unwrap_or(0.0)
        };
        let choices = match kind {
            Kind::Model => Err("A model is its own menu entry.".to_string()),
            Kind::Construction => spots(&lua.root).map(|s| read_choices(&lua.root, &s)),
        };
        Ok(Some(Entry {
            kind,
            name: text("description", "name"),
            about: text("description", "description"),
            icon: text("description", "icon"),
            places,
            on_track: (kind == Kind::Construction && is_asset(t))
                .then(|| t.get_str(type_field(t)) == Some("ASSET_TRACK")),
            year_from: year("yearFrom"),
            year_to: year("yearTo"),
            choices,
        }))
    }

    /// The entry as a file can hold it: a lone model has no button, and buttons
    /// have pictures only if they all do.
    fn as_kept(&self) -> Entry {
        let mut e = self.clone();
        if let Ok(c) = &mut e.choices {
            let alone = c.list.len() < 2;
            let bare = c.list.iter().any(|x| x.picture.is_empty());
            for x in &mut c.list {
                if alone {
                    x.name.clear();
                }
                if alone || bare {
                    x.picture.clear();
                }
            }
            if alone {
                c.label.clear();
            }
        }
        e
    }

    /// The file's text with this entry in it. Only what changed is rewritten.
    pub fn apply_to(&self, src: &str) -> Result<String, String> {
        self.as_kept().write_to(src)
    }

    fn write_to(&self, src: &str) -> Result<String, String> {
        let old = Entry::parse(src, self.kind)?.ok_or("the file isn't in a menu any more")?;
        let at = |path: &str| match self.kind {
            Kind::Construction => keys(path),
            Kind::Model => keys(&format!("metadata.{path}")),
        };
        let mut out = src.to_string();
        let kind_field = type_field(LuaFile::parse(src).map_err(|e| e.to_string())?.table());
        let mut set = |changed: bool, path: &str, value: String| -> Result<(), String> {
            if changed {
                out = mdl_tree::set_at(&out, &at(path), Some(&value))?;
            }
            Ok(())
        };
        set(self.name != old.name, "description.name", tr(&self.name))?;
        set(
            self.about != old.about,
            "description.description",
            tr(&self.about),
        )?;
        set(self.icon != old.icon, "description.icon", quote(&self.icon))?;
        set(
            self.year_from != old.year_from,
            "availability.yearFrom",
            num(self.year_from),
        )?;
        set(
            self.year_to != old.year_to,
            "availability.yearTo",
            num(self.year_to),
        )?;
        if let Some(track) = self.on_track {
            set(
                old.on_track != self.on_track,
                kind_field,
                quote(asset_type(track)),
            )?;
        }
        set(
            self.places != old.places,
            "menuCategory.categories",
            places_text(&self.places),
        )?;
        if let (Ok(new), Ok(was)) = (&self.choices, &old.choices) {
            if new != was {
                out = write_choices(&out, new)?;
            }
        }
        // Read back what was written.
        let now = Entry::parse(&out, self.kind)?;
        if now.as_ref() != Some(self) {
            return Err("the file has an unusual layout there, so it was left alone".into());
        }
        Ok(out)
    }

    pub fn tabs(&self) -> impl Iterator<Item = &str> {
        self.places.iter().map(|p| p.tab.as_str())
    }

    /// Why the entry can't be saved like this.
    pub fn problem(&self) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some("Give it a name.".into());
        }
        if self.places.is_empty() {
            return Some("Put it in at least one tab.".into());
        }
        for (i, p) in self.places.iter().enumerate() {
            if self.places[..i].iter().any(|q| q.tab == p.tab) {
                return Some("The same tab is listed twice.".into());
            }
        }
        if self.year_to > 0.0 && self.year_to < self.year_from {
            return Some("Its last year is before its first.".into());
        }
        match &self.choices {
            Ok(c) if c.list.is_empty() => Some("Add at least one model.".into()),
            _ => None,
        }
    }
}

fn lua_line(src: &str, offset: usize) -> (usize, usize) {
    crate::lua::line_col(src, offset)
}

fn path_or_text(n: &Node) -> Option<String> {
    n.as_text().or_else(|| path_text(n)).map(String::from)
}

fn read_choices(root: &Node, s: &Spots) -> Choices {
    let models = mdl_tree::at(root, &s.models)
        .and_then(Node::as_table)
        .into_iter()
        .flat_map(Table::array)
        .filter_map(path_text);
    let param = s.param.and_then(|i| {
        root.as_table()?
            .get_table("params")?
            .array()
            .nth(i)?
            .as_table()
    });
    let item = |k: &str, i: usize| {
        param
            .and_then(|p| p.get_table(k)?.array().nth(i))
            .and_then(path_or_text)
            .unwrap_or_default()
    };
    // Only icon buttons have pictures; the others show the values as text.
    let pictures = param.is_some_and(|p| p.get_str("uiType") == Some("IconButton"));
    Choices {
        label: param
            .and_then(|p| p.get("name"))
            .and_then(Node::as_text)
            .unwrap_or_default()
            .to_string(),
        any_number: s.any_number,
        list: models
            .enumerate()
            .map(|(i, m)| Choice {
                model: m.to_string(),
                name: item(if pictures { "tooltips" } else { "values" }, i),
                picture: if pictures {
                    item("values", i)
                } else {
                    String::new()
                },
            })
            .collect(),
    }
}

/// `_("…")`, for text the player reads.
fn tr(s: &str) -> String {
    format!("_({})", quote(s))
}

fn num(v: f64) -> String {
    crate::mdl_edit::num(v)
}

fn asset_type(track: bool) -> &'static str {
    if track {
        "ASSET_TRACK"
    } else {
        "ASSET_DEFAULT"
    }
}

fn block(items: impl Iterator<Item = String>, tabs: usize) -> String {
    let pad = "\t".repeat(tabs);
    let mut s = String::from("{\n");
    for i in items {
        s.push_str(&format!("{pad}\t{i},\n"));
    }
    s.push_str(&format!("{pad}}}"));
    s
}

fn places_text(places: &[Place]) -> String {
    block(
        places.iter().map(|p| {
            let mut s = format!("{{ category = {}", quote(&p.tab));
            if !p.filters.is_empty() {
                let f: Vec<String> = p.filters.iter().map(|f| quote(f)).collect();
                s.push_str(&format!(", filterCategories = {{ {} }}", f.join(", ")));
            }
            if let Some(o) = p.order {
                s.push_str(&format!(", order = {}", num(o)));
            }
            s + " }"
        }),
        2,
    )
}

fn models_text(list: &[Choice]) -> String {
    block(
        list.iter().map(|c| format!("resolve({})", quote(&c.model))),
        3,
    )
}

/// The buttons of the Settings panel: pictures, unless one has none.
fn values(c: &Choices) -> [(&'static str, String); 3] {
    let names = || block(c.list.iter().map(|x| tr(&x.name)), 3);
    if c.list.iter().all(|x| !x.picture.is_empty()) {
        [
            ("uiType", quote("IconButton")),
            ("values", block(c.list.iter().map(|x| quote(&x.picture)), 3)),
            ("tooltips", names()),
        ]
    } else {
        [
            ("uiType", quote("ComboBox")),
            ("values", names()),
            ("tooltips", names()),
        ]
    }
}

fn param_text(key: &str, c: &Choices) -> String {
    let mut s = format!(
        "{{\n\t\t\tkey = {},\n\t\t\tname = {},\n",
        quote(key),
        tr(&c.label)
    );
    for (k, v) in values(c) {
        s.push_str(&format!("\t\t\t{k} = {v},\n"));
    }
    s + "\t\t\tdefaultIndex = 1,\n\t\t}"
}

fn write_choices(src: &str, c: &Choices) -> Result<String, String> {
    let lua = LuaFile::parse(src).map_err(|e| e.to_string())?;
    let s = spots(&lua.root)?;
    if c.list.len() < 2 && !s.any_number {
        return Err("This entry's script expects a choice, so keep at least two models.".into());
    }
    let mut out = mdl_tree::set_at(src, &s.models, Some(&models_text(&c.list)))?;
    let params = keys("params");
    match s.param {
        Some(i) if c.list.len() < 2 => {
            let mut at = params;
            at.push(Step::Index(i));
            out = mdl_tree::remove(&out, &at)?;
        }
        Some(i) => {
            let spot = |k: &str| {
                let mut at = params.clone();
                at.extend([Step::Index(i), Step::Key(k.into())]);
                at
            };
            out = mdl_tree::set_at(&out, &spot("name"), Some(&tr(&c.label)))?;
            for (k, v) in values(c) {
                out = mdl_tree::set_at(&out, &spot(k), Some(&v))?;
            }
            let default = mdl_tree::at(&lua.root, &spot("defaultIndex")).and_then(Node::as_number);
            if default.is_some_and(|d| d > c.list.len() as f64) {
                out = mdl_tree::set_at(&out, &spot("defaultIndex"), Some("1"))?;
            }
        }
        None if c.list.len() < 2 => {}
        None => {
            let key = mdl_tree::at(&lua.root, &keys("updateScript.params.picker"))
                .and_then(Node::as_str)
                .ok_or(MODELS_ELSEWHERE)?;
            out = mdl_tree::push_item(&out, &params, &param_text(key, c))?;
        }
    }
    Ok(out)
}

/// A new entry's `.con.lua`. `stem` is its file name, and `key` tells its Settings
/// apart from those of every other mod.
pub fn new_con(e: &Entry, stem: &str, key: &str) -> Result<String, String> {
    let c = e.choices.as_ref().map_err(String::clone)?;
    let mut s = format!(
        "function data()\nreturn {{\n\ttype = {},\n",
        quote(asset_type(e.on_track == Some(true)))
    );
    s.push_str(&format!(
        "\tdescription = {{\n\t\tname = {},\n\t\tdescription = {},\n\t\ticon = {},\n\t}},\n",
        tr(&e.name),
        tr(&e.about),
        quote(&e.icon)
    ));
    s.push_str(&format!(
        "\tavailability = {{ yearFrom = {}, yearTo = {}, }},\n",
        num(e.year_from),
        num(e.year_to)
    ));
    s.push_str(&format!(
        "\tmenuCategory = {{ categories = {}, }},\n",
        places_text(&e.places)
    ));
    s.push_str("\tbuildMode = \"MULTI\",\n\tskipCollision = true,\n\theightAdjustable = true,\n");
    if c.list.len() > 1 {
        s.push_str(&format!(
            "\tparams = {{\n\t\t{},\n\t}},\n",
            param_text(key, c)
        ));
    } else {
        s.push_str("\tparams = { },\n");
    }
    s.push_str(&format!(
        "\tupdateScript = {{\n\t\tfileName = {},\n\t\tparams = {{\n\t\t\tpicker = {},\n\t\t\tmodels = {},\n\t\t}},\n\t}},\n}}\nend\n",
        quote(&format!("{stem}.script@updateFn")),
        quote(key),
        models_text(&c.list)
    ));
    // What was written has to read back as the same entry.
    let mut want = e.as_kept();
    if let Ok(w) = want.choices.as_mut() {
        w.any_number = true;
    }
    want.on_track = Some(e.on_track == Some(true));
    match Entry::parse(&s, Kind::Construction)? {
        Some(back) if back == want => Ok(s),
        _ => Err("the new file can't be read back".into()),
    }
}

/// The script beside a new entry's `.con.lua`. It reads everything from there.
pub const SCRIPT: &str = r#"-- Places the model that is picked in the Settings panel.
-- The models are listed in the .con.lua beside this file.
function data()
return {
	updateFn = function(captureParams, params)
		-- Some scripts are written with these two the other way round.
		if not captureParams.models then
			captureParams, params = params, captureParams
		end
		local models = captureParams.models
		local picked = params[captureParams.picker] or 1
		return {
			subconstructions = {
				{
					tag = 1,
					models = {
						{
							id = models[picked] or models[1],
							transf = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, },
							tag = "main",
						},
					},
				},
			},
			cost = 0,
			bulldozeCost = 0,
			maintenanceCost = 0,
		}
	end,
}
end
"#;

/// A tab of a mod's own (`menu` is one of [`MENUS`]), or a filter (`menu` is `None`).
pub fn new_tab(id: &str, name: &str, menu: Option<&str>, order: f64, icon: &str) -> String {
    let (kind, menu) = match menu {
        Some(m) => ("menu_category", format!("\t\tmenu = {},\n", quote(m))),
        None => ("menu_filter_category", String::new()),
    };
    format!(
        "function data()\nreturn {{\n\ttype = {},\n\tdata = {{\n\t\tcategory = {},\n\t\torder = {},\n\t\tname = {},\n\t\ticon = resolve({}),\n{menu}\t}},\n}}\nend\n",
        quote(kind),
        quote(id),
        num(order),
        tr(name),
        quote(icon),
    )
}

/// A menu entry of the open mod.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub at: Resolved,
    pub file: PathBuf,
    pub entry: Result<Entry, String>,
}

pub fn kind_of(path: &str) -> Option<Kind> {
    let l = path.to_ascii_lowercase();
    if l.ends_with(".con.lua") {
        Some(Kind::Construction)
    } else if l.ends_with(".mdl") {
        Some(Kind::Model)
    } else {
        None
    }
}

/// The menu entries of the open mod, by path.
pub fn find_entries(ws: &Workspace) -> Vec<Found> {
    let root = ws.current.content_dir();
    ws.current
        .content_files()
        .into_iter()
        .filter_map(|f| {
            let kind = kind_of(&f)?;
            let file = root.join(&f);
            let src = std::fs::read_to_string(&file).ok()?;
            if !src.contains("menuCategory") {
                return None;
            }
            Some(Found {
                at: Resolved {
                    scope: Scope::Current,
                    content_path: f,
                },
                file,
                entry: Entry::parse(&src, kind).transpose()?,
            })
        })
        .collect()
}

/// Where a path written in the file at `from` leads.
pub fn target(from: &Resolved, written: &str) -> Option<Resolved> {
    ResPath::parse(written)
        .ok()
        .map(|p| p.resolve(&from.content_path, &from.scope))
}

/// `a/x.tga` is kept on disk as `a/x@2x.tga`.
fn double_size(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !stem.ends_with("@2x") => format!("{stem}@2x.{ext}"),
        _ => path.to_string(),
    }
}

/// The file of a menu picture: the double-size one the game keeps, or the plain one.
pub fn picture_file(ws: &Workspace, at: &Resolved) -> Option<PathBuf> {
    [double_size(&at.content_path), at.content_path.clone()]
        .into_iter()
        .find_map(|content_path| {
            match ws.locate(&Resolved {
                scope: at.scope.clone(),
                content_path,
            }) {
                Location::Found(p) => Some(p),
                _ => None,
            }
        })
}

/// A vehicle's side icon, the one its `.mdl` names or the usual place for it.
pub fn side_icon(ws: &Workspace, model: &Resolved) -> Option<Resolved> {
    let Location::Found(file) = ws.locate(model) else {
        return None;
    };
    let named = std::fs::read_to_string(file)
        .ok()
        .and_then(|s| LuaFile::parse(s).ok())
        .and_then(|l| {
            l.table()
                .get_table("metadata")?
                .get_table("description")?
                .get("iconSmall")
                .and_then(path_or_text)
        })
        .and_then(|w| target(model, &w));
    let stem = model_stem(&model.content_path);
    let usual = target(model, &format!("icons/{stem}_icon_small.tga"));
    [named, usual]
        .into_iter()
        .flatten()
        .find(|r| picture_file(ws, r).is_some())
}

pub fn model_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".mdl").unwrap_or(name)
}

/// The name a model shows the player, or its file name.
pub fn model_name(ws: &Workspace, model: &Resolved) -> String {
    let read = || {
        let Location::Found(file) = ws.locate(model) else {
            return None;
        };
        let l = LuaFile::parse(std::fs::read_to_string(file).ok()?).ok()?;
        let d = l.table().get_table("metadata")?.get_table("description")?;
        let name = d.get("name")?.as_text()?.trim().to_string();
        // A key into strings.json is no name.
        let is_key = !name.chars().any(|c| c.is_lowercase()) && name.contains('_');
        (!name.is_empty() && !is_key).then_some(name)
    };
    read().unwrap_or_else(|| model_stem(&model.content_path).replace('_', " "))
}

/// How an entry's files write the path of a model or picture.
pub fn written(at: &Resolved) -> String {
    absolute_form(&at.scope, &at.content_path)
}

/// A menu picture's size on disk (double the size it's shown at).
pub const PICTURE: (u32, u32) = (240, 150);
/// A tab's or filter's picture. The wiki's copies are 24 pixels, doubled.
pub const TAB_PICTURE: (u32, u32) = (48, 48);

fn to_image(i: &Rgba) -> Option<RgbaImage> {
    RgbaImage::from_raw(i.width, i.height, i.pixels.clone())
}

/// `pictures` one above the other, filling a see-through picture of `size`. Side
/// icons keep their sizes relative to each other.
pub fn stack(pictures: &[Rgba], size: (u32, u32)) -> Rgba {
    const EDGE: u32 = 6;
    let mut out = RgbaImage::new(size.0, size.1);
    let imgs: Vec<RgbaImage> = pictures.iter().filter_map(to_image).collect();
    let widest = imgs.iter().map(|i| i.width()).max().unwrap_or(1).max(1);
    let tall: u32 = imgs.iter().map(|i| i.height()).sum::<u32>().max(1);
    let gaps = EDGE * (imgs.len() as u32 + 1);
    let k = ((size.0 - 2 * EDGE) as f32 / widest as f32)
        .min(size.1.saturating_sub(gaps) as f32 / tall as f32);
    let sized: Vec<RgbaImage> = imgs
        .iter()
        .map(|i| {
            let side = |v: u32| ((v as f32 * k).round() as u32).max(1);
            shrink(i, side(i.width()), side(i.height()))
        })
        .collect();
    let used = sized.iter().map(|i| i.height() + EDGE).sum::<u32>();
    let mut y = (size.1 + EDGE).saturating_sub(used) / 2;
    for i in &sized {
        let x = size.0.saturating_sub(i.width()) / 2;
        imageops::overlay(&mut out, i, x as i64, y as i64);
        y += i.height() + EDGE;
    }
    Rgba {
        width: size.0,
        height: size.1,
        pixels: out.into_raw(),
    }
}

/// Resize without the colour of see-through pixels leaking into the edges.
fn shrink(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let mut pre = img.clone();
    for p in pre.pixels_mut() {
        for c in 0..3 {
            p[c] = (p[c] as u32 * p[3] as u32 / 255) as u8;
        }
    }
    let mut out = imageops::resize(&pre, w, h, FilterType::Triangle);
    for p in out.pixels_mut().filter(|p| p[3] > 0) {
        for c in 0..3 {
            p[c] = (p[c] as u32 * 255 / p[3] as u32).min(255) as u8;
        }
    }
    out
}

/// Any picture (`.png`, `.tga`, `.dds`…) made to fit `size`.
pub fn picture_from(file: &Path, size: (u32, u32)) -> Result<Rgba, String> {
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let img = match ext.as_deref() {
        Some("tga" | "dds") => texture::load(file)?.0,
        _ => {
            let i = image::open(file)
                .map_err(|e| format!("{}: {e}", file.display()))?
                .to_rgba8();
            Rgba {
                width: i.width(),
                height: i.height(),
                pixels: i.into_raw(),
            }
        }
    };
    Ok(stack(&[img], size))
}

/// A plain picture for a new tab: four white squares.
pub fn plain_tab_picture() -> Rgba {
    let (w, h) = TAB_PICTURE;
    let img = RgbaImage::from_fn(w, h, |x, y| {
        let on = |v: u32| (8..22).contains(&v) || (26..40).contains(&v);
        image::Rgba([255, 255, 255, if on(x) && on(y) { 255 } else { 0 }])
    });
    Rgba {
        width: w,
        height: h,
        pixels: img.into_raw(),
    }
}

/// Where a new entry for a model belongs: its tab and filter, and whether it
/// stands on tracks.
pub fn guess(ws: &Workspace, model: &Resolved) -> (Place, bool) {
    let carrier = match ws.locate(model) {
        Location::Found(f) => std::fs::read_to_string(f)
            .ok()
            .and_then(|s| LuaFile::parse(s).ok())
            .and_then(|l| {
                let t = l.table().get_table("metadata")?;
                let v = t.get_table("transportVehicle")?;
                Some(v.get_str("carrier").unwrap_or_default().to_uppercase())
            }),
        _ => None,
    };
    let path = model.content_path.to_ascii_lowercase();
    let vehicle = carrier.is_some() || path.starts_with("vehicle/");
    let filter = match carrier.as_deref() {
        Some("RAIL") => "train",
        Some("TRAM") => "tram",
        Some("WATER") => "ship",
        _ => [
            "helicopter",
            "lamp",
            "sign",
            "truck",
            "tram",
            "train",
            "plane",
            "ship",
            "bus",
            "car",
        ]
        .into_iter()
        .find(|w| path.split(['/', '_', '.', '-']).any(|part| part == *w))
        .unwrap_or(""),
    };
    let place = Place {
        tab: if vehicle {
            "landscaping_vehicles"
        } else {
            "landscaping_assets"
        }
        .into(),
        filters: (!filter.is_empty())
            .then(|| filter.to_string())
            .into_iter()
            .collect(),
        order: Some(1000.0),
    };
    (place, matches!(filter, "train" | "tram") && vehicle)
}

/// Every model of this mod, the game and the other mods, in that order.
pub fn find_models(ws: &Workspace) -> Vec<Resolved> {
    let mut out = Vec::new();
    for (scope, root) in ws.roots() {
        if scope != Scope::Current && ws.is_current(&scope) {
            continue;
        }
        let mut here = crate::archive::packed_files(&root, "");
        here.extend(ModFolder::files_in(&root));
        here.retain(|f| f.to_ascii_lowercase().ends_with(".mdl"));
        here.sort();
        here.dedup();
        out.extend(here.into_iter().map(|content_path| Resolved {
            scope: scope.clone(),
            content_path,
        }));
    }
    out
}

/// A changed `mod.json`: its path and new text, if it changed, and what to tell the
/// person.
type NewModJson = (Option<(PathBuf, String)>, Vec<String>);

/// `mod.json` with the mods that an entry's files come from, if it lacks any:
/// its path and new text, and what to tell the person. `models` are the texts of
/// models written along with it.
pub fn with_dependencies(ws: &Workspace, e: &Entry, models: &[&str]) -> Result<NewModJson, String> {
    let ids = e
        .choices
        .iter()
        .flat_map(|c| &c.list)
        .flat_map(|x| [x.model.clone(), x.picture.clone()])
        .chain(
            models
                .iter()
                .flat_map(|t| crate::lua::string_tokens(t).unwrap_or_default())
                .map(|t| t.text)
                .filter(|t| t.contains("::/")),
        )
        .filter_map(|p| match ResPath::parse(&p).ok()?.scope {
            Scope::Mod(id) if !ws.is_current(&Scope::Mod(id.clone())) => Some(id),
            _ => None,
        })
        .collect();
    let mut notes = Default::default();
    let changed = crate::parts::dependencies(ws, &ids, &mut notes)?;
    Ok((
        changed.map(|(path, _, after)| (path, after)),
        notes.into_iter().collect(),
    ))
}

/// What the game would trip over in an entry: `(a model is missing, text)`.
pub fn problems(ws: &Workspace, at: &Resolved, e: &Entry) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    if e.places.is_empty() {
        out.push((false, "it's in no tab, so no menu shows it".to_string()));
    }
    let own = |id: &str| TABS.iter().any(|t| t.1 == id);
    if !e.tabs().all(own) {
        let (tabs, _) = find_tabs(ws);
        for t in e.tabs().filter(|t| !tabs.iter().any(|x| x.id == *t)) {
            // Module menus have tabs of their own.
            if !t.starts_with("modules_") {
                out.push((
                    false,
                    format!("no tab called \"{t}\" is known in the game or your mods"),
                ));
            }
        }
    }
    let lost = |written: &str| {
        target(at, written).is_none_or(|r| {
            matches!(ws.content_root(&r.scope), Ok(root) if root.is_dir())
                && picture_file(ws, &r).is_none()
                && ws.base_file_doubt(&r).is_none()
        })
    };
    if !e.icon.is_empty() && lost(&e.icon) {
        out.push((false, format!("its picture {} isn't there", e.icon)));
    }
    if let Ok(c) = &e.choices {
        for x in &c.list {
            if lost(&x.model) {
                out.push((true, format!("the model {} isn't there", x.model)));
            }
            if !x.picture.is_empty() && lost(&x.picture) {
                out.push((false, format!("the picture {} isn't there", x.picture)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize) -> Entry {
        Entry {
            kind: Kind::Construction,
            name: "Class 99".into(),
            about: "A \"parked\" one".into(),
            icon: "c99.tga".into(),
            places: vec![Place {
                tab: "landscaping_vehicles".into(),
                filters: vec!["train".into()],
                order: Some(1000.0),
            }],
            on_track: Some(true),
            year_from: 0.0,
            year_to: 0.0,
            choices: Ok(Choices {
                label: "Class 99 selection".into(),
                any_number: true,
                list: (0..n)
                    .map(|i| Choice {
                        model: format!("/vehicle/c99_{i}.mdl"),
                        name: format!("Livery {i}"),
                        picture: format!("/vehicle/icons/c99_{i}_icon_small.tga"),
                    })
                    .collect(),
            }),
        }
    }

    #[test]
    fn a_new_entry_reads_back_and_changes_size() {
        let e = entry(3);
        let src = new_con(&e, "c99", "me_c99").unwrap();
        assert_eq!(Entry::parse(&src, Kind::Construction).unwrap().unwrap(), e);
        assert_eq!(e.apply_to(&src).unwrap(), src, "nothing changed");

        // Down to one: no choice is left in the Settings panel.
        let mut one = e.clone();
        one.choices.as_mut().unwrap().list.truncate(1);
        let small = one.apply_to(&src).unwrap();
        assert!(!small.contains("IconButton"), "{small}");
        // And back up again.
        let back = e.apply_to(&small).unwrap();
        assert_eq!(Entry::parse(&back, Kind::Construction).unwrap().unwrap(), e);

        assert!(new_con(&one, "c99", "me_c99").is_ok());

        // A model without a picture turns the buttons into a list of names.
        let mut names = e.clone();
        names.choices.as_mut().unwrap().list[1].picture.clear();
        assert!(names.apply_to(&src).unwrap().contains("ComboBox"));
    }

    const BY_HAND: &str = r#"-- mine
function data()
return {
	type = "ASSET_TRACK",
	description = { name = _("Old"), description = _("D"), icon = "a.tga" }, -- keep
	menuCategory = { categories = { { category = "landscaping_vehicles" } } },
	params = {
		{ key = "rot", values = { "0", "90", "180" } },
		{ key = "l", name = _("Class 99 selection"), uiType = "IconButton", defaultIndex = 2, values = { "a.tga", "b.tga" } },
	},
	updateScript = { fileName = "x.script@updateFn", params = { opts = { trains = { "a.mdl", "b.mdl" } } } },
}
end
"#;

    #[test]
    fn reads_and_changes_entries_written_by_hand() {
        let mut e = Entry::parse(BY_HAND, Kind::Construction).unwrap().unwrap();
        let c = e.choices.clone().unwrap();
        assert_eq!((c.label.as_str(), c.list.len()), ("Class 99 selection", 2));
        assert_eq!(c.list[1].picture, "b.tga");
        e.name = "New".into();
        e.places.push(Place {
            tab: "rail_assets".into(),
            filters: vec![],
            order: None,
        });
        let out = e.apply_to(BY_HAND).unwrap();
        assert!(
            out.contains("-- keep") && out.contains("_(\"New\")"),
            "{out}"
        );
        assert!(out.contains("trains = { \"a.mdl\", \"b.mdl\" }"));
        // The official example asset's name for the type.
        let named = BY_HAND.replace("type = \"ASSET", "constructionType = \"ASSET");
        let mut as_example = Entry::parse(&named, Kind::Construction).unwrap().unwrap();
        let track = as_example.on_track.unwrap();
        as_example.on_track = Some(!track);
        let out = as_example.apply_to(&named).unwrap();
        assert!(!out.contains("\ttype =") && out.contains("constructionType = \"ASSET"));
        // Its script may not cope with a lone model.
        e.choices.as_mut().unwrap().list.pop();
        assert!(e.apply_to(BY_HAND).is_err());
        // Models that only the script knows are left to it.
        let src = BY_HAND.replace("\"b.mdl\"", "other()");
        let e = Entry::parse(&src, Kind::Construction).unwrap().unwrap();
        assert!(e.choices.is_err());
    }

    #[test]
    fn a_tree_is_moved_in_its_model() {
        let src = "function data()\nreturn {\n\tversion = 2,\n\tmetadata = {\n\t\ttree = { },\n\t\tdescription = { name = _(\"Oak\"), },\n\t\tmenuCategory = { categories = { { category = \"landscaping_vegetation\", filterCategories = { \"tree\" }, order = 5, }, }, },\n\t},\n}\nend\n";
        let mut e = Entry::parse(src, Kind::Model).unwrap().unwrap();
        e.places[0].filters.push("bush".into());
        e.year_from = 1900.0;
        let out = e.apply_to(src).unwrap();
        assert!(out.contains("{ \"tree\", \"bush\" }") && out.contains("yearFrom = 1900"));
        assert!(Entry::parse("function data() return { } end", Kind::Model)
            .unwrap()
            .is_none());
    }

    #[test]
    fn finds_tabs_entries_and_their_faults() {
        let d = tempfile::tempdir().unwrap();
        let put = |p: &str, b: &[u8]| {
            let p = d.path().join("content").join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        std::fs::write(
            d.path().join("mod.json"),
            r#"{"modId":"me_x","revision":1}"#,
        )
        .unwrap();
        put(
            "gui/depot.res.lua",
            new_tab(
                "me_x_depot",
                "Depot things",
                Some("LANDSCAPING"),
                9000.0,
                "d.tga",
            )
            .as_bytes(),
        );
        put(
            "gui/f.res.lua",
            new_tab("me_x_f", "Mine", None, 1.0, "f.tga").as_bytes(),
        );
        let mut e = entry(2);
        e.places[0].tab = "me_x_depot".into();
        put(
            "asset/c99.con.lua",
            new_con(&e, "c99", "k").unwrap().as_bytes(),
        );
        put("asset/c99@2x.tga", b"x");
        put("vehicle/c99_0.mdl", b"function data() return { metadata = { description = { name = _(\"Ninety nine\") } } } end");
        put("vehicle/icons/c99_0_icon_small@2x.tga", b"x");
        let ws = Workspace::new(d.path());
        let (tabs, filters) = find_tabs(&ws);
        assert_eq!(tabs.last().unwrap().title(), "Landscaping › Depot things");
        assert_eq!(filters.last().unwrap().id, "me_x_f");
        let found = find_entries(&ws);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].entry.as_ref(), Ok(&e));
        let p = problems(&ws, &found[0].at, &e);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p.iter().any(|(bad, t)| *bad && t.contains("c99_1.mdl")));
        let m = target(&found[0].at, "/vehicle/c99_0.mdl").unwrap();
        assert_eq!(model_name(&ws, &m), "Ninety nine");
        assert_eq!(
            written(&side_icon(&ws, &m).unwrap()),
            "/vehicle/icons/c99_0_icon_small.tga"
        );
    }

    #[test]
    fn stacks_side_icons() {
        let red = Rgba {
            width: 400,
            height: 112,
            pixels: [255, 0, 0, 255].repeat(400 * 112),
        };
        let s = stack(&[red.clone(), red], PICTURE);
        assert_eq!((s.width, s.height), PICTURE);
        let at = |x: u32, y: u32| s.pixels[((y * s.width + x) * 4 + 3) as usize];
        assert_eq!((at(120, 40), at(120, 110)), (255, 255));
        assert_eq!((at(120, 75), at(0, 0)), (0, 0), "a gap between them");
    }
}
