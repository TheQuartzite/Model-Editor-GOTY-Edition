//! The editor's look lives in the shared `blueprint` crate, so Malen.org looks the same.

pub use blueprint::*;

use eframe::egui::Ui;

/// Like [`visible_rows`], for rows of different heights (text that wraps). All rows
/// are laid out once to measure them, and again when `key` or the count changes.
pub fn visible_uneven_rows(
    ui: &mut Ui,
    salt: &str,
    key: u64,
    count: usize,
    mut row: impl FnMut(&mut Ui, usize),
) {
    let id = ui.scope_id().with(("visible_uneven_rows", salt));
    type Heights = std::sync::Arc<Vec<f32>>;
    let known: Option<(u64, Heights)> = ui.ctx().data(|m| m.get_temp(id));
    let known = known.filter(|(k, h)| *k == key && h.len() == count);
    let measure = known.is_none();
    let old = known.map_or_else(Default::default, |(_, h)| h);
    let gap = ui.spacing().item_spacing.y;
    let clip = ui.clip_rect();
    let mut heights: Option<Vec<f32>> = measure.then(|| vec![0.0; count]);
    // Rows out of sight, not yet made room for.
    let mut skipped = 0.0;
    for i in 0..count {
        let y0 = ui.cursor().top() + skipped;
        if !measure && (y0 > clip.bottom() || y0 + old[i] < clip.top()) {
            skipped += old[i] + gap;
            continue;
        }
        if skipped > 0.0 {
            ui.add_space(skipped);
            skipped = 0.0;
        }
        let y0 = ui.cursor().top();
        row(ui, i);
        let h = ui.min_rect().bottom() - y0;
        // The panel's width changed, so the text wraps differently.
        if measure || (h - old[i]).abs() > 0.5 {
            heights.get_or_insert_with(|| old.to_vec())[i] = h;
        }
    }
    if skipped > 0.0 {
        ui.add_space(skipped - gap);
    }
    if let Some(h) = heights {
        ui.ctx()
            .data_mut(|m| m.insert_temp(id, (key, Heights::new(h))));
        if !measure {
            ui.ctx().request_repaint();
        }
    }
}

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
