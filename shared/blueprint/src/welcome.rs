//! The first start: a short launch animation (a wall of triangles opens
//! and a sign on it shows the app's icon), a few set-up pages with the
//! sign beside them, and the triangles closing up to show the app.
//!
//! The app owns a [`Welcome`] while it runs. Each frame it calls [`Welcome::show`]
//! with a closure that fills in the current page, and draws itself underneath only
//! once [`Welcome::covers_app`] says the triangles have started to close up.

use egui::emath::easing::{cubic_in_out, cubic_out};
use egui::{pos2, vec2, Align2, Color32, FontId, Id, LayerId, Order, Rect, RichText, Sense, Ui};

use crate::art::{Drawing, Pictogram};
use crate::controls::{Lift, LIFT, ON_LIFT};
use crate::wall::{self, Wall};
use crate::{p, semibold, Kind};

/// A set-up page as it is listed on the sign.
pub struct Page {
    pub name: &'static str,
    pub icon: Pictogram,
}

/// What differs between the two apps.
pub struct Brand {
    pub name: &'static str,
    pub tagline: &'static str,
    pub version: &'static str,
    pub art: Drawing,
    /// The set-up pages, in order.
    pub pages: &'static [Page],
}

/// What was pressed this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// "Skip setup": leave everything as it is.
    Skip,
    /// The last page's main button: go on to the tour.
    Tour,
    /// "Skip tour": keep what was set up and open the app.
    Finish,
}

/// Seconds the launch animation takes, and when its parts start.
const SPLASH: f32 = 3.3;
const SIGN_ON: f32 = 1.35;
const DRAW: (f32, f32) = (1.5, 2.5);
/// The sign moves aside and the first page comes in.
const SETTLE: f32 = 0.6;
/// Triangles covering a page, and closing up over the next.
const CLOSE: f32 = 0.34;
const OPEN: f32 = 0.58;
/// The end: triangles cover the pages, then close up over the app.
const COVER: f32 = 0.54;
const REVEAL: f32 = 1.0;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Splash,
    Pages,
    Leaving,
}

pub struct Welcome {
    brand: Brand,
    phase: Phase,
    /// Seconds into the phase. Counts drawn frames rather than the wall clock, so a
    /// slow first frame can't swallow the animation.
    clock: f32,
    page: usize,
    /// The page shown before this one, for the sign's number and progress.
    before: usize,
    /// Seconds since the page last changed.
    page_clock: f32,
    /// The page asked for, while triangles cover the current one, and for how long.
    turning: Option<(usize, f32)>,
    /// The highlight in the list of pages.
    lift: Option<Lift>,
}

impl Welcome {
    pub fn new(brand: Brand) -> Self {
        Welcome {
            brand,
            phase: Phase::Splash,
            clock: 0.0,
            page: 0,
            before: 0,
            page_clock: 0.0,
            turning: None,
            lift: None,
        }
    }

    /// Start closing the setup and open the app.
    pub fn leave(&mut self) {
        if self.phase != Phase::Leaving {
            self.phase = Phase::Leaving;
            self.clock = 0.0;
        }
    }

    pub fn is_leaving(&self) -> bool {
        self.phase == Phase::Leaving
    }

    /// Nothing of the app shows yet, so it needn't draw.
    pub fn covers_app(&self) -> bool {
        self.phase != Phase::Leaving || self.clock < COVER
    }

    /// The triangles have gone: drop this.
    pub fn is_done(&self) -> bool {
        self.phase == Phase::Leaving && self.clock >= COVER + REVEAL
    }

    /// Draw over the whole window. `body` fills in the page it is given.
    pub fn show(&mut self, ui: &mut Ui, body: impl FnOnce(&mut Ui, usize)) -> Event {
        let ctx = ui.ctx().clone();
        crate::with_motion(&ctx, || self.show_inner(ui, body))
    }

    fn show_inner(&mut self, ui: &mut Ui, body: impl FnOnce(&mut Ui, usize)) -> Event {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let dt = ctx.input(|i| i.unstable_dt).min(0.05);
        self.clock += dt;
        self.page_clock += dt;
        let mut event = Event::None;

        match self.phase {
            Phase::Splash => {
                let skip = ctx.input(|i| {
                    i.pointer.any_pressed()
                        || i.events
                            .iter()
                            .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
                });
                // Before the clock starts again for the pages.
                let t = if skip { SPLASH } else { self.clock.min(SPLASH) };
                if t >= SPLASH {
                    self.phase = Phase::Pages;
                    self.clock = 0.0;
                    self.page_clock = 0.0;
                }
                self.backdrop(ui, screen, t);
                self.sign(ui, screen, t, 0.0);
                ctx.request_repaint();
            }
            Phase::Pages => {
                self.turn_page(&ctx, dt);
                let settle = (self.clock / SETTLE).min(1.0);
                self.backdrop(ui, screen, SPLASH);
                event = self.pages(ui, screen, settle, body);
                if self.clock < SETTLE + OPEN || self.page_clock < OPEN {
                    ctx.request_repaint();
                }
            }
            Phase::Leaving => {
                if self.clock < COVER {
                    self.backdrop(ui, screen, SPLASH);
                    // The page stays in view, but its buttons no longer count.
                    self.pages(ui, screen, 1.0, body);
                }
                self.open_up(&ctx, screen);
                ctx.request_repaint();
            }
        }
        event
    }

    fn turn_page(&mut self, ctx: &egui::Context, dt: f32) {
        if let Some((to, t)) = &mut self.turning {
            *t += dt;
            ctx.request_repaint();
            if *t >= CLOSE {
                self.before = self.page;
                self.page = *to;
                self.page_clock = 0.0;
                self.turning = None;
            }
        }
    }

    /// The wall. Its triangles open from the middle outwards.
    fn backdrop(&self, ui: &Ui, r: Rect, t: f32) {
        ui.painter().rect_filled(r, 0.0, wall::BEHIND);
        Wall::new(r).paint(ui.painter(), |cell| {
            let start = cell.from_middle * 0.7 + cell.chance * 0.12;
            cubic_in_out(((t - start) / 0.6).clamp(0.0, 1.0))
        });
    }

    /// Where the page begins: where two of the wall's triangles meet.
    fn column(r: Rect) -> f32 {
        let w = Wall::new(r).cell.x / 2.0;
        ((r.width() * 0.33 / w).round() * w).max(230.0)
    }

    fn sign_rect(r: Rect, aside: f32) -> Rect {
        // Height for its width: the list of pages needs less than the icon.
        const TALL: f32 = 1.4;
        const LIST: f32 = 1.12;
        let col = Self::column(r);
        let big = (r.height() * 0.68 / TALL).min(r.width() * 0.45).min(360.0);
        let small = (col - 44.0).min((r.height() - 48.0) / LIST).min(340.0);
        let w = egui::lerp(big..=small, aside);
        let middle = r
            .center()
            .lerp(pos2(r.left() + col / 2.0, r.center().y), aside);
        Rect::from_center_size(middle, vec2(w, w * egui::lerp(TALL..=LIST, aside)))
    }

    /// The sign with the app's icon, which becomes the list of pages.
    /// `aside` (0..1) moves it from the middle of the window to the left column.
    fn sign(&self, ui: &Ui, r: Rect, t: f32, aside: f32) -> Rect {
        let c = p();
        let sign = Self::sign_rect(r, aside);
        let light = cubic_out(((t - SIGN_ON) / 0.3).clamp(0.0, 1.0));
        if light <= 0.0 {
            return sign;
        }
        let mut painter = ui.painter().with_clip_rect(sign.expand(6.0));
        painter.multiply_opacity(light);
        painter.rect(
            sign,
            crate::WINDOW_RADIUS as f32,
            c.panel,
            egui::Stroke::new(1.0, c.line_strong),
            egui::StrokeKind::Outside,
        );
        let k = sign.width() / 300.0;
        let at = |x: f32, y: f32| sign.min + vec2(x, y) * k;

        let fade = 1.0 - (aside * 3.0).min(1.0);
        if fade > 0.0 {
            let draw = ((t - DRAW.0) / (DRAW.1 - DRAW.0)).clamp(0.0, 1.0);
            let mut art = painter.clone();
            art.multiply_opacity(fade);
            self.brand.art.paint(
                &art,
                Rect::from_min_size(at(48.0, 30.0), vec2(204.0, 204.0) * k),
                draw,
            );
            let text = cubic_out(((t - 2.1) / 0.3).clamp(0.0, 1.0));
            art.text(
                at(24.0, 276.0),
                Align2::LEFT_CENTER,
                self.brand.name,
                FontId::new(26.0 * k, semibold()),
                c.text.gamma_multiply(text),
            );
            let tagline = art.layout(
                self.brand.tagline.to_owned(),
                FontId::proportional(12.5 * k),
                c.text_dim.gamma_multiply(text),
                252.0 * k,
            );
            art.galley(at(24.0, 298.0), tagline, c.text_dim);
            let done = cubic_in_out(((t - 1.55) / 1.3).clamp(0.0, 1.0));
            progress(
                &art,
                Rect::from_min_max(at(24.0, 362.0), at(276.0, 365.0)),
                done,
            );
            art.text(
                at(24.0, 388.0),
                Align2::LEFT_CENTER,
                self.brand.version,
                FontId::monospace(11.0 * k),
                c.muted,
            );
        }
        let show = ((aside - 0.45) / 0.55).clamp(0.0, 1.0);
        if show > 0.0 {
            painter.multiply_opacity(show);
            painter.text(
                at(24.0, 32.0),
                Align2::LEFT_CENTER,
                self.brand.name,
                FontId::new(17.0 * k, semibold()),
                c.text,
            );
            painter.text(
                at(24.0, 53.0),
                Align2::LEFT_CENTER,
                self.brand.version,
                FontId::monospace(11.0 * k),
                c.muted,
            );
            // The number rolls over to the next one.
            let roll = cubic_out((self.page_clock / 0.4).min(1.0));
            let window = Rect::from_min_max(at(24.0, 76.0), at(110.0, 132.0));
            let digits = painter.with_clip_rect(window);
            let way = if self.page >= self.before { 1.0 } else { -1.0 };
            let rolling = self.page != self.before && roll < 1.0;
            let old = rolling.then_some((self.before, -roll));
            let new = (self.page, if rolling { 1.0 - roll } else { 0.0 });
            for (page, off) in old.into_iter().chain([new]) {
                digits.text(
                    window.left_center() + vec2(0.0, off * way * window.height()),
                    Align2::LEFT_CENTER,
                    format!("{:02}", page + 1),
                    FontId::new(52.0 * k, semibold()),
                    c.text,
                );
            }
            let n = self.brand.pages.len();
            painter.text(
                at(276.0, 119.0),
                Align2::RIGHT_CENTER,
                format!("{}/{n}", self.page + 1),
                FontId::monospace(12.0 * k),
                c.muted,
            );
            let part = |page: usize| (page + 1) as f32 / n as f32;
            progress(
                &painter,
                Rect::from_min_max(at(24.0, 144.0), at(276.0, 147.0)),
                egui::lerp(part(self.before)..=part(self.page), roll),
            );
        }
        sign
    }

    /// The pages as rows of a list, below the number. The highlight travels between
    /// them as it does in the apps' own lists.
    fn page_rows(&mut self, ui: &Ui, sign: Rect, show: f32) -> Option<usize> {
        let c = p();
        let k = sign.width() / 300.0;
        let rows = Rect::from_min_size(
            sign.min + vec2(12.0, 164.0) * k,
            vec2(276.0, 52.0 * self.brand.pages.len() as f32) * k,
        );
        let height = 52.0 * k;
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(show);

        let to = self.turning.map_or(self.page, |(to, _)| to) as f32 * height;
        let dt = ui.input(|i| i.stable_dt.min(0.034));
        let lift = match self.lift {
            Some(l) if crate::motion(ui.ctx()).is_none_or(|m| m.list_lift) => l.step(to, dt),
            _ => Lift::at(to),
        };
        self.lift = Some(lift);
        if lift != Lift::at(to) {
            ui.ctx().request_repaint();
        }
        let plate = Rect::from_min_size(rows.min + vec2(0.0, lift.y), vec2(rows.width(), height));
        painter.rect_filled(plate, crate::RADIUS as f32, LIFT);

        let mut go = None;
        for (i, page) in self.brand.pages.iter().enumerate() {
            let r = Rect::from_min_size(
                rows.min + vec2(0.0, i as f32 * height),
                vec2(rows.width(), height),
            );
            let resp = ui.interact(r, Id::unique(("welcome-page", i)), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, page.name.to_string())
            });
            let idle = if resp.hovered() || resp.has_focus() {
                c.accent
            } else {
                c.text_dim
            };
            // The text changes colour where the plate passes it.
            for (clip, ink, paper) in [(r, idle, c.panel), (r.intersect(plate), ON_LIFT, LIFT)] {
                let hidden = clip == r && plate.expand(0.5).contains_rect(r);
                if !clip.is_positive() || (hidden && ink == idle) {
                    continue;
                }
                let part = painter.with_clip_rect(clip);
                let icon = Rect::from_center_size(
                    pos2(r.left() + 26.0 * k, r.center().y),
                    vec2(24.0, 24.0) * k,
                );
                page.icon.paint(&part, icon, ink, paper);
                part.text(
                    pos2(r.left() + 52.0 * k, r.center().y),
                    Align2::LEFT_CENTER,
                    page.name,
                    FontId::proportional((14.0 * k).max(12.0)),
                    ink,
                );
            }
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                go = Some(i);
            }
        }
        go
    }

    fn pages(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        settle: f32,
        body: impl FnOnce(&mut Ui, usize),
    ) -> Event {
        let c = p();
        let mut event = Event::None;
        let sheet = Rect::from_min_max(pos2(r.left() + Self::column(r), r.top()), r.max);
        let foot_h = 72.0;
        let foot_top = sheet.bottom() - foot_h;

        // The page, with triangles closing up over it.
        let opening = self.page_clock - if self.page == self.before { 0.2 } else { 0.0 };
        if opening > 0.0 {
            let upper = sheet.with_max_y(foot_top);
            ui.painter().rect_filled(upper, 0.0, c.panel);
            let page_rect = Rect::from_min_max(
                sheet.min + vec2(40.0, 36.0),
                pos2(
                    (sheet.left() + 660.0).min(sheet.right() - 28.0),
                    foot_top - 8.0,
                ),
            );
            let page = self.page;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt(("welcome-body", page))
                    .max_rect(page_rect),
                |ui| {
                    ui.set_clip_rect(page_rect.expand2(vec2(8.0, 0.0)));
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| body(ui, page));
                },
            );
            let closing = self.turning.map(|(_, t)| t);
            if closing.is_some() || opening < OPEN {
                Wall::new(r)
                    .part(upper)
                    .paint(&ui.painter().with_clip_rect(upper), |cell| match closing {
                        Some(t) => cubic_out(((t - cell.along * 0.12) / 0.2).clamp(0.0, 1.0)),
                        None => {
                            1.0 - cubic_in_out(
                                ((opening - cell.along * 0.22) / 0.36).clamp(0.0, 1.0),
                            )
                        }
                    });
            }
        }

        // Back, Next and Skip, on a strip that stays put.
        let shown = cubic_out(((settle - 0.3) / 0.7).clamp(0.0, 1.0));
        let foot = Rect::from_min_max(pos2(sheet.left(), foot_top), sheet.max)
            .translate(vec2(0.0, foot_h * (1.0 - shown)));
        ui.painter().rect_filled(foot, 0.0, c.chrome);
        ui.painter()
            .hline(foot.x_range(), foot.top(), egui::Stroke::new(1.0, c.line));
        let page = self.page;
        let last = page + 1 == self.brand.pages.len();
        let mut go = None;
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("welcome-foot")
                .max_rect(foot.shrink2(vec2(40.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                crate::button_group(ui, |ui| {
                    if page > 0 && crate::button(ui, "Back").clicked() {
                        go = Some(page - 1);
                    }
                    let next = if last { "Start tour" } else { "Next" };
                    if crate::button_ex(ui, next, Kind::Primary, true).clicked() {
                        if last {
                            event = Event::Tour;
                        } else {
                            go = Some(page + 1);
                        }
                    }
                });
                ui.add_space(8.0);
                let (skip, hint, what) = if last {
                    ("Skip tour", "Help shows the tour again.", Event::Finish)
                } else {
                    (
                        "Skip setup",
                        "Changes no settings. Help shows the setup again.",
                        Event::Skip,
                    )
                };
                let skip = RichText::new(skip).color(c.muted);
                if ui
                    .add(egui::Button::new(skip).frame(false))
                    .on_hover_text(hint)
                    .clicked()
                {
                    event = what;
                }
            },
        );

        // The sign glides over everything on its way to the side.
        let sign = self.sign(ui, r, SPLASH, cubic_in_out(settle));
        let show = ((settle - 0.6) / 0.4).clamp(0.0, 1.0);
        if show > 0.0 {
            go = self.page_rows(ui, sign, show).or(go);
        }
        if let Some(i) = go.filter(|i| self.turning.is_none() && *i != self.page) {
            self.turning = Some((i, 0.0));
            ui.ctx().request_repaint();
        }
        event
    }

    /// Triangles cover the pages, then close up from the middle outwards with the
    /// app behind them.
    fn open_up(&self, ctx: &egui::Context, r: Rect) {
        let painter =
            ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("welcome-wall")));
        let covering = self.clock < COVER;
        let t = if covering {
            self.clock
        } else {
            self.clock - COVER
        };
        Wall::new(r).paint(&painter, |cell| {
            if covering {
                let start = (1.0 - cell.from_middle) * 0.2;
                cubic_out(((t - start) / 0.32).clamp(0.0, 1.0))
            } else {
                let start = cell.from_middle * 0.42 + cell.chance * 0.1;
                1.0 - cubic_in_out(((t - start) / 0.46).clamp(0.0, 1.0))
            }
        });
    }
}

/// How far along something is, as a thin line that fills.
pub(crate) fn progress(painter: &egui::Painter, r: Rect, done: f32) {
    let c = p();
    painter.rect_filled(r, 0.0, c.line_strong);
    let done = r.with_max_x(r.left() + r.width() * done);
    painter.rect_filled(done, 0.0, c.accent);
}

/// The heading and one-line introduction of a page.
pub fn heading(ui: &mut Ui, title: &str, intro: &str) {
    ui.label(
        RichText::new(title)
            .family(semibold())
            .size(24.0)
            .color(p().text),
    );
    ui.add_space(2.0);
    ui.label(RichText::new(intro).color(p().text_dim));
    ui.add_space(18.0);
}

/// How a line of a check list turned out.
#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Found,
    /// Not there, and that's fine.
    Optional,
    /// Not there, and it's needed.
    Missing,
}

/// One line of a check list: what was looked for, and where it was found.
pub fn check(ui: &mut Ui, mark: Mark, what: &str, detail: &str) {
    let (text, col) = match mark {
        Mark::Found => ("FOUND", p().ok),
        Mark::Optional => ("NONE", p().muted),
        Mark::Missing => ("MISSING", p().warn),
    };
    ui.horizontal(|ui| {
        crate::tag(ui, what, mark as u64, text, col);
        ui.label(RichText::new(what).color(p().text));
    });
    if !detail.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(detail)
                    .monospace()
                    .size(11.5)
                    .color(p().muted),
            )
            .wrap(),
        );
    }
    ui.add_space(8.0);
}

/// A wide card that starts something: a title, what it does, and its shortcut.
pub fn card(ui: &mut Ui, title: &str, detail: &str, shortcut: &str) -> egui::Response {
    let c = p();
    let width = ui.available_width();
    let pad = vec2(18.0, 11.0);
    let key = ui.painter().layout_no_wrap(
        shortcut.to_string(),
        FontId::monospace(11.5),
        Color32::PLACEHOLDER,
    );
    let room = width - pad.x * 2.0 - key.size().x - 12.0;
    let title_g = ui.painter().layout(
        title.to_string(),
        FontId::new(15.0, semibold()),
        Color32::PLACEHOLDER,
        room,
    );
    let detail_g = ui.painter().layout(
        detail.to_string(),
        FontId::proportional(12.5),
        Color32::PLACEHOLDER,
        room,
    );
    let h = pad.y * 2.0 + title_g.size().y + 3.0 + detail_g.size().y;
    let (r, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let on = resp.hovered() || resp.has_focus();
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    painter.rect_filled(r, crate::RADIUS as f32, c.raised);
    let k = crate::sweep(ui, r, &resp, on, Kind::Normal);
    painter.rect_stroke(
        r,
        crate::RADIUS as f32,
        egui::Stroke::new(1.0, c.line_strong),
        egui::StrokeKind::Inside,
    );
    let at = r.min + pad;
    let below = title_g.size().y + 3.0;
    painter.galley(at, title_g, c.text);
    painter.galley(
        at + vec2(0.0, below),
        detail_g,
        c.muted.lerp_to_gamma(c.text, k),
    );
    painter.galley(
        pos2(
            r.right() - pad.x - key.size().x,
            r.center().y - key.size().y / 2.0,
        ),
        key,
        c.accent,
    );
    ui.add_space(2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, w: &mut Welcome, events: Vec<egui::Event>) -> Option<usize> {
        let mut seen = None;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0))),
            predicted_dt: 0.05,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            w.show(ui, |_, page| seen = Some(page));
        });
        out.textures_delta.clear();
        seen
    }

    fn welcome() -> (egui::Context, Welcome) {
        let ctx = egui::Context::default();
        crate::apply(&ctx);
        let w = Welcome::new(Brand {
            name: "App",
            tagline: "does things",
            version: "1.0",
            art: Drawing::train(),
            pages: &[
                Page {
                    name: "One",
                    icon: Pictogram::Folder,
                },
                Page {
                    name: "Two",
                    icon: Pictogram::Pointer,
                },
            ],
        });
        (ctx, w)
    }

    #[test]
    fn plays_then_shows_the_first_page_then_opens_the_app() {
        let (ctx, mut w) = welcome();
        assert_eq!(frame(&ctx, &mut w, vec![]), None);
        let page = (0..400).find_map(|_| frame(&ctx, &mut w, vec![]));
        assert_eq!(page, Some(0));
        assert!(w.covers_app() && !w.is_done());
        w.leave();
        assert!((0..400).any(|_| {
            frame(&ctx, &mut w, vec![]);
            w.is_done()
        }));
        assert!(!w.covers_app());
    }

    #[test]
    fn any_key_skips_the_animation() {
        let (ctx, mut w) = welcome();
        frame(&ctx, &mut w, vec![]);
        let key = egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut w, vec![key]);
        // The sign makes way first; the whole animation would take far longer.
        let page = (0..6).find_map(|_| frame(&ctx, &mut w, vec![]));
        assert_eq!(page, Some(0));
    }
}
