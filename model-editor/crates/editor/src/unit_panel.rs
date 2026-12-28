//! The left panel for a multiple unit (`.mu.lua`): its name and store fields,
//! its cars front to back (turn, reorder, add, remove), and Save. The 3D preview
//! shows the whole train while it's open.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mu::{self, CarFlags, MultipleUnit, UnitPart};
use tpf3_formats::needs;
use tpf3_formats::scene::{ConsistCar, ModelLocation};
use tpf3_formats::workspace::Workspace;
use tpf3_formats::write::{CommitOptions, WritePlan};

use crate::theme;

pub enum UnitEvent {
    None,
    /// The cars changed: show the new train.
    Changed,
    /// Open this car's model in the editor.
    OpenModel(PathBuf),
    /// Status bar text.
    Status(String),
    /// A car's .mdl was changed on disk.
    ModelWritten,
    /// Throw away a new unit that was never saved.
    Discard,
}

/// What one car resolved to.
struct Car {
    file: Result<PathBuf, String>,
    mdl: Option<Mdl>,
    flags: CarFlags,
    /// Why the editor won't change this car's .mdl, if it won't.
    read_only: Option<String>,
}

pub struct UnitEditor {
    pub file: PathBuf,
    /// The file as last read or written; `None` while it doesn't exist yet.
    disk: Option<String>,
    pub unit: MultipleUnit,
    saved: MultipleUnit,
    warnings: Vec<String>,
    cars: Vec<Car>,
    tags_text: String,
    group_text: String,
    add_filter: String,
    /// The file was changed by something else since it was read.
    changed_outside: bool,
    /// Why the editor won't write this unit, if it won't.
    pub read_only: Option<String>,
}

impl UnitEditor {
    /// Open an existing `.mu.lua`.
    pub fn open(ws: &Workspace, file: &Path, read_only: Option<String>) -> Result<Self, String> {
        let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        let (unit, warnings) = MultipleUnit::parse(&text).map_err(|e| e.to_string())?;
        let mut e = UnitEditor {
            file: file.to_path_buf(),
            disk: Some(text),
            saved: unit.clone(),
            tags_text: unit.filter_tags.join(", "),
            group_text: unit.group_file_name.clone().unwrap_or_default(),
            unit,
            warnings,
            cars: Vec::new(),
            add_filter: String::new(),
            changed_outside: false,
            read_only,
        };
        e.refresh_cars(ws, None);
        Ok(e)
    }

    /// A new unit at `file` (not written until Save), starting with `first`.
    pub fn new(ws: &Workspace, file: &Path, first: Option<&Path>) -> Self {
        let stem = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem = stem.trim_end_matches(".mu.lua").trim_end_matches(".MU.LUA");
        let mut unit = MultipleUnit::new(stem.replace('_', " "));
        if let Some(f) = first {
            unit.parts
                .push(UnitPart::new(mu::part_name_for(ws, file, f)));
        }
        let mut e = UnitEditor {
            file: file.to_path_buf(),
            disk: None,
            saved: MultipleUnit::default(),
            tags_text: unit.filter_tags.join(", "),
            group_text: String::new(),
            unit,
            warnings: Vec::new(),
            cars: Vec::new(),
            add_filter: String::new(),
            changed_outside: false,
            read_only: None,
        };
        e.refresh_cars(ws, None);
        e
    }

    pub fn is_dirty(&self) -> bool {
        self.disk.is_none() || self.unit != self.saved
    }

    /// Look every car up again (after the cars or the files changed).
    fn refresh_cars(&mut self, ws: &Workspace, protected: Option<&[PathBuf]>) {
        self.cars = self
            .unit
            .parts
            .iter()
            .map(|p| {
                let file = mu::locate_part(ws, &self.file, &p.name);
                let mdl = file.as_ref().ok().and_then(|f| {
                    std::fs::read_to_string(f)
                        .ok()
                        .and_then(|t| Mdl::parse(t).ok())
                });
                let flags = mdl.as_ref().map(CarFlags::read).unwrap_or_default();
                let read_only = match &file {
                    Ok(f) => match ws.resolve_file(f) {
                        Some(r) if !ws.is_current(&r.scope) => {
                            Some(format!("This car belongs to {}.", r.scope))
                        }
                        _ if protected.is_some_and(|ps| ps.iter().any(|d| f.starts_with(d))) => {
                            Some("This car is in a folder the editor never writes to.".into())
                        }
                        _ => None,
                    },
                    Err(_) => Some("Not found.".into()),
                };
                Car {
                    file,
                    mdl,
                    flags,
                    read_only,
                }
            })
            .collect();
    }

    /// The cars for the 3D preview (those that were found and read).
    pub fn consist(&self, ws: &Workspace) -> Vec<ConsistCar> {
        self.unit
            .parts
            .iter()
            .zip(&self.cars)
            .enumerate()
            .filter_map(|(i, (p, c))| {
                let f = c.file.as_ref().ok()?;
                Some(ConsistCar {
                    label: format!("{} ({})", i + 1, p.name),
                    model: ModelLocation::find(ws, f),
                    mdl: c.mdl.clone()?,
                    forward: p.forward,
                })
            })
            .collect()
    }

    /// Write the unit. `force` overwrites a file that changed on disk meanwhile.
    fn save(
        &mut self,
        ws: &Workspace,
        protected: Vec<PathBuf>,
        backup: PathBuf,
        force: bool,
    ) -> Result<String, String> {
        if let Some(why) = &self.read_only {
            return Err(why.clone());
        }
        let now = std::fs::read_to_string(&self.file).ok();
        if !force && now != self.disk {
            self.changed_outside = true;
            return Err("The file changed on disk since it was opened.".into());
        }
        let text = match &now {
            Some(src) => self.unit.apply_to(src).map_err(|e| e.to_string())?,
            None => self.unit.to_new_file(),
        };
        let mut files = vec![(self.file.clone(), Some(text.clone().into_bytes()))];
        let notes = needs::add_to(ws, &mut files);
        let mut plan = WritePlan::new();
        for (path, bytes) in files {
            plan.add(path, bytes.unwrap_or_default());
        }
        let report = plan
            .commit(&CommitOptions {
                allow_overwrite: true,
                backup_dir: Some(backup),
                protected,
            })
            .map_err(|e| e.to_string())?;
        crashlog::action(format!("multiple unit saved: {}", self.file.display()));
        self.disk = Some(text);
        self.saved = self.unit.clone();
        self.changed_outside = false;
        let saved = match report.backup_folder {
            Some(b) => format!(
                "Saved {} (the old one is backed up in {})",
                self.file.display(),
                b.display()
            ),
            None => format!("Saved {}", self.file.display()),
        };
        Ok([vec![saved], notes].concat().join(". "))
    }

    fn revert(&mut self, ws: &Workspace) {
        if let Ok(text) = std::fs::read_to_string(&self.file) {
            if let Ok((u, w)) = MultipleUnit::parse(&text) {
                self.unit = u.clone();
                self.saved = u;
                self.warnings = w;
                self.disk = Some(text);
                self.tags_text = self.unit.filter_tags.join(", ");
                self.group_text = self.unit.group_file_name.clone().unwrap_or_default();
                self.changed_outside = false;
            }
        }
        self.refresh_cars(ws, None);
    }

    /// Draw the panel. `models` are the open mod's models (path, path shown).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ws: &Workspace,
        models: &[(PathBuf, String)],
        protected: Vec<PathBuf>,
        backup: PathBuf,
    ) -> UnitEvent {
        let c = theme::p();
        let mut ev = UnitEvent::None;
        let mut cars_changed = false;
        let editable = self.read_only.is_none();

        theme::section_label(ui, "Multiple unit");
        ui.label(
            RichText::new(
                self.file
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
            )
            .monospace()
            .color(c.text),
        )
        .on_hover_text(self.file.display().to_string());
        if self.disk.is_none() {
            ui.label(RichText::new("New, not saved yet.").small().color(c.warn));
        }
        if let Some(why) = &self.read_only {
            ui.add(egui::Label::new(RichText::new(why).small().color(c.warn)).wrap());
        }
        for w in &self.warnings {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Can't read: {w}"))
                        .small()
                        .color(c.warn),
                )
                .wrap(),
            );
        }

        ui.add_enabled_ui(editable, |ui| {
            ui.add_space(6.0);
            ui.label(RichText::new("Name (shown in the vehicle store)").small().color(c.muted));
            ui.add(egui::TextEdit::singleline(&mut self.unit.name).desired_width(f32::INFINITY));
            ui.label(RichText::new("Description").small().color(c.muted));
            ui.add(
                egui::TextEdit::multiline(&mut self.unit.desc)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            ui.label(RichText::new("Filter tags (comma separated)").small().color(c.muted))
                .on_hover_text("Which depots sell it. \"default\" is the usual one; leave empty to hide it from every depot.");
            if ui
                .add(egui::TextEdit::singleline(&mut self.tags_text).desired_width(f32::INFINITY))
                .changed()
            {
                self.unit.filter_tags = self
                    .tags_text
                    .split(',')
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
            }
            ui.label(RichText::new("Store group file (groupFileName, optional)").small().color(c.muted))
                .on_hover_text("Groups this unit under another vehicle in the store. Written relative to this file. Leave empty for none.");
            if ui
                .add(egui::TextEdit::singleline(&mut self.group_text).desired_width(f32::INFINITY))
                .changed()
            {
                let g = self.group_text.trim();
                self.unit.group_file_name = (!g.is_empty()).then(|| g.to_string());
            }
        });

        ui.add_space(8.0);
        theme::section_label(
            ui,
            &format!("Cars, front first ({})", self.unit.parts.len()),
        );
        if self.unit.parts.is_empty() {
            ui.weak("No cars yet. Add some below.");
        }
        let mut action: Option<(usize, CarAction)> = None;
        let n = self.unit.parts.len();
        for i in 0..n {
            let part = &self.unit.parts[i];
            let car = self.cars.get(i);
            egui::Frame::new()
                .fill(c.raised)
                .corner_radius(theme::RADIUS)
                .inner_margin(egui::Margin::symmetric(6, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{}", i + 1)).monospace().color(c.accent));
                        let found = car.is_some_and(|c| c.file.is_ok());
                        let name = RichText::new(&part.name).color(if found { c.text } else { c.err });
                        let r = ui.label(name);
                        match car.map(|c| &c.file) {
                            Some(Ok(f)) => {
                                r.on_hover_text(f.display().to_string());
                                if theme::small_button(ui, "Open")
                                    .on_hover_text("Open this car's model")
                                    .clicked()
                                {
                                    ev = UnitEvent::OpenModel(f.clone());
                                }
                            }
                            Some(Err(e)) => {
                                r.on_hover_text(format!("Not found: {e}"));
                            }
                            None => {}
                        };
                        if theme::small_button_ex(ui, "Remove", editable)
                            .clicked()
                        {
                            action = Some((i, CarAction::Remove));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add_enabled_ui(editable, |ui| {
                            let facing = if part.forward { "Forward" } else { "Turned" };
                            if ui
                                .selectable_label(!part.forward, facing)
                                .on_hover_text("Click to turn the car round (forward = false turns it by 180°, like the ICE 1's rear power car)")
                                .clicked()
                            {
                                action = Some((i, CarAction::Turn));
                            }
                            theme::button_group(ui, |ui| {
if theme::small_button_ex(ui, "Up", i > 0)
                                .on_hover_text("Move towards the front")
                                .clicked()
                            {
                                action = Some((i, CarAction::Up));
                            }
                            if theme::small_button_ex(ui, "Down", i + 1 < n)
                                .on_hover_text("Move towards the back")
                                .clicked()
                            {
                                action = Some((i, CarAction::Down));
                            }
                            if theme::small_button(ui, "Copy")
                                .on_hover_text("Add the same car again right behind it")
                                .clicked()
                            {
                                action = Some((i, CarAction::Duplicate));
                            }
});
                        });
                    });
                    if let Some(car) = car.filter(|c| c.mdl.is_some()) {
                        ui.horizontal_wrapped(|ui| {
                            let only = car.flags.multiple_unit_only == Some(true);
                            let (text, col) = if only {
                                ("Sold only in units", c.ok)
                            } else {
                                ("Also sold on its own", c.muted)
                            };
                            ui.label(RichText::new(text).small().color(col)).on_hover_text(
                                "multipleUnitOnly in the car's .mdl (metadata.transportVehicle). Cars made only for a unit set it to true so they don't show up alone in the store.",
                            );
                            if car.read_only.is_none()
                                && theme::small_button(ui, if only { "Sell alone too" } else { "Unit only" })
                                    .on_hover_text(format!(
                                        "Set multipleUnitOnly = {} in this car's .mdl (backed up first)",
                                        !only
                                    ))
                                    .clicked()
                            {
                                action = Some((i, CarAction::SetUnitOnly(!only)));
                            }
                            if car.flags.reversible == Some(true) {
                                ui.label(RichText::new("reversible").small().color(c.ok))
                                    .on_hover_text("reversible = true in the car's .mdl");
                            }
                        });
                    }
                });
            ui.add_space(2.0);
        }
        if n > 1 {
            // Reversible trains: the first and last car and every powered car need
            // reversible = true (TPF3 docs, "Reversible trains").
            let ends_reversible = [0, n - 1].iter().all(|&i| {
                self.cars
                    .get(i)
                    .is_some_and(|c| c.flags.reversible == Some(true))
            });
            let text = if ends_reversible {
                "First and last car are reversible, so the train can drive either way (powered cars in between need it too)."
            } else {
                "Not reversible: the first and last car (and every powered car) need reversible = true for the train to drive either way."
            };
            ui.add(egui::Label::new(RichText::new(text).small().color(c.muted)).wrap());
        }

        if let Some((i, a)) = action {
            match a {
                CarAction::Turn => {
                    let p = &mut self.unit.parts[i];
                    p.forward = !p.forward;
                }
                CarAction::Up => self.unit.parts.swap(i, i - 1),
                CarAction::Down => self.unit.parts.swap(i, i + 1),
                CarAction::Duplicate => {
                    let p = self.unit.parts[i].clone();
                    self.unit.parts.insert(i + 1, p);
                }
                CarAction::Remove => {
                    self.unit.parts.remove(i);
                }
                CarAction::SetUnitOnly(v) => {
                    if let Some(Ok(f)) = self.cars.get(i).map(|c| &c.file) {
                        let f = f.clone();
                        ev = match set_unit_only(&f, v, protected.clone(), backup.clone()) {
                            Ok(()) => UnitEvent::ModelWritten,
                            Err(e) => {
                                UnitEvent::Status(format!("Couldn't change {}: {e}", f.display()))
                            }
                        };
                    }
                }
            }
            cars_changed = true;
        }

        if editable {
            ui.add_space(6.0);
            theme::section_label(ui, "Add a car");
            ui.add(
                egui::TextEdit::singleline(&mut self.add_filter)
                    .hint_text("Filter this mod's models")
                    .desired_width(f32::INFINITY),
            );
            let terms = crate::model_tree::terms(&self.add_filter);
            let here = self
                .file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            // Models in the unit's own folder first: that's where its cars live.
            let mut list: Vec<&(PathBuf, String)> = models
                .iter()
                .filter(|(_, rel)| crate::model_tree::matches(&rel.to_lowercase(), &terms))
                .collect();
            list.sort_by_key(|(p, _)| !p.starts_with(&here));
            let shown = list.len().min(12);
            let mut add: Option<PathBuf> = None;
            for (p, rel) in list.iter().take(shown) {
                ui.horizontal(|ui| {
                    if theme::small_button(ui, "+")
                        .on_hover_text("Add at the back")
                        .clicked()
                    {
                        add = Some(p.clone());
                    }
                    ui.label(RichText::new(rel).small())
                        .on_hover_text(p.display().to_string());
                });
            }
            if list.len() > shown {
                ui.label(
                    RichText::new(format!(
                        "{} more: type to narrow it down",
                        list.len() - shown
                    ))
                    .small()
                    .color(c.muted),
                );
            }
            if theme::button(ui, "Browse…")
                .on_hover_text("Pick a model file anywhere")
                .clicked()
            {
                add = rfd::FileDialog::new()
                    .add_filter("TPF3 model", &["mdl"])
                    .set_directory(&here)
                    .pick_file();
            }
            if let Some(p) = add {
                let name = mu::part_name_for(ws, &self.file, &p);
                if !mu::is_plain_relative(&name) {
                    ev = UnitEvent::Status(format!(
                        "Added {name}. It isn't in this unit's folder; the TPF3 docs only show cars named relative to the .mu.lua, so keep cars beside it if the game doesn't find this one."
                    ));
                }
                self.unit.parts.push(UnitPart::new(name));
                cars_changed = true;
            }
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let dirty = self.is_dirty();
            if theme::button_ex(ui, "Save", theme::Kind::Primary, editable && dirty)
                .on_hover_text("Write the .mu.lua. Anything else in the file stays as it is; the old file is backed up.")
                .clicked()
            {
                ev = match self.save(ws, protected.clone(), backup.clone(), false) {
                    Ok(m) => UnitEvent::Status(m),
                    Err(e) => UnitEvent::Status(format!("Not saved: {e}")),
                };
            }
            if self.disk.is_some()
                && theme::button_ex(ui, "Revert", theme::Kind::Normal, dirty)
                    .on_hover_text("Throw away the changes and read the file again")
                    .clicked()
            {
                self.revert(ws);
                cars_changed = true;
            }
            if self.disk.is_none()
                && theme::button(ui, "Discard")
                    .on_hover_text("Throw this new unit away without saving")
                    .clicked()
            {
                ev = UnitEvent::Discard;
            }
        });
        if self.changed_outside {
            ui.add(
                egui::Label::new(
                    RichText::new("This file was changed outside the editor since it was opened.")
                        .small()
                        .color(c.warn),
                )
                .wrap(),
            );
            ui.horizontal(|ui| {
                theme::button_group(ui, |ui| {
                    if theme::button(ui, "Save anyway").clicked() {
                        ev = match self.save(ws, protected.clone(), backup.clone(), true) {
                            Ok(m) => UnitEvent::Status(m),
                            Err(e) => UnitEvent::Status(format!("Not saved: {e}")),
                        };
                    }
                    if theme::button(ui, "Reload from disk").clicked() {
                        self.revert(ws);
                        cars_changed = true;
                    }
                });
            });
        }

        if cars_changed && !matches!(ev, UnitEvent::Discard) {
            self.refresh_cars(ws, Some(&protected));
            if matches!(ev, UnitEvent::None) {
                ev = UnitEvent::Changed;
            }
        }
        ev
    }

    /// Re-read the cars, e.g. after one of their files changed.
    pub fn reload_cars(&mut self, ws: &Workspace, protected: &[PathBuf]) {
        self.refresh_cars(ws, Some(protected));
    }
}

enum CarAction {
    Turn,
    Up,
    Down,
    Duplicate,
    Remove,
    SetUnitOnly(bool),
}

fn set_unit_only(
    file: &Path,
    value: bool,
    protected: Vec<PathBuf>,
    backup: PathBuf,
) -> Result<(), String> {
    let src = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let out = mu::set_multiple_unit_only(&src, value)?;
    let mut plan = WritePlan::new();
    plan.add(file.to_path_buf(), out.into_bytes());
    plan.commit(&CommitOptions {
        allow_overwrite: true,
        backup_dir: Some(backup),
        protected,
    })
    .map_err(|e| e.to_string())?;
    crashlog::action(format!("multipleUnitOnly = {value} in {}", file.display()));
    Ok(())
}

/// Every `.mu.lua` under the mod's content folder, sorted by path.
pub fn scan_units(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 12 {
                    walk(&p, out, depth + 1);
                }
            } else if mu::is_mu_file(&p) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("content"), &mut out, 0);
    out.sort();
    out
}

/// A file name for a new unit next to `beside` that isn't taken yet.
pub fn new_unit_path(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.mu.lua"));
    let mut i = 2;
    while p.exists() {
        p = dir.join(format!("{stem}_{i}.mu.lua"));
        i += 1;
    }
    p
}
