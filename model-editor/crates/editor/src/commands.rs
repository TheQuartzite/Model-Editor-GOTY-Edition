//! Every action the editor can take, with its name, menu and shortcut. The Ctrl+K
//! command menu searches this list, and shortcuts can be changed in Settings.

use std::collections::BTreeMap;

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

use crate::tool_icons::ToolIcon;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    CommandMenu,
    OpenModel,
    OpenMod,
    FindModel,
    CopyFile,
    RenameFile,
    ModHub,
    LiveryWizard,
    Dependencies,
    ExportMod,
    Validate,
    MakeIcons,
    PanWell,
    Decals,
    Parts,
    ModelDetails,
    ModDetails,
    ToggleProblems,
    OpenInArtApp,
    Settings,
    OpenCrashLogs,
    Welcome,
    Tour,
    Quit,
}

impl Cmd {
    pub const ALL: &'static [Cmd] = &[
        Cmd::CommandMenu,
        Cmd::OpenModel,
        Cmd::OpenMod,
        Cmd::FindModel,
        Cmd::CopyFile,
        Cmd::RenameFile,
        Cmd::ModHub,
        Cmd::LiveryWizard,
        Cmd::Dependencies,
        Cmd::ExportMod,
        Cmd::Validate,
        Cmd::MakeIcons,
        Cmd::PanWell,
        Cmd::ModelDetails,
        Cmd::Decals,
        Cmd::Parts,
        Cmd::ModDetails,
        Cmd::ToggleProblems,
        Cmd::OpenInArtApp,
        Cmd::Settings,
        Cmd::OpenCrashLogs,
        Cmd::Welcome,
        Cmd::Tour,
        Cmd::Quit,
    ];

    /// Stable id used in the config file.
    pub fn id(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "command_menu",
            Cmd::OpenModel => "open_model",
            Cmd::OpenMod => "open_mod",
            Cmd::FindModel => "find_model",
            Cmd::CopyFile => "copy_file",
            Cmd::RenameFile => "rename_file",
            Cmd::ModHub => "mod_hub",
            Cmd::LiveryWizard => "livery_wizard",
            Cmd::Dependencies => "dependencies",
            Cmd::ExportMod => "export_mod",
            Cmd::Validate => "validate",
            Cmd::MakeIcons => "make_icons",
            Cmd::PanWell => "pan_well",
            Cmd::Decals => "decals",
            Cmd::Parts => "parts",
            Cmd::ModelDetails => "model_details",
            Cmd::ModDetails => "mod_details",
            Cmd::ToggleProblems => "toggle_problems",
            Cmd::OpenInArtApp => "open_in_art_app",
            Cmd::Settings => "settings",
            Cmd::OpenCrashLogs => "open_crash_logs",
            Cmd::Welcome => "welcome",
            Cmd::Tour => "tour",
            Cmd::Quit => "quit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "Command menu",
            Cmd::OpenModel => "Open model…",
            Cmd::OpenMod => "Open mod folder…",
            Cmd::FindModel => "Find a model in this mod",
            Cmd::CopyFile => "Copy model or selected material…",
            Cmd::RenameFile => "Rename model or selected material…",
            Cmd::ModHub => "Mod Hub mods (mod.io)…",
            Cmd::LiveryWizard => "Livery Wizard…",
            Cmd::Dependencies => "Dependencies…",
            Cmd::ExportMod => "Export mod…",
            Cmd::Validate => "Validate",
            Cmd::MakeIcons => "Icon Maker…",
            Cmd::PanWell => "Recess Cutter…",
            Cmd::Decals => "Decals…",
            Cmd::Parts => "Add or remove parts…",
            Cmd::ModelDetails => "Model details…",
            Cmd::ModDetails => "Mod details…",
            Cmd::ToggleProblems => "Show/hide problems",
            Cmd::OpenInArtApp => "Open in art app",
            Cmd::Settings => "Settings…",
            Cmd::OpenCrashLogs => "Open crash logs folder",
            Cmd::Welcome => "First-start setup…",
            Cmd::Tour => "Tour of the window",
            Cmd::Quit => "Quit",
        }
    }

    /// What else someone may type in the command menu to find it, now that the
    /// names are short.
    fn also(self) -> &'static str {
        match self {
            Cmd::LiveryWizard => "repaint a vehicle",
            Cmd::Decals => "put images on the model",
            Cmd::OpenInArtApp => "paint selected texture malen",
            Cmd::Parts => "add a pantograph",
            Cmd::PanWell => "cut a pan well into the roof",
            Cmd::MakeIcons => "in-game store list icons screenshot",
            Cmd::ModelDetails => "name years power capacity particles",
            Cmd::ModDetails => "edit name description creators",
            Cmd::Dependencies => "mods this mod needs",
            Cmd::Validate => "check the mod for problems",
            Cmd::ExportMod => "without dependency files",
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

    /// The picture beside its name. Only tools have one.
    pub fn icon(self) -> Option<ToolIcon> {
        Some(match self {
            Cmd::LiveryWizard => ToolIcon::Roller,
            Cmd::Decals => ToolIcon::Sticker,
            Cmd::OpenInArtApp => ToolIcon::Brush,
            Cmd::Parts => ToolIcon::Puzzle,
            Cmd::PanWell => ToolIcon::Well,
            Cmd::MakeIcons => ToolIcon::Camera,
            Cmd::ModelDetails => ToolIcon::Vehicle,
            Cmd::ModDetails => ToolIcon::Page,
            Cmd::Dependencies => ToolIcon::Linked,
            Cmd::Validate => ToolIcon::Tick,
            Cmd::ExportMod => ToolIcon::Export,
            Cmd::Settings => ToolIcon::Sliders,
            _ => return None,
        })
    }

    /// The Tools menu, group by group.
    pub const TOOLS: &'static [(&'static str, &'static [Cmd])] = &[
        (
            "Paint",
            &[Cmd::LiveryWizard, Cmd::Decals, Cmd::OpenInArtApp],
        ),
        (
            "Change the model",
            &[Cmd::ModelDetails, Cmd::Parts, Cmd::PanWell],
        ),
        (
            "Finish the mod",
            &[
                Cmd::ModDetails,
                Cmd::MakeIcons,
                Cmd::Dependencies,
                Cmd::Validate,
                Cmd::ExportMod,
            ],
        ),
        ("Editor", &[Cmd::Settings]),
    ];

    pub fn default_shortcut(self) -> &'static str {
        match self {
            Cmd::CommandMenu => "Ctrl+K",
            Cmd::OpenModel => "Ctrl+O",
            Cmd::OpenMod => "Ctrl+Shift+O",
            Cmd::FindModel => "Ctrl+F",
            Cmd::CopyFile => "Ctrl+D",
            Cmd::RenameFile => "F2",
            Cmd::ModHub => "Ctrl+Shift+M",
            Cmd::LiveryWizard => "Ctrl+L",
            Cmd::Dependencies => "Ctrl+Shift+D",
            Cmd::ExportMod => "Ctrl+Shift+E",
            Cmd::Validate => "F5",
            Cmd::MakeIcons => "Ctrl+Shift+I",
            Cmd::PanWell => "Ctrl+Shift+W",
            Cmd::Decals => "Ctrl+Shift+L",
            Cmd::Parts => "Ctrl+Shift+P",
            Cmd::ModelDetails => "Ctrl+M",
            Cmd::ModDetails => "Ctrl+I",
            Cmd::ToggleProblems => "Ctrl+J",
            Cmd::OpenInArtApp => "Ctrl+E",
            Cmd::Settings => "Ctrl+Comma",
            Cmd::OpenCrashLogs => "",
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

    #[test]
    fn every_tool_has_an_icon() {
        for c in Cmd::TOOLS.iter().flat_map(|(_, c)| *c) {
            assert!(c.icon().is_some(), "{c:?}");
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
