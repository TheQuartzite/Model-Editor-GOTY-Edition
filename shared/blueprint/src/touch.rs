//! Touch screens, such as the Steam Deck's.
//!
//! egui turns the first finger into a mouse with its left button down. This adds what
//! that leaves out:
//!
//! - Two fingers move and zoom a view ([`view`]), and let go of whatever the first of
//!   them had taken hold of.
//! - Everything is easier to hit: bigger buttons and rows, and [`reach`] for handles.
//! - A bar ([`bar`]) stands in for the right button and the keys a mouse is used with.
//!
//! The app hands its input to [`hook`] before egui sees it.
//!
//! In the Deck's Gaming Mode, Steam passes one finger on as a plain mouse, so there the
//! bar's buttons are the only way to move and zoom without the trackpads.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::{
    vec2, Context, Event, Id, Key, LayerId, Modifiers, PointerButton, Pos2, RawInput, Rect,
    RichText, TouchDeviceId, TouchId, TouchPhase, Ui, Vec2,
};

use crate::{button_ex, button_group, p, section_label, Kind};

/// When the window is set out for fingers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Once the screen is touched, and always on a Steam Deck.
    #[default]
    Auto,
    On,
    Off,
}

/// What the Settings window has for touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub mode: Mode,
    /// Show the touch bar.
    pub bar: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            bar: true,
        }
    }
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The window is set out for fingers.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// How near a press has to be to a handle, given how near a mouse has to be.
pub fn reach(mouse: f32) -> f32 {
    if active() {
        (mouse * 2.0).max(18.0)
    } else {
        mouse
    }
}

/// Whether a press at `at` takes hold of a handle on the edge of something with its
/// middle at `middle`. A finger's wider reach leaves the middle for moving it, however
/// small it is on the screen.
pub fn grabs(at: Pos2, handle: Pos2, mouse: f32, middle: Pos2) -> bool {
    let away = at.distance(handle);
    away <= mouse || (away < reach(mouse) && away < at.distance(middle))
}

/// How a view should move this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub pan: Vec2,
    /// More than 1 is closer.
    pub zoom: f32,
    /// What stays in place while zooming.
    pub at: Pos2,
}

/// What the buttons of the bar hold down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// A press in a view counts as the right button.
    pub right: bool,
    /// A drag in a view moves it, whatever the tool.
    pub pan: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Held {
    fn over(self, m: Modifiers) -> Modifiers {
        Modifiers {
            alt: m.alt || self.alt,
            ctrl: m.ctrl || self.ctrl,
            shift: m.shift || self.shift,
            command: m.command || self.ctrl,
            ..m
        }
    }
}

type Finger = (TouchDeviceId, TouchId);

/// Stands for the mouse, where the system passes a finger on as one.
const PRETEND: Finger = (TouchDeviceId(0x70c4), TouchId(0));

struct Gesture {
    /// Where the fingers were when it began: the view there is the one that moves.
    start: Pos2,
    /// Their middle, and how far they are from it. Forgotten when a finger comes or goes.
    last: Option<(Pos2, f32)>,
    pan: Vec2,
    zoom: f32,
}

#[derive(Default)]
struct State {
    options: Options,
    /// The bigger look is in place.
    big: bool,
    on_deck: bool,
    /// A real touch was seen, so there is no need to pretend.
    seen: bool,
    fingers: BTreeMap<Finger, Pos2>,
    /// The finger that egui takes for the mouse, while it holds the button down.
    pressing: Option<Finger>,
    gesture: Option<Gesture>,
    /// The fingers of a gesture are leaving: what they still do as a mouse is dropped.
    leaving: bool,
    /// A finger left, and egui hears of it a frame later. Otherwise a tap would have
    /// no position in the very frame that it counts as a click.
    gone: bool,
    held: Held,
    /// The mouse, or the pretended finger, is down, as this button.
    down_as: Option<PointerButton>,
    keys: Vec<Key>,
    views: Vec<(LayerId, Rect)>,
    /// From the bar's zoom buttons.
    zoom: f32,
}

impl State {
    /// The middle of the fingers, and how far they are from it.
    fn spread(&self) -> Option<(Pos2, f32)> {
        let n = self.fingers.len() as f32;
        if n < 2.0 {
            return None;
        }
        let sum = self
            .fingers
            .values()
            .fold(Vec2::ZERO, |a, f| a + f.to_vec2());
        let middle = (sum / n).to_pos2();
        let away: f32 = self.fingers.values().map(|f| f.distance(middle)).sum();
        Some((middle, (away / n).max(1.0)))
    }

    fn fingers_moved(&mut self) {
        let Some((middle, away)) = self.spread() else {
            if let Some(g) = &mut self.gesture {
                g.last = None;
            }
            return;
        };
        let g = self.gesture.get_or_insert(Gesture {
            start: middle,
            last: None,
            pan: Vec2::ZERO,
            zoom: 1.0,
        });
        if let Some((m, a)) = g.last {
            g.pan += middle - m;
            g.zoom *= away / a;
        }
        g.last = Some((middle, away));
    }

    fn active(&self) -> bool {
        match self.options.mode {
            Mode::Auto => self.seen || self.on_deck,
            Mode::On => true,
            Mode::Off => false,
        }
    }

    fn in_view(&self, ctx: &Context, at: Pos2) -> bool {
        let top = ctx.layer_id_at(at);
        self.views
            .iter()
            .any(|(l, r)| r.contains(at) && top.is_none_or(|t| t == *l))
    }
}

type Shared = Arc<Mutex<State>>;

fn state(ctx: &Context) -> Shared {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(Id::unique("blueprint-touch"), || {
            Arc::new(Mutex::new(State {
                // Steam sets it for everything it starts on a Deck.
                on_deck: std::env::var_os("SteamDeck").is_some_and(|v| v == "1"),
                zoom: 1.0,
                ..Default::default()
            }))
        })
        .clone()
    })
}

/// The button goes up without counting as a click, and what was dragged stays put.
fn let_go(out: &mut Vec<Event>, at: Pos2, modifiers: Modifiers) {
    out.push(Event::PointerMoved(at + vec2(1000.0, 0.0)));
    out.push(Event::PointerMoved(at));
    out.push(Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers,
    });
    out.push(Event::PointerGone);
}

/// Call from `raw_input_hook`, before egui gets the input.
pub fn hook(ctx: &Context, raw: &mut RawInput, options: Options) {
    let shared = state(ctx);
    let s = &mut *shared.lock().unwrap();
    if options.mode == Mode::Off && s.options.mode != Mode::Off {
        s.held = Held::default();
        s.fingers.clear();
        s.gesture = None;
        s.leaving = false;
        s.pressing = None;
    }
    s.options = options;
    if options.mode != Mode::Off {
        rewrite(ctx, s, raw);
    }
    s.views.clear();
    // Not while a finger is down: what it is on would move from under it.
    if s.fingers.is_empty() && s.down_as.is_none() && s.big != s.active() {
        s.big = s.active();
        ACTIVE.store(s.big, Ordering::Relaxed);
        crate::dress(ctx);
        ctx.request_repaint();
    }
}

fn rewrite(ctx: &Context, s: &mut State, raw: &mut RawInput) {
    let events = std::mem::take(&mut raw.events);
    let out = &mut raw.events;
    if std::mem::take(&mut s.gone) {
        out.push(Event::PointerGone);
    }
    let now = ctx.input(|i| i.modifiers);
    let mut real = now;
    if let Some(g) = &mut s.gesture {
        (g.pan, g.zoom) = (Vec2::ZERO, 1.0);
    }
    for e in events {
        match e {
            Event::Touch {
                device_id,
                id,
                phase,
                pos,
                ..
            } => {
                let finger = (device_id, id);
                s.seen = true;
                match phase {
                    TouchPhase::Start => {
                        s.leaving = false;
                        s.fingers.insert(finger, pos);
                        if s.fingers.len() == 1 {
                            // egui presses the button for it next.
                            s.pressing = Some(finger);
                        } else if let Some(f) = s.pressing.take() {
                            let at = s.fingers.get(&f).copied().unwrap_or(pos);
                            let_go(out, at, s.held.over(real));
                            s.down_as = None;
                        }
                        if let Some(g) = &mut s.gesture {
                            g.last = None;
                        }
                    }
                    TouchPhase::Move => {
                        if let Some(f) = s.fingers.get_mut(&finger) {
                            *f = pos;
                        }
                    }
                    TouchPhase::End | TouchPhase::Cancel => {
                        s.fingers.remove(&finger);
                        if phase == TouchPhase::Cancel && s.pressing == Some(finger) {
                            // egui only hears that the pointer is gone, not that the
                            // button is up.
                            s.pressing = None;
                            s.down_as = None;
                            let_go(out, pos, s.held.over(real));
                        }
                        if let Some(g) = &mut s.gesture {
                            g.last = None;
                            if s.fingers.is_empty() {
                                s.gesture = None;
                                s.leaving = true;
                            }
                        }
                    }
                }
                s.fingers_moved();
                out.push(e);
            }
            // The mouse that egui makes of the first finger has no part in a gesture.
            Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone
                if s.gesture.is_some() || s.leaving => {}
            Event::PointerMoved(pos) => {
                out.push(e);
                if s.down_as.is_some() && !s.seen && s.active() {
                    out.push(pretend(TouchPhase::Move, pos));
                }
            }
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } => {
                let mut button = button;
                if button == PointerButton::Primary {
                    if pressed {
                        let in_view = s.in_view(ctx, pos);
                        if s.held.right && in_view {
                            button = PointerButton::Secondary;
                        }
                        s.down_as = Some(button);
                        // Holding still on a button opens its menu. In a view, take as
                        // long as you like before you move.
                        let long = if in_view && s.active() { 1e9 } else { 0.8 };
                        ctx.options_mut(|o| o.input_options.max_click_duration = long);
                    } else if let Some(b) = s.down_as.take() {
                        button = b;
                    }
                    if !s.seen && s.active() {
                        let phase = if pressed {
                            TouchPhase::Start
                        } else {
                            TouchPhase::End
                        };
                        out.push(pretend(phase, pos));
                    }
                    if !pressed {
                        s.pressing = None;
                    }
                }
                out.push(Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: s.held.over(modifiers),
                });
            }
            Event::PointerGone if s.seen => s.gone = true,
            Event::ModifiersChanged(m) => {
                real = m;
                out.push(Event::ModifiersChanged(s.held.over(m)));
            }
            Event::WindowFocused(false) => {
                s.fingers.clear();
                s.gesture = None;
                s.pressing = None;
                s.down_as = None;
                out.push(e);
            }
            _ => out.push(e),
        }
    }
    if s.fingers.is_empty() {
        s.leaving = false;
    }
    // Losing the window makes egui forget what is held, so this looks every frame.
    // What a button of the bar let go of was already taken off by `toggle`.
    let want = s.held.over(real);
    let have = out.iter().rev().find_map(|e| match e {
        Event::ModifiersChanged(m) => Some(*m),
        _ => None,
    });
    if have.unwrap_or(now) != want {
        out.push(Event::ModifiersChanged(want));
    }
    for key in std::mem::take(&mut s.keys) {
        for pressed in [true, false] {
            out.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
    }
}

fn pretend(phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: PRETEND.0,
        id: PRETEND.1,
        phase,
        pos,
        force: None,
    }
}

/// Two or more fingers are down, or have not all left yet.
pub fn gesturing(ctx: &Context) -> bool {
    state(ctx).lock().unwrap().gesture.is_some()
}

/// A finger is what holds the button down, rather than a mouse.
pub fn by_finger(ctx: &Context) -> bool {
    !state(ctx).lock().unwrap().fingers.is_empty()
}

/// The buttons of the bar that are lit.
pub fn held(ctx: &Context) -> Held {
    state(ctx).lock().unwrap().held
}

/// Say that `rect` is a view that two fingers can move, and hear how it should move.
/// Call it every frame. `main` views also follow the bar's zoom buttons.
pub fn view(ui: &Ui, rect: Rect, main: bool) -> Option<View> {
    let layer = ui.layer_id();
    let shared = state(ui.ctx());
    let s = &mut *shared.lock().unwrap();
    s.views.push((layer, rect));
    let mut v = View {
        pan: Vec2::ZERO,
        zoom: 1.0,
        at: rect.center(),
    };
    if main {
        v.zoom = std::mem::replace(&mut s.zoom, 1.0);
    }
    if let Some(g) = &mut s.gesture {
        let top = ui.ctx().layer_id_at(g.start);
        if rect.contains(g.start) && top.is_none_or(|t| t == layer) {
            v.pan = std::mem::take(&mut g.pan);
            v.zoom *= std::mem::replace(&mut g.zoom, 1.0);
            v.at = g.last.map_or(v.at, |(middle, _)| middle);
        }
    }
    (v.pan != Vec2::ZERO || v.zoom != 1.0).then_some(v)
}

/// A button of the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    /// Light it to hold these down; again to let go. Name, what it does, what it holds.
    Hold(&'static str, &'static str, Held),
    /// Nothing held: the ordinary use of one finger. Lit while none of its group is.
    Plain(&'static str, &'static str),
    /// Closer and further, for as long as they are pressed.
    Zoom,
    /// Presses a key. Name, what it does, the key.
    Press(&'static str, &'static str, Key),
}

/// Whether the bar has a place in the window now.
pub fn wants_bar(ctx: &Context) -> bool {
    let shared = state(ctx);
    let s = shared.lock().unwrap();
    s.big && s.options.bar
}

/// The touch bar: groups of buttons in a row.
pub fn bar(ui: &mut Ui, groups: &[&[Item]]) {
    let shared = state(ui.ctx());
    ui.horizontal(|ui| {
        for (n, group) in groups.iter().enumerate() {
            if n > 0 {
                ui.add_space(6.0);
            }
            // Of a group with a plain button, one at a time.
            let single = group.iter().any(|i| matches!(i, Item::Plain(..)));
            let of_group = |h: Held| {
                group
                    .iter()
                    .any(|i| matches!(i, Item::Hold(_, _, w) if has(h, *w)))
            };
            button_group(ui, |ui| {
                for item in *group {
                    let held = shared.lock().unwrap().held;
                    match *item {
                        Item::Hold(name, about, what) => {
                            let on = has(held, what);
                            if lit(ui, name, on).on_hover_text(about).clicked() {
                                let mut h = held;
                                if single {
                                    for i in *group {
                                        if let Item::Hold(_, _, w) = i {
                                            h = set(h, *w, false);
                                        }
                                    }
                                }
                                toggle(ui.ctx(), &shared, set(h, what, !on));
                            }
                        }
                        Item::Plain(name, about) => {
                            let on = !of_group(held);
                            if lit(ui, name, on).on_hover_text(about).clicked() {
                                let mut h = held;
                                for i in *group {
                                    if let Item::Hold(_, _, w) = i {
                                        h = set(h, *w, false);
                                    }
                                }
                                toggle(ui.ctx(), &shared, h);
                            }
                        }
                        Item::Zoom => {
                            for (name, way) in [("Zoom −", -1.0f32), ("Zoom +", 1.0)] {
                                let r = lit(ui, name, false);
                                if r.is_pointer_button_down_on() {
                                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                                    shared.lock().unwrap().zoom *= (way * 1.6 * dt).exp();
                                    ui.ctx().request_repaint();
                                }
                            }
                        }
                        Item::Press(name, about, key) => {
                            if lit(ui, name, false).on_hover_text(about).clicked() {
                                shared.lock().unwrap().keys.push(key);
                                ui.ctx().request_repaint();
                            }
                        }
                    }
                }
            });
        }
    });
}

fn lit(ui: &mut Ui, name: &str, on: bool) -> egui::Response {
    let kind = if on { Kind::Primary } else { Kind::Normal };
    button_ex(ui, name, kind, true)
}

fn has(h: Held, what: Held) -> bool {
    (!what.right || h.right)
        && (!what.pan || h.pan)
        && (!what.shift || h.shift)
        && (!what.ctrl || h.ctrl)
        && (!what.alt || h.alt)
}

fn set(h: Held, what: Held, on: bool) -> Held {
    let one = |was: bool, w: bool| if w { on } else { was };
    Held {
        right: one(h.right, what.right),
        pan: one(h.pan, what.pan),
        shift: one(h.shift, what.shift),
        ctrl: one(h.ctrl, what.ctrl),
        alt: one(h.alt, what.alt),
    }
}

fn toggle(ctx: &Context, shared: &Shared, to: Held) {
    let mut s = shared.lock().unwrap();
    let was = std::mem::replace(&mut s.held, to);
    drop(s);
    // The hook adds what is held to what egui knows, so take off what no longer is.
    ctx.input_mut(|i| {
        let m = &mut i.modifiers;
        m.shift &= !(was.shift && !to.shift);
        m.alt &= !(was.alt && !to.alt);
        if was.ctrl && !to.ctrl {
            (m.ctrl, m.command) = (false, false);
        }
    });
    ctx.request_repaint();
}

/// Touch, in the Settings window. True when something changed.
pub fn settings(ui: &mut Ui, o: &mut Options) -> bool {
    let before = *o;
    section_label(ui, "Touch screen");
    ui.horizontal(|ui| {
        ui.label("Bigger buttons");
        for (mode, name, about) in [
            (
                Mode::Auto,
                "Automatic",
                "On a Steam Deck, and elsewhere once you touch the screen",
            ),
            (Mode::On, "Always", "Also with a mouse"),
            (
                Mode::Off,
                "Never",
                "Touch works as a plain mouse, without gestures",
            ),
        ] {
            ui.selectable_value(&mut o.mode, mode, name)
                .on_hover_text(about);
        }
    });
    ui.add_enabled(
        o.mode != Mode::Off,
        egui::Checkbox::new(&mut o.bar, "Touch bar at the bottom of the window"),
    );
    ui.add_space(4.0);
    for line in [
        "One finger is the left mouse button. Two fingers move the view, and pinching zooms.",
        "Hold a finger on a button to read what it does, or on a list row for its menu.",
        "In the Deck's Gaming Mode, Steam passes on one finger only: use the touch bar there.",
        "Steam + X opens the Deck's keyboard.",
    ] {
        ui.label(RichText::new(line).color(p().muted));
    }
    *o != before
}

/// Make everything easier to hit.
pub(crate) fn enlarge(s: &mut egui::Style) {
    let sp = &mut s.spacing;
    sp.item_spacing.y = 8.0;
    sp.button_padding = vec2(12.0, 7.0);
    sp.interact_size = vec2(sp.interact_size.x.max(48.0), 34.0);
    sp.icon_width = 20.0;
    sp.icon_width_inner = 12.0;
    sp.slider_rail_height = 10.0;
    sp.scroll.bar_width = 14.0;
    sp.scroll.handle_min_length = 40.0;
    s.interaction.interact_radius = 10.0;
    s.interaction.resize_grab_radius_side = 12.0;
    s.interaction.resize_grab_radius_corner = 18.0;
}

pub(crate) fn input_options(o: &mut egui::InputOptions, big: bool) {
    let d = egui::InputOptions::default();
    o.max_click_dist = if big { 12.0 } else { d.max_click_dist };
    o.max_double_click_delay = if big { 0.45 } else { d.max_double_click_delay };
    if !big {
        o.max_click_duration = d.max_click_duration;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    const DEV: TouchDeviceId = TouchDeviceId(1);

    /// What eframe makes of a finger: the touch, and a mouse for the first one.
    struct Screen {
        ctx: Context,
        mouse: Option<u64>,
        events: Vec<Event>,
        time: f64,
        options: Options,
    }

    #[derive(Default)]
    struct Seen {
        view: Option<View>,
        clicked: bool,
        right: bool,
        dragged: Vec2,
        hover: bool,
        down: bool,
        modifiers: Modifiers,
    }

    impl Screen {
        fn new(mode: Mode) -> Self {
            let mut s = Self {
                ctx: Context::default(),
                mouse: None,
                events: vec![],
                time: 0.0,
                options: Options { mode, bar: true },
            };
            crate::apply(&s.ctx);
            s.frame();
            s.frame();
            s
        }

        fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
            let pos = pos2(x, y);
            self.events.push(Event::Touch {
                device_id: DEV,
                id: TouchId(id),
                phase,
                pos,
                force: None,
            });
            if self.mouse.is_some_and(|m| m != id) {
                return;
            }
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            match phase {
                TouchPhase::Start => {
                    self.mouse = Some(id);
                    self.events.extend([Event::PointerMoved(pos), button(true)]);
                }
                TouchPhase::Move => self.events.push(Event::PointerMoved(pos)),
                TouchPhase::End => {
                    self.mouse = None;
                    self.events.extend([button(false), Event::PointerGone]);
                }
                TouchPhase::Cancel => {
                    self.mouse = None;
                    self.events.push(Event::PointerGone);
                }
            }
        }

        fn frame(&mut self) -> Seen {
            self.time += 0.02;
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 500.0))),
                time: Some(self.time),
                events: std::mem::take(&mut self.events),
                ..Default::default()
            };
            hook(&self.ctx, &mut raw, self.options);
            let mut seen = Seen::default();
            let mut out = self.ctx.run_ui(raw, |ui| {
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0));
                let r = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                seen.view = view(ui, rect, true).or(seen.view);
                seen.clicked |= r.clicked();
                seen.right |= r.dragged_by(PointerButton::Secondary);
                seen.dragged += r.drag_delta();
                seen.hover |= r.clicked() && r.hover_pos().is_some();
                seen.down = ui.input(|i| i.pointer.any_down());
                seen.modifiers = ui.input(|i| i.modifiers);
            });
            out.textures_delta.clear();
            seen
        }
    }

    #[test]
    fn a_tap_is_a_click_with_a_place() {
        let mut s = Screen::new(Mode::Auto);
        s.touch(1, TouchPhase::Start, 100.0, 100.0);
        assert!(!s.frame().clicked);
        s.touch(1, TouchPhase::End, 100.0, 100.0);
        let seen = s.frame();
        assert!(seen.clicked && seen.hover);
        s.frame();
        assert!(s.ctx.input(|i| i.pointer.latest_pos().is_none()));
    }

    #[test]
    fn two_fingers_move_and_zoom_and_nothing_else() {
        let mut s = Screen::new(Mode::Auto);
        s.touch(1, TouchPhase::Start, 100.0, 100.0);
        s.frame();
        s.touch(2, TouchPhase::Start, 200.0, 100.0);
        let seen = s.frame();
        assert!(!seen.down && !seen.clicked && seen.view.is_none());
        s.touch(1, TouchPhase::Move, 90.0, 120.0);
        s.touch(2, TouchPhase::Move, 210.0, 120.0);
        let seen = s.frame();
        let v = seen.view.unwrap();
        assert!((v.pan - vec2(0.0, 20.0)).length() < 1e-3, "{v:?}");
        assert!((v.zoom - 1.2).abs() < 1e-3, "{v:?}");
        assert_eq!(v.at, pos2(150.0, 120.0));
        assert_eq!(seen.dragged, Vec2::ZERO);
        // Still fingers, still view.
        assert!(s.frame().view.is_none());
        // One left: neither a drag nor a click, not even on the way out.
        s.touch(1, TouchPhase::End, 90.0, 120.0);
        assert!(s.frame().view.is_none());
        s.touch(2, TouchPhase::Move, 260.0, 200.0);
        let seen = s.frame();
        assert!(seen.view.is_none() && seen.dragged == Vec2::ZERO);
        s.touch(2, TouchPhase::End, 260.0, 200.0);
        assert!(!s.frame().clicked);
        // And the next tap is one again.
        s.touch(3, TouchPhase::Start, 50.0, 50.0);
        s.frame();
        s.touch(3, TouchPhase::End, 50.0, 50.0);
        assert!(s.frame().clicked);
    }

    #[test]
    fn a_cancelled_touch_lets_go() {
        let mut s = Screen::new(Mode::Auto);
        s.touch(1, TouchPhase::Start, 100.0, 100.0);
        assert!(s.frame().down);
        s.touch(1, TouchPhase::Cancel, 100.0, 100.0);
        let seen = s.frame();
        assert!(!seen.down && !seen.clicked);
    }

    #[test]
    fn the_bar_holds_buttons_and_keys() {
        let mut s = Screen::new(Mode::On);
        let shared = state(&s.ctx);
        let to = Held {
            right: true,
            shift: true,
            ..Default::default()
        };
        toggle(&s.ctx, &shared, to);
        s.touch(1, TouchPhase::Start, 100.0, 100.0);
        assert!(s.frame().modifiers.shift);
        s.touch(1, TouchPhase::Move, 160.0, 100.0);
        assert!(s.frame().right);
        s.touch(1, TouchPhase::End, 160.0, 100.0);
        assert!(!s.frame().down, "the button it went down as goes up");
        toggle(&s.ctx, &shared, Held::default());
        assert!(!s.frame().modifiers.shift);
        assert!(!s.frame().modifiers.shift);
    }

    #[test]
    fn choices_of_the_bar() {
        let right = Held {
            right: true,
            ..Default::default()
        };
        let ctrl = Held {
            ctrl: true,
            ..Default::default()
        };
        let both = set(set(Held::default(), right, true), ctrl, true);
        assert!(has(both, right) && has(both, ctrl));
        assert_eq!(set(both, ctrl, false), right);
    }

    #[test]
    fn older_settings_get_the_defaults() {
        let o: Options = serde_json::from_str("{}").unwrap();
        assert_eq!(o, Options::default());
    }
}
