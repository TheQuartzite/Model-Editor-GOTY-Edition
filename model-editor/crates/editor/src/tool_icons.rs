//! The line drawings beside the tools' names in the Tools menu, the command menu
//! and the tools' own panels.

use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui};
use tpf3_formats::publish::Audience;

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolIcon {
    Roller,
    Sticker,
    Brush,
    Puzzle,
    Vehicle,
    Well,
    Tilt,
    Pantograph,
    Lamp,
    Camera,
    Page,
    Linked,
    Tick,
    Export,
    Import,
    Crate,
    Sliders,
    Ball,
    Cube,
    Folder,
    NewFolder,
    Magnifier,
    Download,
    Copies,
    TextBox,
    Clock,
    Door,
    Warning,
    Prompt,
    Compass,
    Flag,
    Fault,
    Bug,
    Plus,
    Minus,
    Refresh,
    Speaker,
    Swap,
    Timeline,
    Shelf,
    Scissors,
    Seat,
}

impl ToolIcon {
    /// Draw it into `rect` (a square) in one colour.
    pub fn paint(self, painter: &Painter, rect: Rect, ink: Color32) {
        // Drawn on a 24 x 24 grid.
        let k = rect.width() / 24.0;
        let at = |(x, y): (f32, f32)| rect.min + vec2(x, y) * k;
        let pen = Stroke::new((1.9 * k).max(1.2), ink);
        let points = |p: &[(f32, f32)]| p.iter().copied().map(at).collect::<Vec<Pos2>>();
        let line = |p: &[(f32, f32)]| {
            painter.add(Shape::line(points(p), pen));
        };
        let outline = |p: &[(f32, f32)]| {
            painter.add(Shape::closed_line(points(p), pen));
        };
        let solid = |p: &[(f32, f32)]| {
            painter.add(Shape::convex_polygon(points(p), ink, Stroke::NONE));
        };
        let ring = |c, r: f32| {
            painter.circle_stroke(at(c), r * k, pen);
        };
        let dot = |c, r: f32| {
            painter.circle_filled(at(c), r * k, ink);
        };
        match self {
            ToolIcon::Timeline => {
                line(&[(5.0, 2.0), (5.0, 22.0)]);
                for y in [5.0, 12.0, 19.0] {
                    dot((5.0, y), 2.6);
                    line(&[(10.5, y), (22.0, y)]);
                }
            }
            ToolIcon::Seat => {
                // Someone sitting, and a label above.
                dot((8.5, 4.5), 2.6);
                line(&[(7.5, 8.5), (8.5, 15.5), (15.5, 15.5), (16.5, 21.5)]);
                line(&[(3.0, 7.5), (4.5, 20.0), (12.0, 20.0)]);
                outline(&[(14.5, 3.0), (22.0, 3.0), (22.0, 7.5), (14.5, 7.5)]);
            }
            ToolIcon::Scissors => {
                line(&[(5.0, 2.0), (15.5, 16.5)]);
                line(&[(19.0, 2.0), (8.5, 16.5)]);
                ring((6.5, 18.7), 3.0);
                ring((17.5, 18.7), 3.0);
            }
            ToolIcon::Shelf => {
                // A menu with a tab on top and things in it.
                outline(&[
                    (2.0, 9.0),
                    (4.0, 9.0),
                    (4.0, 3.5),
                    (11.0, 3.5),
                    (11.0, 9.0),
                    (22.0, 9.0),
                    (22.0, 20.5),
                    (2.0, 20.5),
                ]);
                for x in [7.0, 12.0, 17.0] {
                    dot((x, 14.8), 1.9);
                }
            }
            ToolIcon::Roller => {
                solid(&[(2.0, 3.0), (18.0, 3.0), (18.0, 9.0), (2.0, 9.0)]);
                line(&[
                    (18.0, 6.0),
                    (22.0, 6.0),
                    (22.0, 12.5),
                    (11.0, 12.5),
                    (11.0, 16.0),
                ]);
                solid(&[(9.0, 15.0), (13.0, 15.0), (13.0, 22.5), (9.0, 22.5)]);
            }
            ToolIcon::Sticker => {
                // A picture whose corner is peeling off.
                outline(&[
                    (3.0, 3.0),
                    (21.0, 3.0),
                    (21.0, 14.0),
                    (14.0, 21.0),
                    (3.0, 21.0),
                ]);
                solid(&[(14.0, 14.0), (21.0, 14.0), (14.0, 21.0)]);
                dot((9.0, 9.0), 2.4);
            }
            ToolIcon::Brush => {
                line(&[(21.5, 2.5), (11.5, 12.5)]);
                solid(&[(19.5, 2.0), (22.0, 4.5), (13.5, 13.5), (10.5, 10.5)]);
                solid(&[
                    (9.0, 12.0),
                    (12.0, 15.0),
                    (9.5, 20.0),
                    (2.0, 22.0),
                    (5.0, 14.5),
                ]);
            }
            ToolIcon::Puzzle => outline(&[
                (3.0, 8.0),
                (8.0, 8.0),
                (7.0, 5.0),
                (8.5, 2.5),
                (11.5, 2.5),
                (13.0, 5.0),
                (12.0, 8.0),
                (17.0, 8.0),
                (17.0, 13.0),
                (20.0, 12.0),
                (22.0, 13.5),
                (22.0, 16.5),
                (20.0, 18.0),
                (17.0, 17.0),
                (17.0, 22.0),
                (3.0, 22.0),
            ]),
            ToolIcon::Vehicle => {
                // A coach from the side.
                outline(&[(2.0, 5.0), (22.0, 5.0), (22.0, 16.5), (2.0, 16.5)]);
                line(&[(2.0, 11.5), (22.0, 11.5)]);
                line(&[(8.7, 5.0), (8.7, 11.5)]);
                line(&[(15.3, 5.0), (15.3, 11.5)]);
                dot((7.0, 19.0), 2.6);
                dot((17.0, 19.0), 2.6);
            }
            ToolIcon::Speaker => {
                solid(&[(2.0, 9.0), (7.0, 9.0), (7.0, 15.0), (2.0, 15.0)]);
                solid(&[(6.5, 9.0), (13.0, 3.5), (13.0, 20.5), (6.5, 15.0)]);
                line(&[(16.0, 8.5), (17.6, 12.0), (16.0, 15.5)]);
                line(&[(19.0, 5.5), (22.0, 12.0), (19.0, 18.5)]);
            }
            ToolIcon::Tilt => {
                // A coach end-on, leaning over level rails.
                outline(&[(8.5, 2.0), (20.0, 4.5), (17.0, 18.0), (5.5, 15.5)]);
                line(&[(9.4, 6.6), (17.0, 8.3)]);
                line(&[(3.0, 21.5), (21.0, 21.5)]);
            }
            ToolIcon::Well => {
                // The roof from the side, with a recess, and an arrow into it.
                line(&[
                    (1.5, 12.0),
                    (6.0, 12.0),
                    (6.0, 20.5),
                    (18.0, 20.5),
                    (18.0, 12.0),
                    (22.5, 12.0),
                ]);
                line(&[(12.0, 2.5), (12.0, 12.0)]);
                solid(&[(8.0, 11.0), (16.0, 11.0), (12.0, 16.5)]);
            }
            ToolIcon::Pantograph => {
                line(&[(2.0, 21.5), (20.0, 21.5)]);
                line(&[(6.0, 21.5), (20.0, 14.0), (11.5, 5.0)]);
                line(&[(1.5, 7.5), (4.5, 4.0), (18.5, 4.0), (21.5, 7.5)]);
            }
            ToolIcon::Lamp => {
                // A headlight from the side, with its beam to the left.
                outline(&[
                    (12.0, 4.5),
                    (15.5, 5.0),
                    (19.0, 7.5),
                    (20.5, 12.0),
                    (19.0, 16.5),
                    (15.5, 19.0),
                    (12.0, 19.5),
                    (13.5, 12.0),
                ]);
                line(&[(9.0, 6.0), (2.5, 8.0)]);
                line(&[(10.0, 12.0), (2.5, 14.0)]);
                line(&[(9.0, 18.0), (2.5, 20.0)]);
            }
            ToolIcon::Camera => {
                outline(&[
                    (2.0, 7.0),
                    (7.0, 7.0),
                    (9.0, 4.0),
                    (15.0, 4.0),
                    (17.0, 7.0),
                    (22.0, 7.0),
                    (22.0, 20.0),
                    (2.0, 20.0),
                ]);
                ring((12.0, 13.2), 3.8);
            }
            ToolIcon::Page => {
                outline(&[(4.0, 2.0), (20.0, 2.0), (20.0, 22.0), (4.0, 22.0)]);
                line(&[(8.0, 7.5), (16.0, 7.5)]);
                line(&[(8.0, 12.0), (16.0, 12.0)]);
                line(&[(8.0, 16.5), (13.0, 16.5)]);
            }
            ToolIcon::Linked => {
                outline(&[(8.0, 2.0), (16.0, 2.0), (16.0, 8.5), (8.0, 8.5)]);
                outline(&[(2.0, 15.5), (9.0, 15.5), (9.0, 22.0), (2.0, 22.0)]);
                outline(&[(15.0, 15.5), (22.0, 15.5), (22.0, 22.0), (15.0, 22.0)]);
                line(&[(5.5, 15.5), (5.5, 12.0), (18.5, 12.0), (18.5, 15.5)]);
                line(&[(12.0, 8.5), (12.0, 12.0)]);
            }
            ToolIcon::Tick => {
                ring((12.0, 12.0), 10.0);
                line(&[(7.0, 12.5), (10.7, 16.2), (17.2, 8.5)]);
            }
            ToolIcon::Export => {
                line(&[(3.0, 13.0), (3.0, 21.5), (21.0, 21.5), (21.0, 13.0)]);
                line(&[(12.0, 16.5), (12.0, 7.0)]);
                solid(&[(7.0, 8.5), (12.0, 2.0), (17.0, 8.5)]);
            }
            ToolIcon::Import => {
                // A model going into a tray.
                line(&[(2.0, 14.0), (2.0, 21.5), (22.0, 21.5), (22.0, 14.0)]);
                outline(&[
                    (12.0, 2.0),
                    (18.0, 5.2),
                    (18.0, 11.8),
                    (12.0, 15.0),
                    (6.0, 11.8),
                    (6.0, 5.2),
                ]);
                line(&[(6.0, 5.2), (12.0, 8.5), (18.0, 5.2)]);
                line(&[(12.0, 8.5), (12.0, 15.0)]);
            }
            ToolIcon::Crate => {
                // An old crate, and an arrow to the next one.
                outline(&[(1.5, 8.0), (11.0, 8.0), (11.0, 20.5), (1.5, 20.5)]);
                line(&[(1.5, 12.2), (11.0, 12.2)]);
                line(&[(6.2, 12.2), (6.2, 20.5)]);
                line(&[(6.2, 4.0), (18.0, 4.0), (18.0, 13.0)]);
                solid(&[(13.5, 12.0), (18.0, 19.0), (22.5, 12.0)]);
            }
            ToolIcon::Sliders => {
                for (y, x) in [(5.0, 16.0), (12.0, 8.0), (19.0, 14.0)] {
                    line(&[(2.0, y), (22.0, y)]);
                    dot((x, y), 3.2);
                }
            }
            ToolIcon::Ball => {
                // A material's sample ball, half in shade.
                ring((12.0, 12.0), 9.5);
                solid(&[
                    (12.0, 2.5),
                    (16.8, 3.8),
                    (20.2, 7.2),
                    (21.5, 12.0),
                    (20.2, 16.8),
                    (16.8, 20.2),
                    (12.0, 21.5),
                ]);
            }
            ToolIcon::Cube => {
                outline(&[
                    (12.0, 2.0),
                    (21.0, 7.0),
                    (21.0, 17.0),
                    (12.0, 22.0),
                    (3.0, 17.0),
                    (3.0, 7.0),
                ]);
                line(&[(3.0, 7.0), (12.0, 12.0), (21.0, 7.0)]);
                line(&[(12.0, 12.0), (12.0, 22.0)]);
            }
            ToolIcon::Folder => {
                outline(&[
                    (2.0, 4.0),
                    (9.0, 4.0),
                    (11.5, 7.5),
                    (22.0, 7.5),
                    (22.0, 20.0),
                    (2.0, 20.0),
                ]);
                line(&[(2.0, 11.5), (22.0, 11.5)]);
            }
            ToolIcon::NewFolder => {
                // The folder, with a plus in place of its corner.
                line(&[
                    (12.0, 20.0),
                    (2.0, 20.0),
                    (2.0, 4.0),
                    (9.0, 4.0),
                    (11.5, 7.5),
                    (22.0, 7.5),
                    (22.0, 11.0),
                ]);
                line(&[(18.0, 13.5), (18.0, 22.5)]);
                line(&[(13.5, 18.0), (22.5, 18.0)]);
            }
            ToolIcon::Magnifier => {
                ring((10.0, 10.0), 7.5);
                line(&[(15.5, 15.5), (22.0, 22.0)]);
            }
            ToolIcon::Download => {
                line(&[(3.0, 13.0), (3.0, 21.5), (21.0, 21.5), (21.0, 13.0)]);
                line(&[(12.0, 2.0), (12.0, 11.5)]);
                solid(&[(7.0, 10.5), (17.0, 10.5), (12.0, 17.0)]);
            }
            ToolIcon::Copies => {
                outline(&[(8.0, 7.0), (21.0, 7.0), (21.0, 22.0), (8.0, 22.0)]);
                line(&[(3.5, 17.0), (3.5, 2.0), (16.0, 2.0)]);
            }
            ToolIcon::TextBox => {
                // A name being typed: a box with the text cursor in it.
                line(&[(11.0, 6.5), (2.0, 6.5), (2.0, 17.5), (11.0, 17.5)]);
                line(&[(19.0, 6.5), (22.0, 6.5), (22.0, 17.5), (19.0, 17.5)]);
                line(&[(15.0, 3.0), (15.0, 21.0)]);
                line(&[(12.5, 3.0), (17.5, 3.0)]);
                line(&[(12.5, 21.0), (17.5, 21.0)]);
                line(&[(5.5, 12.0), (10.5, 12.0)]);
            }
            ToolIcon::Clock => {
                ring((12.0, 12.0), 10.0);
                line(&[(12.0, 6.0), (12.0, 12.5), (16.5, 15.0)]);
            }
            ToolIcon::Door => {
                line(&[(13.0, 6.5), (13.0, 2.5), (3.0, 2.5), (3.0, 21.5)]);
                line(&[(3.0, 21.5), (13.0, 21.5), (13.0, 17.5)]);
                line(&[(8.0, 12.0), (17.0, 12.0)]);
                solid(&[(16.0, 7.5), (22.0, 12.0), (16.0, 16.5)]);
            }
            ToolIcon::Warning => {
                outline(&[(12.0, 2.5), (22.5, 21.0), (1.5, 21.0)]);
                line(&[(12.0, 9.0), (12.0, 14.5)]);
                dot((12.0, 17.6), 1.3);
            }
            ToolIcon::Prompt => {
                outline(&[(2.0, 4.0), (22.0, 4.0), (22.0, 20.0), (2.0, 20.0)]);
                line(&[(6.0, 8.5), (10.0, 12.0), (6.0, 15.5)]);
                line(&[(12.0, 15.5), (18.0, 15.5)]);
            }
            ToolIcon::Compass => {
                ring((12.0, 12.0), 10.0);
                solid(&[(17.0, 7.0), (13.6, 13.6), (10.4, 10.4)]);
                outline(&[(7.0, 17.0), (10.4, 10.4), (13.6, 13.6)]);
            }
            ToolIcon::Flag => {
                line(&[(5.0, 1.5), (5.0, 22.5)]);
                solid(&[(5.0, 3.0), (20.0, 8.0), (5.0, 13.0)]);
            }
            ToolIcon::Fault => {
                outline(&[(4.0, 2.0), (20.0, 2.0), (20.0, 22.0), (4.0, 22.0)]);
                line(&[(12.0, 6.5), (12.0, 13.5)]);
                dot((12.0, 17.2), 1.4);
            }
            ToolIcon::Bug => {
                line(&[(8.0, 2.0), (10.0, 5.5)]);
                line(&[(16.0, 2.0), (14.0, 5.5)]);
                solid(&[
                    (8.0, 9.0),
                    (8.5, 6.5),
                    (12.0, 5.0),
                    (15.5, 6.5),
                    (16.0, 9.0),
                ]);
                outline(&[
                    (7.0, 9.0),
                    (17.0, 9.0),
                    (17.0, 17.0),
                    (12.0, 22.0),
                    (7.0, 17.0),
                ]);
                line(&[(12.0, 9.0), (12.0, 21.0)]);
                for (y, out) in [(11.0, 8.0), (14.5, 14.5), (18.0, 21.0)] {
                    line(&[(7.0, y - 0.5), (2.0, out)]);
                    line(&[(17.0, y - 0.5), (22.0, out)]);
                }
            }
            ToolIcon::Plus | ToolIcon::Minus => {
                outline(&[(3.0, 3.0), (21.0, 3.0), (21.0, 21.0), (3.0, 21.0)]);
                line(&[(7.5, 12.0), (16.5, 12.0)]);
                if self == ToolIcon::Plus {
                    line(&[(12.0, 7.5), (12.0, 16.5)]);
                }
            }
            ToolIcon::Swap => {
                line(&[(2.0, 7.5), (15.0, 7.5)]);
                solid(&[(14.5, 2.5), (22.0, 7.5), (14.5, 12.5)]);
                line(&[(22.0, 17.0), (9.0, 17.0)]);
                solid(&[(9.5, 12.0), (2.0, 17.0), (9.5, 22.0)]);
            }
            ToolIcon::Refresh => {
                // Most of a circle, clockwise from the right, with a head on it.
                let round = |i: i32| {
                    let a = (i as f32 * 15.0 + 20.0).to_radians();
                    (12.0 + 9.0 * a.cos(), 12.0 + 9.0 * a.sin())
                };
                line(&(0..=19).map(round).collect::<Vec<_>>());
                solid(&[(22.5, 3.0), (22.5, 11.0), (14.5, 9.5)]);
            }
        }
    }

    /// Its place in a row of widgets.
    pub fn show(self, ui: &mut Ui, side: f32, ink: Color32) {
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
        self.paint(ui.painter(), rect, ink);
    }
}

/// A command for one of the menu bar's menus.
pub fn menu_entry(icon: ToolIcon, name: &str, shortcut: &str, about: &str) -> theme::Entry {
    theme::Entry {
        icon: std::sync::Arc::new(move |p, r, ink| icon.paint(p, r, ink)),
        name: name.into(),
        shortcut: shortcut.into(),
        about: about.into(),
        news: None,
    }
}

/// The top of a tool's panel: its picture and name, and × to close it. Returns
/// false once that is clicked.
pub fn panel_title(ui: &mut Ui, icon: ToolIcon, name: &str) -> bool {
    let mut open = true;
    ui.horizontal(|ui| {
        icon.show(ui, 20.0, theme::p().accent);
        ui.label(
            eframe::egui::RichText::new(name)
                .family(theme::semibold())
                .size(16.0)
                .color(theme::p().text),
        );
        ui.with_layout(
            eframe::egui::Layout::right_to_left(eframe::egui::Align::Center),
            |ui| {
                if theme::button(ui, "×").on_hover_text("Close").clicked() {
                    open = false;
                }
            },
        );
    });
    open
}

/// The heading of one step in a tool's panel, with a line above it.
pub fn step(ui: &mut Ui, name: &str) {
    ui.add_space(6.0);
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    ui.painter().hline(x, y, Stroke::new(1.0, theme::p().line));
    ui.add_space(8.0);
    theme::section_label(ui, name);
    ui.add_space(2.0);
}

/// One line of a form: its name in a column of its own, so that what follows
/// lines up from row to row.
pub fn form_row<R>(ui: &mut Ui, name: &str, hint: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let h = ui.spacing().interact_size.y;
        let (rect, r) = ui.allocate_exact_size(vec2(86.0, h), Sense::hover());
        ui.painter().text(
            pos2(rect.left(), rect.center().y),
            eframe::egui::Align2::LEFT_CENTER,
            name,
            eframe::egui::TextStyle::Body.resolve(ui.style()),
            theme::p().text_dim,
        );
        if !hint.is_empty() {
            r.on_hover_text(hint);
        }
        add(ui)
    })
    .inner
}

/// The row that asks who a new mod is meant for.
pub fn meant_for_row(ui: &mut Ui, choice: &mut Option<Audience>, usual: Audience) {
    form_row(ui, "Meant for", MEANT_FOR, |ui| {
        let w = ui.available_width();
        if let Some(a) = meant_for_box(ui, w, choice.unwrap_or(usual)) {
            *choice = Some(a);
        }
    });
}

pub const MEANT_FOR: &str = "Decides whether Validate also notes what Mod.io or the consoles will probably object to. It never stops you from saving or exporting.";

/// The drop-down alone. Returns a new choice.
pub fn meant_for_box(ui: &mut Ui, width: f32, now: Audience) -> Option<Audience> {
    let labels = Audience::ALL.map(Audience::label);
    let at = Audience::ALL.iter().position(|a| *a == now);
    theme::dropdown(ui, "meant-for", width, &labels, at, "").map(|i| Audience::ALL[i])
}

/// Number boxes of equal width across the rest of a [`form_row`]. Each is what
/// stands before the number, the number, how much a drag changes it, its range and
/// what stands after it. True if one was changed.
pub fn numbers(
    ui: &mut Ui,
    fields: &mut [(&str, &mut f64, f64, std::ops::RangeInclusive<f64>, &str)],
) -> bool {
    let n = fields.len().max(1) as f32;
    let gap = ui.spacing().item_spacing.x;
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let w = (row.width() - gap * (n - 1.0)) / n;
    let mut changed = false;
    for (i, (before, v, speed, range, after)) in fields.iter_mut().enumerate() {
        let decimals = match *after {
            " more" | " stops" | " rows" | " left" | " right" => 0,
            "°" => 1,
            " along" | " across" | " high" => 2,
            _ => 3,
        };
        let drag = eframe::egui::DragValue::new(*v)
            .speed(*speed)
            .range(range.clone())
            .max_decimals(decimals)
            .prefix(*before)
            .suffix(*after);
        let left = row.left() + (w + gap) * i as f32;
        let cell = Rect::from_min_size(pos2(left, row.top()), vec2(w, row.height()));
        changed |= ui
            .put(cell, drag)
            .on_hover_text("Drag to change it, or click to type")
            .changed();
    }
    changed
}

/// How wide a [`reset_button`] is.
pub const RESET: f32 = 24.0;

/// A small round arrow that puts one value back. Without anything to put back it
/// only keeps the place free, so that the rows line up.
pub fn reset_button(ui: &mut Ui, on: bool, hint: &str) -> bool {
    let size = vec2(RESET, ui.spacing().interact_size.y);
    if !on {
        ui.allocate_exact_size(size, Sense::hover());
        return false;
    }
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Button, true, "Reset"));
    let c = theme::p();
    let col = if r.hovered() || r.has_focus() {
        c.accent
    } else {
        c.text_dim
    };
    let (mid, radius) = (rect.center(), 5.0);
    let on_ring = |deg: f32| mid + radius * eframe::egui::Vec2::angled(deg.to_radians());
    let ring: Vec<_> = (0..=20)
        .map(|i| on_ring(-150.0 + 14.0 * i as f32))
        .collect();
    let start = ring[0];
    let line = Stroke::new(1.6, col);
    ui.painter().line(ring, line);
    ui.painter().line(
        vec![start - vec2(0.5, 4.5), start, start + vec2(4.5, 0.0)],
        line,
    );
    r.on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}

/// Keep what scrolls clear of the scroll bar, for a panel made of full-width rows.
pub fn clear_of_scroll_bar(ui: &mut Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_allocated_width = scroll.floating_width + 2.0;
}
