//! The New mod window: starts an empty mod of your own, to be filled with the other
//! tools. What it writes is in [`tpf3_formats::newmod`].

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use tpf3_formats::modjson::{suggest_mod_id, MAX_NAME_LEN, MAX_SUMMARY_LEN};
use tpf3_formats::names::is_valid_mod_id;
use tpf3_formats::newmod::{self, NewMod};
use tpf3_formats::publish::Audience;
use tpf3_formats::workspace::Workspace;

use crate::config::Config;
use crate::theme;
use crate::tool_icons::{form_row, meant_for_row};

pub enum NewModEvent {
    None,
    Close,
    Made(Made),
}

pub struct Made {
    pub root: PathBuf,
    pub author: String,
    pub meant_for: Audience,
}

pub struct NewModWindow {
    name: String,
    summary: String,
    author: String,
    /// Typed by hand; until then the id follows the names.
    id: Option<String>,
    /// The folder the mod's own folder goes in.
    parent: Option<PathBuf>,
    /// Folders offered for it: what each is, and where.
    parents: Vec<(&'static str, PathBuf)>,
    meant_for: Option<Audience>,
    error: Option<String>,
    /// Put the cursor in the name box on the first frame.
    focus: bool,
}

impl NewModWindow {
    pub fn new(cfg: &Config) -> Self {
        let parents = crate::hub::quick_picks(cfg);
        NewModWindow {
            name: String::new(),
            summary: String::new(),
            author: cfg.author.clone(),
            id: None,
            parent: parents.first().map(|(_, p)| p.clone()),
            parents,
            meant_for: None,
            error: None,
            focus: true,
        }
    }

    /// `author_modname`, as the TPF3 wiki recommends.
    fn id(&self) -> String {
        if let Some(id) = &self.id {
            return id.clone();
        }
        let name = suggest_mod_id(&self.name);
        let author = suggest_mod_id(&self.author);
        if author.is_empty() || name.is_empty() {
            name
        } else {
            format!("{author}_{name}")
        }
    }

    /// Where it would go: a folder named like the id.
    fn root(&self) -> Option<PathBuf> {
        let id = self.id();
        (!id.is_empty()).then_some(self.parent.as_ref()?.join(id))
    }

    /// What is in the way of making it, if it isn't just a name that's still missing.
    fn problem(&self, ws: &Workspace, protected: &[PathBuf]) -> Option<String> {
        let id = self.id();
        if self.parent.is_none() {
            return Some("Choose the folder it goes in.".into());
        }
        if self.name.trim().is_empty() {
            return None;
        }
        if id.is_empty() {
            return Some("Give it a mod id, of a-z, 0-9 and _.".into());
        }
        if !is_valid_mod_id(&id) {
            return Some("A mod id may only have a-z, 0-9 and _.".into());
        }
        let root = self.root()?;
        if root.exists() {
            return Some(format!("There is a folder named {id} there already."));
        }
        if tpf3_formats::write::is_protected(&root, protected) {
            return Some(
                "That is in the game or Mod Hub folder, which the editor never writes to.".into(),
            );
        }
        if ws.current_id.as_ref() == Some(&id) || ws.other_mods.contains_key(&id) {
            return Some(format!(
                "Another mod has the id {id}. The game would take them for the same mod."
            ));
        }
        None
    }

    /// `unsaved` is what in the open mod has changes that opening another would lose.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        cfg: &Config,
        ws: &Workspace,
        unsaved: Option<&str>,
    ) -> NewModEvent {
        let mut open = true;
        let mut event = NewModEvent::None;
        egui::Window::new("New mod")
            .open(&mut open)
            .default_width(480.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.label(
                    RichText::new("Starts an empty mod. Fill it with the other tools.")
                        .color(theme::p().text_dim),
                );
                ui.add_space(8.0);
                self.form(ui, cfg);
                ui.add_space(6.0);
                if let Some(root) = self.root() {
                    ui.label(
                        RichText::new(root.display().to_string())
                            .monospace()
                            .small()
                            .color(theme::p().muted),
                    );
                }
                let protected = cfg.protected_dirs();
                let problem = self.problem(ws, &protected).or_else(|| {
                    unsaved.map(|w| format!("{w} has unsaved changes. Save or close it first."))
                });
                if let Some(p) = &problem {
                    ui.colored_label(theme::p().warn, p);
                }
                if let Some(e) = &self.error {
                    ui.colored_label(theme::p().err, format!("Couldn't make the mod: {e}."));
                }
                ui.add_space(6.0);
                let ready = problem.is_none() && !self.name.trim().is_empty();
                ui.horizontal(|ui| {
                    if theme::button_ex(ui, "Make the mod", theme::Kind::Primary, ready).clicked()
                        && ready
                    {
                        match self.make(cfg, &protected) {
                            Ok(made) => event = NewModEvent::Made(made),
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if theme::button(ui, "Cancel").clicked() {
                        event = NewModEvent::Close;
                    }
                });
            });
        if !open && matches!(event, NewModEvent::None) {
            return NewModEvent::Close;
        }
        event
    }

    fn form(&mut self, ui: &mut egui::Ui, cfg: &Config) {
        let name = form_row(ui, "Name", "What the game's mod list calls it.", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .char_limit(MAX_NAME_LEN)
                    .hint_text("e.g. West Highland Stations")
                    .desired_width(f32::INFINITY),
            )
        });
        if std::mem::take(&mut self.focus) {
            name.request_focus();
        }
        form_row(
            ui,
            "Summary",
            "One line about it, shown when pointing at it in the Mod Hub. You can write it later in Mod details.",
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.summary)
                        .char_limit(MAX_SUMMARY_LEN)
                        .hint_text("optional")
                        .desired_width(f32::INFINITY),
                )
            },
        );
        form_row(ui, "Your name", "Credited as the mod's creator.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.author).desired_width(f32::INFINITY))
        });
        let mut id = self.id();
        form_row(
            ui,
            "Mod id",
            "The game tells mods apart by it, and it names the mod's folder. It can't be changed once people use the mod.",
            |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut id).desired_width(f32::INFINITY));
                if r.changed() {
                    // Follows the names again once it is emptied.
                    self.id = (!id.is_empty()).then_some(id);
                }
            },
        );
        self.folder_row(ui);
        meant_for_row(ui, &mut self.meant_for, cfg.meant_for_new);
    }

    fn folder_row(&mut self, ui: &mut egui::Ui) {
        let mut folders: Vec<String> = (self.parents.iter())
            .map(|(what, p)| format!("{what}: {}", p.display()))
            .collect();
        folders.push("Another folder…".into());
        let now = (self.parents.iter()).position(|(_, p)| Some(p) == self.parent.as_ref());
        let shown = self.parent.as_ref().map(|p| p.display().to_string());
        let picked = form_row(ui, "In", "The folder the mod's own folder goes in.", |ui| {
            let w = ui.available_width();
            let other = shown.as_deref().unwrap_or("Choose a folder…");
            theme::dropdown(ui, "new-mod-parent", w, &folders, now, other)
        });
        match picked {
            Some(i) if i < self.parents.len() => self.parent = Some(self.parents[i].1.clone()),
            Some(_) => {
                let mut d = rfd::FileDialog::new().set_title("Where should the mod go?");
                if let Some(p) = &self.parent {
                    d = d.set_directory(p);
                }
                if let Some(p) = d.pick_folder() {
                    self.parent = Some(p);
                }
            }
            None => {}
        }
    }

    fn make(&self, cfg: &Config, protected: &[PathBuf]) -> Result<Made, String> {
        let root = self.root().ok_or("it has no folder yet")?;
        let m = NewMod {
            id: self.id(),
            name: self.name.clone(),
            summary: self.summary.clone(),
            author: self.author.clone(),
        };
        newmod::create(&root, &m, protected)?;
        Ok(Made {
            root,
            author: self.author.trim().to_string(),
            meant_for: self.meant_for.unwrap_or(cfg.meant_for_new),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(dir: &std::path::Path) -> NewModWindow {
        NewModWindow {
            name: "West Highland Stations".into(),
            author: "Quarter".into(),
            parent: Some(dir.to_path_buf()),
            ..NewModWindow::new(&Config::default())
        }
    }

    #[test]
    fn the_id_follows_the_names_until_it_is_typed() {
        let mut w = window("/mods".as_ref());
        assert_eq!(w.id(), "quarter_west_highland_stations");
        w.author.clear();
        assert_eq!(w.id(), "west_highland_stations");
        w.id = Some("stations".into());
        assert_eq!(w.root(), Some(PathBuf::from("/mods/stations")));
    }

    #[test]
    fn says_what_is_in_the_way() {
        let d = tempfile::tempdir().unwrap();
        let mut ws = Workspace::new("");
        let mut w = window(d.path());
        assert_eq!(w.problem(&ws, &[]), None);
        assert!(w.problem(&ws, &[d.path().to_path_buf()]).is_some());
        ws.other_mods.insert(w.id(), "/elsewhere/content".into());
        assert!(w.problem(&ws, &[]).unwrap().contains("Another mod"));
        w.id = Some("Stations".into());
        assert!(w.problem(&ws, &[]).unwrap().contains("a-z"));
        // Nothing to build an id from.
        w.id = None;
        w.author.clear();
        w.name = "Вокзалы".into();
        assert!(w.problem(&ws, &[]).unwrap().contains("Give it"));
    }

    #[test]
    fn makes_it_where_it_says() {
        let d = tempfile::tempdir().unwrap();
        let w = window(d.path());
        let made = w.make(&Config::default(), &[]).unwrap();
        assert_eq!(made.root, d.path().join("quarter_west_highland_stations"));
        assert!(made.root.join("mod.json").is_file());
        assert!(w.problem(&Workspace::new(""), &[]).is_some());
    }
}
