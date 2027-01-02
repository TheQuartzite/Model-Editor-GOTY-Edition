//! Malen.org: a Paint.NET-style image editor for Linux and Windows, tuned for making
//! Transport Fever 3 textures.

// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod adjust;
mod app;
mod canvas;
mod clipboard;
mod desktop;
mod dialogs;
mod doc;
mod document;
mod history;
mod icons;
mod io;
mod lift;
mod mixer;
mod mods;
mod paint;
mod panels;
mod selection;
mod settings;
mod shapes;
mod shrink;
mod text;
mod text_tool;
mod welcome;
mod wrap;

use std::path::PathBuf;

/// Must match the Flatpak app id and the .desktop file name, so Wayland
/// compositors show the right icon and name.
pub const APP_ID: &str = "io.github.thequartzite.Malen";

/// Where crash logs go: $XDG_STATE_HOME/malen (inside the Flatpak this is
/// ~/.var/app/io.github.thequartzite.Malen/.local/state/malen), or %LOCALAPPDATA%\malen on Windows.
pub fn crash_log_dir() -> PathBuf {
    let base = platform::state_dir().unwrap_or_else(std::env::temp_dir);
    base.join("malen")
}

fn main() -> eframe::Result<()> {
    crashlog::install(
        "Malen.org",
        env!("CARGO_PKG_VERSION"),
        Some(crash_log_dir()),
    );
    crashlog::action("start");
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    // Keep an app menu entry Malen made pointing at this AppImage after updates.
    let _ = desktop_entry::refresh(&desktop::APP);
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Malen.org")
        .with_app_id(APP_ID)
        .with_inner_size([1400.0, 900.0])
        .with_min_inner_size([800.0, 500.0])
        .with_drag_and_drop(true);
    if let Some(icon) = desktop::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let r = eframe::run_native(
        "Malen.org",
        options,
        Box::new(|cc| Ok(Box::new(app::MalenApp::new(cc, files)))),
    );
    // "Restart now" after an update: start the new version.
    updater::relaunch_if_requested();
    // There's no console to print the reason on when Windows can't open the window.
    #[cfg(windows)]
    if let Err(e) = &r {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Malen.org couldn't start")
            .set_description(format!("{e}\n\nUpdating the graphics driver often helps."))
            .show();
    }
    r
}
