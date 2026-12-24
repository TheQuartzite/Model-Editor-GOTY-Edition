//! The Changes by tool window, and how a change is drawn there and in the update
//! bar.

use blueprint as theme;
use egui::{pos2, vec2, Color32, Rect, RichText, ScrollArea, Sense, Ui};

use crate::{Change, Kind, Log, Version};

pub fn colour(kind: Kind) -> Color32 {
    let c = theme::p();
    match kind {
        Kind::New => c.accent,
        Kind::Changed => c.warn,
        Kind::Fixed => c.ok,
    }
}

/// What the menus and tooltips say about a tool that is marked.
pub fn news(log: &Log, tool: &str) -> Option<theme::News> {
    let (v, c) = log.news(tool)?;
    let how = match c.kind {
        Kind::New => "Added",
        _ => "Changed",
    };
    Some(theme::News {
        when: format!("{how} in {}", v.number),
        text: c.text.clone(),
    })
}

fn heading(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text)
        .family(theme::semibold())
        .size(size)
        .color(theme::p().text)
}

/// A change: its kind, title and text. `tool` puts the tool's name before the
/// title.
fn change(ui: &mut Ui, c: &Change, tool: bool) {
    ui.horizontal(|ui| {
        theme::still_tag(ui, c.kind.name(), colour(c.kind));
        let title = if tool && c.tool != c.title {
            format!("{}: {}", c.tool, c.title)
        } else {
            c.title.clone()
        };
        ui.add(egui::Label::new(heading(title, 14.0)).wrap());
    });
    ui.add(egui::Label::new(RichText::new(&c.text).color(theme::p().text_dim)).wrap());
}

/// The notes of the versions an update brings, up to three side by side.
pub fn notes(ui: &mut Ui, versions: &[Version]) {
    let across = versions.len().clamp(1, 3);
    for (i, row) in versions.chunks(across).enumerate() {
        if i > 0 {
            ui.separator();
        }
        ui.columns(across, |cols| {
            for (ui, v) in cols.iter_mut().zip(row) {
                ui.horizontal(|ui| {
                    ui.label(heading(&v.number, 18.0));
                    ui.weak(v.day());
                });
                for c in &v.changes {
                    ui.add_space(4.0);
                    change(ui, c, true);
                }
                ui.add_space(6.0);
            }
        });
    }
}

/// Where a tool is, as its app says it.
#[derive(Default)]
pub struct Place {
    /// Such as "Tools › Decals".
    pub at: String,
    /// The window's Show it button can open it.
    pub opens: bool,
}

/// The Changes by tool window.
#[derive(Default)]
pub struct ChangesWindow {
    pub open: bool,
    query: String,
    /// The tool picked. None: all of them.
    tool: Option<String>,
}

fn matches(query: &str, v: &Version, c: &Change) -> bool {
    let all = format!(
        "{} {} {} {} {}",
        c.tool,
        c.title,
        c.text,
        v.number,
        c.kind.name()
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| all.contains(w))
}

impl ChangesWindow {
    /// Shows the window while it's open. `place` says where a tool is. Returns
    /// the tool to show, once Show it is pressed.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        log: &mut Log,
        place: impl Fn(&str) -> Place,
    ) -> Option<String> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut show = None;
        egui::Window::new(title)
            .open(&mut open)
            .default_size([860.0, 540.0])
            .min_size([620.0, 320.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .collapsible(false)
            .show(ctx, |ui| {
                egui::Panel::left("changes_tools")
                    .resizable(true)
                    .default_size(240.0)
                    .show(ui, |ui| self.list(ui, log));
                egui::CentralPanel::default().show(ui, |ui| {
                    show = self.changes(ui, log, place);
                });
            });
        // Show it closes the window, which would cover the tool.
        self.open = open && show.is_none();
        show
    }

    fn list(&mut self, ui: &mut Ui, log: &mut Log) {
        ui.add_space(2.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search changes")
                .desired_width(f32::INFINITY),
        );
        if r.changed() {
            // What was picked may not hold what is looked for.
            self.tool = None;
        }
        ui.add_space(4.0);
        if log.any_news() {
            egui::Panel::bottom("changes_marks")
                .show_separator_line(false)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    if theme::small_button(ui, "Clear the marks")
                        .on_hover_text("Takes the New marks off every tool")
                        .clicked()
                    {
                        log.clear_marks();
                    }
                    ui.add_space(4.0);
                });
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if theme::noted_row(ui, "All tools", "", self.tool.is_none()).clicked() {
                    self.tool = None;
                }
                let mut found = false;
                let mut picked = None;
                for (tool, version) in log.tools() {
                    let any = log.versions.iter().any(|v| {
                        v.changes
                            .iter()
                            .any(|c| c.tool == tool && matches(&self.query, v, c))
                    });
                    if !any {
                        continue;
                    }
                    found = true;
                    let chosen = self.tool.as_deref() == Some(tool);
                    let r = theme::noted_row(ui, tool, version, chosen);
                    if log.news(tool).is_some() {
                        // Between the name and the version.
                        let at = pos2(r.rect.right() - 66.0, r.rect.center().y);
                        theme::news_mark(ui.painter(), at);
                    }
                    if r.clicked() {
                        picked = Some(tool.to_owned());
                    }
                }
                if let Some(t) = picked {
                    log.used(&t);
                    self.tool = Some(t);
                }
                if !found {
                    ui.add_space(6.0);
                    ui.weak("No change has all of these words.");
                }
            });
    }

    fn changes(&self, ui: &mut Ui, log: &Log, place: impl Fn(&str) -> Place) -> Option<String> {
        let mut show = None;
        ui.horizontal(|ui| {
            ui.label(heading(self.tool.as_deref().unwrap_or("All tools"), 19.0));
            if let Some(t) = &self.tool {
                let p = place(t);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if p.opens && theme::plain_button(ui, "Show it").clicked() {
                        show = Some(t.clone());
                    }
                    ui.add(egui::Label::new(RichText::new(p.at).weak()).truncate());
                });
            }
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("changes", &self.tool))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let found: Vec<(&Version, &Change)> = log
                    .versions
                    .iter()
                    .flat_map(|v| v.changes.iter().map(move |c| (v, c)))
                    .filter(|(_, c)| self.tool.as_ref().is_none_or(|t| *t == c.tool))
                    .filter(|(v, c)| matches(&self.query, v, c))
                    .collect();
                for (i, (v, c)) in found.iter().enumerate() {
                    let again = i > 0 && found[i - 1].0.number == v.number;
                    let last = i + 1 == found.len();
                    self.entry(ui, (!again).then_some(*v), c, i == 0, last);
                }
            });
        show
    }

    /// A change with its version and day on the left, on a line that joins them.
    fn entry(&self, ui: &mut Ui, v: Option<&Version>, c: &Change, first: bool, last: bool) {
        const SIDE: f32 = 86.0;
        const TEXT: f32 = SIDE + 26.0;
        let col = theme::p();
        ui.spacing_mut().item_spacing.y = 3.0;
        let space = ui.available_rect_before_wrap();
        let inner = Rect::from_min_max(space.min + vec2(TEXT, 0.0), space.max);
        let used = ui
            .scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                change(ui, c, self.tool.is_none());
                ui.add_space(16.0);
                ui.min_rect()
            })
            .inner;
        let p = ui.painter();
        let mid = space.top() + 9.0;
        if let Some(v) = v {
            let right = space.left() + SIDE;
            let font = egui::FontId::new(14.0, theme::semibold());
            let r = p.text(
                pos2(right, mid),
                egui::Align2::RIGHT_CENTER,
                &v.number,
                font,
                col.text,
            );
            p.text(
                pos2(right, r.bottom() + 1.0),
                egui::Align2::RIGHT_TOP,
                v.day(),
                egui::FontId::proportional(11.5),
                col.muted,
            );
        }
        let x = space.left() + SIDE + 12.0;
        let top = if first { mid } else { space.top() };
        let bottom = if last { mid } else { used.bottom() + 3.0 };
        p.vline(x, top..=bottom, egui::Stroke::new(1.0, col.line_strong));
        theme::parallelogram(p, x - 6.0, mid - 5.0, 9.0, 10.0, 3.0, colour(c.kind));
        ui.allocate_rect(
            Rect::from_min_max(space.min, pos2(space.right(), used.bottom())).intersect(space),
            Sense::hover(),
        );
    }
}
