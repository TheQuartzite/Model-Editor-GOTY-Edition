//! A tour of an app's window: dims everything except one part at a time and says
//! what that part does.
//!
//! The app calls [`mark`] where it draws each part, and [`Tour::show`] at the end of
//! the frame. A stop whose part isn't on screen is left out.

use egui::emath::easing::cubic_out;
use egui::{pos2, vec2, Color32, FontId, Id, Key, Order, Rect, RichText, Sense};

use crate::art::{INK, PAPER};
use crate::{p, semibold, Kind};

pub struct Stop {
    /// The name given to [`mark`].
    pub part: &'static str,
    pub title: &'static str,
    pub text: &'static str,
}

/// Say where a part of the window is this frame.
pub fn mark(ctx: &egui::Context, part: &'static str, rect: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::unique(("tour", part)), (pass, rect)));
}

fn find(ctx: &egui::Context, part: &str) -> Option<Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, Rect)>(Id::unique(("tour", part))))
        .filter(|(at, _)| *at == pass)
        .map(|(_, r)| r.intersect(ctx.content_rect()))
        .filter(|r| r.is_positive())
}

pub struct Tour {
    stops: &'static [Stop],
    at: usize,
    /// Where the opening was before this stop, and seconds since it set off.
    from: Option<Rect>,
    clock: f32,
    /// How many stops were done before this one.
    before: usize,
}

const MOVE: f32 = 0.3;
const WIDTH: f32 = 340.0;
const GAP: f32 = 14.0;
/// Height of a note's head.
const HEAD: f32 = 62.0;

impl Tour {
    pub fn new(stops: &'static [Stop]) -> Self {
        Tour {
            stops,
            at: 0,
            from: None,
            clock: 0.0,
            before: 0,
        }
    }

    /// Draw over the app. Returns false once the tour is over.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        crate::with_motion(ctx, || self.show_inner(ctx))
    }

    fn show_inner(&mut self, ctx: &egui::Context) -> bool {
        let c = p();
        let screen = ctx.content_rect();
        // Only the parts on screen, so the count is right too.
        let parts: Vec<(usize, Rect)> = self
            .stops
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((i, find(ctx, s.part)?.shrink(1.0))))
            .collect();
        let Some(n) = parts.iter().position(|(i, _)| *i >= self.at) else {
            return false;
        };
        let (i, target) = parts[n];
        self.at = i;
        let stop = &self.stops[i];

        self.clock += ctx.input(|i| i.unstable_dt).min(0.05);
        let t = cubic_out((self.clock / MOVE).min(1.0));
        if t < 1.0 {
            ctx.request_repaint();
        }
        let from = self.from.unwrap_or(screen);
        let hole = Rect::from_min_max(from.min.lerp(target.min, t), from.max.lerp(target.max, t));

        let last = n + 1 == parts.len();
        let mut go = None;
        let mut end = false;
        ctx.input_mut(|i| {
            use egui::Modifiers as M;
            let mut hit = |k| i.consume_key(M::NONE, k);
            if hit(Key::ArrowRight) {
                go = Some(n + 1);
            }
            if hit(Key::ArrowLeft) && n > 0 {
                go = Some(n - 1);
            }
            if hit(Key::Escape) {
                end = true;
            }
        });

        egui::Area::new(Id::unique("tour"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .constrain(false)
            .show(ctx, |ui| {
                // Takes every click and scroll, so nothing underneath reacts.
                ui.allocate_rect(screen, Sense::click_and_drag());
                let dim = Color32::from_black_alpha(165);
                let painter = ui.painter().clone();
                for r in [
                    Rect::from_min_max(screen.min, pos2(screen.right(), hole.top())),
                    Rect::from_min_max(pos2(screen.left(), hole.bottom()), screen.max),
                    Rect::from_min_max(
                        pos2(screen.left(), hole.top()),
                        pos2(hole.left(), hole.bottom()),
                    ),
                    Rect::from_min_max(
                        pos2(hole.right(), hole.top()),
                        pos2(screen.right(), hole.bottom()),
                    ),
                ] {
                    painter.rect_filled(r, 0.0, dim);
                }
                painter.rect_stroke(
                    hole,
                    0.0,
                    egui::Stroke::new(2.0, c.accent),
                    egui::StrokeKind::Inside,
                );

                let pad = 16.0;
                let text = painter.layout(
                    stop.text.to_string(),
                    FontId::proportional(13.5),
                    c.text_dim,
                    WIDTH - pad * 2.0,
                );
                let height = HEAD + pad * 2.0 + text.size().y + 14.0 + 28.0;
                let note = place(screen, target, vec2(WIDTH, height))
                    .translate(vec2(16.0 * (1.0 - t), 0.0));
                painter.rect(
                    note,
                    crate::WINDOW_RADIUS as f32,
                    c.panel,
                    egui::Stroke::new(1.0, c.line_strong),
                    egui::StrokeKind::Inside,
                );
                // Its head is a lit sign: the stop's number, name and progress.
                let head = note.with_max_y(note.top() + HEAD);
                painter.rect_filled(head, 0.0, PAPER);
                painter.with_clip_rect(head).text(
                    pos2(head.left() + 14.0, head.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{:02}", n + 1),
                    FontId::new(48.0, semibold()),
                    INK,
                );
                let x = head.left() + 86.0;
                painter.text(
                    pos2(x, head.top() + 21.0),
                    egui::Align2::LEFT_CENTER,
                    stop.title,
                    FontId::new(16.0, semibold()),
                    INK,
                );
                let done = |n: usize| n as f32 / parts.len() as f32;
                let before = done(self.before.min(parts.len()));
                crate::welcome::ticks(
                    &painter,
                    Rect::from_min_max(
                        pos2(x, head.top() + 38.0),
                        pos2(head.right() - 62.0, head.top() + 50.0),
                    ),
                    egui::lerp(before..=done(n + 1), t),
                    0.6,
                );
                painter.text(
                    pos2(head.right() - 14.0, head.top() + 44.0),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:02}/{:02}", n + 1, parts.len()),
                    FontId::monospace(11.0),
                    INK,
                );
                let inner = note.with_min_y(head.bottom()).shrink(pad);
                let text_h = text.size().y;
                painter.galley(inner.min, text, c.text_dim);

                let row =
                    Rect::from_min_max(pos2(inner.left(), inner.top() + text_h + 14.0), inner.max);
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(row)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        crate::button_group(ui, |ui| {
                            if n > 0 && crate::button(ui, "Back").clicked() {
                                go = Some(n - 1);
                            }
                            let next = if last { "Done" } else { "Next" };
                            if crate::button_ex(ui, next, Kind::Primary, true).clicked() {
                                go = Some(n + 1);
                            }
                        });
                        if !last {
                            ui.add_space(4.0);
                            let stop = RichText::new("End tour").color(c.muted);
                            if ui.add(egui::Button::new(stop).frame(false)).clicked() {
                                end = true;
                            }
                        }
                    },
                );
            });
        match go {
            _ if end => return false,
            Some(to) if to >= parts.len() => return false,
            Some(to) => {
                self.at = parts[to].0;
                self.from = Some(hole);
                self.before = n + 1;
                self.clock = 0.0;
                ctx.request_repaint();
            }
            None => {}
        }
        true
    }
}

/// Where the note goes: beside the part if there's room, else inside it.
fn place(screen: Rect, part: Rect, size: egui::Vec2) -> Rect {
    let safe = screen.shrink(10.0);
    let x = part.left().clamp(safe.left(), safe.right() - size.x);
    let y = part
        .top()
        .clamp(safe.top(), (safe.bottom() - size.y).max(safe.top()));
    let spots = [
        pos2(part.right() + GAP, y),
        pos2(x, part.bottom() + GAP),
        pos2(x, part.top() - GAP - size.y),
        pos2(part.left() - GAP - size.x, y),
    ];
    spots
        .into_iter()
        .map(|at| Rect::from_min_size(at, size))
        .find(|r| safe.contains_rect(*r))
        .unwrap_or_else(|| Rect::from_center_size(part.center(), size))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOPS: &[Stop] = &[
        Stop {
            part: "a",
            title: "A",
            text: "a",
        },
        Stop {
            part: "hidden",
            title: "Hidden",
            text: "never drawn",
        },
        Stop {
            part: "b",
            title: "B",
            text: "b",
        },
    ];

    fn frame(ctx: &egui::Context, tour: &mut Tour, key: Option<Key>) -> bool {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0));
        let events = key
            .map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            })
            .into_iter()
            .collect();
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut on = false;
        let mut out = ctx.run_ui(input, |ui| {
            mark(
                ui.ctx(),
                "a",
                Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 500.0)),
            );
            mark(
                ui.ctx(),
                "b",
                Rect::from_min_size(pos2(700.0, 0.0), vec2(100.0, 30.0)),
            );
            on = tour.show(ui.ctx());
        });
        out.textures_delta.clear();
        on
    }

    #[test]
    fn steps_over_parts_that_are_not_on_screen() {
        let ctx = egui::Context::default();
        crate::apply(&ctx);
        let mut t = Tour::new(STOPS);
        assert!(frame(&ctx, &mut t, None));
        assert_eq!(t.at, 0);
        assert!(frame(&ctx, &mut t, Some(Key::ArrowRight)));
        assert_eq!(t.at, 2);
        assert!(frame(&ctx, &mut t, Some(Key::ArrowLeft)));
        assert_eq!(t.at, 0);
        assert!(frame(&ctx, &mut t, Some(Key::ArrowRight)));
        assert!(!frame(&ctx, &mut t, Some(Key::ArrowRight)));
    }

    #[test]
    fn the_note_stays_on_screen() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0));
        let size = vec2(WIDTH, 170.0);
        for part in [
            Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 500.0)),
            Rect::from_min_max(pos2(700.0, 4.0), pos2(790.0, 30.0)),
            Rect::from_min_max(pos2(0.0, 400.0), pos2(800.0, 500.0)),
            Rect::from_min_max(pos2(300.0, 40.0), pos2(800.0, 400.0)),
        ] {
            let r = place(screen, part, size);
            assert!(screen.contains_rect(r), "{part:?} put it at {r:?}");
        }
    }
}
