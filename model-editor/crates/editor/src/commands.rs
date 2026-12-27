//! Every action the editor can take, with its name, menu and shortcut. The Ctrl+K
//! command menu searches this list, and shortcuts can be changed in Settings.

use std::collections::BTreeMap;

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

use crate::tool_icons::ToolIcon;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    CommandMenu,
    NewMod,
    OpenModel,
    OpenMod,
    FindModel,
    CopyFile,
    RenameFile,
    ImportFbx,
    PortMod,
    ModHub,
    StagingAreas,
    LiveryWizard,
    Dependencies,
    ExportMod,
    Validate,
    MakeIcons,
    PanWell,
    Tilt,
    Pantographs,
    Places,
    Lights,
    Decals,
    Parts,
    Splice,
    Materials,
    ModelDetails,
    SoundSets,
    AssetMenus,
    ModDetails,
    ToggleProblems,
    OpenInArtApp,
    Settings,
    OpenCrashLogs,
    ReportBug,
    Changes,
    Welcome,
    Tour,
    Quit,
}

impl Cmd {
    pub const ALL: &'static [Cmd] = &[
        Cmd::CommandMenu,
        Cmd::NewMod,
        Cmd::OpenModel,
        Cmd::OpenMod,
        Cmd::FindModel,
        Cmd::CopyFile,
        Cmd::RenameFile,
        Cmd::ImportFbx,
        Cmd::PortMod,
        Cmd::ModHub,
        Cmd::StagingAreas,
        Cmd::LiveryWizard,
        Cmd::Dependencies,
        Cmd::ExportMod,
        Cmd::Validate,
        Cmd::MakeIcons,
        Cmd::PanWell,
        Cmd::Tilt,
        Cmd::Pantographs,
        Cmd::Places,
        Cmd::Lights,
        Cmd::ModelDetails,
        Cmd::SoundSets,
        Cmd::AssetMenus,
        Cmd::Decals,
        Cmd::Parts,
        Cmd::Splice,
        Cmd::Materials,
        Cmd::ModDetails,
        Cmd::ToggleProblems,
        Cmd::OpenInArtApp,
        Cmd::Settings,
        Cmd::OpenCrashLogs,
        Cmd::ReportBug,
        Cmd::Changes,
        Cmd::Welcome,
        Cmd::Tour,
        Cmd::Quit,
    ];

    /// Stable id used in the config file.
    pub fn id(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "command_menu",
            Cmd::NewMod => "new_mod",
            Cmd::OpenModel => "open_model",
            Cmd::OpenMod => "open_mod",
            Cmd::FindModel => "find_model",
            Cmd::CopyFile => "copy_file",
            Cmd::RenameFile => "rename_file",
            Cmd::ImportFbx => "import_fbx",
            Cmd::PortMod => "port_mod",
            Cmd::ModHub => "mod_hub",
            Cmd::StagingAreas => "staging_areas",
            Cmd::LiveryWizard => "livery_wizard",
            Cmd::Dependencies => "dependencies",
            Cmd::ExportMod => "export_mod",
            Cmd::Validate => "validate",
            Cmd::MakeIcons => "make_icons",
            Cmd::PanWell => "pan_well",
            Cmd::Tilt => "tilt",
            Cmd::Pantographs => "pantographs",
            Cmd::Places => "places",
            Cmd::Lights => "lights",
            Cmd::Decals => "decals",
            Cmd::Parts => "parts",
            Cmd::Splice => "splice",
            Cmd::Materials => "materials",
            Cmd::ModelDetails => "model_details",
            Cmd::SoundSets => "sound_sets",
            Cmd::AssetMenus => "asset_menus",
            Cmd::ModDetails => "mod_details",
            Cmd::ToggleProblems => "toggle_problems",
            Cmd::OpenInArtApp => "open_in_art_app",
            Cmd::Settings => "settings",
            Cmd::OpenCrashLogs => "open_crash_logs",
            Cmd::ReportBug => "report_bug",
            Cmd::Changes => "changes",
            Cmd::Welcome => "welcome",
            Cmd::Tour => "tour",
            Cmd::Quit => "quit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "Command menu",
            Cmd::NewMod => "New mod…",
            Cmd::OpenModel => "Open model…",
            Cmd::OpenMod => "Open mod folder…",
            Cmd::FindModel => "Find a model",
            Cmd::CopyFile => "Copy file…",
            Cmd::RenameFile => "Rename file…",
            Cmd::ImportFbx => "Import FBX…",
            Cmd::PortMod => "Port a mod…",
            Cmd::ModHub => "Mod Hub mods…",
            Cmd::StagingAreas => "Staging areas…",
            Cmd::LiveryWizard => "Livery Wizard…",
            Cmd::Dependencies => "Dependencies…",
            Cmd::ExportMod => "Export mod…",
            Cmd::Validate => "Validate",
            Cmd::MakeIcons => "Icon Maker…",
            Cmd::PanWell => "Recess Cutter…",
            Cmd::Tilt => "Tilt…",
            Cmd::Pantographs => "Pantographs…",
            Cmd::Places => "Labels and seats…",
            Cmd::Lights => "Lights…",
            Cmd::Decals => "Decals…",
            Cmd::Parts => "Add or remove parts…",
            Cmd::Splice => "Model Splicer…",
            Cmd::Materials => "Materials…",
            Cmd::ModelDetails => "Model details…",
            Cmd::SoundSets => "Sound sets…",
            Cmd::AssetMenus => "Asset menus…",
            Cmd::ModDetails => "Mod details…",
            Cmd::ToggleProblems => "Problems list",
            Cmd::OpenInArtApp => "Open in art app",
            Cmd::Settings => "Settings…",
            Cmd::OpenCrashLogs => "Crash logs",
            Cmd::ReportBug => "Report a bug…",
            Cmd::Changes => "Changes by tool…",
            Cmd::Welcome => "First-start setup…",
            Cmd::Tour => "Tour of the window",
            Cmd::Quit => "Quit",
        }
    }

    /// What else someone may type in the command menu to find it, now that the
    /// names are short.
    fn also(self) -> &'static str {
        match self {
            Cmd::NewMod => "create make start an empty mod of my own",
            Cmd::LiveryWizard => "repaint copy a vehicle from the base game new livery",
            Cmd::Decals => {
                "put images on the model nameplate plaque badge insignia raised letters text"
            }
            Cmd::OpenInArtApp => "paint selected texture malen",
            Cmd::Splice => "cut copy and paste a piece clipboard split shorten coach delete gangway coupler lengthen cab wall bulkhead close hole",
            Cmd::Parts => "add a pantograph headlights taillights",
            Cmd::Materials => "change material type new mtl glass emissive",
            Cmd::PanWell => "cut a pan well into the roof",
            Cmd::Tilt => "tilting train lean into curves",
            Cmd::Lights => "headlight taillight marker lamp beam halogen led matrix interior saloon cab brightness emissive",
            Cmd::Pantographs => "raise lower fold overhead wire catenary animation",
            Cmd::Places => "line number destination text driver crew passengers entry points entrances doors rows",
            Cmd::MakeIcons => "in-game store list icons screenshot",
            Cmd::ModelDetails => "name years power capacity particles",
            Cmd::SoundSets => "engine horn doors audio wav",
            Cmd::AssetMenus => {
                "placeable vehicles lamps landscaping build menu tab category con.lua"
            }
            Cmd::ModDetails => "edit name description creators",
            Cmd::Dependencies => "mods this mod needs",
            Cmd::Validate => "check the mod for problems",
            Cmd::ExportMod => "without dependency files",
            Cmd::CopyFile => "duplicate model selected material",
            Cmd::RenameFile => "model selected material",
            Cmd::ImportFbx => "blender 3d model mesh new vehicle convert msh",
            Cmd::PortMod => "convert import tpf1 tpf2 transport fever 2 old train tram bus truck plane ship zip",
            Cmd::ModHub => "mod.io",
            Cmd::StagingAreas => "sync update copy mods to the game",
            Cmd::ToggleProblems => "show hide problems",
            Cmd::OpenCrashLogs => "open crash logs folder",
            Cmd::ReportBug => "issue ticket idea feedback github",
            Cmd::Changes => "changelog what's new history versions",
            _ => "",
        }
    }

    /// How well it matches what was typed (lower is better), or None.
    pub fn score(self, query: &str) -> Option<usize> {
        let by_name = fuzzy_score(query, self.label());
        let by_use = self
            .also()
            .find(&query.trim().to_lowercase())
            .map(|i| 50 + i);
        by_name.into_iter().chain(by_use).min()
    }

    /// What it does, for the panel beside the menus.
    pub fn about(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "Type part of a command's name to find it and run it.",
            Cmd::NewMod => "Start an empty mod of your own, to fill with the other tools.",
            Cmd::OpenModel => "Open an .mdl file, and the mod it belongs to.",
            Cmd::OpenMod => "Open a whole mod and list its models.",
            Cmd::FindModel => "Search the models of the open mod by name.",
            Cmd::CopyFile => "Copy the selected material, or the open model if none is selected.",
            Cmd::RenameFile => {
                "Rename the selected material, or the open model, and correct every path to it."
            }
            Cmd::ImportFbx => {
                "Turn an .fbx from Blender into a new model, or parts of the open one."
            }
            Cmd::PortMod => "Turn the vehicles of a TPF1 or TPF2 mod into a new TPF3 mod.",
            Cmd::ModHub => "List the mods installed from mod.io, to open or copy.",
            Cmd::StagingAreas => {
                "Compare your staging area with the game's, and update either one."
            }
            Cmd::LiveryWizard => {
                "Copy a vehicle into a mod of yours, with its textures ready to repaint."
            }
            Cmd::Dependencies => "List the other mods this mod needs.",
            Cmd::ExportMod => "Save a copy of the mod without other mods' files.",
            Cmd::Validate => "Check the mod for problems.",
            Cmd::MakeIcons => "Make the vehicle's store picture and list icons.",
            Cmd::Materials => "Change a material's type, textures and settings, or make a new one.",
            Cmd::PanWell => "Cut a box-shaped recess into the roof.",
            Cmd::Tilt => "Make a train's body lean into curves.",
            Cmd::Pantographs => {
                "Make a pantograph rise to the overhead wire and fold away without one."
            }
            Cmd::Places => {
                "Place text, drivers, passengers and the ways in and out in the 3D view."
            }
            Cmd::Lights => "Add lights, change the ones it has, and light the cab and saloon.",
            Cmd::Decals => {
                "Put an image on the model's surface, or a nameplate or badge with depth."
            }
            Cmd::Splice => "Cut, copy, delete and paste pieces of a model, or shorten a vehicle.",
            Cmd::Parts => "Take parts off, or add parts and pantographs from other models.",
            Cmd::ModelDetails => {
                "Edit the model's name, years, particles and every other value in its file."
            }
            Cmd::SoundSets => "Change what vehicles sound like, or make a sound set of your own.",
            Cmd::AssetMenus => {
                "Put vehicles, lamps and other models in the menus of things to place."
            }
            Cmd::ModDetails => "Edit the mod's name, description and creators.",
            Cmd::ToggleProblems => "Show or hide the list of problems below the 3D view.",
            Cmd::OpenInArtApp => "Open the selected texture in your art app.",
            Cmd::Settings => "Set the folders, shortcuts, animations and Discord.",
            Cmd::OpenCrashLogs => "Open the folder where the editor saves its crash logs.",
            Cmd::ReportBug => {
                "Write a bug report or an idea, and post it on the editor's GitHub page."
            }
            Cmd::Changes => "See what changed in each tool, version by version.",
            Cmd::Welcome => "Go through the questions of the first start again.",
            Cmd::Tour => "Point out each part of the window in turn.",
            Cmd::Quit => "Close the editor.",
        }
    }

    /// The picture beside its name.
    pub fn icon(self) -> ToolIcon {
        match self {
            Cmd::LiveryWizard => ToolIcon::Roller,
            Cmd::Decals => ToolIcon::Sticker,
            Cmd::OpenInArtApp => ToolIcon::Brush,
            Cmd::Parts => ToolIcon::Puzzle,
            Cmd::Splice => ToolIcon::Scissors,
            Cmd::Materials => ToolIcon::Ball,
            Cmd::PanWell => ToolIcon::Well,
            Cmd::Tilt => ToolIcon::Tilt,
            Cmd::Pantographs => ToolIcon::Pantograph,
            Cmd::Places => ToolIcon::Seat,
            Cmd::Lights => ToolIcon::Lamp,
            Cmd::MakeIcons => ToolIcon::Camera,
            Cmd::ModelDetails => ToolIcon::Vehicle,
            Cmd::SoundSets => ToolIcon::Speaker,
            Cmd::AssetMenus => ToolIcon::Shelf,
            Cmd::ModDetails => ToolIcon::Page,
            Cmd::Dependencies => ToolIcon::Linked,
            Cmd::Validate => ToolIcon::Tick,
            Cmd::ExportMod => ToolIcon::Export,
            Cmd::Settings => ToolIcon::Sliders,
            Cmd::CommandMenu => ToolIcon::Prompt,
            Cmd::NewMod => ToolIcon::NewFolder,
            Cmd::OpenModel => ToolIcon::Cube,
            Cmd::OpenMod => ToolIcon::Folder,
            Cmd::FindModel => ToolIcon::Magnifier,
            Cmd::CopyFile => ToolIcon::Copies,
            Cmd::RenameFile => ToolIcon::TextBox,
            Cmd::ImportFbx => ToolIcon::Import,
            Cmd::PortMod => ToolIcon::Crate,
            Cmd::ModHub => ToolIcon::Download,
            Cmd::StagingAreas => ToolIcon::Swap,
            Cmd::ToggleProblems => ToolIcon::Warning,
            Cmd::OpenCrashLogs => ToolIcon::Fault,
            Cmd::ReportBug => ToolIcon::Bug,
            Cmd::Changes => ToolIcon::Timeline,
            Cmd::Welcome => ToolIcon::Flag,
            Cmd::Tour => ToolIcon::Compass,
            Cmd::Quit => ToolIcon::Door,
        }
    }

    /// The File menu, group by group. Recent files go after the second.
    pub const FILE: &'static [&'static [Cmd]] = &[
        &[
            Cmd::NewMod,
            Cmd::OpenModel,
            Cmd::OpenMod,
            Cmd::FindModel,
            Cmd::ModHub,
        ],
        &[Cmd::PortMod, Cmd::ImportFbx, Cmd::CopyFile, Cmd::RenameFile],
    ];

    /// The Help menu's commands, group by group, before what belongs to the desktop.
    pub const HELP: &'static [&'static [Cmd]] = &[
        &[Cmd::Settings],
        &[
            Cmd::Changes,
            Cmd::Tour,
            Cmd::Welcome,
            Cmd::ReportBug,
            Cmd::OpenCrashLogs,
        ],
    ];

    /// The name CHANGELOG.md lists it under.
    pub fn tool(self) -> &'static str {
        match self {
            Cmd::CopyFile | Cmd::RenameFile => "Copy and rename",
            Cmd::FindModel => "Models list",
            Cmd::ModHub => "Mod Hub",
            Cmd::Welcome | Cmd::Tour => "First start",
            _ => self.label().trim_end_matches('…'),
        }
    }

    /// Where it is in the menu bar, such as "Tools › Decals".
    pub fn place(self) -> String {
        let within = |menu: &[&[Cmd]]| menu.iter().any(|g| g.contains(&self));
        let menu = if within(Self::FILE) {
            "File"
        } else if within(Self::TOOLS) {
            "Tools"
        } else if within(Self::HELP) {
            "Help"
        } else {
            "View"
        };
        format!("{menu} › {}", self.label().trim_end_matches('…'))
    }

    /// The Tools menu: painting, changing the model and finishing the mod.
    pub const TOOLS: &'static [&'static [Cmd]] = &[
        &[Cmd::LiveryWizard, Cmd::Decals, Cmd::OpenInArtApp],
        &[
            Cmd::ModelDetails,
            Cmd::Materials,
            Cmd::SoundSets,
            Cmd::Parts,
            Cmd::Splice,
            Cmd::PanWell,
            Cmd::Tilt,
            Cmd::Pantographs,
            Cmd::Places,
            Cmd::Lights,
        ],
        &[
            Cmd::ModDetails,
            Cmd::MakeIcons,
            Cmd::AssetMenus,
            Cmd::Dependencies,
            Cmd::Validate,
            Cmd::StagingAreas,
            Cmd::ExportMod,
        ],
    ];

    pub fn default_shortcut(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "Ctrl+K",
            Cmd::NewMod => "Ctrl+N",
            Cmd::OpenModel => "Ctrl+O",
            Cmd::OpenMod => "Ctrl+Shift+O",
            Cmd::FindModel => "Ctrl+F",
            Cmd::CopyFile => "Ctrl+D",
            Cmd::RenameFile => "F2",
            Cmd::ImportFbx => "Ctrl+Shift+F",
            Cmd::PortMod => "Ctrl+Shift+Y",
            Cmd::ModHub => "Ctrl+Shift+M",
            Cmd::StagingAreas => "Ctrl+Shift+G",
            Cmd::LiveryWizard => "Ctrl+L",
            Cmd::Dependencies => "Ctrl+Shift+D",
            Cmd::ExportMod => "Ctrl+Shift+E",
            Cmd::Validate => "F5",
            Cmd::MakeIcons => "Ctrl+Shift+I",
            Cmd::PanWell => "Ctrl+Shift+W",
            Cmd::Tilt => "Ctrl+Shift+K",
            Cmd::Pantographs => "Ctrl+Shift+U",
            Cmd::Places => "Ctrl+Shift+N",
            Cmd::Lights => "Ctrl+Shift+H",
            Cmd::Decals => "Ctrl+Shift+L",
            Cmd::Parts => "Ctrl+Shift+P",
            Cmd::Splice => "Ctrl+Shift+X",
            Cmd::Materials => "Ctrl+Shift+T",
            Cmd::ModelDetails => "Ctrl+M",
            Cmd::SoundSets => "Ctrl+Shift+S",
            Cmd::AssetMenus => "Ctrl+Shift+A",
            Cmd::ModDetails => "Ctrl+I",
            Cmd::ToggleProblems => "Ctrl+J",
            Cmd::OpenInArtApp => "Ctrl+E",
            Cmd::Settings => "Ctrl+Comma",
            Cmd::OpenCrashLogs => "",
            Cmd::ReportBug => "",
            Cmd::Changes => "",
            Cmd::Welcome => "",
            Cmd::Tour => "",
            Cmd::Quit => "Ctrl+Q",
        }
    }

    /// The shortcut text in effect, from the config or the default.
    pub fn shortcut_text(self, bindings: &BTreeMap<String, String>) -> String {
        bindings
            .get(self.id())
            .cloned()
            .unwrap_or_else(|| self.default_shortcut().to_string())
    }

    pub fn shortcut(self, bindings: &BTreeMap<String, String>) -> Option<KeyboardShortcut> {
        parse_shortcut(&self.shortcut_text(bindings))
    }
}

/// Parse "Ctrl+Shift+K", "F5", "Ctrl+Comma". Empty text means no shortcut.
pub fn parse_shortcut(text: &str) -> Option<KeyboardShortcut> {
    let mut mods = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" => mods |= Modifiers::COMMAND,
            "shift" => mods |= Modifiers::SHIFT,
            "alt" => mods |= Modifiers::ALT,
            _ => {
                key = Some(
                    Key::from_name(part).or_else(|| Key::from_name(&part.to_ascii_uppercase()))?,
                )
            }
        }
    }
    Some(KeyboardShortcut::new(mods, key?))
}

/// Simple fuzzy match: every character of the query appears in order.
/// Returns a score (lower is better) or None.
pub fn fuzzy_score(query: &str, text: &str) -> Option<usize> {
    let q = query.to_lowercase();
    let t = text.to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    if let Some(i) = t.find(&q) {
        return Some(i);
    }
    let mut pos = 0;
    let mut gaps = 0;
    for c in q.chars() {
        let rest = &t[pos..];
        let i = rest.find(c)?;
        gaps += i;
        pos += i + c.len_utf8();
    }
    Some(100 + gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        let s = parse_shortcut("Ctrl+K").unwrap();
        assert_eq!(s.logical_key, Key::K);
        assert!(s.modifiers.command);
        assert_eq!(parse_shortcut("F5").unwrap().logical_key, Key::F5);
        assert!(parse_shortcut("Ctrl+Shift+O").unwrap().modifiers.shift);
        assert!(parse_shortcut("Ctrl+Comma").is_some());
        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("Ctrl+Nope").is_none());
        for c in Cmd::ALL {
            let d = c.default_shortcut();
            assert!(d.is_empty() || parse_shortcut(d).is_some(), "{d}");
        }
    }

    #[test]
    fn default_shortcuts_are_all_different() {
        let mut seen = std::collections::BTreeSet::new();
        for c in Cmd::ALL {
            let d = c.default_shortcut();
            assert!(d.is_empty() || seen.insert(d), "{d} is used twice");
        }
    }

    /// The panel beside the menus has room for three lines.
    #[test]
    fn explanations_are_short_sentences() {
        for c in Cmd::ALL {
            let about = c.about();
            assert!(about.ends_with('.') && about.len() <= 84, "{about}");
        }
    }

    #[test]
    fn custom_bindings_win() {
        let mut b = BTreeMap::new();
        b.insert("validate".to_string(), "Ctrl+R".to_string());
        assert_eq!(Cmd::Validate.shortcut(&b).unwrap().logical_key, Key::R);
        assert_eq!(Cmd::OpenModel.shortcut(&b).unwrap().logical_key, Key::O);
    }

    #[test]
    fn tools_are_found_by_what_they_do() {
        assert!(Cmd::PanWell.score("pan well").is_some());
        assert!(Cmd::Parts.score("Pantograph").is_some());
        assert!(Cmd::Settings.score("pantograph").is_none());
    }

    #[test]
    fn fuzzy() {
        assert!(fuzzy_score("liv", "Livery Wizard…").is_some());
        assert!(fuzzy_score("lwz", "Livery Wizard…").is_some());
        assert!(fuzzy_score("zzz", "Livery Wizard…").is_none());
        assert!(
            fuzzy_score("val", "Validate mod").unwrap()
                < fuzzy_score("vld", "Validate mod").unwrap()
        );
    }
}
