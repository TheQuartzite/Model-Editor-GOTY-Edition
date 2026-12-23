//! Finding Malen.org on this computer, so the editor can offer to open textures
//! in it without anyone typing a command.

use std::path::{Path, PathBuf};

const MALEN_ID: &str = "io.github.thequartzite.Malen";
const RELEASES: &str = "https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases";

/// The art app command that starts Malen.org, if it's installed: through its app
/// menu entry, as a Flatpak, or as a download next to this app.
pub fn find_malen() -> Option<String> {
    let home = platform::home()?;
    // Inside the editor's Flatpak, XDG_DATA_HOME is the sandbox's own; the real
    // menu entries are still under home.
    let mut data = vec![home.join(".local/share")];
    data.extend(platform::env_dir("XDG_DATA_HOME"));
    let me = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    let mut downloads: Vec<PathBuf> = me
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    downloads.extend(["AppImages", "Applications"].map(|d| home.join(d)));
    let flatpaks = [
        home.join(".local/share/flatpak"),
        PathBuf::from("/var/lib/flatpak"),
    ];
    find_in(&data, &flatpaks, &downloads)
}

/// Where to get Malen.org.
pub fn open_download_page() {
    platform::open_url(RELEASES);
}

fn find_in(data: &[PathBuf], flatpaks: &[PathBuf], downloads: &[PathBuf]) -> Option<String> {
    data.iter()
        .find_map(|d| from_menu(&d.join("applications")))
        .or_else(|| {
            flatpaks
                .iter()
                .any(|d| d.join("app").join(MALEN_ID).exists())
                .then(|| format!("flatpak run {MALEN_ID}"))
        })
        .or_else(|| downloads.iter().find_map(|d| from_folder(d)))
}

/// Malen's menu entry, whether Malen or a tool like Gear Lever made it.
fn from_menu(dir: &Path) -> Option<String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
        .collect();
    files.sort();
    files.iter().find_map(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        let own_name = p.file_stem().is_some_and(|n| n == MALEN_ID);
        let is_malen = own_name
            || text
                .lines()
                .any(|l| l == "Name=Malen.org" || l == format!("StartupWMClass={MALEN_ID}"));
        if !is_malen {
            return None;
        }
        command_from_exec(text.lines().find_map(|l| l.strip_prefix("Exec="))?)
    })
}

/// Turns a menu entry's `Exec=` into an art app command: undoes its escaping and
/// drops the `%F` placeholders. `None` if the program is gone.
fn command_from_exec(exec: &str) -> Option<String> {
    // Every string in a desktop file is escaped once, and quoted words once more.
    let exec = exec.replace("\\\\", "\\");
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' if quoted => word.get_or_insert_default().extend(chars.next()),
            c if c.is_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words.retain(|w| !(w.len() == 2 && w.starts_with('%')));
    // An entry can outlive the file it starts.
    if words.is_empty()
        || words
            .iter()
            .any(|w| w.starts_with('/') && !Path::new(w).exists())
    {
        return None;
    }
    let quote = |w: &String| {
        if w.contains(char::is_whitespace) {
            format!("\"{w}\"")
        } else {
            w.clone()
        }
    };
    Some(words.iter().map(quote).collect::<Vec<_>>().join(" "))
}

/// The newest Malen.org download in a folder that can be started.
fn from_folder(dir: &Path) -> Option<String> {
    let ext = if cfg!(windows) { "exe" } else { "AppImage" };
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let p = e.path();
            e.file_name().to_string_lossy().starts_with("Malen.org")
                && p.extension().is_some_and(|x| x == ext)
                && can_start(&p)
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path().display().to_string())
}

#[cfg(unix)]
fn can_start(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn can_start(p: &Path) -> bool {
    p.is_file()
}

// Menu entries, Flatpaks and AppImages: Linux only.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_malen_by_menu_entry_then_flatpak_then_download() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (data, flat, dl) = (
            t.path().join("data"),
            t.path().join("flatpak"),
            t.path().join("my apps"),
        );
        let find = || {
            find_in(
                std::slice::from_ref(&data),
                std::slice::from_ref(&flat),
                std::slice::from_ref(&dl),
            )
        };
        assert_eq!(find(), None);

        fs::create_dir_all(&dl).unwrap();
        let app = dl.join("Malen.org-0.6.5-x86_64.AppImage");
        fs::write(&app, "").unwrap();
        assert_eq!(find(), None, "not executable, so it wouldn't start");
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find(), Some(app.display().to_string()));

        fs::create_dir_all(flat.join("app").join(MALEN_ID)).unwrap();
        assert_eq!(find(), Some(format!("flatpak run {MALEN_ID}")));

        let menu = data.join("applications");
        fs::create_dir_all(&menu).unwrap();
        fs::write(
            menu.join("gear_lever_malen.desktop"),
            format!(
                "[Desktop Entry]\nName=Malen.org\nExec=env A=1 \"{}\" %F\n",
                app.display()
            ),
        )
        .unwrap();
        assert_eq!(find(), Some(format!("env A=1 \"{}\"", app.display())));

        // A menu entry whose file is gone doesn't count.
        fs::remove_file(&app).unwrap();
        assert_eq!(find(), Some(format!("flatpak run {MALEN_ID}")));
    }
}
