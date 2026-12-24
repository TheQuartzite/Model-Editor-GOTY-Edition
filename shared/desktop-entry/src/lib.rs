//! Puts a running AppImage in the app menu, with its icon.
//!
//! A Flatpak install already gets its menu entry and icon from Flatpak. An
//! AppImage does not, so each app can add one itself: a `.desktop` file and icons
//! under `~/.local/share`. The entry's file name and `StartupWMClass` match the
//! window's app id, so KDE and GNOME show the right taskbar icon on Wayland.

use std::path::{Path, PathBuf};

/// What an app's menu entry says, and its icons.
pub struct App {
    /// Reverse-DNS app id: the window's Wayland app id and the entry's file name.
    pub id: &'static str,
    pub name: &'static str,
    pub generic_name: &'static str,
    pub comment: &'static str,
    /// `%f` for one file, `%F` for several.
    pub exec_args: &'static str,
    pub categories: &'static str,
    pub keywords: &'static str,
    /// Empty for none.
    pub mime_types: &'static str,
    pub svg: &'static [u8],
    /// (size, PNG bytes), e.g. 48, 64, 128, 256.
    pub pngs: &'static [(u32, &'static [u8])],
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

fn entry_path(app: &App, data: &Path) -> PathBuf {
    data.join("applications")
        .join(format!("{}.desktop", app.id))
}

pub fn status(app: &App) -> MenuEntry {
    match (appimage(), data_home()) {
        (Some(img), Some(data)) => status_in(app, &data, &img),
        _ => MenuEntry::NotAppImage,
    }
}

fn status_in(app: &App, data: &Path, appimage: &Path) -> MenuEntry {
    let ours = entry_path(app, data);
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
pub fn install(app: &App) -> std::io::Result<PathBuf> {
    let img = appimage().ok_or_else(|| std::io::Error::other("not running from an AppImage"))?;
    let data = data_home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    install_in(app, &data, &img)
}

fn install_in(app: &App, data: &Path, appimage: &Path) -> std::io::Result<PathBuf> {
    let id = app.id;
    let icons = data.join("icons/hicolor");
    write(&icons.join(format!("scalable/apps/{id}.svg")), app.svg)?;
    for (s, png) in app.pngs {
        write(&icons.join(format!("{s}x{s}/apps/{id}.png")), png)?;
    }
    let path = entry_path(app, data);
    write(&path, desktop_file(app, appimage).as_bytes())?;
    // Menus notice new files by themselves; this only speeds up older ones.
    let _ = std::process::Command::new("update-desktop-database")
        .arg(data.join("applications"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    Ok(path)
}

/// Remove the editor's own menu entry and icons.
pub fn uninstall(app: &App) -> std::io::Result<()> {
    let data = data_home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let id = app.id;
    let icons = data.join("icons/hicolor");
    let _ = std::fs::remove_file(icons.join(format!("scalable/apps/{id}.svg")));
    for (s, _) in app.pngs {
        let _ = std::fs::remove_file(icons.join(format!("{s}x{s}/apps/{id}.png")));
    }
    std::fs::remove_file(entry_path(app, &data))
}

/// At start-up: if the editor made its own entry before, point it at this
/// AppImage (an update renames the file) and bring the icons up to date.
/// Returns what it did, for the crash log, or None when nothing was needed.
pub fn refresh(app: &App) -> Option<String> {
    let (img, data) = (appimage()?, data_home()?);
    if status_in(app, &data, &img) != MenuEntry::Ours {
        return None;
    }
    let wanted = desktop_file(app, &img);
    if std::fs::read_to_string(entry_path(app, &data))
        .ok()
        .as_deref()
        == Some(&wanted)
    {
        return None;
    }
    Some(match install_in(app, &data, &img) {
        Ok(_) => "refreshed app menu entry".into(),
        Err(e) => format!("app menu entry refresh failed: {e}"),
    })
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

fn desktop_file(app: &App, appimage: &Path) -> String {
    let exec = exec_quote(&appimage.to_string_lossy());
    let mime = if app.mime_types.is_empty() {
        String::new()
    } else {
        format!("MimeType={}\n", app.mime_types)
    };
    format!(
        "[Desktop Entry]
Type=Application
Name={name}
GenericName={generic}
Comment={comment}
Exec={exec} {args}
Icon={id}
Terminal=false
Categories={categories}
Keywords={keywords}
{mime}StartupNotify=true
StartupWMClass={id}
X-AppImage-Managed-By-App=true
",
        name = app.name,
        generic = app.generic_name,
        comment = app.comment,
        args = app.exec_args,
        id = app.id,
        categories = app.categories,
        keywords = app.keywords,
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

    const APP: App = App {
        id: "io.example.Test",
        name: "Test",
        generic_name: "Tester",
        comment: "Tests things",
        exec_args: "%f",
        categories: "Graphics;",
        keywords: "test;",
        mime_types: "image/png;",
        svg: b"<svg/>",
        pngs: &[(48, b"png")],
    };

    #[test]
    fn quotes_exec() {
        assert_eq!(
            exec_quote("/home/q/Apps/TPF3.AppImage"),
            "\"/home/q/Apps/TPF3.AppImage\""
        );
        assert_eq!(exec_quote("/a b/$x\"y"), "\"/a b/\\\\$x\\\\\"y\"");
    }

    #[test]
    fn installs_and_detects() {
        let t = tempfile::tempdir().unwrap();
        let img = t.path().join("TPF3-Model-Editor-0.4.0-x86_64.AppImage");
        std::fs::write(&img, b"").unwrap();
        let data = t.path().join("share");
        assert_eq!(status_in(&APP, &data, &img), MenuEntry::Missing);

        // Gear Lever style entry under another name.
        let other = data.join("applications/tpf3-model-editor.desktop");
        write(&other, format!("Exec={} %f\n", img.display()).as_bytes()).unwrap();
        assert_eq!(
            status_in(&APP, &data, &img),
            MenuEntry::OtherTool(other.clone())
        );
        std::fs::remove_file(&other).unwrap();

        let p = install_in(&APP, &data, &img).unwrap();
        assert_eq!(status_in(&APP, &data, &img), MenuEntry::Ours);
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.contains("StartupWMClass=io.example.Test"));
        assert!(text.contains("MimeType=image/png;"));
        assert!(text.contains(&img.display().to_string()));
        assert!(data
            .join("icons/hicolor/48x48/apps/io.example.Test.png")
            .is_file());
    }
}
