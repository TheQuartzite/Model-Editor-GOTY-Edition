//! A list of a model's parts to tick, in groups with plain names: Doors, Windows,
//! Bogies and so on. A group opens to its parts, and a part that is there more than
//! once, or has more than one material, to the names it has in the files.

use std::collections::BTreeMap;

use eframe::egui::collapsing_header::CollapsingState;
use eframe::egui::{self, RichText};
use tpf3_formats::panwell::PartKey;
use tpf3_formats::parts::leaf;
use tpf3_formats::splice::kinds::{plain, Kind};
use tpf3_formats::splice::{Choices, Reached};

use crate::theme;

pub type Kinds = BTreeMap<PartKey, Kind>;

/// Tickable parts in groups. True if any were ticked or unticked. `cuts`: say which
/// are cut through.
pub fn show(
    ui: &mut egui::Ui,
    id: &str,
    list: &[Reached],
    kinds: &Kinds,
    cuts: bool,
    choices: &mut Choices,
) -> bool {
    let mut groups: BTreeMap<Kind, BTreeMap<String, Vec<&Reached>>> = BTreeMap::new();
    for p in list {
        let kind = kinds.get(&p.key).copied().unwrap_or(Kind::Other);
        let same = groups.entry(kind).or_default();
        same.entry(plain(&p.key.0)).or_default().push(p);
    }
    let few = list.len() < 6;
    let mut changed = false;
    ui.spacing_mut().item_spacing.y = 4.0;
    for (kind, families) in &groups {
        let all: Vec<&Reached> = families.values().flatten().copied().collect();
        let head = Row {
            id: ui.make_persistent_id((id, kind)),
            name: RichText::new(kind.name()).family(theme::semibold()),
            parts: &all,
            side: side(&all, cuts),
            open: few,
            hint: None,
        };
        changed |= head.show(ui, choices, |ui, choices| {
            let mut changed = false;
            for (name, parts) in families {
                if let [one] = parts[..] {
                    let mut on = one.ticked;
                    ui.horizontal(|ui| {
                        ui.add_space(ui.spacing().indent);
                        if ui
                            .checkbox(&mut on, name)
                            .on_hover_text(in_files(&one.key))
                            .changed()
                        {
                            choices.insert(one.key.clone(), on);
                            changed = true;
                        }
                        if cuts && !one.whole {
                            note(ui, "cut through");
                        }
                    });
                    continue;
                }
                let family = Row {
                    id: ui.make_persistent_id((id, kind, name)),
                    name: RichText::new(name),
                    parts,
                    side: side(parts, cuts),
                    open: false,
                    hint: Some("Open it for the names in the files"),
                };
                changed |= family.show(ui, choices, |ui, choices| {
                    let mut changed = false;
                    for p in parts {
                        let mut on = p.ticked;
                        let name = RichText::new(in_files(&p.key)).small();
                        if ui.checkbox(&mut on, name).changed() {
                            choices.insert(p.key.clone(), on);
                            changed = true;
                        }
                    }
                    changed
                });
            }
            changed
        });
    }
    changed
}

/// The node's name and its material's, as the files have them.
fn in_files(key: &PartKey) -> String {
    match leaf(&key.1) {
        "" => key.0.clone(),
        m => format!("{} · {m}", key.0),
    }
}

/// How many there are, and whether the box cuts any of them.
fn side(parts: &[&Reached], cuts: bool) -> String {
    let some = parts.iter().filter(|p| p.ticked).count();
    let mut out = match parts.len() {
        n if some > 0 && some < n => format!("{some} of {n} parts"),
        1 => String::new(),
        n => format!("{n} parts"),
    };
    if cuts && parts.iter().any(|p| !p.whole) {
        out.push_str(if out.is_empty() { "" } else { " · " });
        out.push_str("cut through");
    }
    out
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add(
            egui::Label::new(RichText::new(text).small().color(theme::p().muted))
                .truncate()
                .selectable(false),
        );
    });
}

/// A line that opens, with one tick for all that is in it.
struct Row<'a> {
    id: egui::Id,
    name: RichText,
    parts: &'a [&'a Reached],
    side: String,
    open: bool,
    hint: Option<&'a str>,
}

impl Row<'_> {
    fn show(
        self,
        ui: &mut egui::Ui,
        choices: &mut Choices,
        body: impl FnOnce(&mut egui::Ui, &mut Choices) -> bool,
    ) -> bool {
        let mut changed = false;
        let mut toggled = false;
        let state = CollapsingState::load_with_default_open(ui.ctx(), self.id, self.open);
        let header = state.show_header(ui, |ui| {
            let ticked = self.parts.iter().filter(|p| p.ticked).count();
            let mut on = ticked == self.parts.len();
            let some = ticked > 0 && !on;
            if ui
                .add(egui::Checkbox::without_text(&mut on).indeterminate(some))
                .changed()
            {
                for p in self.parts {
                    choices.insert(p.key.clone(), on);
                }
                changed = true;
            }
            let mut r = ui.add(
                egui::Label::new(self.name)
                    .sense(egui::Sense::click())
                    .selectable(false),
            );
            if let Some(h) = self.hint {
                r = r.on_hover_text(h);
            }
            toggled = r.clicked();
            note(ui, &self.side);
        });
        header.body(|ui| changed |= body(ui, choices));
        if toggled {
            let mut s = CollapsingState::load_with_default_open(ui.ctx(), self.id, self.open);
            s.toggle(ui);
            s.store(ui.ctx());
        }
        changed
    }
}
