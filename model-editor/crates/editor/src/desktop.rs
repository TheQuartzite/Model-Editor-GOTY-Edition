//! The editor's icon and app menu entry. The work is in the shared
//! `desktop-entry` crate, which Malen.org uses too.

pub use desktop_entry::MenuEntry;

pub const APP_ID: &str = "io.github.thequartzite.TF3ModelEditor";

pub const APP: desktop_entry::App = desktop_entry::App {
    id: APP_ID,
    name: "Modular Creation Engine",
    generic_name: "Model Editor (MCE)",
    comment: "Repaint and check Transport Fever 3 mods",
    exec_args: "%f",
    categories: "Graphics;3DGraphics;Game;",
    keywords: "MCE;Transport Fever;TPF3;mod;livery;repaint;model;",
    mime_types: "",
    svg: include_bytes!("../../../flatpak/io.github.thequartzite.TF3ModelEditor.svg"),
    pngs: &[
        (48, include_bytes!("../assets/icon/icon-48.png")),
        (64, include_bytes!("../assets/icon/icon-64.png")),
        (128, include_bytes!("../assets/icon/icon-128.png")),
        (256, include_bytes!("../assets/icon/icon-256.png")),
    ],
};

/// The window and taskbar icon, for desktops that take it from the window (X11).
pub fn window_icon() -> Option<eframe::egui::IconData> {
    eframe::icon_data::from_png_bytes(APP.pngs[3].1).ok()
}

pub fn status() -> MenuEntry {
    desktop_entry::status(&APP)
}

pub fn install() -> std::io::Result<std::path::PathBuf> {
    desktop_entry::install(&APP)
}

pub fn uninstall() -> std::io::Result<()> {
    desktop_entry::uninstall(&APP)
}

/// Keep an entry the editor made pointing at this AppImage after updates.
pub fn refresh() {
    if let Some(what) = desktop_entry::refresh(&APP) {
        crashlog::action(what);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_decodes() {
        assert!(super::window_icon().is_some_and(|i| i.width == 256 && i.height == 256));
    }
}
