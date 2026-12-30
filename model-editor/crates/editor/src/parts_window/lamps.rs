//! Step 3 of adding a part: its headlights and taillights. A window shows the part
//! head on; each light is dragged onto its lens there, and all of them go onto the
//! model with the part.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, pos2, vec2, Color32, Key, Rect, Sense, Stroke};
use tpf3_formats::lamps::{self, Face, Lamp, LampKind, Look, Picture};
use tpf3_formats::parts::{self, leaf, Change, Copy, SourceModel};
use tpf3_formats::workspace::Workspace;

use super::{wrapped, PartsWindow};
use crate::theme;
use crate::tool_icons::{form_row, numbers, step};
use crate::viewport::Extra;

/// Longest side of the drawing, in pixels.
const SIDE: u32 = 1000;

type Drawn = Option<(Picture, Vec<Lamp>)>;

#[derive(Default)]
pub(super) struct Setup {
    open: bool,
    /// The window opened by itself for this model already.
    offered: bool,
    /// Seen from there; `None` until the part has been looked at.
    face: Option<Face>,
    drawing: Option<Receiver<Drawn>>,
    picture: Option<Picture>,
    texture: Option<egui::TextureHandle>,
    /// Where lights were found by themselves.
    found: Vec<Lamp>,
    lamps: Vec<Lamp>,
    /// They were put there by hand, so another look at the part leaves them alone.
    touched: bool,
    chosen: Option<usize>,
    /// The size is being dragged, not the place.
    sizing: bool,
    look: Look,
    /// Light sources the part has already.
    own_lights: usize,
}

impl Setup {
    /// What the lights would write, to notice a change.
    pub(super) fn key(&self) -> String {
        if self.lamps.is_empty() {
            return String::new();
        }
        format!("{:?}", (&self.lamps, self.look, self.face))
    }

    pub(super) fn add(
        &self,
        file: &Path,
        copies: &[Copy],
        change: Change,
    ) -> Result<Change, String> {
        match &self.picture {
            Some(p) if !self.lamps.is_empty() => {
                lamps::add(file, p, &self.lamps, &self.look, copies, change)
            }
            _ if self.lamps.is_empty() => Ok(change),
            _ => Err("the drawing of the part isn't ready yet".into()),
        }
    }

    pub(super) fn ghost(&self, places: &[(bool, bool, [f64; 16])]) -> Vec<Extra> {
        let Some(pic) = &self.picture else {
            return Vec::new();
        };
        self.lamps
            .iter()
            .map(|l| {
                let shape = lamps::shape(pic, l);
                Extra {
                    triangles: places
                        .iter()
                        .flat_map(|(_, _, m)| shape.iter().map(|p| parts::apply(m, *p)))
                        .map(|p| p.map(|v| v as f32))
                        .collect(),
                    color: tint(l.kind),
                    alpha: 1.0,
                }
            })
            .collect()
    }

    /// "1 headlight and 2 taillights".
    fn summary(&self) -> String {
        let all: Vec<String> = LampKind::ALL
            .into_iter()
            .filter_map(|k| {
                let n = self.lamps.iter().filter(|l| l.kind == k).count();
                let name = k.label().to_lowercase();
                (n > 0).then(|| format!("{n} {name}{}", if n == 1 { "" } else { "s" }))
            })
            .collect();
        if all.is_empty() {
            "No lights added.".into()
        } else {
            all.join(", ")
        }
    }

    /// Take over a drawing once it's done. True if the lights changed with it.
    fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(rx) = &self.drawing else {
            return false;
        };
        let drawn = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(d) => d,
        };
        self.drawing = None;
        let Some((pic, found)) = drawn else {
            self.picture = None;
            self.texture = None;
            return true;
        };
        let size = [pic.image.width as usize, pic.image.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &pic.image.pixels);
        self.texture = Some(ctx.load_texture("part-head-on", image, egui::TextureOptions::LINEAR));
        self.picture = Some(pic);
        self.found = found;
        if !self.touched {
            self.lamps.clear();
            self.chosen = None;
            if self.open {
                self.lamps = self.found.clone();
            }
        }
        true
    }

    fn put(&mut self, kind: LampKind) {
        let Some(p) = &self.picture else { return };
        let [w, h] = p.size();
        // Beside the ones already in the middle.
        let n = self.lamps.len() as f32;
        let radius = self
            .lamps
            .last()
            .map_or((w.min(h) * 0.14).clamp(0.02, 0.1), |l| l.radius);
        self.lamps.push(Lamp {
            kind,
            at: [
                p.left + w / 2.0 + (n % 3.0 - 1.0) * radius,
                p.bottom + h / 2.0,
            ],
            radius,
        });
        self.chosen = Some(self.lamps.len() - 1);
        self.touched = true;
    }

    /// The window with the drawing. True if something in it was changed.
    pub(super) fn window(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = self.poll(ctx);
        if !self.open {
            return changed;
        }
        let mut open = true;
        let mut done = false;
        let room = ctx.content_rect();
        egui::Window::new("Headlights and taillights")
            .open(&mut open)
            .default_width(560.0)
            .default_pos(pos2(room.left() + 330.0, room.top() + 90.0))
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                wrapped(ui, "Drag each light onto its lens. Drag its edge to change the size.");
                let names = Face::ALL.map(Face::label);
                let now = Face::ALL.iter().position(|f| Some(*f) == self.face);
                let hint = "The side of the part that its lights shine from";
                let pick = form_row(ui, "Seen from", hint, |ui| {
                    theme::segments(ui, "lamp-face", &names, now.unwrap_or(0))
                });
                if let Some(i) = pick {
                    self.face = Some(Face::ALL[i]);
                    // Places on another side mean nothing here.
                    self.lamps.clear();
                    self.touched = false;
                    self.chosen = None;
                    self.picture = None;
                    changed = true;
                }
                ui.add_space(4.0);
                changed |= self.canvas(ui);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    theme::button_group(ui, |ui| {
                        for k in LampKind::ALL {
                            let about = match k {
                                LampKind::Headlight => "White, with a beam that lights the track. Lit at the leading end of the train.",
                                LampKind::Marker => "White, without a beam. Lit at the leading end of the train.",
                                LampKind::Taillight => "Red. Lit at the last end of the train.",
                            };
                            let b = theme::button(ui, format!("+ {}", k.label())).on_hover_text(about);
                            if b.clicked() && self.picture.is_some() {
                                self.put(k);
                                changed = true;
                            }
                        }
                    });
                    let any = !self.found.is_empty();
                    let b = theme::button_ex(ui, "Find lenses", theme::Kind::Normal, any)
                        .on_hover_text("Puts a light on every round lens it can find, instead of the ones there now. Red lenses become taillights.");
                    if b.clicked() {
                        self.lamps = self.found.clone();
                        self.chosen = None;
                        self.touched = true;
                        changed = true;
                    }
                });
                changed |= self.chosen_ui(ui);
                changed |= self.look_ui(ui);
                ui.add_space(6.0);
                done = theme::wide_primary(ui, "Done", true).clicked();
            });
        self.open = open && !done;
        changed
    }

    /// The light that is selected.
    fn chosen_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(i) = self.chosen.filter(|i| *i < self.lamps.len()) else {
            ui.weak("Click a light to change or remove it.");
            return false;
        };
        let mut changed = false;
        let mut sized = false;
        let now = LampKind::ALL.iter().position(|k| *k == self.lamps[i].kind);
        let names = LampKind::ALL.map(LampKind::label);
        let pick = form_row(ui, "This one is a", "", |ui| {
            theme::segments(ui, "lamp-kind", &names, now.unwrap_or(0))
        });
        if let Some(k) = pick {
            self.lamps[i].kind = LampKind::ALL[k];
            changed = true;
        }
        let mut size = (f64::from(self.lamps[i].radius) * 2000.0).round();
        form_row(ui, "Its size", "Across, in millimetres", |ui| {
            ui.scope(|ui| {
                ui.set_max_width(120.0);
                sized = numbers(ui, &mut [("", &mut size, 1.0, 10.0..=1000.0, " mm")]);
            });
            if theme::button(ui, "Remove")
                .on_hover_text("Or press Delete")
                .clicked()
            {
                self.lamps.remove(i);
                self.chosen = None;
                changed = true;
            }
        });
        if let Some(l) = self.lamps.get_mut(i).filter(|_| sized) {
            l.radius = (size / 2000.0) as f32;
            changed = true;
        }
        self.touched |= changed;
        changed
    }

    /// What all of them have in common.
    fn look_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let was = self.look;
        let l = &mut self.look;
        let white = form_row(ui, "White is", "Headlights and marker lights", |ui| {
            theme::segments(
                ui,
                "lamp-white",
                &["Warm, like a bulb", "Cool, like an LED"],
                usize::from(l.cool),
            )
        });
        if let Some(i) = white {
            l.cool = i == 1;
        }
        let hint = "The game decides when it is dark: at night and in heavy rain";
        let lit = form_row(ui, "Lit", hint, |ui| {
            theme::segments(
                ui,
                "lamp-lit",
                &["When it's dark", "All day"],
                usize::from(l.all_day),
            )
        });
        if let Some(i) = lit {
            l.all_day = i == 1;
        }
        let hint =
            "Strength of each headlight's beam. 0 leaves the beam out, so only the lens glows.";
        form_row(ui, "Beam", hint, |ui| {
            numbers(ui, &mut [("strength  ", &mut l.beam, 0.05, 0.0..=20.0, "")])
        });
        was != self.look
    }

    /// The part head on, with the lights on it.
    fn canvas(&mut self, ui: &mut egui::Ui) -> bool {
        let wide = ui.available_width();
        let (Some(pic), Some(tex)) = (&self.picture, &self.texture) else {
            let (rect, _) = ui.allocate_exact_size(vec2(wide, 200.0), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, theme::p().chrome);
            let text = if self.drawing.is_some() {
                "Drawing the part…"
            } else {
                "This part has nothing to draw."
            };
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::TextStyle::Body.resolve(ui.style()),
                theme::p().text_dim,
            );
            return false;
        };
        let [w, h] = pic.size();
        let tall = (ui.ctx().content_rect().height() * 0.42).max(160.0);
        // Pixels on the screen for each metre.
        let scale = (wide / w).min(tall / h);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(wide, (h * scale).max(120.0)), Sense::click_and_drag());
        let area = Rect::from_center_size(rect.center(), vec2(w, h) * scale);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, theme::p().chrome);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(tex.id(), area, uv, Color32::WHITE);

        let (left, bottom) = (pic.left, pic.bottom);
        let to_screen = |at: [f32; 2]| {
            pos2(
                area.left() + (at[0] - left) * scale,
                area.bottom() - (at[1] - bottom) * scale,
            )
        };
        let to_part = |q: egui::Pos2| {
            [
                left + (q.x - area.left()) / scale,
                bottom + (area.bottom() - q.y) / scale,
            ]
        };
        // The light under the pointer, and whether that is its edge.
        let under = |lamps: &[Lamp], chosen: Option<usize>, q: egui::Pos2| {
            let far = |l: &Lamp| to_screen(l.at).distance(q) - l.radius * scale;
            let edge = |l: &Lamp| (4.0f32).min(l.radius * scale * 0.4);
            chosen
                .into_iter()
                .chain((0..lamps.len()).rev())
                .filter(|i| *i < lamps.len())
                .find(|i| far(&lamps[*i]) < theme::touch::reach(6.0))
                .map(|i| (i, far(&lamps[i]) > -edge(&lamps[i])))
        };
        let mut changed = false;
        if resp.drag_started() || resp.clicked() {
            let at = ui
                .input(|i| i.pointer.press_origin())
                .or(resp.interact_pointer_pos());
            let hit = at.and_then(|q| under(&self.lamps, self.chosen, q));
            self.chosen = hit.map(|h| h.0);
            self.sizing = hit.is_some_and(|h| h.1);
            resp.request_focus();
        }
        if resp.dragged() {
            let moved = resp.drag_delta() / scale;
            if let Some(l) = self.chosen.and_then(|i| self.lamps.get_mut(i)) {
                if self.sizing {
                    if let Some(q) = resp.interact_pointer_pos().map(to_part) {
                        let r = (q[0] - l.at[0]).hypot(q[1] - l.at[1]);
                        l.radius = r.clamp(0.005, 0.5);
                    }
                } else {
                    // Stays on the drawing, so that it can't be lost.
                    l.at[0] = (l.at[0] + moved.x).clamp(left, left + w);
                    l.at[1] = (l.at[1] - moved.y).clamp(bottom, bottom + h);
                }
                changed |= moved != egui::Vec2::ZERO;
            }
        }
        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Delete)) {
            if let Some(i) = self.chosen.take().filter(|i| *i < self.lamps.len()) {
                self.lamps.remove(i);
                changed = true;
            }
        }
        self.touched |= changed;
        if let Some(q) = resp.hover_pos() {
            if let Some((_, edge)) = under(&self.lamps, self.chosen, q) {
                ui.ctx().set_cursor_icon(if edge {
                    egui::CursorIcon::ResizeHorizontal
                } else {
                    egui::CursorIcon::Grab
                });
            }
        }
        for (i, l) in self.lamps.iter().enumerate() {
            let (c, r) = (to_screen(l.at), l.radius * scale);
            let col = tint(l.kind);
            p.circle_filled(c, r, col.gamma_multiply(0.45));
            p.circle_stroke(c, r + 1.0, Stroke::new(3.0, Color32::from_black_alpha(170)));
            p.circle_stroke(c, r, Stroke::new(2.0, col));
            if self.chosen == Some(i) {
                p.circle_stroke(c, r + 5.0, Stroke::new(1.5, theme::p().accent));
            }
            let name = l.kind.label();
            let font = egui::TextStyle::Small.resolve(ui.style());
            let at = c + vec2(0.0, r + 7.0);
            let text = p.layout_no_wrap(name.into(), font, Color32::WHITE);
            let mut back =
                Rect::from_center_size(at + vec2(0.0, 7.0), text.size() + vec2(8.0, 2.0));
            // Above it where there's no room below.
            if back.bottom() > rect.bottom() {
                back = back.translate(vec2(0.0, -2.0 * r - 28.0));
            }
            p.rect_filled(back, 0.0, Color32::from_black_alpha(190));
            p.galley(back.min + vec2(4.0, 1.0), text, Color32::WHITE);
        }
        changed
    }
}

fn tint(kind: LampKind) -> Color32 {
    match kind {
        LampKind::Headlight => Color32::from_rgb(255, 236, 150),
        LampKind::Marker => Color32::WHITE,
        LampKind::Taillight => Color32::from_rgb(255, 60, 50),
    }
}

impl PartsWindow {
    /// Draw the ticked parts head on again. The window opens by itself, once for each
    /// model, when their names say that they are lamps.
    pub(super) fn look_for_lamps(&mut self, ws: &Workspace) {
        let l = &mut self.lamps;
        let Some(s) = self
            .source
            .as_ref()
            .filter(|_| !self.source_nodes.is_empty())
        else {
            (l.picture, l.texture, l.drawing) = (None, None, None);
            l.open = false;
            l.lamps.clear();
            l.touched = false;
            return;
        };
        let infos = s.mdl.nodes(0);
        let taken: Vec<String> = self
            .source_nodes
            .iter()
            .flat_map(|&i| parts::subtree(&infos, i))
            .map(|i| leaf(&infos[i].node_path).to_lowercase())
            .collect();
        l.own_lights = own_lights(&s.mdl, &taken);
        let lampish = |n: &String| {
            ["light", "lamp", "bmac", "lens"]
                .iter()
                .any(|w| n.contains(w))
        };
        let file = s.file.file_stem().unwrap_or_default().to_string_lossy();
        if !l.offered
            && l.own_lights == 0
            && self.tab == super::Tab::Add
            && (taken.iter().any(lampish) || lampish(&file.to_lowercase()))
        {
            (l.open, l.offered) = (true, true);
        }
        // A part at the back of its own vehicle faces backwards.
        if l.face.is_none() || !l.touched {
            let back = self.geometry.center()[0] < -1.0;
            l.face = Some(if back { Face::Back } else { Face::Front });
        }
        self.draw_head_on(ws);
    }

    fn draw_head_on(&mut self, ws: &Workspace) {
        let (Some(s), Some(face)) = (&self.source, self.lamps.face) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (ws, file, at, mdl) = (ws.clone(), s.file.clone(), s.at.clone(), s.mdl.clone());
        let nodes: Vec<usize> = self.source_nodes.iter().copied().collect();
        let attached = self.source_attached;
        std::thread::spawn(move || {
            let from = SourceModel {
                file: &file,
                at: &at,
                mdl: &mdl,
            };
            let _ = tx.send(lamps::picture(&ws, &from, &nodes, attached, face, SIDE));
        });
        self.lamps.drawing = Some(rx);
    }

    pub(super) fn lamps_ui(&mut self, ui: &mut egui::Ui, ws: &Workspace) {
        // Another side was chosen in the window.
        if self.lamps.open && self.lamps.picture.is_none() && self.lamps.drawing.is_none() {
            self.draw_head_on(ws);
        }
        step(ui, "3  Its headlights and taillights");
        if self.lamps.own_lights > 0 {
            let n = self.lamps.own_lights;
            let s = if n == 1 { "" } else { "s" };
            wrapped(ui, &format!("It has {n} light source{s} of its own, which can come along (at the bottom). Only add lights here if some are missing."));
        }
        let label = if self.lamps.lamps.is_empty() {
            "Set up lights…"
        } else {
            "Change lights…"
        };
        if theme::button(ui, label)
            .on_hover_text("Shows the part head on, to put its lights on the lenses")
            .clicked()
        {
            self.lamps.open = true;
            self.lamps.offered = true;
            if self.lamps.lamps.is_empty() && !self.lamps.touched {
                self.lamps.lamps = self.lamps.found.clone();
                self.dirty = true;
            }
        }
        wrapped(ui, &self.lamps.summary());
        if self.lamps.drawing.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
}

/// How many light sources the model has on the nodes in `names` (lower case).
fn own_lights(mdl: &tpf3_formats::mdl::Mdl, names: &[String]) -> usize {
    let Some(block) = mdl
        .table()
        .get_table("metadata")
        .and_then(|m| m.get_table("lightSourceList"))
    else {
        return 0;
    };
    block
        .get_table("lights")
        .into_iter()
        .flat_map(|l| l.array())
        .filter_map(|l| l.as_table())
        .filter_map(|l| {
            l.get_str("meshId")
                .filter(|s| !s.is_empty())
                .or(block.get_str("meshId"))
        })
        .filter(|n| names.contains(&n.to_lowercase()))
        .count()
}
