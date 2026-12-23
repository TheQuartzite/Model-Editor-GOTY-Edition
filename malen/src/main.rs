//! Malen.org: a Paint.NET-style image editor for Linux and Windows, tuned for making
//! Transport Fever 3 textures.

// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod adjust;
mod app;
mod canvas;
mod desktop;
mod dialogs;
mod doc;
mod document;
mod history;
mod icons;
mod io;
mod mods;
mod paint;
mod panels;
mod selection;
mod settings;
mod shapes;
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

/// Write a detailed crash log (message, location, full backtrace, versions)
/// before the default panic output.
fn install_crash_logger() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current();
        let report = format!(
            "Malen.org {} crashed\nunix time: {secs}\nthread: {}\nos: {} {}\nwayland: {}\n\n{info}\n\nbacktrace:\n{bt}\n",
            env!("CARGO_PKG_VERSION"),
            thread.name().unwrap_or("unnamed"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "no".into()),
        );
        let dir = crash_log_dir();
        let path = dir.join(format!("crash-{secs}.log"));
        if std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, &report))
            .is_ok()
        {
            eprintln!("malen: crash log written to {}", path.display());
        }
        default(info);
    }));
}

fn main() -> eframe::Result<()> {
    install_crash_logger();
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
