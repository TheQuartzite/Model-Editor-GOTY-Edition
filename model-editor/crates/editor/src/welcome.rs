//! The editor's first start: what the set-up pages ask, and what they change.
//! The animation and layout are in the shared `blueprint::welcome`.

use std::path::{Path, PathBuf};

use blueprint::art::{Drawing, Pictogram};
use blueprint::tour::Stop;
use blueprint::welcome::{self as pages, Brand, Event, Mark, Page, Welcome};
use eframe::egui::{self, RichText};

use crate::commands::Cmd;
use crate::config::Config;
use crate::{art_app, desktop, theme};

const PAGES: &[Page] = &[
    Page {
        name: "Folders",
        icon: Pictogram::Folder,
    },
    Page {
        name: "Art app",
        icon: Pictogram::Brush,
    },
    Page {
        name: "Tour",
        icon: Pictogram::Pointer,
    },
];

#[derive(Clone, Copy, PartialEq)]
enum ArtApp {
    Malen,
    Other,
    None,
}

/// The tour: one stop per part of the window, marked where it is drawn.
pub const TOUR: &[Stop] = &[
    Stop {
        part: "mods",
        title: "Mods",
        text: "Lists the mods in the staging area, mods folders, Mod Hub, game and DLC. Click a mod to list its models, then a model to open it. An open model shows its materials and meshes here.",
    },
    Stop {
        part: "preview",
        title: "3D preview",
        text: "Shows the open model with its textures. Drag to turn, right-drag to move, scroll to zoom, double-click to frame the model.",
    },
    Stop {
        part: "details",
        title: "Material details",
        text: "Appears here when you click a material. Lists its textures. Click a texture to swap it for another file. Ctrl+E opens it in the art app.",
    },
    Stop {
        part: "wizard",
        title: "Livery Wizard",
        text: "Creates a new livery of the open vehicle: tick what to repaint and name it. Writes the .mdl, .mtl and mod.json files, and copies the textures into the mod to paint over.",
    },
    Stop {
        part: "validate",
        title: "Validate",
        text: "Checks the open mod for missing files, wrong paths and invalid values.",
    },
    Stop {
        part: "problems",
        title: "Problems",
        text: "Lists what Validate found: errors, warnings and notes, each with its file.",
    },
    Stop {
        part: "screenshot",
        title: "Screenshot",
        text: "Makes the open vehicle's in-game icons: store picture, small icon, list icon and their recolour masks.",
    },
    Stop {
        part: "menus",
        title: "Menus",
        text: "File: open, copy and rename models, and copy mods from the Mod Hub. Tools: repaint a vehicle, change its parts, and name, check and export the mod. Help: Settings, what changed in each version, and this tour.",
    },
    Stop {
        part: "find",
        title: "Find a command",
        text: "Searches every command by name and shows its shortcut.",
    },
];

/// What the pages collect. Nothing is saved until the last page.
struct Form {
    /// Folders the editor found by itself, and the ones picked by hand.
    auto: Config,
    manual: Config,
    /// "I know what I'm doing".
    by_hand: bool,
    art_app: ArtApp,
    /// The command that starts Malen.org, if it was found.
    malen: Option<String>,
    other_app: String,
    add_to_menu: bool,
}

impl Form {
    fn new(cfg: &Config) -> Self {
        let mut auto = cfg.clone();
        auto.look_for_folders();
        let malen = art_app::find_malen();
        let current = cfg.art_app.trim();
        let art_app = match &malen {
            Some(m) if current.is_empty() || current == m => ArtApp::Malen,
            _ if !current.is_empty() => ArtApp::Other,
            _ => ArtApp::None,
        };
        Form {
            manual: auto.clone(),
            auto,
            by_hand: false,
            other_app: if art_app == ArtApp::Other {
                current.to_string()
            } else {
                String::new()
            },
            art_app,
            malen,
            add_to_menu: true,
        }
    }

    fn result(&self) -> Config {
        let mut cfg = if self.by_hand {
            self.manual.clone()
        } else {
            self.auto.clone()
        };
        cfg.art_app = match self.art_app {
            ArtApp::Malen => self.malen.clone().unwrap_or_default(),
            ArtApp::Other => self.other_app.trim().to_string(),
            ArtApp::None => String::new(),
        };
        cfg
    }
}

/// How the first start ended.
pub enum Outcome {
    Skipped,
    Finished { cfg: Box<Config>, add_to_menu: bool },
}

pub struct FirstStart {
    welcome: Welcome,
    form: Form,
    /// What to do once the app shows, picked on the last page.
    pub then: Option<Cmd>,
    /// Show the tour once the app shows.
    pub tour: bool,
}

impl FirstStart {
    pub fn new(cfg: &Config) -> Self {
        FirstStart {
            welcome: Welcome::new(Brand {
                name: "Modular Creation Engine",
                tagline: "MCE: model editor for Transport Fever 3",
                version: env!("CARGO_PKG_VERSION"),
                art: Drawing::train(),
                pages: PAGES,
            }),
            form: Form::new(cfg),
            then: None,
            tour: false,
        }
    }

    pub fn covers_app(&self) -> bool {
        self.welcome.covers_app()
    }

    pub fn is_done(&self) -> bool {
        self.welcome.is_done()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, menu: &desktop::MenuEntry) -> Option<Outcome> {
        let form = &mut self.form;
        let leaving = self.welcome.is_leaving();
        let mut picked = None;
        let event = self.welcome.show(ui, |ui, page| match page {
            0 => folders_page(ui, form),
            1 => art_page(ui, form),
            _ => start_page(ui, form, menu, &mut picked),
        });
        let finished = matches!(event, Event::Finish | Event::Tour) || picked.is_some();
        if leaving || (!finished && event != Event::Skip) {
            return None;
        }
        self.welcome.leave();
        self.then = picked;
        self.tour = event == Event::Tour;
        if !finished {
            return Some(Outcome::Skipped);
        }
        Some(Outcome::Finished {
            cfg: Box::new(self.form.result()),
            add_to_menu: self.form.add_to_menu && *menu == desktop::MenuEntry::Missing,
        })
    }
}

fn join(dirs: &[PathBuf]) -> String {
    let v: Vec<_> = dirs.iter().map(|d| d.display().to_string()).collect();
    v.join("\n")
}

fn is_game(d: &Path) -> bool {
    d.join("base/content").is_dir()
}

fn folders_page(ui: &mut egui::Ui, form: &mut Form) {
    let intro = if form.by_hand {
        "Manual: select each folder. They can be changed later in Settings."
    } else {
        "Auto: the editor searches for these folders."
    };
    pages::heading(ui, "Folders", intro);
    if form.by_hand {
        manual_folders(ui, &mut form.manual);
    } else {
        auto_folders(ui, &mut form.auto);
    }
    ui.add_space(14.0);
    if theme::switch(ui, &mut form.by_hand, "I know what I'm doing").changed() && form.by_hand {
        // Start from whatever was found.
        form.manual = form.auto.clone();
    }
    if !form.by_hand {
        ui.label(RichText::new("Switches to manual folder selection.").color(theme::p().muted));
    }
}

fn auto_folders(ui: &mut egui::Ui, cfg: &mut Config) {
    match cfg.staging_area() {
        Some(d) => pages::check(ui, Mark::Found, "Staging area", &d.display().to_string()),
        None => pages::check(
            ui,
            Mark::Missing,
            "Staging area",
            "Not found. New liveries are written here. Turn on the switch below to select it.",
        ),
    }
    if cfg.hub_dirs.is_empty() {
        pages::check(
            ui,
            Mark::Optional,
            "mod.io mods",
            "Not found. The game creates it when you subscribe to a mod in the Mod Hub.",
        );
    } else {
        pages::check(ui, Mark::Found, "mod.io mods", &join(&cfg.hub_dirs));
    }
    match &cfg.game_dir {
        Some(d) if is_game(d) => pages::check(
            ui,
            Mark::Found,
            "Transport Fever 3",
            &d.display().to_string(),
        ),
        _ => pages::check(
            ui,
            Mark::Missing,
            "Transport Fever 3",
            "Not found. Turn on the switch below to select the game folder.",
        ),
    }
    if theme::button(ui, "Look again").clicked() {
        cfg.look_for_folders();
    }
}

fn manual_folders(ui: &mut egui::Ui, cfg: &mut Config) {
    let staging = cfg.staging_dir.clone().or_else(|| cfg.staging_area());
    let warn = staging
        .as_ref()
        .filter(|d| cfg.protected_dirs().iter().any(|p| d.starts_with(p)))
        .map(|_| {
            "That's inside the game or mod.io folder, which the editor never writes to. Select another."
        });
    let shown = staging.map(|d| d.display().to_string());
    if let Some(d) = folder_row(
        ui,
        "Staging area",
        "New liveries are written here.",
        shown,
        warn,
    ) {
        cfg.staging_dir = Some(d);
    }

    let shown = Some(join(&cfg.hub_dirs)).filter(|s| !s.is_empty());
    let what = "The game installs Mod Hub mods here. The editor only reads it.";
    if let Some(d) = folder_row(ui, "mod.io mod install folder", what, shown, None) {
        cfg.hub_dirs = vec![mods_inside(d)];
    }

    let warn = cfg
        .game_dir
        .as_ref()
        .filter(|d| !is_game(d))
        .map(|_| "That doesn't look like the game: it has no base/content folder.");
    let shown = cfg.game_dir.as_ref().map(|d| d.display().to_string());
    let what = "The game folder in steamapps/common. The editor only reads it.";
    if let Some(d) = folder_row(ui, "Transport Fever 3", what, shown, warn) {
        // Its own mods folder comes along, as it does when the game is found by itself.
        let mods = d.join("mods");
        if mods.is_dir() && !cfg.mods_dirs.contains(&mods) {
            cfg.mods_dirs.push(mods);
        }
        cfg.game_dir = Some(d);
    }
}

/// mod.io keeps mods in `<game id>/mods`; picking the folder above works too.
fn mods_inside(d: PathBuf) -> PathBuf {
    let mods = d.join("mods");
    if mods.is_dir() {
        mods
    } else {
        d
    }
}

/// One folder to select by hand. Returns the one picked.
fn folder_row(
    ui: &mut egui::Ui,
    name: &str,
    what: &str,
    path: Option<String>,
    warn: Option<&str>,
) -> Option<PathBuf> {
    let mut picked = None;
    ui.push_id(name, |ui| {
        theme::section_label(ui, name);
        ui.label(what);
        ui.horizontal_wrapped(|ui| {
            let text = if path.is_some() {
                "Change…"
            } else {
                "Select…"
            };
            if theme::button(ui, text).clicked() {
                picked = rfd::FileDialog::new().set_title(name).pick_folder();
            }
            let col = if path.is_some() {
                theme::p().info
            } else {
                theme::p().muted
            };
            let path = path.unwrap_or_else(|| "not set".into());
            ui.label(RichText::new(path).monospace().size(11.5).color(col));
        });
        if let Some(w) = warn {
            ui.colored_label(theme::p().warn, w);
        }
        ui.add_space(12.0);
    });
    picked
}

fn art_page(ui: &mut egui::Ui, form: &mut Form) {
    pages::heading(
        ui,
        "Art app",
        "Ctrl+E opens the selected texture in this app. The 3D preview reloads when the file is saved.",
    );
    ui.radio_value(&mut form.art_app, ArtApp::Malen, "Malen.org");
    ui.indent("malen", |ui| match &form.malen {
        Some(cmd) => {
            pages::check(ui, Mark::Found, "Installed", cmd);
        }
        None => {
            pages::check(
                ui,
                Mark::Optional,
                "Not found on this computer",
                "Malen.org is a separate image editor that opens DDS and TGA. Select it if it is on this computer, or download it.",
            );
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, "Select Malen.org…").clicked() {
                    if let Some(cmd) = pick_program() {
                        form.malen = Some(cmd);
                        form.art_app = ArtApp::Malen;
                    }
                }
                if theme::button(ui, "Download page").clicked() {
                    art_app::open_download_page();
                }
                if theme::button(ui, "Look again").clicked() {
                    form.malen = art_app::find_malen();
                    if form.malen.is_some() {
                        form.art_app = ArtApp::Malen;
                    }
                }
            });
        }
    });
    ui.add_space(8.0);
    ui.radio_value(&mut form.art_app, ArtApp::Other, "Another art app");
    ui.indent("other", |ui| {
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut form.other_app)
                    .desired_width(260.0)
                    .hint_text(if cfg!(windows) {
                        "a program"
                    } else {
                        "e.g. flatpak run org.gimp.GIMP"
                    }),
            );
            if edit.changed() {
                form.art_app = ArtApp::Other;
            }
            if theme::button(ui, "Select…").clicked() {
                if let Some(cmd) = pick_program() {
                    form.other_app = cmd;
                    form.art_app = ArtApp::Other;
                }
            }
        });
    });
    ui.add_space(8.0);
    ui.radio_value(&mut form.art_app, ArtApp::None, "Not now");
}

fn pick_program() -> Option<String> {
    let mut pick = rfd::FileDialog::new();
    if cfg!(windows) {
        pick = pick.add_filter("Programs", &["exe"]);
    }
    pick.pick_file().map(|f| f.display().to_string())
}

fn start_page(
    ui: &mut egui::Ui,
    form: &mut Form,
    menu: &desktop::MenuEntry,
    picked: &mut Option<Cmd>,
) {
    pages::heading(
        ui,
        "Tour",
        "Points at each part of the window and says what it does.",
    );
    theme::section_label(ui, "Or start with");
    for (cmd, title, detail) in [
        (
            Cmd::LiveryWizard,
            "Repaint a vehicle",
            "Opens the Livery Wizard.",
        ),
        (
            Cmd::NewMod,
            "Start a new mod",
            "Makes an empty mod to fill with the other tools.",
        ),
        (
            Cmd::OpenMod,
            "Open a mod",
            "Opens a mod folder and lists its models.",
        ),
        (
            Cmd::ModHub,
            "Copy a mod from the Mod Hub",
            "Copies a subscribed mod to a folder where it can be edited.",
        ),
    ] {
        let keys = cmd.shortcut_text(&form.auto.keybindings);
        if pages::card(ui, title, detail, &keys).clicked() {
            *picked = Some(cmd);
        }
    }
    if *menu == desktop::MenuEntry::Missing {
        ui.add_space(8.0);
        ui.checkbox(
            &mut form.add_to_menu,
            "Add Modular Creation Engine to the app menu",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_picked_by_hand_only_count_while_the_switch_is_on() {
        let auto = Config {
            staging_dir: Some("/found/staging_area".into()),
            ..Default::default()
        };
        let mut form = Form {
            manual: Config {
                staging_dir: Some("/mine".into()),
                ..auto.clone()
            },
            auto,
            by_hand: true,
            art_app: ArtApp::Malen,
            malen: Some("flatpak run malen".into()),
            other_app: "gimp".into(),
            add_to_menu: true,
        };
        assert_eq!(form.result().staging_dir, Some("/mine".into()));
        assert_eq!(form.result().art_app, "flatpak run malen");
        form.by_hand = false;
        form.art_app = ArtApp::Other;
        assert_eq!(
            form.result().staging_dir,
            Some("/found/staging_area".into())
        );
        assert_eq!(form.result().art_app, "gimp");
        form.art_app = ArtApp::None;
        assert_eq!(form.result().art_app, "");
    }

    #[test]
    fn the_folder_above_modio_mods_works_too() {
        let t = tempfile::tempdir().unwrap();
        let mods = t.path().join("10640/mods");
        std::fs::create_dir_all(&mods).unwrap();
        assert_eq!(mods_inside(t.path().join("10640")), mods);
        assert_eq!(mods_inside(mods.clone()), mods);
    }
}
