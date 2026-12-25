//! Malen's icon and app menu entry, through the shared `desktop-entry` crate
//! (the Modular Creation Engine uses the same one).

pub use desktop_entry::MenuEntry;

pub const APP: desktop_entry::App = desktop_entry::App {
    id: crate::APP_ID,
    name: "Malen.org",
    generic_name: "Image Editor",
    comment: "Paint and edit Transport Fever 3 textures",
    exec_args: "%F",
    categories: "Graphics;2DGraphics;RasterGraphics;",
    keywords: "paint;texture;dds;tga;transport fever;",
    mime_types: "image/x-tga;image/x-targa;image/x-dds;image/vnd-ms.dds;image/png;image/jpeg;image/bmp;image/openraster;",
    svg: include_bytes!("../flatpak/io.github.thequartzite.Malen.svg"),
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

#[cfg(test)]
mod tests {
    #[test]
    fn icon_decodes() {
        assert!(super::window_icon().is_some_and(|i| i.width == 256 && i.height == 256));
    }
}
