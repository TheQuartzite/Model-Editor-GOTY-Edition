//! The main window: state, menus, keyboard shortcuts, and the commands
//! they run. Panels, the canvas and dialogs live in their own modules.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use blueprint as theme;
use bug_report::{BugReport, ReportEvent};
use eframe::egui::{self, Key, Modifiers};
use image::RgbaImage;

use crate::adjust::{self, Adjustment, ChannelOp};
use crate::canvas::Drag;
use crate::clipboard::Clipboard;
use crate::desktop;
use crate::dialogs::Dialog;
use crate::doc::{ChannelView, Doc};
use crate::document::{DocState, Layer};
use crate::io::{self, FileKind};
use crate::mixer::{self, Mixer};
use crate::paint::{self, Ink};
use crate::selection::Mask;
use crate::settings::{Settings, Tool};
use crate::welcome::{self, FirstStart};
use blueprint::tour::{self, Tour};
use changelog::ui::Place;

pub struct MalenApp {
    pub docs: Vec<Doc>,
    pub current: usize,
    pub settings: Settings,
    pub dialog: Option<Dialog>,
    pub drag: Option<Drag>,
    /// A finger just came down on the image: see [`Self::finger_waits`].
    pub finger: Option<(f64, Vec<egui::Event>)>,
    pub clipboard: Clipboard,
    /// The V key was seen going down (see `paste_pressed`).
    v_seen: bool,
    pub status: Option<(String, f64)>,
    pub checker: Option<egui::TextureHandle>,
    pub quit_confirmed: bool,
    pub cursor_px: Option<(i64, i64)>,
    /// The AppImage's app menu entry, checked at start-up and after changes.
    pub menu_entry: desktop::MenuEntry,
    /// Offer to add the AppImage to the app menu.
    pub menu_banner: bool,
    /// The open texture shown on its model.
    pub wrap: crate::wrap::WrapView,
    /// Send the wrapped view the whole image next frame.
    pub wrap_full: bool,
    /// A shape drawn with the Shapes tool, still movable until placed.
    pub shape: Option<crate::shapes::PendingShape>,
    /// Pixels being moved, resized or turned.
    pub lift_edit: Option<crate::lift::LiftEdit>,
    /// Text being typed with the Text tool, still movable until finished.
    pub text: Option<crate::text_tool::PendingText>,
    /// The canvas's id, for giving it the keyboard while you type on it.
    pub canvas_id: Option<egui::Id>,
    pub font_filter: String,
    /// Sample pictures for the font list, made as they scroll into view.
    pub font_samples: std::collections::HashMap<String, egui::TextureHandle>,
    /// Shift is held (constrains shapes).
    pub shift: bool,
    pub updates: updater::ui::Updates,
    /// What changed in each version, and which tools are marked as new.
    pub log: changelog::Log,
    pub changes: changelog::ui::ChangesWindow,
    /// The Mods list: switch between mods and their textures.
    pub mods: crate::mods::ModsPanel,
    /// The first-start animation and pages, while they show.
    pub first_start: Option<FirstStart>,
    tour: Option<Tour>,
    pub discord: discord::Presence,
    /// The mod folder whose name was last looked up for Discord.
    discord_mod: Option<(PathBuf, String)>,
    /// The Settings window is open.
    pub settings_open: bool,
    /// The log of a crash not yet told about.
    crash_banner: Option<PathBuf>,
    /// Puts layers together on the GPU, where there is one.
    pub mixer: Option<Mixer>,
    /// The Report a bug window, and whether it's open. Closed, it keeps what was typed.
    bug_report: Option<(BugReport, bool)>,
}

const CHANGELOG: &str = include_str!("../CHANGELOG.md");

/// Where the Changes by Tool window says a tool is, and whether it can open it.
fn place_of(tool: &str) -> Place {
    let (at, opens) = match tool {
        // Its window is the one that is open.
        CHANGES => ("Help › Changes by Tool", false),
        MODS => ("The Mods button in the toolbar", true),
        WRAPPED => ("The Wrapped View button in the toolbar", true),
        REPORT => ("Help › Report a Bug", true),
        DISCORD | TOUCH => ("File › Settings", true),
        UPDATES => ("Help › Check for Updates", true),
        FIRST_START => ("Help › Tour of the Window", true),
        "Colors" => ("The panel on the right", false),
        "Copy and paste" => ("The Edit menu", false),
        "Save" => ("The File menu", false),
        "Window" => ("All of the window", false),
        "Windows" => ("The Releases page on GitHub", false),
        _ if tool_named(tool).is_some() => ("The tools on the left", true),
        _ => ("", false),
    };
    Place {
        at: at.into(),
        opens,
    }
}

fn tool_named(name: &str) -> Option<Tool> {
    Tool::ALL.into_iter().find(|t| t.name() == name)
}

// Names in the changelog that aren't a tool of the tool column.
pub const CHANGES: &str = "Changes by tool";
pub const MODS: &str = "Mods list";
pub const WRAPPED: &str = "Wrapped View";
pub const REPORT: &str = "Report a bug";
pub const UPDATES: &str = "Updates";
pub const DISCORD: &str = "Discord";
pub const TOUCH: &str = "Touch screen";
pub const FIRST_START: &str = "First start";

impl MalenApp {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, "settings"))
            .unwrap_or_default();
        // An image saved without them by an older version must not decide for the next.
        settings.save.dds.mipmaps = true;
        let log = changelog::Log::new(
            CHANGELOG,
            env!("CARGO_PKG_VERSION"),
            "malen",
            !settings.welcomed,
        );
        let mut app = MalenApp {
            log,
            changes: Default::default(),
            docs: Vec::new(),
            current: 0,
            settings,
            dialog: None,
            drag: None,
            finger: None,
            shape: None,
            lift_edit: None,
            text: None,
            canvas_id: None,
            font_filter: String::new(),
            font_samples: Default::default(),
            shift: false,
            clipboard: Default::default(),
            crash_banner: None,
            mixer: None,
            bug_report: None,
            v_seen: false,
            status: None,
            checker: None,
            quit_confirmed: false,
            cursor_px: None,
            menu_entry: desktop_entry::status(&desktop::APP),
            updates: updater::ui::Updates::new(
                &cc.egui_ctx,
                "Malen.org",
                "malen",
                "Malen.org-",
                env!("CARGO_PKG_VERSION"),
            ),
            menu_banner: false,
            wrap: Default::default(),
            wrap_full: true,
            mods: Default::default(),
            first_start: None,
            tour: None,
            discord: discord::Presence::new(discord::MALEN),
            discord_mod: None,
            settings_open: false,
        };
        app.wrap.open = app.settings.wrap_open;
        app.wrap.flip_v = app.settings.wrap_flip_v;
        app.mods.selected = app.settings.mods_selected.clone();
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            crate::wrap::gpu::Gpu::install(rs);
            app.mixer = Mixer::new(rs);
            crashlog::action(match app.mixer {
                Some(_) => "layers put together by the GPU",
                None => "layers put together by the processor",
            });
        }
        app.crash_banner = crashlog::latest_crash_log(Some(&crate::crash_log_dir()))
            .filter(|p| app.settings.last_seen_crash.as_ref() != Some(p) && is_new_log(p));
        app.menu_banner =
            app.menu_entry == desktop::MenuEntry::Missing && !app.settings.app_menu_declined;
        // Started with a texture to open: get to it, and leave the welcome for the
        // next plain start.
        if !app.settings.welcomed && files.is_empty() {
            app.show_welcome();
        }
        for f in files {
            app.open_path(&f);
        }
        app
    }

    pub fn show_welcome(&mut self) {
        self.place_pending();
        let folders = self.mods.cfg().clone();
        self.first_start = Some(FirstStart::new(folders, self.settings.mods_open));
    }

    pub fn show_tour(&mut self) {
        self.place_pending();
        // The Mods list is one of its stops.
        self.settings.mods_open = true;
        self.tour = Some(Tour::new(welcome::TOUR));
    }

    /// The first start. Returns whether it hides everything else.
    fn welcome_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mut w) = self.first_start.take() else {
            return false;
        };
        // A dropped file, or a question about closing, needs the app itself.
        if self.dialog.is_some() || ui.ctx().input(|i| !i.raw.dropped_files.is_empty()) {
            self.settings.welcomed = true;
            w.leave();
        }
        if let Some(outcome) = w.show(ui, &self.menu_entry) {
            if let welcome::Outcome::Finished {
                mods_open,
                add_to_menu,
            } = outcome
            {
                self.settings.mods_open = mods_open;
                if self.menu_banner {
                    // Asked and answered on the last page.
                    self.menu_banner = false;
                    self.settings.app_menu_declined = !add_to_menu;
                }
                if add_to_menu {
                    self.add_to_app_menu();
                }
            }
            self.settings.welcomed = true;
        }
        let covers = w.covers_app();
        if w.is_done() {
            if w.tour {
                self.show_tour();
            }
            match w.then {
                Some(welcome::Then::NewImage) => {
                    self.dialog = Some(Dialog::new_image(
                        &self.settings,
                        self.clipboard.get().as_deref(),
                    ));
                }
                Some(welcome::Then::Open) => self.open_dialog(),
                None => {}
            }
        } else {
            self.first_start = Some(w);
        }
        covers
    }

    // ------------------------------------------------------------ helpers

    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.current)
    }

    pub fn doc_mut(&mut self) -> Option<&mut Doc> {
        self.docs.get_mut(self.current)
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), now()));
    }

    pub fn error(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        crashlog::action(format!("error: {msg}"));
        eprintln!("malen: {msg}");
        self.dialog = Some(Dialog::Message {
            title: "Something went wrong".into(),
            text: msg,
        });
    }

    /// Keep whatever is still being drawn or typed, before something else
    /// changes or saves the image.
    pub fn place_pending(&mut self) {
        self.commit_shape();
        self.commit_text();
        self.finish_lift();
    }

    /// Run an edit on the current document and record it in history.
    pub fn edit(&mut self, name: &str, f: impl FnOnce(&mut DocState)) {
        self.place_pending();
        if let Some(doc) = self.doc_mut() {
            f(&mut doc.state);
            doc.state.active = doc
                .state
                .active
                .min(doc.state.layers.len().saturating_sub(1));
            doc.redraw_all();
            doc.commit(name);
            crashlog::action(format!("edit: {name}"));
        }
    }

    pub fn ink_color(&self, secondary: bool) -> [u8; 4] {
        if secondary {
            self.settings.secondary
        } else {
            self.settings.primary
        }
    }

    // ------------------------------------------------------------ files

    pub fn new_image(&mut self, w: u32, h: u32, fill: [u8; 4]) {
        let st = DocState::new(Layer::new(
            "Background",
            RgbaImage::from_pixel(w, h, image::Rgba(fill)),
        ));
        let n = self.docs.iter().filter(|d| d.path.is_none()).count() + 1;
        self.docs
            .push(Doc::new(st, format!("Untitled {n}"), "New Image"));
        self.current = self.docs.len() - 1;
    }

    pub fn open_dialog(&mut self) {
        let mut d = rfd::FileDialog::new()
            .set_title("Open image")
            .add_filter("All images", &io::ALL_EXTENSIONS);
        for k in FileKind::ALL {
            d = d.add_filter(k.name(), k.extensions());
        }
        if let Some(dir) = &self.settings.last_folder {
            d = d.set_directory(dir);
        }
        if let Some(files) = d.pick_files() {
            for f in files {
                self.open_path(&f);
            }
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        // Already open? Just switch to it.
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.path.as_deref().is_some_and(|p| io::same_file(p, path)))
        {
            self.current = i;
            return;
        }
        crashlog::action(format!("open {}", path.display()));
        match io::load(path) {
            Ok(loaded) => {
                let mut doc = Doc::new(loaded.state, file_name(path), "Open Image");
                doc.path = Some(path.to_path_buf());
                doc.kind = FileKind::from_path(path);
                doc.labels = loaded.channel_labels;
                if let Some(fmt) = loaded.dds_format {
                    doc.dds = Some(io::dds::DdsOptions {
                        format: fmt,
                        mipmaps: true,
                        ..self.settings.save.dds
                    });
                }
                doc.mark_saved();
                self.docs.push(doc);
                self.current = self.docs.len() - 1;
                self.remember(path);
            }
            Err(e) => {
                self.settings.recent.retain(|r| r != path);
                self.error(e);
            }
        }
    }

    fn remember(&mut self, path: &Path) {
        self.settings.add_recent(path.to_path_buf());
        if let Some(dir) = path.parent() {
            self.settings.last_folder = Some(dir.to_path_buf());
        }
    }

    /// Save the current image. Asks for a file name when it has none (or
    /// `save_as`), then shows the format's options when it has any.
    pub fn save(&mut self, idx: usize, save_as: bool, close_after: bool) {
        self.place_pending();
        let Some(doc) = self.docs.get(idx) else {
            return;
        };
        // Never write into the game or Mod Hub folders: the game owns them, and
        // an update would undo the change. Ask where to put a copy instead.
        let protected = doc
            .path
            .as_deref()
            .is_some_and(|p| self.mods.cfg().is_protected(p));
        // The same texture in a mod of yours is most likely the one that's meant.
        let own_copy = match (&doc.path, protected) {
            (Some(p), true) => self.mods.own_copies(p).into_iter().next(),
            _ => None,
        };
        let doc = &self.docs[idx];
        let save_as = save_as || protected;
        let target = match (&doc.path, doc.kind, save_as) {
            (Some(p), Some(k), false) => Some((p.clone(), k, false)),
            _ => {
                let stem = doc
                    .path
                    .as_deref()
                    .map(io::layer_name)
                    .unwrap_or_else(|| doc.name.clone());
                // DDS is the default for a first save; Save As keeps the current format.
                let default_kind = if save_as {
                    doc.kind.unwrap_or(FileKind::Dds)
                } else {
                    FileKind::Dds
                };
                let mut d = rfd::FileDialog::new()
                    .set_title(if protected {
                        "Save a copy: the game and Mod Hub folders are read only"
                    } else {
                        "Save image as"
                    })
                    .set_file_name(format!("{stem}.{}", default_kind.extensions()[0]));
                d = d.add_filter(default_kind.name(), default_kind.extensions());
                for k in FileKind::ALL.into_iter().filter(|k| *k != default_kind) {
                    d = d.add_filter(k.name(), k.extensions());
                }
                let start = match &own_copy {
                    Some(c) => c.parent().map(Path::to_path_buf),
                    None if protected => self.mods.cfg().staging_area(),
                    None => None,
                };
                let doc = &self.docs[idx];
                if let Some(dir) = start
                    .as_deref()
                    .or(doc.path.as_deref().and_then(Path::parent))
                    .or(self.settings.last_folder.as_deref())
                {
                    d = d.set_directory(dir);
                }
                d.save_file().map(|mut p| {
                    let kind = FileKind::from_path(&p).unwrap_or_else(|| {
                        p.set_extension(default_kind.extensions()[0]);
                        default_kind
                    });
                    (p, kind, true)
                })
            }
        };
        let Some((path, kind, ask)) = target else {
            return;
        };
        if ask && let Some(why) = self.cannot_save_to(idx, &path) {
            self.error(why);
            return;
        }
        if ask && kind.has_options() {
            let mut opts = self.settings.save;
            if let Some(dds) = self.docs[idx].dds {
                opts.dds = dds;
            }
            self.dialog = Some(Dialog::SaveOptions {
                doc: idx,
                path,
                kind,
                opts,
                close_after,
            });
        } else {
            let mut opts = self.settings.save;
            if let Some(dds) = self.docs[idx].dds {
                opts.dds = dds;
            }
            self.write_file(idx, &path, kind, opts, close_after);
        }
    }

    /// Why image `idx` can't be saved as `path`, if there's a reason.
    fn cannot_save_to(&mut self, idx: usize, path: &Path) -> Option<String> {
        if self.mods.cfg().is_protected(path) {
            return Some(format!(
                "{} is in the game or Mod Hub folder, which Malen never writes to. Nothing was saved. Pick a folder in your staging area.",
                path.display()
            ));
        }
        let open =
            self.docs.iter().enumerate().any(|(i, d)| {
                i != idx && d.path.as_deref().is_some_and(|p| io::same_file(p, path))
            });
        open.then(|| {
            format!(
                "{} is open in another tab. Nothing was saved. Close that tab first, or pick another name.",
                path.display()
            )
        })
    }

    pub fn write_file(
        &mut self,
        idx: usize,
        path: &Path,
        kind: FileKind,
        opts: io::SaveOptions,
        close_after: bool,
    ) {
        let Some(doc) = self.docs.get_mut(idx) else {
            return;
        };
        crashlog::action(format!("save {}", path.display()));
        let flattened = !kind.keeps_layers() && doc.state.layers.len() > 1;
        // The folder can go while the image is open (moved, renamed or deleted in a
        // file manager). Save where the image belongs all the same, and say so.
        let gone = path.parent().filter(|d| !d.is_dir()).map(Path::to_path_buf);
        if let Some(d) = &gone
            && let Err(e) = std::fs::create_dir_all(d)
        {
            self.error(format!(
                "{} isn't there any more and couldn't be made again: {e}. Nothing was saved. Use Save As to save somewhere else.",
                d.display()
            ));
            return;
        }
        match io::save(path, kind, &doc.state, &opts, &doc.labels) {
            Ok(()) => {
                doc.path = Some(path.to_path_buf());
                doc.kind = Some(kind);
                doc.name = file_name(path);
                if kind == FileKind::Dds {
                    doc.dds = Some(opts.dds);
                }
                doc.mark_saved();
                self.settings.save = opts;
                // Only for this image: the game refuses a texture without them.
                self.settings.save.dds.mipmaps = true;
                self.remember(path);
                let mut msg = format!("Saved {}", path.display());
                if flattened {
                    msg.push_str(" (layers flattened in the file; save as .ora to keep them)");
                }
                self.notify(msg);
                if close_after {
                    self.close_doc(idx, true);
                }
                if let Some(d) = gone {
                    crashlog::action(format!("folder was gone, made again: {}", d.display()));
                    self.dialog = Some(Dialog::Message {
                        title: "Saved, but its folder was gone".into(),
                        text: format!(
                            "{} was moved, renamed or deleted while this image was open. Malen made the folder again and saved the image in it. Any other files that were there are still missing.",
                            d.display()
                        ),
                    });
                }
            }
            Err(e) => self.error(e),
        }
    }

    /// Close a tab. Asks first when it has unsaved changes, unless `force`.
    pub fn close_doc(&mut self, idx: usize, force: bool) {
        if idx >= self.docs.len() {
            return;
        }
        self.place_pending();
        if !force && self.docs[idx].is_modified() {
            self.current = idx;
            self.dialog = Some(Dialog::ConfirmClose { doc: idx });
            return;
        }
        self.drag = None;
        self.docs.remove(idx);
        if self.current >= self.docs.len() {
            self.current = self.docs.len().saturating_sub(1);
        }
    }

    // ------------------------------------------------------------ edit

    pub fn add_to_app_menu(&mut self) {
        match desktop_entry::install(&desktop::APP) {
            Ok(p) => self.notify(format!("Added to the app menu: {}", p.display())),
            Err(e) => self.error(format!("Couldn't add to the app menu: {e}")),
        }
        self.menu_entry = desktop_entry::status(&desktop::APP);
        self.menu_banner = false;
    }

    pub fn remove_from_app_menu(&mut self) {
        match desktop_entry::uninstall(&desktop::APP) {
            Ok(()) => self.notify("Removed from the app menu."),
            Err(e) => self.error(format!("Couldn't remove the app menu entry: {e}")),
        }
        self.menu_entry = desktop_entry::status(&desktop::APP);
    }

    /// Whether undo and redo have anything to do, counting text being typed.
    pub fn undo_state(&self) -> (bool, bool) {
        if let Some(t) = &self.text {
            return (true, t.edit.can_redo());
        }
        self.doc().map_or((false, false), |d| {
            (
                d.history.can_undo() || self.shape.is_some(),
                d.history.can_redo(),
            )
        })
    }

    pub fn undo(&mut self) {
        if self.lift_edit.is_some() {
            self.cancel_lift();
            return;
        }
        if self.shape.is_some() {
            // Undo first takes back the shape you haven't placed yet.
            self.cancel_shape();
            return;
        }
        if self.text.is_some() {
            self.undo_text();
            return;
        }
        self.drag = None;
        if let Some(d) = self.doc_mut() {
            d.revert();
            d.undo();
        }
    }

    pub fn redo(&mut self) {
        if let Some(t) = &mut self.text {
            t.edit.redo();
            return;
        }
        self.cancel_shape();
        self.cancel_lift();
        self.drag = None;
        if let Some(d) = self.doc_mut() {
            d.redo();
        }
    }

    pub fn copy(&mut self, merged: bool) -> bool {
        let Some(doc) = self.doc() else { return false };
        let st = &doc.state;
        let src = if merged {
            st.flatten()
        } else {
            (*st.active_layer().pixels).clone()
        };
        let (x0, y0, x1, y1) = st.work_bounds();
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        let mut out = image::imageops::crop_imm(&src, x0, y0, x1 - x0, y1 - y0).to_image();
        if let Some(sel) = &st.selection {
            for (x, y, p) in out.enumerate_pixels_mut() {
                let k = sel.get(x + x0, y + y0) as u32;
                p.0[3] = ((p.0[3] as u32 * k) / 255) as u8;
            }
        }
        crashlog::action(format!("copy {} x {}", out.width(), out.height()));
        self.clipboard.set(out);
        true
    }

    pub fn paste_new_layer(&mut self) {
        let Some(clip) = self.clipboard.get() else {
            self.notify(NO_IMAGE);
            return;
        };
        let Some(doc) = self.doc() else {
            self.paste_new_image();
            return;
        };
        let (w, h) = (doc.state.width, doc.state.height);
        // Paste back where it came from if a selection is active, else top-left.
        let (px, py) = doc
            .state
            .selection
            .as_ref()
            .and_then(|m| m.bounds())
            .map_or((0, 0), |b| (b.0, b.1));
        self.edit("Paste", |st| st.paste_layer(clip.clone(), (px, py)));
        self.settings.tool = Tool::MoveSelected;
        if clip.width() > w || clip.height() > h {
            // Show all of it, so its handles can be reached.
            if let Some(d) = self.doc_mut() {
                d.view.fit_size = Some((w.max(px + clip.width()), h.max(py + clip.height())));
                d.view.needs_fit = 3;
            }
            self.notify("The pasted image is larger than this one. Drag a corner to shrink it.");
        }
    }

    pub fn paste_new_image(&mut self) {
        let Some(clip) = self.clipboard.get() else {
            self.notify(NO_IMAGE);
            return;
        };
        let st = DocState::new(Layer::new("Background", (*clip).clone()));
        let n = self.docs.len() + 1;
        self.docs
            .push(Doc::new(st, format!("Pasted {n}"), "Paste Into New Image"));
        self.current = self.docs.len() - 1;
    }

    pub fn erase_selection(&mut self) {
        self.edit("Erase Selection", |st| {
            let m = st
                .selection
                .clone()
                .map(|m| (*m).clone())
                .unwrap_or_else(|| Mask::full(st.width, st.height));
            paint::fill_mask(
                st.active_pixels_mut(),
                &m,
                None,
                Ink::Overwrite([0, 0, 0, 0]),
            );
        });
    }

    pub fn fill_selection(&mut self) {
        let c = self.settings.primary;
        let cv = self.doc().map(|d| d.channel_view).unwrap_or_default();
        self.edit("Fill Selection", |st| {
            let m = st
                .selection
                .clone()
                .map(|m| (*m).clone())
                .unwrap_or_else(|| Mask::full(st.width, st.height));
            let ink = match cv.channel() {
                Some(ch) => Ink::Channel {
                    ch,
                    value: adjust::luma(c),
                },
                None => Ink::Overwrite(c),
            };
            paint::fill_mask(st.active_pixels_mut(), &m, None, ink);
        });
    }

    pub fn select_all(&mut self) {
        self.edit("Select All", |st| {
            st.selection = Some(Arc::new(Mask::full(st.width, st.height)))
        });
    }

    pub fn deselect(&mut self) {
        if self.doc().is_some_and(|d| d.state.selection.is_some()) {
            self.edit("Deselect", |st| st.selection = None);
        }
    }

    pub fn invert_selection(&mut self) {
        self.edit("Invert Selection", |st| {
            st.selection = match &st.selection {
                Some(m) => Some(Arc::new(m.inverted())).filter(|m| !m.is_empty()),
                None => None,
            }
        });
    }

    // ------------------------------------------------------------ image & layers

    pub fn transform_image(&mut self, name: &str, f: impl Fn(&RgbaImage) -> RgbaImage) {
        self.edit(name, |st| {
            for l in st.layers.iter_mut() {
                l.pixels = Arc::new(f(&l.pixels));
            }
            st.selection = None;
            st.width = st.layers[0].pixels.width();
            st.height = st.layers[0].pixels.height();
        });
        if let Some(d) = self.doc_mut() {
            d.view.needs_fit = 3;
        }
    }

    pub fn crop_to_selection(&mut self) {
        let Some(b) = self
            .doc()
            .and_then(|d| d.state.selection.as_ref())
            .and_then(|m| m.bounds())
        else {
            self.notify("Select an area to crop to first");
            return;
        };
        let (x0, y0, x1, y1) = b;
        self.transform_image("Crop to Selection", |img| {
            image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image()
        });
    }

    pub fn flatten(&mut self) {
        self.edit("Flatten", |st| {
            let flat = st.flatten();
            st.layers = vec![Layer::new("Background", flat)];
            st.active = 0;
        });
    }

    pub fn add_layer(&mut self) {
        self.edit("Add New Layer", |st| {
            let n = st.layers.len() + 1;
            let at = st.active + 1;
            st.layers
                .insert(at, Layer::blank(format!("Layer {n}"), st.width, st.height));
            st.active = at;
        });
    }

    pub fn delete_layer(&mut self) {
        if self.doc().is_some_and(|d| d.state.layers.len() > 1) {
            self.edit("Delete Layer", |st| {
                st.layers.remove(st.active);
                st.active = st.active.saturating_sub(1);
            });
        }
    }

    pub fn duplicate_layer(&mut self) {
        self.edit("Duplicate Layer", |st| {
            let mut l = st.active_layer().clone();
            l.name = format!("{} copy", l.name);
            st.layers.insert(st.active + 1, l);
            st.active += 1;
        });
    }

    pub fn merge_down(&mut self) {
        if self.doc().is_some_and(|d| d.state.active > 0) {
            self.edit("Merge Layer Down", |st| {
                let top = st.layers.remove(st.active);
                st.active -= 1;
                let lower = &mut st.layers[st.active];
                let mut base = lower.clone();
                base.opacity = 1.0;
                base.visible = true;
                let mut out = RgbaImage::new(st.width, st.height);
                crate::document::composite_region(
                    &[base, top],
                    &mut out,
                    0,
                    0,
                    st.width,
                    st.height,
                );
                lower.pixels = Arc::new(out);
            });
        }
    }

    pub fn move_layer(&mut self, up: bool) {
        let ok = self.doc().is_some_and(|d| {
            if up {
                d.state.active + 1 < d.state.layers.len()
            } else {
                d.state.active > 0
            }
        });
        if ok {
            self.edit(
                if up {
                    "Move Layer Up"
                } else {
                    "Move Layer Down"
                },
                |st| {
                    let to = if up { st.active + 1 } else { st.active - 1 };
                    st.layers.swap(st.active, to);
                    st.active = to;
                },
            );
        }
    }

    /// Move the selected pixels, or everything on the layer, to the middle of
    /// the image.
    pub fn centre(&mut self, whole_layer: bool) {
        self.place_pending();
        let idx = self.current;
        let Some(doc) = self.docs.get_mut(idx) else {
            return;
        };
        if !crate::lift::centre(idx, doc, whole_layer) {
            self.notify("Nothing to move: it is in the middle already, or empty");
        }
    }

    pub fn flip_layer(&mut self, horizontal: bool) {
        self.edit(
            if horizontal {
                "Flip Layer Horizontal"
            } else {
                "Flip Layer Vertical"
            },
            |st| {
                let img = st.active_pixels_mut();
                if horizontal {
                    image::imageops::flip_horizontal_in_place(img);
                } else {
                    image::imageops::flip_vertical_in_place(img);
                }
            },
        );
    }

    pub fn import_layer(&mut self) {
        if self.doc().is_none() {
            return;
        }
        let mut d = rfd::FileDialog::new()
            .set_title("Import from file")
            .add_filter("Images", &io::ALL_EXTENSIONS);
        if let Some(dir) = &self.settings.last_folder {
            d = d.set_directory(dir);
        }
        let Some(path) = d.pick_file() else { return };
        match io::load_flat(&path) {
            Ok(img) => {
                let name = io::layer_name(&path);
                self.edit("Import From File", |st| {
                    let mut canvas = RgbaImage::new(st.width, st.height);
                    image::imageops::replace(&mut canvas, &img, 0, 0);
                    st.layers.insert(st.active + 1, Layer::new(name, canvas));
                    st.active += 1;
                });
                if img.dimensions()
                    != self
                        .doc()
                        .map(|d| (d.state.width, d.state.height))
                        .unwrap_or_default()
                {
                    self.notify(
                        "Imported image is a different size; it was placed at the top-left corner",
                    );
                }
            }
            Err(e) => self.error(e),
        }
    }

    /// Instant adjustments (no dialog).
    pub fn quick_adjust(&mut self, adj: Adjustment) {
        let channels = self
            .doc()
            .map(|d| d.channel_view.channel_mask())
            .unwrap_or([true, true, true, false]);
        self.edit(adj.name(), |st| {
            let src = st.active_layer().pixels.clone();
            let sel = st.selection.clone();
            adjust::apply(&adj, &src, st.active_pixels_mut(), sel.as_deref(), channels);
        });
    }

    pub fn open_adjust_dialog(&mut self, adj: Adjustment) {
        self.place_pending();
        let Some(doc) = self.doc() else { return };
        let before = doc.state.active_layer().pixels.clone();
        let mut channels = doc.channel_view.channel_mask();
        if !adj.per_channel() {
            channels = [true, true, true, false];
        }
        self.dialog = Some(Dialog::Adjust {
            adj,
            before,
            channels,
            applied: None,
        });
    }

    pub fn channel_op(&mut self, op: ChannelOp) {
        self.edit(&op.label(), |st| {
            let sel = st.selection.clone();
            adjust::channel_op(op, st.active_pixels_mut(), sel.as_deref());
        });
    }

    // ------------------------------------------------------------ frame

    /// Whether Ctrl+V was pressed. egui turns the plain copy, cut and paste
    /// keys into events of their own, and sends nothing at all for a paste
    /// when the system clipboard has nothing it can read. Malen's own copy may
    /// still be there then, so a V that is let go without having been seen
    /// going down counts as well.
    fn paste_pressed(&mut self, ctx: &egui::Context) -> bool {
        let mut paste = false;
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Paste(_) | egui::Event::PasteImage(_) => {
                        paste = true;
                        self.v_seen = true;
                    }
                    egui::Event::Key {
                        key: Key::V,
                        pressed,
                        ..
                    } => {
                        paste |= !pressed && !self.v_seen;
                        self.v_seen = *pressed;
                    }
                    _ => {}
                }
            }
        });
        paste
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let paste = self.paste_pressed(ctx);
        if self.dialog.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.cancel_dialog();
            }
            return;
        }
        self.text_keys(ctx);
        let cmd = Modifiers::COMMAND;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let alt = Modifiers::ALT;
        // Exact modifier match (from the key event itself), so Ctrl+N and
        // Ctrl+Shift+N are different shortcuts.
        let k = |m: Modifiers, key: Key| ctx.input_mut(|i| take_key(i, m, key));
        let happened = |e: egui::Event| ctx.input(|i| i.events.contains(&e));

        // Most specific first so Ctrl+Shift+S isn't taken as Ctrl+S.
        if k(cs, Key::S) {
            self.save(self.current, true, false);
        } else if k(cmd, Key::S) {
            self.save(self.current, false, false);
        }
        if k(cmd, Key::O) {
            self.open_dialog();
        }
        if k(cmd, Key::N) {
            self.dialog = Some(Dialog::new_image(
                &self.settings,
                self.clipboard.get().as_deref(),
            ));
        }
        if k(cs, Key::W) {
            self.toggle_wrap();
        }
        if k(cs, Key::M) {
            self.settings.mods_open ^= true;
        }
        if k(cmd, Key::W) && !self.docs.is_empty() {
            self.close_doc(self.current, false);
        }
        // Inside a text box these belong to the box.
        let in_box = ctx.egui_wants_keyboard_input();
        if !in_box {
            if k(cs, Key::Z) || k(cmd, Key::Y) {
                self.redo();
            } else if k(cmd, Key::Z) {
                self.undo();
            }
        }
        // Without an image open, a paste makes a new one.
        if k(cs, Key::V) {
            self.paste_new_layer();
        } else if k(cmd | Modifiers::ALT, Key::V) {
            self.paste_new_image();
        } else if paste && !in_box {
            self.paste_new_layer();
        }
        if self.doc().is_none() {
            return;
        }
        if k(cs, Key::C) {
            self.copy(true);
        } else if !in_box && happened(egui::Event::Copy) {
            self.copy(false);
        }
        if !in_box && happened(egui::Event::Cut) && self.copy(false) {
            self.erase_selection();
        }
        if !in_box && k(cmd, Key::A) {
            self.select_all();
        }
        if k(cmd, Key::D) {
            self.deselect();
        }
        if k(cmd, Key::I) {
            self.invert_selection();
        }
        if k(cs, Key::X) {
            self.crop_to_selection();
        }
        if k(cs, Key::F) {
            self.flatten();
        }
        if k(cs, Key::N) {
            self.add_layer();
        }
        if k(cs, Key::D) {
            self.duplicate_layer();
        }
        if k(cmd, Key::M) {
            self.merge_down();
        }
        if k(cs, Key::G) {
            self.quick_adjust(Adjustment::BlackAndWhite);
        }
        if k(cs, Key::I) {
            self.quick_adjust(Adjustment::Invert);
        }
        if k(cs, Key::U) {
            self.open_adjust_dialog(Adjustment::default_hue_sat());
        }
        if k(cmd, Key::L) {
            self.open_adjust_dialog(Adjustment::default_levels());
        }
        if k(cmd, Key::R) {
            self.dialog = self.doc().map(Dialog::resize);
        }
        if k(cs, Key::R) {
            self.dialog = self.doc().map(Dialog::canvas_size);
        }
        if k(cmd, Key::B) {
            if let Some(d) = self.doc_mut() {
                d.view.needs_fit = 3;
            }
        }
        if k(cmd, Key::Num0) {
            if let Some(d) = self.doc_mut() {
                let anchor = d.view.offset;
                d.zoom_to(1.0, anchor);
            }
        }
        if k(cmd, Key::Plus) || k(cmd, Key::Equals) {
            self.zoom_step(true);
        }
        if k(cmd, Key::Minus) {
            self.zoom_step(false);
        }
        for (n, key) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
        ]
        .into_iter()
        .enumerate()
        {
            if k(alt, key) {
                if let Some(d) = self.doc_mut() {
                    d.set_channel_view(ChannelView::ALL[n]);
                }
            }
        }
        if k(cmd, Key::Tab) {
            self.current = (self.current + 1) % self.docs.len();
        }

        // Single-letter keys, only when not typing in a text box.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if k(Modifiers::NONE, Key::Delete) {
            self.erase_selection();
        }
        if k(Modifiers::NONE, Key::Backspace) {
            self.fill_selection();
        }
        if k(Modifiers::NONE, Key::X) {
            std::mem::swap(&mut self.settings.primary, &mut self.settings.secondary);
        }
        if k(Modifiers::NONE, Key::D) {
            self.settings.primary = [0, 0, 0, 255];
            self.settings.secondary = [255, 255, 255, 255];
        }
        if k(Modifiers::NONE, Key::A) {
            // Quick alpha toggle.
            if let Some(d) = self.doc_mut() {
                let v = if d.channel_view == ChannelView::Alpha {
                    ChannelView::All
                } else {
                    ChannelView::Alpha
                };
                d.set_channel_view(v);
            }
        }
        if k(Modifiers::NONE, Key::OpenBracket) {
            self.settings.tools.brush_size = (self.settings.tools.brush_size
                - size_step(self.settings.tools.brush_size))
            .max(1.0);
        }
        if k(Modifiers::NONE, Key::CloseBracket) {
            self.settings.tools.brush_size = (self.settings.tools.brush_size
                + size_step(self.settings.tools.brush_size))
            .min(500.0);
        }
        for (letter, key) in [
            ('S', Key::S),
            ('M', Key::M),
            ('Z', Key::Z),
            ('H', Key::H),
            ('B', Key::B),
            ('P', Key::P),
            ('E', Key::E),
            ('F', Key::F),
            ('G', Key::G),
            ('K', Key::K),
            ('O', Key::O),
            ('T', Key::T),
        ] {
            if k(Modifiers::NONE, key) {
                let group = Tool::group(letter);
                let next = match group.iter().position(|t| *t == self.settings.tool) {
                    Some(i) => group[(i + 1) % group.len()],
                    None => group[0],
                };
                self.settings.tool = next;
            }
        }
        if self.shape.is_some() {
            if k(Modifiers::NONE, Key::Enter) {
                self.commit_shape();
            } else if k(Modifiers::NONE, Key::Escape) {
                self.cancel_shape();
            }
        }
        if k(Modifiers::NONE, Key::Escape) {
            self.cancel_lift();
            if let Some(d) = self.drag.take() {
                let _ = d;
                if let Some(doc) = self.doc_mut() {
                    doc.revert();
                }
            }
        }
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap.open = !self.wrap.open;
        self.wrap_full = true;
        // The canvas changes size, so fit the image to it again.
        for d in &mut self.docs {
            d.view.needs_fit = 3;
        }
    }

    /// Images in other tabs keep their layers on the GPU while there is room.
    fn tidy_gpu(&mut self) {
        let Some(mixer) = &self.mixer else { return };
        mixer.tidy();
        let used: u64 = self.docs.iter().map(Doc::gpu_bytes).sum();
        if used > mixer::BUDGET {
            for (i, d) in self.docs.iter_mut().enumerate() {
                if i != self.current {
                    d.leave_gpu();
                }
            }
        }
    }

    /// The wrapped view beside the canvas.
    pub fn wrap_panel(&mut self, ui: &mut egui::Ui) {
        use crate::wrap::{CanvasInfo, WrapAction};
        let ctx = ui.ctx().clone();
        let full = std::mem::take(&mut self.wrap_full);
        let cursor = self.cursor_px;
        let info = self.docs.get_mut(self.current).map(|d| {
            d.texture(&ctx, self.mixer.as_ref());
            let pending = d.take_wrap_upload(full, self.mixer.as_ref());
            CanvasInfo {
                key: d.key,
                path: d.path.as_deref(),
                size: [d.state.width, d.state.height],
                pending,
                cursor,
            }
        });
        // Load the model remembered for this texture, or the only one found.
        if let Some(tex) = info.as_ref().and_then(|i| i.path) {
            self.wrap.search(Some(tex));
            let want = self
                .settings
                .wrap_models
                .get(tex)
                .cloned()
                .filter(|m| m.is_file())
                .or_else(|| self.wrap.candidates.first().cloned());
            match want {
                Some(m) => self.wrap.load(m),
                None => {
                    if self
                        .wrap
                        .model()
                        .is_some_and(|m| !self.wrap.candidates.iter().any(|c| c == m))
                    {
                        self.wrap.unload();
                    }
                }
            }
        }
        let tex = info.as_ref().and_then(|i| i.path).map(Path::to_path_buf);
        match self.wrap.ui(ui, info) {
            WrapAction::None => {}
            WrapAction::Close => self.toggle_wrap(),
            WrapAction::NeedFullCanvas => {
                self.wrap_full = true;
                ctx.request_repaint();
            }
            WrapAction::Chose(m) => self.choose_wrap_model(tex, m),
            WrapAction::Browse => {
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Choose the model to wrap this texture on")
                    .add_filter("TPF3 model", &["mdl"]);
                if let Some(dir) = tex.as_deref().and_then(|t| {
                    t.ancestors()
                        .find(|a| a.file_name().is_some_and(|n| n == "content"))
                        .map(Path::to_path_buf)
                }) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(m) = dlg.pick_file() {
                    self.choose_wrap_model(tex, m);
                }
            }
        }
    }

    fn choose_wrap_model(&mut self, tex: Option<PathBuf>, model: PathBuf) {
        if let Some(t) = tex {
            self.settings.wrap_models.insert(t, model.clone());
        }
        self.wrap.unload();
        self.wrap.load(model);
        self.wrap_full = true;
    }

    pub fn zoom_step(&mut self, up: bool) {
        if let Some(d) = self.doc_mut() {
            let z = crate::doc::zoom_step(d.view.zoom, up);
            // Zoom around the middle of the visible image area.
            let anchor = d.view.offset
                + egui::vec2(d.state.width as f32, d.state.height as f32) * d.view.zoom / 2.0;
            d.zoom_to(z, anchor);
        }
    }

    fn handle_drops_and_close(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        for p in dropped {
            self.open_path(&p);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed {
            self.place_pending();
            let unsaved = self.docs.iter().filter(|d| d.is_modified()).count();
            if unsaved > 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::ConfirmQuit { unsaved });
            }
        }
    }

    pub fn mods_panel(&mut self, ui: &mut egui::Ui) {
        let open: Vec<PathBuf> = self.docs.iter().filter_map(|d| d.path.clone()).collect();
        let current = self.doc().and_then(|d| d.path.clone());
        if let Some(crate::mods::ModsAction::Open(p)) = self.mods.ui(ui, &open, current.as_deref())
        {
            self.open_path(&p);
        }
    }

    pub fn open_bug_report(&mut self, about_crash: bool) {
        self.place_pending();
        match self.bug_report.as_mut() {
            Some((r, open)) => {
                r.reopen(about_crash);
                *open = true;
            }
            None => {
                let app = bug_report::App {
                    name: "Malen.org",
                    version: env!("CARGO_PKG_VERSION"),
                    crashes: crate::crash_log_dir(),
                    sent_by: "report a bug",
                };
                self.bug_report = Some((BugReport::new(app, about_crash), true));
            }
        }
    }

    fn bug_report_window(&mut self, ctx: &egui::Context) {
        let Some((r, open)) = self.bug_report.as_mut().filter(|(_, open)| *open) else {
            return;
        };
        match r.show(ctx) {
            ReportEvent::None => {}
            ReportEvent::Close => *open = false,
            ReportEvent::CrashReported(log) => self.crash_seen(log),
        }
    }

    fn changes_window(&mut self, ctx: &egui::Context) {
        let show = self
            .changes
            .show(ctx, "Changes by Tool", &mut self.log, place_of);
        match show.as_deref() {
            None => {}
            Some(MODS) => self.settings.mods_open = true,
            Some(WRAPPED) if !self.wrap.open => self.toggle_wrap(),
            Some(REPORT) => self.open_bug_report(false),
            Some(UPDATES) => self.updates.check_now(ctx),
            Some(DISCORD | TOUCH) => self.settings_open = true,
            Some(FIRST_START) => self.show_tour(),
            Some(name) => {
                if let Some(t) = tool_named(name) {
                    self.settings.tool = t;
                }
            }
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let doing = self.doing();
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(480.0)
            .show(ctx, |ui| {
                theme::touch::settings(ui, &mut self.settings.touch);
                if self.discord.available() {
                    ui.add_space(10.0);
                    theme::section_label(ui, DISCORD);
                    let options = &mut self.settings.discord;
                    self.discord.settings(ui, "Malen.org", options, &doing);
                }
            });
        self.settings_open = open;
    }

    /// What you're working on, for Discord.
    fn doing(&mut self) -> discord::Doing {
        let Some(doc) = self.docs.get(self.current) else {
            return discord::Doing {
                plain: "No image open",
                ..Default::default()
            };
        };
        let root = (doc.path.as_deref())
            .filter(|_| self.settings.discord.names)
            .and_then(tpf3_formats::scene::mod_root_of);
        // Its name is in a file, so it's read once for each mod.
        self.discord_mod = root.map(|root| match self.discord_mod.take() {
            Some((r, name)) if r == root => (r, name),
            _ => {
                let name = tpf3_formats::modio::display_name(&root);
                (root, name)
            }
        });
        discord::Doing {
            plain: "Painting a texture",
            verb: "Painting",
            file: Some(doc.name.clone()),
            in_mod: self.discord_mod.as_ref().map(|(_, name)| name.clone()),
        }
    }

    /// Takes the New mark off what is in use, whichever way it was opened.
    fn note_used(&mut self) {
        self.log.used(self.settings.tool.name());
        let open = [
            (self.settings.mods_open, MODS),
            (self.wrap.open, WRAPPED),
            (self.settings_open, TOUCH),
            (self.changes.open, CHANGES),
            (self.settings_open, DISCORD),
            (self.tour.is_some(), FIRST_START),
            (
                self.bug_report.as_ref().is_some_and(|(_, open)| *open),
                REPORT,
            ),
        ];
        for (_, name) in open.iter().filter(|(open, _)| *open) {
            self.log.used(name);
        }
    }

    fn crash_seen(&mut self, log: PathBuf) {
        self.settings.last_seen_crash = Some(log);
        self.crash_banner = None;
    }

    fn crash_banner_ui(&mut self, ui: &mut egui::Ui) {
        let Some(log) = self.crash_banner.clone() else {
            return;
        };
        ui.horizontal(|ui| {
            ui.colored_label(
                theme::p().warn,
                "Malen.org crashed last time. A detailed log was saved.",
            );
            theme::button_group(ui, |ui| {
                if theme::button(ui, "Report it…").clicked() {
                    self.open_bug_report(true);
                }
                if theme::button(ui, "Open log").clicked() {
                    platform::open(&log);
                }
                if theme::button(ui, "Dismiss").clicked() {
                    self.crash_seen(log);
                }
            });
        });
    }

    fn window_title(&self) -> String {
        match self.doc() {
            Some(d) => format!("{} - Malen.org", d.title()),
            None => "Malen.org".into(),
        }
    }
}

impl eframe::App for MalenApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        theme::touch::hook(ctx, raw, self.settings.touch);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tidy_gpu();
        self.handle_drops_and_close(&ctx);
        self.updates.poll(&ctx);
        if self.welcome_ui(ui) {
            return;
        }
        // Keys wait for the wipe and the tour.
        if self.first_start.is_none() && self.tour.is_none() {
            self.shortcuts(&ctx);
        }
        self.shape_upkeep();
        self.text_upkeep();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.window_title()));

        egui::Panel::top("menu")
            .frame(theme::chrome_frame())
            .show(ui, |ui| self.menu_bar(ui));
        self.updates.show(ui);
        egui::Panel::top("toolbar")
            .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(10, 6)))
            .show(ui, |ui| self.toolbar(ui));
        if self.crash_banner.is_some() {
            egui::Panel::top("crash_banner")
                .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(10, 6)))
                .show(ui, |ui| self.crash_banner_ui(ui));
        }
        if self.menu_banner {
            egui::Panel::top("menu_banner")
                .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(10, 6)))
                .show(ui, |ui| self.menu_banner_ui(ui));
        }
        let r = egui::Panel::top("tool_options")
            .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(10, 6)))
            .show(ui, |ui| self.tool_options(ui));
        tour::mark(&ctx, "options", r.response.rect);
        let r = egui::Panel::bottom("status")
            .frame(theme::chrome_frame())
            .show(ui, |ui| self.status_bar(ui));
        tour::mark(&ctx, "status", r.response.rect);
        if theme::touch::wants_bar(&ctx) {
            egui::Panel::bottom("touch")
                .frame(theme::chrome_frame())
                .show(ui, |ui| self.touch_bar(ui));
        }
        if self.settings.mods_open {
            let r = egui::Panel::left("mods")
                .resizable(true)
                .default_size(250.0)
                .min_size(180.0)
                .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(8, 8)))
                .show(ui, |ui| self.mods_panel(ui));
            tour::mark(&ctx, "mods", r.response.rect);
        }
        let r = egui::Panel::left("tools")
            .resizable(false)
            .exact_size(if theme::touch::active() { 104.0 } else { 84.0 })
            .frame(theme::panel_frame().inner_margin(egui::Margin::symmetric(8, 8)))
            .show(ui, |ui| self.tool_column(ui));
        tour::mark(&ctx, "tools", r.response.rect);
        let r = egui::Panel::right("panels")
            .resizable(true)
            .default_size(260.0)
            .min_size(200.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| self.side_panels(ui));
        tour::mark(&ctx, "panels", r.response.rect);
        let r = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::p().viewport)
                    .inner_margin(egui::Margin::same(6)),
            )
            .show(ui, |ui| self.central(ui));
        tour::mark(&ctx, "canvas", r.response.rect);

        self.bug_report_window(&ctx);
        self.changes_window(&ctx);
        self.settings_window(&ctx);
        let doing = self.doing();
        self.discord.show(self.settings.discord, doing);
        self.note_used();
        self.show_dialog(&ctx);
        // A question about closing comes before the tour.
        if self.dialog.is_none()
            && let Some(mut t) = self.tour.take()
            && t.show(&ctx)
        {
            self.tour = Some(t);
        }
        if self.drag.is_none() {
            if let Some(d) = self.doc_mut() {
                d.update_thumbs(&ctx);
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.settings.wrap_open = self.wrap.open;
        self.settings.wrap_flip_v = self.wrap.flip_v;
        self.settings.mods_selected = self.mods.selected.clone();
        eframe::set_value(storage, "settings", &self.settings);
    }
}

const NO_IMAGE: &str = "There is no copied image to paste";

/// Whether a crash log is from 0.6.7 or later (`crash-<date>-<time>-<ms>.log`). Older
/// ones may be months old, so they aren't brought up.
fn is_new_log(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.to_string_lossy().matches('-').count() == 3)
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_string()
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Consume a key press whose modifiers match `m` exactly.
fn take_key(i: &mut egui::InputState, m: Modifiers, key: Key) -> bool {
    let pos = i.events.iter().position(|e| match e {
        egui::Event::Key {
            key: k,
            pressed: true,
            modifiers,
            ..
        } => {
            *k == key
                && modifiers.shift == m.shift
                && modifiers.alt == m.alt
                && modifiers.command == m.command
        }
        _ => false,
    });
    match pos {
        Some(p) => {
            i.events.remove(p);
            true
        }
        None => false,
    }
}

fn size_step(s: f32) -> f32 {
    if s < 10.0 {
        1.0
    } else if s < 50.0 {
        5.0
    } else {
        10.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new version needs its notes in CHANGELOG.md: they go into the app, the
    /// update bar and the release's page.
    #[test]
    fn the_changelog_is_in_order() {
        let faults = changelog::faults(CHANGELOG, env!("CARGO_PKG_VERSION"));
        assert!(faults.is_empty(), "CHANGELOG.md: {faults:#?}");
        for c in changelog::parse(CHANGELOG).iter().flat_map(|v| &v.changes) {
            let named = !place_of(&c.tool).at.is_empty();
            assert!(named, "place_of doesn't say where {} is", c.tool);
        }
    }
}
