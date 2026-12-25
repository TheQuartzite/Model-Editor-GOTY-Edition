//! Malen's first start: what the pages show, and what they start.
//! The animation and layout are in the shared `blueprint::welcome`.

use blueprint as theme;
use blueprint::art::{Drawing, Pictogram};
use blueprint::tour::Stop;
use blueprint::welcome::{self as pages, Brand, Event, Mark, Page, Welcome};
use eframe::egui::{self, RichText};

use crate::desktop::MenuEntry;
use crate::mods::EditorConfig;

const PAGES: &[Page] = &[
    Page {
        name: "Folders",
        icon: Pictogram::Folder,
    },
    Page {
        name: "Shortcuts",
        icon: Pictogram::Keys,
    },
    Page {
        name: "Tour",
        icon: Pictogram::Pointer,
    },
];

/// The tour: one stop per part of the window, marked where it is drawn.
pub const TOUR: &[Stop] = &[
    Stop {
        part: "mods",
        title: "Mods list",
        text: "Lists the same mods as Modular Creation Engine. Click a mod to list its textures. Click a texture to open it.",
    },
    Stop {
        part: "tools",
        title: "Tools",
        text: "Selection, move, zoom, fill, gradient, paint, erase, colour picker, shapes and text. Hover a tool for its name and key. The two squares are the primary and secondary colour.",
    },
    Stop {
        part: "options",
        title: "Tool options",
        text: "Settings of the selected tool, such as brush size and hardness.",
    },
    Stop {
        part: "canvas",
        title: "Canvas",
        text: "Shows the open image. Ctrl+scroll zooms, middle-drag moves the view. Dropping a file here opens it in a new tab.",
    },
    Stop {
        part: "panels",
        title: "Layers, History, Colors",
        text: "Layers: add, reorder, hide, and set opacity and blend mode. History: click a step to go back to it. Colors: pick the colours or type a hex value.",
    },
    Stop {
        part: "wrapped",
        title: "Wrapped View",
        text: "Shows the open texture on its 3D model. Updates while you paint.",
    },
    Stop {
        part: "menus",
        title: "Menus",
        text: "Image: resize, crop, rotate and flip. Layers › Channels: copy, swap, invert or fill single channels. Adjustments: levels, hue/saturation, brightness/contrast. Help: this tour.",
    },
    Stop {
        part: "status",
        title: "Status bar",
        text: "With an image open: its size, the zoom, and which channels are shown. Press A to show only alpha and paint on it.",
    },
];

/// What to do once the app shows, picked on the last page.
#[derive(Clone, Copy, PartialEq)]
pub enum Then {
    NewImage,
    Open,
}

/// How the first start ended.
pub enum Outcome {
    Skipped,
    Finished { mods_open: bool, add_to_menu: bool },
}

pub struct FirstStart {
    welcome: Welcome,
    /// The folders found, as the Mods list will use them.
    folders: EditorConfig,
    mods_open: bool,
    add_to_menu: bool,
    pub then: Option<Then>,
    /// Show the tour once the app shows.
    pub tour: bool,
}

impl FirstStart {
    pub fn new(folders: EditorConfig, mods_open: bool) -> Self {
        FirstStart {
            welcome: Welcome::new(Brand {
                name: "Malen.org",
                tagline: "Image editor for Transport Fever 3 textures",
                version: env!("CARGO_PKG_VERSION"),
                art: Drawing::palette(),
                pages: PAGES,
            }),
            folders,
            mods_open,
            add_to_menu: true,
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

    /// Open onto the app now, e.g. because a file was dropped on the window.
    pub fn leave(&mut self) {
        self.welcome.leave();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, menu: &MenuEntry) -> Option<Outcome> {
        let (folders, mods_open, add_to_menu) =
            (&self.folders, &mut self.mods_open, &mut self.add_to_menu);
        let leaving = self.welcome.is_leaving();
        let mut picked = None;
        let event = self.welcome.show(ui, |ui, page| match page {
            0 => textures_page(ui, folders, mods_open),
            1 => keys_page(ui),
            _ => start_page(ui, menu, add_to_menu, &mut picked),
        });
        let finished = matches!(event, Event::Finish | Event::Tour) || picked.is_some();
        if leaving || (!finished && event != Event::Skip) {
            return None;
        }
        self.welcome.leave();
        self.then = picked;
        self.tour = event == Event::Tour;
        Some(if finished {
            Outcome::Finished {
                mods_open: self.mods_open,
                add_to_menu: self.add_to_menu && *menu == MenuEntry::Missing,
            }
        } else {
            Outcome::Skipped
        })
    }
}

fn textures_page(ui: &mut egui::Ui, folders: &EditorConfig, mods_open: &mut bool) {
    pages::heading(
        ui,
        "Folders",
        "The Mods list shows the mods in these folders.",
    );
    let one = |d: Option<std::path::PathBuf>| d.into_iter().collect::<Vec<_>>();
    for (what, dirs) in [
        ("Staging area", one(folders.staging_area())),
        ("Mods folders", folders.mods_dirs.clone()),
        ("Mod Hub mods", folders.hub_dirs.clone()),
        ("Transport Fever 3", one(folders.game_dir.clone())),
    ] {
        let mark = if dirs.is_empty() {
            Mark::Optional
        } else {
            Mark::Found
        };
        let paths: Vec<_> = dirs.iter().map(|d| d.display().to_string()).collect();
        pages::check(ui, mark, what, &paths.join("\n"));
    }
    ui.label(
        RichText::new("They are set in Modular Creation Engine, under Settings.").color(theme::p().muted),
    );
    ui.add_space(10.0);
    ui.checkbox(mods_open, "Show the Mods list");
}

fn keys_page(ui: &mut egui::Ui) {
    pages::heading(
        ui,
        "Shortcuts",
        "Tool keys are the same as in Paint.NET where the tool exists there.",
    );
    egui::Grid::new("welcome-keys")
        .num_columns(2)
        .spacing([24.0, 9.0])
        .show(ui, |ui| {
            for (keys, what) in [
                ("B  E  F  G", "Paintbrush, Eraser, Paint Bucket, Gradient"),
                (
                    "S  M",
                    "Selection and move tools. Press again for the next one",
                ),
                ("O  T", "Shapes and Text"),
                ("Ctrl+Shift+W", "Show or hide the Wrapped View"),
                ("Ctrl+Shift+M", "Show or hide the Mods list"),
                ("Ctrl+S", "Save. The default format for new images is DDS"),
            ] {
                ui.label(RichText::new(keys).monospace().color(theme::p().accent));
                ui.label(what);
                ui.end_row();
            }
        });
    ui.add_space(14.0);
    ui.label(RichText::new("Help › Keyboard Shortcuts has the full list.").color(theme::p().muted));
}

fn start_page(
    ui: &mut egui::Ui,
    menu: &MenuEntry,
    add_to_menu: &mut bool,
    picked: &mut Option<Then>,
) {
    pages::heading(
        ui,
        "Tour",
        "Points at each part of the window and says what it does.",
    );
    theme::section_label(ui, "Or start with");
    for (then, title, detail, keys) in [
        (
            Then::Open,
            "Open a texture",
            "DDS, TGA, PNG, JPG, BMP or ORA.",
            "Ctrl+O",
        ),
        (
            Then::NewImage,
            "New image",
            "Set the size and background.",
            "Ctrl+N",
        ),
    ] {
        if pages::card(ui, title, detail, keys).clicked() {
            *picked = Some(then);
        }
    }
    if *menu == MenuEntry::Missing {
        ui.add_space(8.0);
        ui.checkbox(add_to_menu, "Add Malen.org to the app menu");
    }
}
