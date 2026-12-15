//! The editor's look lives in the shared `blueprint` crate, so Malen.org looks the same.

pub use blueprint::*;

use eframe::egui::Ui;

/// A long list inside a scroll area, laid out only where it's on screen: rows
/// above and below the view are left as empty space of the same height, so a list
/// of a thousand mods costs no more per frame than the dozen you can see. Every
/// row must be the same height; `row` draws row `i` (an index into the list).
pub fn visible_rows(ui: &mut Ui, salt: &str, count: usize, mut row: impl FnMut(&mut Ui, usize)) {
    if count == 0 {
        return;
    }
    let id = ui.scope_id().with(("visible_rows", salt));
    let gap = ui.spacing().item_spacing.y;
    // Measured from a drawn row; the first frame guesses.
    let row_h: f32 = ui
        .ctx()
        .data(|m| m.get_temp(id))
        .unwrap_or(ui.spacing().interact_size.y);
    let step = row_h + gap;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let first = (((clip.top() - top) / step).floor().max(0.0) as usize).min(count);
    let last = ((((clip.bottom() - top) / step).ceil().max(0.0) as usize) + 1).min(count);
    let first = first.min(last);
    if first > 0 {
        ui.add_space(first as f32 * step);
    }
    let mut measured = None;
    for i in first..last {
        let y0 = ui.cursor().top();
        row(ui, i);
        let h = ui.min_rect().bottom() - y0;
        if measured.is_none() && h > 0.0 {
            measured = Some(h);
        }
    }
    if last < count {
        ui.add_space((count - last) as f32 * step - gap);
    }
    if let Some(h) = measured {
        if (h - row_h).abs() > 0.5 {
            ui.ctx().data_mut(|m| m.insert_temp(id, h));
            ui.ctx().request_repaint();
        }
    }
}
