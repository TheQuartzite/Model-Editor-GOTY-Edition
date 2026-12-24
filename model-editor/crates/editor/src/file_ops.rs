//! The small window for copying or renaming a model (.mdl) or material (.mtl)
//! of the open mod. It looks up every file that points at it once, in the
//! background, then shows exactly what will change for the name being typed.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui::{self, RichText};
use tpf3_formats::fileops::{self, Op, Plan, Referrer};
use tpf3_formats::path::Resolved;
use tpf3_formats::workspace::Workspace;

use crate::theme;

pub enum FileOpEvent {
    None,
    Close,
    Apply(Box<Plan>),
}

pub struct FileOpWindow {
    pub op: Op,
    pub file: PathBuf,
    from: Resolved,
    name: String,
    /// For a material copy: the open model, which can be pointed at the copy.
    model_file: Option<PathBuf>,
    use_in_model: bool,
    /// Renaming onto a file that already exists: also remove the old file.
    remove_source: bool,
    /// The name as typed is a file that already exists.
    dest_exists: bool,
    refs: Option<Vec<Referrer>>,
    job: Option<mpsc::Receiver<Vec<Referrer>>>,
    /// The plan for the name as typed, worked out when the name changes.
    plan: Option<(String, bool, bool, Result<Plan, String>)>,
    focus: bool,
}

impl FileOpWindow {
    /// `model_file` is the open model, offered as the user of a copied material.
    pub fn new(
        ws: &Workspace,
        op: Op,
        file: &Path,
        model_file: Option<PathBuf>,
    ) -> Result<Self, String> {
        let from = fileops::source_of(ws, file)?;
        let stem = from
            .content_path
            .rsplit('/')
            .next()
            .and_then(|n| n.rsplit_once('.'))
            .map_or(String::new(), |(s, _)| s.to_string());
        let name = match op {
            Op::Copy => format!("{stem}_copy"),
            Op::Rename => stem,
        };
        let (tx, rx) = mpsc::channel();
        let ws2 = ws.clone();
        let source = from.content_path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fileops::find_references(&ws2, &source));
        });
        let is_mtl = from.content_path.to_ascii_lowercase().ends_with(".mtl");
        Ok(FileOpWindow {
            op,
            file: file.to_path_buf(),
            from,
            name,
            model_file: model_file.filter(|_| is_mtl && op == Op::Copy),
            use_in_model: true,
            remove_source: false,
            dest_exists: false,
            refs: None,
            job: Some(rx),
            plan: None,
            focus: true,
        })
    }

    fn kind(&self) -> &'static str {
        if self
            .from
            .content_path
            .to_ascii_lowercase()
            .ends_with(".mtl")
        {
            "material"
        } else {
            "model"
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, ws: &Workspace) -> FileOpEvent {
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(r) => {
                    self.refs = Some(r);
                    self.job = None;
                    self.plan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.refs = Some(Vec::new());
                    self.job = None;
                }
            }
        }
        let mut open = true;
        let mut event = FileOpEvent::None;
        let title = match self.op {
            Op::Copy => format!("Copy {}", self.kind()),
            Op::Rename => format!("Rename {}", self.kind()),
        };
        egui::Window::new(title)
            .open(&mut open)
            .default_width(520.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.label(RichText::new(format!("/{}", self.from.content_path)).monospace());
                ui.add_space(6.0);
                ui.label("New name:");
                let r = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("e.g. body_red"),
                    )
                    .on_hover_text(
                        "A new file name keeps it in the same folder. To put it in another \
                         folder, type the path below content/, e.g. vehicle/bus/red/body.",
                    );
                if std::mem::take(&mut self.focus) {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    event = FileOpEvent::Close;
                }
                if let Some(m) = &self.model_file {
                    let name = m
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    ui.checkbox(&mut self.use_in_model, format!("Use the copy in {name}"))
                        .on_hover_text(
                            "Point the open model at the new material, so you can change it \
                             without touching other models that share the original.",
                        );
                }
                ui.add_space(6.0);

                let Some(refs) = &self.refs else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking for files that use it…");
                    });
                    return;
                };
                let key = self.name.clone();
                let use_in = self.use_in_model;
                let remove = self.remove_source;
                if self
                    .plan
                    .as_ref()
                    .is_none_or(|(k, u, r, _)| *k != key || *u != use_in || *r != remove)
                {
                    let point: Vec<PathBuf> =
                        self.model_file.iter().filter(|_| use_in).cloned().collect();
                    let p =
                        fileops::plan(ws, self.op, &self.file, &self.name, refs, &point, remove);
                    self.dest_exists = matches!(
                        fileops::destination(ws, &self.from, &self.name),
                        Ok((_, true))
                    );
                    self.plan = Some((key, use_in, remove, p));
                }
                if self.dest_exists && self.op == Op::Rename {
                    let old = self.from.content_path.rsplit('/').next().unwrap_or("");
                    ui.checkbox(&mut self.remove_source, format!("Also delete {old}"))
                        .on_hover_text(
                            "Remove the old file once nothing points at it. It goes to the \
                             editor's backups first, and Undo brings it back.",
                        );
                }
                let Some((_, _, _, plan)) = &self.plan else {
                    return;
                };
                let existing = matches!(plan, Ok(p) if p.existing);
                let ok = match plan {
                    Err(e) => {
                        ui.colored_label(theme::p().warn, e);
                        false
                    }
                    Ok(p) => {
                        describe(ui, p, refs);
                        true
                    }
                };
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = match self.op {
                        _ if existing => "Use existing",
                        Op::Copy => "Copy",
                        Op::Rename => "Rename",
                    };
                    let go = theme::button_ex(ui, label, theme::Kind::Primary, ok).on_hover_text(
                        "Files that change are backed up first, and Undo puts everything back.",
                    );
                    if ok && (go.clicked() || enter) {
                        if let Some((_, _, _, Ok(p))) = self.plan.take() {
                            event = FileOpEvent::Apply(Box::new(p));
                        }
                    }
                    if theme::button(ui, "Cancel").clicked() {
                        event = FileOpEvent::Close;
                    }
                });
            });
        if !open {
            return FileOpEvent::Close;
        }
        event
    }
}

/// What the plan will do, in plain words.
fn describe(ui: &mut egui::Ui, p: &Plan, refs: &[Referrer]) {
    let muted = theme::p().muted;
    if p.existing {
        ui.label(format!(
            "/{} already exists. Nothing is overwritten: the paths below are pointed at it instead.",
            p.to.content_path
        ));
        if p.op == Op::Rename && !p.remove_source {
            ui.label(RichText::new("The old file stays where it is.").color(muted));
        }
    } else {
        let verb = match p.op {
            Op::Copy => "Creates",
            Op::Rename => "Moves it to",
        };
        ui.label(format!("{verb} /{}", p.to.content_path));
    }
    for (_, to) in &p.companions {
        ui.label(
            RichText::new(format!(
                "with {}",
                to.file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default()
            ))
            .small()
            .color(muted),
        );
    }
    if !p.own_changes.is_empty() {
        ui.label(format!(
            "{} path{} inside it change so they still point at the same files.",
            p.own_changes.len(),
            if p.own_changes.len() == 1 { "" } else { "s" }
        ));
    }
    let n = p.reference_count();
    match (p.op, n) {
        (_, 0) if p.existing => {}
        (Op::Rename, 0) if refs.is_empty() => {
            ui.label(RichText::new("No other file in this mod uses it.").color(muted));
        }
        (Op::Copy, 0) => {
            let users = refs.len();
            if users > 0 {
                ui.label(
                    RichText::new(format!(
                        "{users} file{} still use{} the original.",
                        if users == 1 { "" } else { "s" },
                        if users == 1 { "s" } else { "" }
                    ))
                    .color(muted),
                );
            }
        }
        _ => {
            ui.label(format!(
                "Updates {n} path{} in {} file{}:",
                if n == 1 { "" } else { "s" },
                p.edits.len(),
                if p.edits.len() == 1 { "" } else { "s" }
            ));
        }
    }
    if !p.edits.is_empty() || !p.own_changes.is_empty() {
        egui::CollapsingHeader::new("Show every change")
            .id_salt("file_op_changes")
            .default_open(p.edits.len() <= 3)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for e in &p.edits {
                            ui.label(RichText::new(format!("/{}", e.content_path)).strong());
                            for (a, b) in &e.changes {
                                ui.label(
                                    RichText::new(format!("  {a}  →  {b}")).monospace().small(),
                                );
                            }
                        }
                        if !p.own_changes.is_empty() {
                            ui.label(RichText::new(format!("/{}", p.to.content_path)).strong());
                            for (a, b) in &p.own_changes {
                                ui.label(
                                    RichText::new(format!("  {a}  →  {b}")).monospace().small(),
                                );
                            }
                        }
                    });
            });
    }
}
