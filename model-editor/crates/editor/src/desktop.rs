//! Desktop integration: the window icon, and putting the AppImage in the app menu.
//!
//! A Flatpak install already gets its menu entry and icon from Flatpak. An
//! AppImage does not, so the editor can add one itself: a `.desktop` file and
//! icons under `~/.local/share`. The entry's file name and `StartupWMClass` match
//! the window's app id, so KDE and GNOME show the right taskbar icon on Wayland.

use std::path::{Path, PathBuf};

pub const APP_ID: &str = "io.github.thequartzite.TF3ModelEditor";

const SVG: &[u8] = include_bytes!("../../../flatpak/io.github.thequartzite.TF3ModelEditor.svg");
const PNGS: &[(u32, &[u8])] = &[
    (48, include_bytes!("../assets/icon/icon-48.png")),
    (64, include_bytes!("../assets/icon/icon-64.png")),
    (128, include_bytes!("../assets/icon/icon-128.png")),
    (256, include_bytes!("../assets/icon/icon-256.png")),
];

/// The window and taskbar icon, for desktops that take it from the window (X11).
pub fn window_icon() -> Option<eframe::egui::IconData> {
    eframe::icon_data::from_png_bytes(PNGS[3].1).ok()
}

/// Whether the running AppImage has an app menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    /// Not running from an AppImage (Flatpak or a plain build): nothing to do.
    NotAppImage,
    /// No entry yet.
    Missing,
    /// The editor's own entry.
    Ours,
    /// Another tool (Gear Lever, AppImageLauncher) made one for this AppImage.
    OtherTool(PathBuf),
}

/// The AppImage file this process runs from, if any.
pub fn appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

fn entry_path(data: &Path) -> PathBuf {
    data.join("applications").join(format!("{APP_ID}.desktop"))
}

pub fn status() -> MenuEntry {
    match (appimage(), data_home()) {
        (Some(img), Some(data)) => status_in(&data, &img),
        _ => MenuEntry::NotAppImage,
    }
}

fn status_in(data: &Path, appimage: &Path) -> MenuEntry {
    let ours = entry_path(data);
    if ours.is_file() {
        return MenuEntry::Ours;
    }
    let needle = appimage.to_string_lossy();
    if let Ok(dir) = std::fs::read_dir(data.join("applications")) {
        for e in dir.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "desktop")
                && std::fs::read_to_string(&p).is_ok_and(|t| t.contains(needle.as_ref()))
            {
                return MenuEntry::OtherTool(p);
            }
        }
    }
    MenuEntry::Missing
}

/// Add (or refresh) the app menu entry and icons for this AppImage.
pub fn install() -> std::io::Result<PathBuf> {
    let img = appimage().ok_or_else(|| std::io::Error::other("not running from an AppImage"))?;
    let data = data_home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    install_in(&data, &img)
}

fn install_in(data: &Path, appimage: &Path) -> std::io::Result<PathBuf> {
    let icons = data.join("icons/hicolor");
    write(&icons.join(format!("scalable/apps/{APP_ID}.svg")), SVG)?;
    for (s, png) in PNGS {
        write(&icons.join(format!("{s}x{s}/apps/{APP_ID}.png")), png)?;
    }
    let path = entry_path(data);
    write(&path, desktop_file(appimage).as_bytes())?;
    // Menus notice new files by themselves; this only speeds up older ones.
    let _ = std::process::Command::new("update-desktop-database")
        .arg(data.join("applications"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    Ok(path)
}

/// Remove the editor's own menu entry and icons.
pub fn uninstall() -> std::io::Result<()> {
    let data = data_home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let icons = data.join("icons/hicolor");
    let _ = std::fs::remove_file(icons.join(format!("scalable/apps/{APP_ID}.svg")));
    for (s, _) in PNGS {
        let _ = std::fs::remove_file(icons.join(format!("{s}x{s}/apps/{APP_ID}.png")));
    }
    std::fs::remove_file(entry_path(&data))
}

/// At start-up: if the editor made its own entry before, point it at this
/// AppImage (an update renames the file) and bring the icons up to date.
pub fn refresh() {
    if let (Some(img), Some(data)) = (appimage(), data_home()) {
        if status_in(&data, &img) == MenuEntry::Ours {
            let wanted = desktop_file(&img);
            if std::fs::read_to_string(entry_path(&data)).ok().as_deref() != Some(&wanted) {
                match install_in(&data, &img) {
                    Ok(_) => crashlog::action("refreshed app menu entry"),
                    Err(e) => crashlog::action(format!("app menu entry refresh failed: {e}")),
                }
            }
        }
    }
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

fn desktop_file(appimage: &Path) -> String {
    let exec = exec_quote(&appimage.to_string_lossy());
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "[Desktop Entry]
Type=Application
Name=TF3 Model Editor
GenericName=Model Editor
Comment=Repaint and check Transport Fever 3 mods
Exec={exec} %f
Icon={APP_ID}
Terminal=false
Categories=Graphics;3DGraphics;Game;
Keywords=Transport Fever;TF3;mod;livery;repaint;model;
StartupNotify=true
StartupWMClass={APP_ID}
SingleMainWindow=true
X-AppImage-Version={version}
X-TF3ME-Managed=true
"
    )
}

/// Quote a path for a desktop file's Exec key: the Exec quoting rules, then the
/// general backslash escaping every string value gets.
fn exec_quote(path: &str) -> String {
    let mut q = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q.replace('\\', "\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_decode() {
        assert!(window_icon().is_some_and(|i| i.width == 256 && i.height == 256));
    }

    #[test]
    fn quotes_exec() {
        assert_eq!(
            exec_quote("/home/q/Apps/TF3.AppImage"),
            "\"/home/q/Apps/TF3.AppImage\""
        );
        assert_eq!(exec_quote("/a b/$x\"y"), "\"/a b/\\\\$x\\\\\"y\"");
    }

    #[test]
    fn installs_and_detects() {
        let t = tempfile::tempdir().unwrap();
        let img = t.path().join("TF3-Model-Editor-0.4.0-x86_64.AppImage");
        std::fs::write(&img, b"").unwrap();
        let data = t.path().join("share");
        assert_eq!(status_in(&data, &img), MenuEntry::Missing);

        // Gear Lever style entry under another name.
        let other = data.join("applications/tf3-model-editor.desktop");
        write(&other, format!("Exec={} %f\n", img.display()).as_bytes()).unwrap();
        assert_eq!(status_in(&data, &img), MenuEntry::OtherTool(other.clone()));
        std::fs::remove_file(&other).unwrap();

        let p = install_in(&data, &img).unwrap();
        assert_eq!(status_in(&data, &img), MenuEntry::Ours);
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.contains(&format!("StartupWMClass={APP_ID}")));
        assert!(text.contains(&img.display().to_string()));
        assert!(data
            .join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"))
            .is_file());
    }
}
