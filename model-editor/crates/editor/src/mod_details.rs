//! The Mod details window: what players see of a mod (its name, summary,
//! description and creators), so `_metadata/modinfo.json` needn't be opened by hand.

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::Done;
use tpf3_formats::moddetails::{self, Creator, Details, Texts};
use tpf3_formats::modjson::{MAX_NAME_LEN, MAX_SUMMARY_LEN};
use tpf3_formats::publish::{is_tag, MAX_TAGS, TAGS};
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;

/// Roles offered in the list. The game's own mods only use CREATOR.
const ROLES: &[(&str, &str)] = &[
    ("CREATOR", "Creator"),
    ("CO_CREATOR", "Co-creator"),
    ("BASED_ON", "Based on work by"),
    ("TESTER", "Tester"),
    ("OTHER", "Other"),
];

pub enum DetailsEvent {
    None,
    Close,
    Saved(Done),
}

pub struct ModDetailsWindow {
    pub root: PathBuf,
    /// As read from disk, to know what changed.
    saved: Details,
    edit: Details,
    /// Which texts are shown: `None` for the main ones, else a translation.
    lang: Option<usize>,
    /// Your name from Settings, offered for a new creator.
    author: String,
    error: Option<String>,
    /// Closing was asked for with unsaved changes.
    confirm_close: bool,
}

impl ModDetailsWindow {
    pub fn new(root: PathBuf, author: &str) -> Result<Self, String> {
        let saved = moddetails::load(&root)?;
        Ok(ModDetailsWindow {
            root,
            edit: saved.clone(),
            saved,
            lang: None,
            author: author.to_string(),
            error: None,
            confirm_close: false,
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.edit != self.saved
    }

    fn save(&mut self, backup_dir: PathBuf, protected: Vec<PathBuf>) -> Result<Done, String> {
        let changes = moddetails::plan(&self.root, &self.saved, &self.edit)?;
        let mut w = WritePlan::new();
        for c in &changes {
            w.add(c.path.clone(), c.after.clone());
        }
        w.commit(&CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(backup_dir),
            protected,
        })
        .map_err(|e| e.to_string())?;
        Ok(Done::written(
            format!("Saved the details of '{}'", self.edit.texts.name.trim()),
            changes
                .into_iter()
                .map(|c| (c.path, c.before, c.after))
                .collect(),
        ))
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        backup_dir: PathBuf,
        protected: Vec<PathBuf>,
    ) -> DetailsEvent {
        let mut open = true;
        let mut event = DetailsEvent::None;
        let mut close = false;
        egui::Window::new("Mod details")
            .open(&mut open)
            .default_width(560.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.label(
                    RichText::new(self.root.display().to_string())
                        .monospace()
                        .small()
                        .color(theme::p().muted),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 220.0).max(160.0))
                    .show(ui, |ui| {
                        self.language_picker(ui);
                        self.texts(ui);
                        ui.add_space(8.0);
                        self.creators(ui);
                        ui.add_space(8.0);
                        self.tags(ui);
                    });
                ui.add_space(8.0);
                if let Some(e) = &self.error {
                    ui.colored_label(theme::p().warn, format!("Couldn't save: {e}"));
                }
                if self.confirm_close {
                    ui.colored_label(theme::p().warn, "You have unsaved changes.");
                }
                let dirty = self.is_dirty();
                let named = !self.edit.texts.name.trim().is_empty();
                ui.horizontal(|ui| {
                    if theme::button_ex(ui, "Save", theme::Kind::Primary, dirty && named)
                        .on_hover_text(
                            "The old file is backed up first, and Undo in the status bar puts it back.",
                        )
                        .clicked()
                        && dirty
                        && named
                    {
                        match self.save(backup_dir, protected) {
                            Ok(done) => event = DetailsEvent::Saved(done),
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if self.confirm_close {
                        theme::button_group(ui, |ui| {
if theme::button(ui, "Discard changes").clicked() {
                            close = true;
                        }
                        if theme::button(ui, "Keep editing").clicked() {
                            self.confirm_close = false;
                        }
});
                    } else if theme::button(ui, "Cancel").clicked() {
                        if dirty {
                            self.confirm_close = true;
                        } else {
                            close = true;
                        }
                    }
                    if !named {
                        ui.colored_label(theme::p().warn, "A mod needs a name.");
                    }
                });
            });
        if !open {
            if self.is_dirty() {
                self.confirm_close = true;
            } else {
                close = true;
            }
        }
        if close && matches!(event, DetailsEvent::None) {
            return DetailsEvent::Close;
        }
        event
    }

    /// Only shown for mods that carry translations.
    fn language_picker(&mut self, ui: &mut egui::Ui) {
        if self.edit.translations.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Language:");
            if ui
                .selectable_label(self.lang.is_none(), "Main (English)")
                .on_hover_text("Shown in every language without a translation of its own")
                .clicked()
            {
                self.lang = None;
            }
            for (i, (code, _)) in self.edit.translations.iter().enumerate() {
                if ui
                    .selectable_label(self.lang == Some(i), code)
                    .on_hover_text("Players with this language see these texts instead")
                    .clicked()
                {
                    self.lang = Some(i);
                }
            }
        });
        ui.add_space(4.0);
    }

    fn texts(&mut self, ui: &mut egui::Ui) {
        let t: &mut Texts = match self.lang {
            Some(i) => &mut self.edit.translations[i].1,
            None => &mut self.edit.texts,
        };
        limited(ui, "Name", &mut t.name, MAX_NAME_LEN);
        limited(ui, "Summary", &mut t.summary, MAX_SUMMARY_LEN)
            .on_hover_text("The short text shown when pointing at the mod in the Mod Hub");
        let (label, text) = match (&mut self.edit.html, self.lang) {
            (Some(html), None) => ("Description (HTML, from description.html)", html),
            _ => ("Description", &mut t.description),
        };
        theme::section_label(ui, label);
        ui.add(
            egui::TextEdit::multiline(text)
                .desired_rows(8)
                .desired_width(f32::INFINITY),
        );
        if self.edit.html.is_some() {
            ui.label(
                RichText::new(
                    "This mod has a description.html, which the game shows instead of the plain description.",
                )
                .small()
                .color(theme::p().muted),
            );
        }
    }

    /// What the Mod Hub lists the mod under.
    fn tags(&mut self, ui: &mut egui::Ui) {
        let tags = &mut self.edit.tags;
        theme::section_label(ui, &format!("Mod Hub tags ({}/{MAX_TAGS})", tags.len()));
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            for (i, t) in tags.iter().enumerate() {
                if theme::small_button(ui, format!("{t}  ×"))
                    .on_hover_text("Take this tag off")
                    .clicked()
                {
                    remove = Some(i);
                }
            }
            for (group, list) in TAGS {
                let left: Vec<&str> = (list.iter().copied())
                    .filter(|t| !tags.iter().any(|x| x == t))
                    .collect();
                if let Some(i) = theme::pick_list(ui, group, &left, None) {
                    tags.push(left[i].to_string());
                }
            }
        });
        if let Some(i) = remove {
            tags.remove(i);
        }
        let unknown: Vec<&str> = (tags.iter().map(String::as_str))
            .filter(|t| !is_tag(t))
            .collect();
        if !unknown.is_empty() {
            ui.colored_label(
                theme::p().warn,
                format!("The Mod Hub doesn't know: {}", unknown.join(", ")),
            );
        } else if tags.len() > MAX_TAGS {
            ui.weak(format!("The TPF3 wiki recommends {MAX_TAGS} at most."));
        }
    }

    fn creators(&mut self, ui: &mut egui::Ui) {
        theme::section_label(ui, "Creators");
        let mut remove = None;
        let mut up = None;
        for (i, c) in self.edit.creators.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut c.name)
                            .desired_width(240.0)
                            .hint_text("name"),
                    );
                    let labels: Vec<&str> = ROLES.iter().map(|(_, l)| *l).collect();
                    let here = ROLES.iter().position(|(r, _)| *r == c.role);
                    if let Some(i) =
                        theme::dropdown(ui, "role", 150.0, &labels, here, role_label(&c.role))
                    {
                        c.role = ROLES[i].0.to_string();
                    }
                    theme::button_group(ui, |ui| {
                        if theme::button_ex(ui, "Up", theme::Kind::Normal, i > 0)
                            .on_hover_text("List this creator higher")
                            .clicked()
                            && i > 0
                        {
                            up = Some(i);
                        }
                        if theme::button(ui, "Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = up {
            self.edit.creators.swap(i, i - 1);
        }
        if let Some(i) = remove {
            self.edit.creators.remove(i);
        }
        if theme::button(ui, "Add creator").clicked() {
            // Your own name first, unless you're already credited.
            let me = self.author.trim();
            let known = self.edit.creators.iter().any(|c| c.name.trim() == me);
            self.edit
                .creators
                .push(Creator::new(if known { "" } else { me }, "CREATOR"));
        }
    }
}

fn role_label(role: &str) -> &str {
    match ROLES.iter().find(|(r, _)| *r == role) {
        Some((_, label)) => label,
        None if role.is_empty() => "No role",
        None => role,
    }
}

/// A one-line field with TPF3's length limit shown. Going over is allowed, but said.
fn limited(ui: &mut egui::Ui, label: &str, text: &mut String, max: usize) -> egui::Response {
    let n = text.chars().count();
    theme::section_label(ui, &format!("{label} ({n}/{max})"));
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
    if n > max {
        ui.colored_label(
            theme::p().warn,
            format!("TPF3's limit is {max} characters; Validate will list this as an error."),
        );
    }
    ui.add_space(4.0);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_backs_up_and_undoes() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("m");
        let info = root.join("_metadata/modinfo.json");
        std::fs::create_dir_all(info.parent().unwrap()).unwrap();
        let before = "{\n  \"name\": \"A\",\n  \"tags\": [\n    \"Train\"\n  ]\n}\n";
        std::fs::write(&info, before).unwrap();
        let backups = d.path().join("b");

        let mut w = ModDetailsWindow::new(root.clone(), "Quarter").unwrap();
        assert!(!w.is_dirty());
        w.edit.texts.name = "B".into();
        assert!(w.save(backups.clone(), vec![root.clone()]).is_err());
        assert_eq!(std::fs::read_to_string(&info).unwrap(), before);

        let done = w.save(backups.clone(), vec![]).unwrap();
        assert!(std::fs::read_to_string(&info).unwrap().contains("\"B\""));
        assert!(backups.is_dir());
        tpf3_formats::fileops::undo(&done, &backups, vec![]).unwrap();
        assert_eq!(std::fs::read_to_string(&info).unwrap(), before);
    }
}
