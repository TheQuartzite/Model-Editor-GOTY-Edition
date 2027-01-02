//! The main window, laid out like TPF2's model editor: menu and big action buttons
//! along the top, the model tree on the left, details in the middle, problems at
//! the bottom.

use std::path::{Path, PathBuf};

use bug_report::{BugReport, ReportEvent};
use changelog::ui::{ChangesWindow, Place};
use eframe::egui::{self, Color32, RichText};
use tpf3_formats::fileops::{self, Op};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mtl::{friendly_map_name, Mtl};
use tpf3_formats::needs;
use tpf3_formats::path::{ResPath, Resolved, Scope};
use tpf3_formats::publish::Audience;
use tpf3_formats::repair::Repair;
use tpf3_formats::validate::{validate_for, About, IssueKind, Report, Severity};
use tpf3_formats::workspace::{Location, Workspace};

use crate::asset_menus::{self, AssetMenusWindow, MenuEvent};
use crate::commands::Cmd;
use crate::config::{self, Config};
use crate::decals::{DecalEvent, DecalTool};
use crate::deps_window::{DepsEvent, DepsWindow, Tab as DepsTab};
use crate::desktop;
use crate::embellish::Embellishments;
use crate::fbx_window::{Around, FbxEvent, FbxWindow, Host};
use crate::file_ops::{FileOpEvent, FileOpWindow};
use crate::flare::Outcome;
use crate::hub::{HubEvent, HubWindow};
use crate::lights_window::{LightEvent, LightsWindow};
use crate::material_window::{MaterialEvent, MaterialWindow};
use crate::mod_details::{DetailsEvent, ModDetailsWindow};
use crate::model_edit::{EditEvent, ModelEditWindow};
use crate::model_tree;
use crate::new_mod::{NewModEvent, NewModWindow};
use crate::pan_well::{PanWellWindow, WellEvent};
use crate::pantographs::{PantoEvent, PantographWindow};
use crate::parts_window::{self, PartsEvent, PartsWindow};
use crate::place_window::{self, PlaceEvent, PlaceWindow};
use crate::port_window::{PortEvent, PortWindow};
use crate::sound_sets::{self, SoundEvent, SoundSetsWindow};
use crate::splice_window::{self, SpliceEvent, SpliceWindow};
use crate::staging_window::{StagingEvent, StagingWindow};
use crate::tex_browser::{self, BrowserEvent, TexBrowser};
use crate::theme;
use crate::tilt_window::{TiltEvent, TiltWindow};
use crate::tool_icons::{meant_for_box, menu_entry, ToolIcon, MEANT_FOR};
use crate::unit_panel::{self, UnitEditor, UnitEvent};
use crate::viewport::{Highlight, NamePlate, Viewport};
use crate::welcome::{self, FirstStart};
use crate::wizard::{Wizard, WizardEvent};
use blueprint::tour::{self, Tour};

struct OpenModel {
    file: PathBuf,
    /// Where it sits: which mod (or base game) and its content path.
    at: Option<Resolved>,
    mdl: Result<Mdl, String>,
}

#[derive(Clone, PartialEq)]
enum Selection {
    None,
    Mesh(String),
    Material(String),
}

/// What the left panel shows: every mod, one mod's models, or the open model.
#[derive(Clone, Copy, PartialEq)]
enum PanelView {
    Mods,
    Models,
    Model,
    /// The open multiple unit (`.mu.lua`).
    Unit,
}

/// Something picked in the left panel, done once the panel is drawn.
enum Nav {
    None,
    To(PanelView),
    Open(PathBuf),
    Cmd(Cmd),
    AddModsFolder,
    /// Open the Mod Hub window on this Mod Hub mod, to copy it somewhere editable.
    CopyHubMod(PathBuf),
    /// Open the Staging areas window on this mod.
    Staging(PathBuf),
    /// Copy or rename this model or material.
    FileOp(Op, PathBuf),
    /// Edit this mod's name, description and creators.
    ModDetails(PathBuf),
    /// Start a new multiple unit, beside this car (or, with `None`, ask where).
    NewUnit(Option<PathBuf>),
}

struct Palette {
    query: String,
    selected: usize,
}

pub struct App {
    cfg: Config,
    ws: Workspace,
    mod_root: Option<PathBuf>,
    model: Option<OpenModel>,
    /// The open multiple unit, if one is open.
    unit: Option<UnitEditor>,
    /// The open mod's .mu.lua files, scanned with its models.
    mod_units: Vec<PathBuf>,
    selection: Selection,
    /// Texture chosen in the details panel, for "open in art app".
    selected_texture: Option<PathBuf>,
    /// The in-panel file browser for swapping one of a material's textures.
    tex_browser: Option<TexBrowser>,
    /// The last texture swap (material file and what changed), for Undo.
    last_swap: Option<(PathBuf, tex_browser::Swapped)>,
    /// The copy/rename window, when open.
    file_op: Option<FileOpWindow>,
    /// The Edit model window (LODs, bounding box, nodes, materials, store group).
    model_edit: Option<ModelEditWindow>,
    /// The Pan well panel (cutting a recess into the roof).
    pan_well: Option<PanWellWindow>,
    tilt: Option<TiltWindow>,
    places: Option<PlaceWindow>,
    /// Closed with changes that weren't saved: opened again as it was.
    places_kept: Option<PlaceWindow>,
    /// The Import FBX panel.
    fbx: Option<FbxWindow>,
    /// The Port a mod window.
    port: Option<PortWindow>,
    pantographs: Option<PantographWindow>,
    lights: Option<LightsWindow>,
    materials: Option<MaterialWindow>,
    /// The Parts panel (take parts off, put parts on).
    parts: Option<PartsWindow>,
    /// The Model Splicer panel (cut, copy and paste pieces of models).
    splice: Option<SpliceWindow>,
    /// The preview load the Parts panel last checked the file against.
    parts_loads: u64,
    /// The Mod details window (name, description, creators).
    mod_details: Option<ModDetailsWindow>,
    new_mod: Option<NewModWindow>,
    /// The Sound sets window, and the [`App::ws_gen`] it last looked at.
    sound_sets: Option<(SoundSetsWindow, u64)>,
    asset_menus: Option<(AssetMenusWindow, u64)>,
    /// The Staging areas window, and the [`App::ws_gen`] it last looked at.
    staging: Option<(StagingWindow, u64)>,
    /// The last copy or rename, for Undo.
    last_file_op: Option<fileops::Done>,
    report: Option<Report>,
    /// A repair of the mod's files running in the background: how many it changed.
    repairing: Option<std::sync::mpsc::Receiver<Result<usize, String>>>,
    /// A validation running in the background, and whether to say so when it ends.
    validating: Option<(std::sync::mpsc::Receiver<Report>, bool)>,
    /// The open mod's .mdl files, scanned once per mod.
    mod_models: Option<(PathBuf, Vec<ModelRow>)>,
    /// The same models as a folder tree, and which of its folders are open.
    model_tree: model_tree::Folder,
    model_tree_open: std::collections::HashSet<String>,
    /// Show the models as one flat list instead of the folder tree.
    models_flat: bool,
    /// Move keyboard focus to the model filter next frame (Ctrl+F).
    focus_model_filter: bool,
    /// The Mods list as shown, rebuilt only when the mods or the open mod change.
    mods_rows: Option<(u64, Vec<ModRow>)>,
    /// Bumped whenever the workspace is rebuilt.
    ws_gen: u64,
    /// The [`App::ws_gen`] the Decals panel last read the model at.
    decals_gen: u64,
    /// The selected material, read from disk once rather than every frame.
    material_detail: Option<(u64, MaterialDetail)>,
    model_filter: String,
    mod_filter: String,
    /// Mods list groups folded shut, by [`ModGroup`] index.
    mods_folded: [bool; 5],
    /// Mod folder → the name shown for it (modinfo.json name, else modId), read once.
    mod_names: std::cell::RefCell<std::collections::HashMap<PathBuf, String>>,
    view: PanelView,
    /// Bumped on every validation, so the problems panel can animate a re-run.
    validated_at: u64,
    show_problems: bool,
    /// The only kind of problem listed, chosen by its count above the list.
    problem_filter: Option<IssueKind>,
    palette: Option<Palette>,
    settings_open: bool,
    settings_text: Option<SettingsForm>,
    settings_tab: SettingsTab,
    wizard: Option<Wizard>,
    hub: Option<HubWindow>,
    deps: Option<DepsWindow>,
    /// Background check for missing dependencies of the open mod: (mod folder, result).
    dep_check: Option<(
        PathBuf,
        Option<std::sync::mpsc::Receiver<Vec<tpf3_formats::deps::Dependency>>>,
    )>,
    status: String,
    crash_banner: Option<PathBuf>,
    /// The Report a bug window, and whether it's open. Closed, it keeps what was typed.
    bug_report: Option<(BugReport, bool)>,
    /// Offer to add the AppImage to the app menu.
    menu_banner: bool,
    /// The app menu entry's state, checked once at start-up and after changes.
    menu_entry: desktop::MenuEntry,
    viewport: Viewport,
    updates: updater::ui::Updates,
    /// What changed in each version, and which tools are marked as new.
    log: changelog::Log,
    changes: ChangesWindow,
    /// The first-start animation and set-up, while they show.
    first_start: Option<FirstStart>,
    discord: discord::Presence,
    /// The mod folder whose name was last looked up for Discord.
    discord_mod: Option<(PathBuf, String)>,
    tour: Option<Tour>,
}

const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

// Tools in the changelog that aren't a command of their own.
const LABELS: &str = "Labels";
const UPDATES: &str = "Updates";
const DISCORD: &str = "Discord";
const TOUCH: &str = "Touch screen";

/// The command that opens a tool of the changelog.
fn command_for(tool: &str) -> Option<Cmd> {
    Cmd::ALL.iter().copied().find(|c| c.tool() == tool)
}

fn is_fbx(file: &Path) -> bool {
    file.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("fbx"))
}

/// The names of a model's parts, as its first LOD has them.
fn node_names(mdl: &Mdl) -> Vec<String> {
    mdl.nodes(0)
        .iter()
        .map(|n| tpf3_formats::parts::leaf(&n.node_path).to_string())
        .collect()
}

/// Splits `room` between two texts `want` wide: whatever one doesn't need goes to
/// the other.
fn share(room: f32, want: [f32; 2]) -> [f32; 2] {
    let half = room / 2.0;
    if want[0] + want[1] <= room {
        want
    } else if want[0] <= half {
        [want[0], room - want[0]]
    } else if want[1] <= half {
        [room - want[1], want[1]]
    } else {
        [half, half]
    }
}

/// How much of the top bar there is room for.
#[derive(Clone, Copy, PartialEq, Debug)]
struct TopBar {
    /// The app's name, in full or as its initials.
    title: &'static str,
    find: Find,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Find {
    Named,
    /// Only its shortcut.
    Short,
    None,
}

impl TopBar {
    /// From roomy to tight.
    const STEPS: [TopBar; 5] = [
        TopBar::new("Modular Creation Engine", Find::Named),
        TopBar::new("Modular Creation Engine", Find::Short),
        TopBar::new("MCE", Find::Short),
        TopBar::new("", Find::Short),
        TopBar::new("", Find::None),
    ];

    const fn new(title: &'static str, find: Find) -> Self {
        TopBar { title, find }
    }

    /// The first that fits in `room`, going by how wide each one is.
    fn fitting(room: f32, width: impl Fn(&TopBar) -> f32) -> TopBar {
        let fits = Self::STEPS.into_iter().find(|b| width(b) <= room);
        fits.unwrap_or(Self::STEPS[Self::STEPS.len() - 1])
    }
}

/// The colour of notes about `about` in the Problems list.
fn about_colour(about: About) -> Color32 {
    let c = theme::p();
    match about {
        About::Game => c.info,
        About::ModIo | About::Consoles => c.accent,
        About::Speed => c.text_dim,
    }
}

/// Where the Changes by tool window says a tool is.
fn place_of(tool: &str) -> Place {
    let (at, opens) = match tool {
        // Its window is the one that is open.
        "Changes by tool" => (Cmd::Changes.place(), false),
        // Both need a file picked first.
        "Copy and rename" => ("File › Copy file, Rename file".into(), false),
        "First start" => (Cmd::Tour.place(), true),
        UPDATES => ("Help › Check for updates".into(), true),
        LABELS => ("The Labels row above the 3D preview".into(), false),
        "3D preview" => ("The middle of the window".into(), false),
        "Texture browser" => ("Click a texture of a material".into(), false),
        "Multiple units" => ("Open a .mu.lua file".into(), false),
        "Mods list" => ("The left panel".into(), false),
        "Menus" => ("The top of the window".into(), false),
        "Buttons and lists" => ("Help › Settings › Embellishments".into(), false),
        DISCORD => ("Help › Settings › Discord".into(), true),
        TOUCH => ("Help › Settings › Touch".into(), true),
        "App menu" => ("The Help menu, in the AppImage".into(), false),
        "Copy and paste" => ("Every text box".into(), false),
        "Windows" => ("The Releases page on GitHub".into(), false),
        _ => match command_for(tool) {
            Some(c) => (c.place(), true),
            None => Default::default(),
        },
    };
    Place { at, opens }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum SettingsTab {
    #[default]
    General,
    Embellishments,
    Touch,
    Discord,
}

#[derive(Clone)]
struct SettingsForm {
    game_dir: String,
    mods_dirs: String,
    hub_dirs: String,
    staging_dir: String,
    game_staging_dir: String,
    author: String,
    art_app: String,
    keys: Vec<(Cmd, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let cfg = Config::load();
        theme::set_motion(&cc.egui_ctx, cfg.embellishments);
        let crash =
            crashlog::latest_crash_log(None).filter(|p| cfg.last_seen_crash.as_ref() != Some(p));
        let ws = Self::workspace_for(&cfg, None);
        let menu_entry = desktop::status();
        let menu_banner = menu_entry == desktop::MenuEntry::Missing && !cfg.app_menu_declined;
        let log = changelog::Log::new(
            CHANGELOG,
            env!("CARGO_PKG_VERSION"),
            "model-editor",
            !cfg.welcomed,
        );
        let mut app = App {
            cfg,
            ws,
            discord: discord::Presence::new(discord::MCE),
            discord_mod: None,
            mod_root: None,
            model: None,
            unit: None,
            mod_units: Vec::new(),
            selection: Selection::None,
            selected_texture: None,
            tex_browser: None,
            last_swap: None,
            file_op: None,
            model_edit: None,
            pan_well: None,
            tilt: None,
            places: None,
            places_kept: None,
            fbx: None,
            port: None,
            pantographs: None,
            lights: None,
            materials: None,
            parts: None,
            splice: None,
            parts_loads: 0,
            mod_details: None,
            new_mod: None,
            sound_sets: None,
            asset_menus: None,
            staging: None,
            last_file_op: None,
            report: None,
            validating: None,
            repairing: None,
            mod_models: None,
            model_tree: Default::default(),
            model_tree_open: Default::default(),
            models_flat: false,
            focus_model_filter: false,
            mods_rows: None,
            ws_gen: 0,
            decals_gen: 0,
            material_detail: None,
            model_filter: String::new(),
            mod_filter: String::new(),
            mods_folded: [false; 5],
            mod_names: Default::default(),
            view: PanelView::Mods,
            validated_at: 0,
            show_problems: true,
            problem_filter: None,
            palette: None,
            settings_open: false,
            settings_text: None,
            settings_tab: Default::default(),
            wizard: None,
            hub: None,
            deps: None,
            dep_check: None,
            status: "Open a model (Ctrl+O) or start the Livery Wizard (Ctrl+L). Ctrl+K finds any command.".into(),
            crash_banner: crash,
            bug_report: None,
            menu_banner,
            menu_entry,
            viewport: Viewport::new(cc.gl.clone()),
            updates: updater::ui::Updates::new(
                &cc.egui_ctx,
                "Modular Creation Engine",
                "model-editor",
                "Modular-Creation-Engine-",
                env!("CARGO_PKG_VERSION"),
            ),
            log,
            changes: ChangesWindow::default(),
            first_start: None,
            tour: None,
        };
        // Started with something to open: get to it, and leave the welcome for the
        // next plain start.
        if !app.cfg.welcomed && std::env::args_os().len() == 1 {
            app.first_start = Some(FirstStart::new(&app.cfg));
        }
        for arg in std::env::args().skip(1) {
            if arg == "--wizard" {
                app.open_wizard();
            } else if ["--edit-model", "--particles", "--all-values"].contains(&arg.as_str()) {
                app.open_model_edit();
                if let Some(w) = app.model_edit.as_mut() {
                    match arg.as_str() {
                        "--particles" => w.open_particles(),
                        "--all-values" => w.open_values(),
                        _ => {}
                    }
                }
            } else if arg == "--pan-well" {
                app.run(Cmd::PanWell, &cc.egui_ctx);
            } else if arg == "--labels" {
                app.open_places(place_window::Tab::Labels);
            } else if arg == "--seats" {
                app.open_places(place_window::Tab::Seats);
            } else if arg == "--entry-points" {
                app.open_places(place_window::Tab::Entrances);
            } else if arg == "--tilt" {
                app.open_tilt();
            } else if arg == "--import-fbx" || arg.starts_with("--import-fbx=") {
                // `--import-fbx=loco.fbx` starts with that file.
                let f = arg.split_once('=').map(|(_, f)| PathBuf::from(f));
                app.open_fbx(&cc.egui_ctx, f.as_deref());
            } else if arg == "--port" || arg.starts_with("--port=") {
                // `--port=old_mod.zip` starts with that mod.
                let f = arg.split_once('=').map(|(_, f)| PathBuf::from(f));
                app.open_port(&cc.egui_ctx, f.as_deref());
            } else if arg == "--pantographs" {
                app.run(Cmd::Pantographs, &cc.egui_ctx);
            } else if arg == "--lights" {
                app.open_lights();
            } else if arg == "--materials" {
                app.open_materials(None);
            } else if arg == "--parts" {
                app.open_parts(parts_window::Tab::Remove);
            } else if arg == "--add-parts" {
                app.open_parts(parts_window::Tab::Add);
            } else if arg == "--splice" {
                app.open_splice(splice_window::Tab::Take);
            } else if arg == "--splice-paste" {
                app.open_splice(splice_window::Tab::Paste);
            } else if arg == "--splice-move" {
                app.open_splice(splice_window::Tab::Move);
            } else if arg == "--splice-shorten" {
                app.open_splice(splice_window::Tab::Shorten);
            } else if arg == "--splice-wall" {
                app.open_splice(splice_window::Tab::Wall);
            } else if arg == "--pantograph" {
                app.open_parts(parts_window::Tab::Pantograph);
            } else if arg == "--decals" || arg.starts_with("--decals=") {
                // `--decals=logo.png` starts placing that image.
                app.open_decals();
                if let (Some(t), Some((_, f))) =
                    (app.viewport.decal_tool.as_mut(), arg.split_once('='))
                {
                    t.start(Path::new(f));
                }
            } else if let Some(f) = arg.strip_prefix("--decal-sheet=") {
                app.open_decals();
                if let Some(t) = &mut app.viewport.decal_tool {
                    t.open_sheet(Path::new(f));
                }
            } else if arg == "--nameplate" || arg.starts_with("--nameplate=") {
                // `--nameplate=MALLARD` starts a plate with that name.
                app.open_decals();
                let text = arg.split_once('=').map_or("NAMEPLATE", |(_, t)| t);
                if let Some(t) = &mut app.viewport.decal_tool {
                    t.start_nameplate(text);
                }
            } else if arg == "--settings" || arg == "--embellishments" || arg == "--discord" {
                app.settings_open = true;
                if arg == "--embellishments" {
                    app.settings_tab = SettingsTab::Embellishments;
                } else if arg == "--discord" {
                    app.settings_tab = SettingsTab::Discord;
                }
            } else if arg == "--new-mod" {
                app.run(Cmd::NewMod, &cc.egui_ctx);
            } else if arg == "--mod-details" {
                app.run(Cmd::ModDetails, &cc.egui_ctx);
            } else if arg == "--sound-sets" {
                app.open_sound_sets(None);
            } else if arg == "--asset-menus" {
                app.open_asset_menus();
            } else if arg == "--report-bug" {
                app.open_bug_report(false);
            } else if arg == "--changes" {
                app.changes.open = true;
            } else if arg == "--staging" {
                app.open_staging(None);
            } else if arg == "--hub" {
                app.hub = Some(HubWindow::new(&app.cfg));
            } else if arg == "--deps" || arg == "--export" {
                let tab = if arg == "--export" {
                    DepsTab::Export
                } else {
                    DepsTab::Dependencies
                };
                app.deps = Some(DepsWindow::new(tab, &app.ws, &app.cfg));
            } else if is_fbx(Path::new(&arg)) {
                app.open_fbx(&cc.egui_ctx, Some(Path::new(&arg)));
            } else {
                app.open_path(Path::new(&arg));
            }
        }
        app
    }

    fn workspace_for(cfg: &Config, mod_root: Option<&Path>) -> Workspace {
        let mut ws = Workspace::new(mod_root.map(Path::to_path_buf).unwrap_or_default());
        if let Some(g) = &cfg.game_dir {
            ws.set_game_dir(g);
        }
        for m in &cfg.mods_dirs {
            ws.add_mods_dir(m);
        }
        if let Some(s) = cfg.staging_area().filter(|s| !cfg.mods_dirs.contains(s)) {
            ws.add_mods_dir(&s);
        }
        // Your own copy of a mod wins over the one the game has.
        if let Some(s) = cfg.game_staging_area() {
            ws.add_mods_dir(&s);
        }
        // Mod Hub mods only fill gaps, so they go in before the folders you located
        // by hand (which always win), but after your mods folders.
        for h in &cfg.hub_dirs {
            ws.add_hub_dir(h);
        }
        for r in &cfg.extra_mods {
            ws.add_mod_root(r);
        }
        ws.set_game_mod_dirs(&cfg.game_mod_dirs());
        ws
    }

    fn refresh_workspace(&mut self) {
        self.ws = Self::workspace_for(&self.cfg, self.mod_root.as_deref());
        self.ws_gen += 1;
        self.mod_names.borrow_mut().clear();
    }

    /// The name to show for a mod folder, rather than a bare mod.io number.
    fn mod_title(&self, root: &Path) -> String {
        self.mod_names
            .borrow_mut()
            .entry(root.to_path_buf())
            .or_insert_with(|| tpf3_formats::modio::display_name(root))
            .clone()
    }

    /// Whether this mod folder is inside the Mod Hub folder (read only).
    fn is_hub_mod(&self, root: &Path) -> bool {
        self.cfg.hub_dirs.iter().any(|d| root.starts_with(d))
    }

    fn save_config(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.status = format!("Couldn't save settings: {e}");
        }
    }

    // ----- Commands -----

    fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        crashlog::action(format!("command: {}", cmd.id()));
        self.log.used(cmd.tool());
        match cmd {
            Cmd::CommandMenu => {
                self.palette = Some(Palette {
                    query: String::new(),
                    selected: 0,
                })
            }
            Cmd::NewMod => {
                if self.new_mod.is_none() {
                    self.new_mod = Some(NewModWindow::new(&self.cfg));
                }
            }
            Cmd::OpenModel => {
                if let Some(f) = rfd::FileDialog::new()
                    .add_filter("TPF3 model or multiple unit", &["mdl", "lua"])
                    .add_filter("FBX model to import", &["fbx", "FBX"])
                    .pick_file()
                {
                    if is_fbx(&f) {
                        self.open_fbx(ctx, Some(&f));
                    } else {
                        self.open_path(&f);
                    }
                }
            }
            Cmd::OpenMod => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.open_path(&d);
                }
            }
            Cmd::CopyFile | Cmd::RenameFile => {
                let op = if cmd == Cmd::CopyFile {
                    Op::Copy
                } else {
                    Op::Rename
                };
                // The selected material if there is one, else the open model.
                let target = match &self.selection {
                    Selection::Material(p) => self.material_file(p),
                    _ => self.model.as_ref().map(|m| m.file.clone()),
                };
                match target {
                    Some(f) => self.start_file_op(op, &f),
                    None => {
                        self.status =
                            "Open a model (or pick one of its materials) to copy or rename it."
                                .into()
                    }
                }
            }
            Cmd::FindModel => {
                if self.mod_root.is_some() {
                    self.view = PanelView::Models;
                    self.focus_model_filter = true;
                }
            }
            Cmd::ModHub => {
                if self.hub.is_none() {
                    self.hub = Some(HubWindow::new(&self.cfg));
                }
            }
            Cmd::StagingAreas => {
                let root = self.mod_root.clone();
                self.open_staging(root.as_deref());
            }
            Cmd::Dependencies | Cmd::ExportMod => {
                let tab = if cmd == Cmd::ExportMod {
                    DepsTab::Export
                } else {
                    DepsTab::Dependencies
                };
                match self.deps.as_mut() {
                    Some(w) => w.tab = tab,
                    None => self.deps = Some(DepsWindow::new(tab, &self.ws, &self.cfg)),
                }
            }
            Cmd::LiveryWizard => self.open_wizard(),
            Cmd::ModelDetails => self.open_model_edit(),
            Cmd::SoundSets => self.open_sound_sets(None),
            Cmd::AssetMenus => self.open_asset_menus(),
            Cmd::ModDetails => match self.mod_root.clone() {
                Some(r) => self.open_mod_details(&r),
                None => self.status = "Open a mod first to edit its name and description.".into(),
            },
            Cmd::Parts => self.open_parts(parts_window::Tab::Remove),
            Cmd::Splice => self.open_splice(splice_window::Tab::Take),
            Cmd::Validate => self.validate_now(),
            Cmd::MakeIcons => {
                if self.model.is_some() {
                    self.viewport.open_icons();
                } else {
                    self.status =
                        "Open a vehicle model first, then press Screenshot to make its icons."
                            .into();
                }
            }
            Cmd::Materials => self.open_materials(None),
            Cmd::PanWell => self.open_pan_well(),
            Cmd::Tilt => self.open_tilt(),
            Cmd::Places => self.open_places(place_window::Tab::Labels),
            Cmd::ImportFbx => self.open_fbx(ctx, None),
            Cmd::PortMod => self.open_port(ctx, None),
            Cmd::Pantographs => self.open_pantographs(Vec::new()),
            Cmd::Lights => self.open_lights(),
            Cmd::Decals => {
                if self.viewport.decal_tool.is_some() {
                    self.viewport.decal_tool = None;
                } else {
                    self.open_decals();
                }
            }
            Cmd::ToggleProblems => self.show_problems = !self.show_problems,
            Cmd::OpenInArtApp => self.open_in_art_app(),
            Cmd::Settings => {
                self.settings_open = true;
                self.settings_text = None;
            }
            Cmd::OpenCrashLogs => {
                let dir = crashlog::default_dir();
                let _ = std::fs::create_dir_all(&dir);
                platform::open(&dir);
            }
            Cmd::ReportBug => self.open_bug_report(false),
            Cmd::Changes => self.changes.open = true,
            Cmd::Welcome => self.first_start = Some(FirstStart::new(&self.cfg)),
            Cmd::Tour => {
                // The Problems panel is one of its stops.
                self.show_problems = true;
                self.tour = Some(Tour::new(welcome::TOUR));
            }
            Cmd::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    /// Open a `.mdl` (and its mod), or a mod folder.
    fn open_path(&mut self, path: &Path) {
        crashlog::action(format!("open {}", path.display()));
        if path.is_dir() {
            self.mod_root = Some(path.to_path_buf());
            self.problem_filter = None;
            self.model = None;
            self.viewport.clear();
            self.refresh_workspace();
            self.validate();
            self.view = PanelView::Models;
            self.status = format!("Opened mod {}", path.display());
            crashlog::set_open_files(vec![path.to_path_buf()]);
            return;
        }
        if tpf3_formats::mu::is_mu_file(path) {
            self.open_unit(path);
            return;
        }
        let mod_root = path
            .ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "content"))
            .and_then(Path::parent)
            .filter(|r| r.join("mod.json").is_file())
            .map(Path::to_path_buf);
        if tpf3_formats::soundset::is_sound_set(&path.to_string_lossy()) {
            match &mod_root {
                Some(r) if self.mod_root.as_ref() != Some(r) => self.open_path(r),
                Some(_) => {}
                None => {
                    self.status =
                        "This sound set isn't inside a mod, so it can't be opened.".into();
                    return;
                }
            }
            self.open_sound_sets(Some(path));
            return;
        }
        if self.mod_root != mod_root {
            self.problem_filter = None;
        }
        self.mod_root = mod_root.clone();
        self.refresh_workspace();
        let at = mod_root
            .as_ref()
            .and_then(|r| path.strip_prefix(r.join("content")).ok())
            .map(|p| Resolved {
                scope: Scope::Current,
                content_path: p.to_string_lossy().replace('\\', "/"),
            })
            .map(|r| match &self.ws.current_id {
                Some(id) => Resolved {
                    scope: Scope::Mod(id.clone()),
                    ..r
                },
                None => r,
            })
            .or_else(|| crate::wizard::locate_picked_model(&self.ws, path));
        let mdl = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        self.viewport.set_model(
            self.ws.clone(),
            path.to_path_buf(),
            mdl.as_ref().ok().cloned(),
        );
        self.viewport.icons_read_only = self.icons_read_only(path);
        self.model = Some(OpenModel {
            file: path.to_path_buf(),
            at,
            mdl,
        });
        self.selection = Selection::None;
        self.view = PanelView::Model;
        self.cfg.add_recent(path);
        self.save_config();
        crashlog::set_open_files(vec![path.to_path_buf()]);
        if self.mod_root.is_some() {
            self.validate();
        } else {
            self.report = None;
            self.validating = None;
        }
        self.status = format!("Opened {}", path.display());
    }

    /// Validate the open mod in the background; the problems panel fills in when
    /// it's done. Opening a model doesn't wait for it.
    fn validate(&mut self) {
        self.start_validate(false);
    }

    /// Validate, and say so in the status bar when it's done.
    fn validate_now(&mut self) {
        self.start_validate(true);
    }

    /// Who the open mod is meant for. Nothing can be done about a mod that can't be
    /// written to, so that one gets no notes.
    fn audience(&self) -> Audience {
        match &self.mod_root {
            Some(r) if self.mod_locked().is_none() => self.cfg.audience(r),
            _ => Audience::JustMe,
        }
    }

    fn start_validate(&mut self, announce: bool) {
        if self.mod_root.is_none() {
            self.status =
                "Validate needs a mod: open a model inside a mod, or a mod folder.".into();
            return;
        }
        if let Some(root) = &self.mod_root {
            crashlog::action(format!("validate {}", root.display()));
        }
        let ws = self.ws.clone();
        let audience = self.audience();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("validate".into())
            .spawn(move || {
                let t = std::time::Instant::now();
                if let Ok(r) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    validate_for(&ws, audience)
                })) {
                    crashlog::action(format!("validated in {} ms", t.elapsed().as_millis()));
                    let _ = tx.send(r);
                } else {
                    crashlog::action("validation crashed");
                }
            })
            .ok();
        // A newer request replaces one still running.
        self.validating = Some((rx, announce));
        if announce {
            self.status = "Validating…".into();
            if self.cfg.embellishments.flare {
                self.viewport.play_flare(None);
            }
        }
    }

    fn poll_validate(&mut self, ctx: &egui::Context) {
        let Some((rx, announce)) = &self.validating else {
            return;
        };
        let announce = *announce;
        match rx.try_recv() {
            Ok(r) => {
                self.viewport.flare_result(Some(if r.has_errors() {
                    Outcome::Errors
                } else if r.count(Severity::Warning) > 0 {
                    Outcome::Warnings
                } else {
                    Outcome::Clean
                }));
                if announce {
                    self.status = format!(
                        "Validated: {} error(s), {} warning(s), {} note(s)",
                        r.count(Severity::Error),
                        r.count(Severity::Warning),
                        r.notes(About::Game)
                    );
                    let upload = r.notes(About::ModIo) + r.notes(About::Consoles);
                    if upload > 0 {
                        self.status += &format!(
                            ". Mod.io will probably complain about {upload} thing{}",
                            if upload == 1 { "" } else { "s" }
                        );
                    }
                }
                self.report = Some(r);
                self.validated_at += 1;
                self.show_problems = true;
                self.validating = None;
                crate::memory::give_back();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.viewport.flare_result(None);
                if announce {
                    self.status = "Validation stopped unexpectedly (see the crash logs).".into();
                }
                self.validating = None;
            }
        }
    }

    fn open_in_art_app(&mut self) {
        let Some(tex) = self.selected_texture.clone() else {
            self.status = "Select a texture in a material first.".into();
            return;
        };
        self.start_art_app(&[tex]);
    }

    fn start_art_app(&mut self, textures: &[PathBuf]) {
        let cmd = self.cfg.art_app.trim().to_string();
        if cmd.is_empty() {
            self.status = "Set the art app command in Settings first.".into();
            return;
        }
        let words = command_words(&cmd);
        let mut parts: Vec<&str> = words.iter().map(String::as_str).collect();
        // Inside the Flatpak sandbox, start the art app on the host.
        if std::env::var_os("FLATPAK_ID").is_some() {
            parts.splice(0..0, ["flatpak-spawn", "--host"]);
        }
        let prog = parts[0];
        match std::process::Command::new(prog)
            .args(&parts[1..])
            .args(textures)
            .spawn()
        {
            Ok(_) => {
                let names: Vec<_> = (textures.iter()).map(|t| t.display().to_string()).collect();
                self.status = format!("Opened {} in the art app", names.join(", "));
            }
            Err(e) => self.status = format!("Couldn't start '{prog}': {e}"),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Esc lets go of the picked mesh or material, when no window wants it.
        // Checked first: a clicked row keeps keyboard focus, which would skip it.
        if self.palette.is_none()
            && self.wizard.is_none()
            && self.file_op.is_none()
            && self.mod_details.is_none()
            && self.new_mod.is_none()
            && self.sound_sets.is_none()
            && self.asset_menus.is_none()
            && self.staging.is_none()
            && self.port.is_none()
            && !self.changes.open
            && !self.bug_report.as_ref().is_some_and(|(_, open)| *open)
            && !self.settings_open
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            // The texture browser closes first; the next Esc lets go of the material.
            if self.tex_browser.take().is_none() {
                self.selection = Selection::None;
                self.selected_texture = None;
            }
        }
        if ctx.egui_wants_keyboard_input() && self.palette.is_none() {
            // Still allow the command menu while typing elsewhere.
            if let Some(sc) = Cmd::CommandMenu.shortcut(&self.cfg.keybindings) {
                if ctx.input_mut(|i| i.consume_shortcut(&sc)) {
                    self.run(Cmd::CommandMenu, ctx);
                }
            }
            return;
        }
        // Ctrl+D also matches while Shift is held, so Ctrl+Shift+D has to go first.
        let mut keys: Vec<_> = Cmd::ALL
            .iter()
            .filter_map(|&c| Some((c, c.shortcut(&self.cfg.keybindings)?)))
            .collect();
        keys.sort_by_key(|(_, sc)| {
            std::cmp::Reverse(sc.modifiers.shift as u8 + sc.modifiers.alt as u8)
        });
        for (cmd, sc) in keys {
            if ctx.input_mut(|i| i.consume_shortcut(&sc)) {
                self.run(cmd, ctx);
            }
        }
    }

    // ----- Panels -----

    fn top_bar(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        let mut cmd = None;
        let b = self.cfg.keybindings.clone();
        let b = &b;
        let recent = self.cfg.recent.clone();
        let mut open_recent = None;
        let mut menu_action = None;
        let mut check_updates = false;
        let log = &self.log;
        let marked = |cmds: &[&[Cmd]]| {
            let mut all = cmds.iter().copied().flatten();
            all.any(|c| log.news(c.tool()).is_some())
        };
        let help_marked = marked(Cmd::HELP) || log.news(UPDATES).is_some();
        let item = |ui: &mut egui::Ui, c: Cmd, out: &mut Option<Cmd>| {
            let mut e = menu_entry(c.icon(), c.label(), &c.shortcut_text(b), c.about());
            e.news = changelog::ui::news(log, c.tool());
            let r = theme::menu_entry(ui, &e);
            if r.clicked() {
                *out = Some(c);
                ui.close();
            }
        };
        let find_hint = Cmd::CommandMenu.shortcut_text(b);
        egui::Panel::top("menu").frame(theme::chrome_frame()).show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                let left = ui.cursor().left();
                theme::tag(ui, "brand", 0, "TPF3", theme::p().accent);
                let button = egui::TextStyle::Button.resolve(ui.style());
                let bold = egui::FontId::new(button.size, theme::semibold());
                let gap = ui.spacing().item_spacing.x;
                let padded = |t: &str, f: &egui::FontId| theme::text_width(ui, t, f) + 28.0;
                // The menus are as wide as they were in the last frame.
                let menus_id = egui::Id::unique("menus-width");
                let menus_width = ui.data(|d| d.get_temp(menus_id)).unwrap_or(190.0);
                let fixed = ui.cursor().left() - left
                    + menus_width
                    + padded("Livery Wizard", &bold)
                    + padded("Validate", &button)
                    + padded("Screenshot", &button)
                    + 4.0 * gap
                    + 22.0;
                let find_name = |f: Find| match f {
                    Find::None => None,
                    Find::Short if find_hint.is_empty() => Some("Find".to_string()),
                    Find::Short => Some(find_hint.clone()),
                    Find::Named if find_hint.is_empty() => Some("Find a command".to_string()),
                    Find::Named => Some(format!("Find a command   {find_hint}")),
                };
                let bar = TopBar::fitting(ui.max_rect().width(), |b| {
                    let title = theme::text_width(ui, b.title, &bold);
                    let find = find_name(b.find).map_or(0.0, |t| padded(&t, &button) + gap);
                    fixed + title + gap + find
                });
                if !bar.title.is_empty() {
                    ui.label(
                        RichText::new(bar.title)
                            .font(bold)
                            .color(theme::p().text),
                    )
                    .on_hover_text(format!("Modular Creation Engine {}", env!("CARGO_PKG_VERSION")));
                    ui.add_space(10.0);
                }
                let menus = ui.cursor().min;
                theme::explained_menu(ui, "File", marked(Cmd::FILE), |ui| {
                    for cmds in Cmd::FILE {
                        for c in *cmds {
                            item(ui, *c, &mut cmd);
                        }
                        theme::menu_gap(ui);
                    }
                    let about = "Open a model or mod you had open before.";
                    let e = menu_entry(ToolIcon::Clock, "Recent", "", about);
                    theme::submenu(ui, &e, |ui| {
                        if recent.is_empty() {
                            theme::menu_note(ui, "nothing yet");
                        }
                        for r in &recent {
                            if theme::menu_item(ui, &r.display().to_string(), "").clicked() {
                                open_recent = Some(r.clone());
                                ui.close();
                            }
                        }
                    });
                    item(ui, Cmd::Quit, &mut cmd);
                });
                theme::explained_menu(ui, "Tools", marked(Cmd::TOOLS), |ui| {
                    for (i, cmds) in Cmd::TOOLS.iter().enumerate() {
                        if i > 0 {
                            theme::menu_gap(ui);
                        }
                        for c in *cmds {
                            item(ui, *c, &mut cmd);
                        }
                    }
                });
                theme::explained_menu(ui, "View", false, |ui| {
                    item(ui, Cmd::ToggleProblems, &mut cmd);
                    item(ui, Cmd::CommandMenu, &mut cmd);
                });
                theme::explained_menu(ui, "Help", help_marked, |ui| {
                    let other = |ui: &mut egui::Ui, icon, name: &str, about: &str| {
                        let mut e = menu_entry(icon, name, "", about);
                        if icon == ToolIcon::Refresh {
                            e.news = changelog::ui::news(log, UPDATES);
                        }
                        let clicked = theme::menu_entry(ui, &e).clicked();
                        if clicked {
                            ui.close();
                        }
                        clicked
                    };
                    for cmds in Cmd::HELP {
                        for c in *cmds {
                            item(ui, *c, &mut cmd);
                        }
                        theme::menu_gap(ui);
                    }
                    match &self.menu_entry {
                        desktop::MenuEntry::NotAppImage => {}
                        desktop::MenuEntry::Missing => {
                            let about = "List the editor among your desktop's apps.";
                            if other(ui, ToolIcon::Plus, "Add to app menu", about) {
                                menu_action = Some(true);
                            }
                        }
                        desktop::MenuEntry::Ours => {
                            let about = "Take the editor off your desktop's list of apps.";
                            if other(ui, ToolIcon::Minus, "Remove from app menu", about) {
                                menu_action = Some(false);
                            }
                        }
                        desktop::MenuEntry::OtherTool(p) => {
                            theme::menu_note(ui, "In the app menu").on_hover_text(format!(
                                "Another tool (such as Gear Lever) added it: {}",
                                p.display()
                            ));
                        }
                    }
                    let about = "Look for a newer version of the editor.";
                    if other(ui, ToolIcon::Refresh, "Check for updates…", about) {
                        check_updates = true;
                    }
                    theme::menu_note(ui, format!("Modular Creation Engine {}", env!("CARGO_PKG_VERSION")));
                });
                let end = egui::pos2(ui.cursor().left() - 8.0, ui.max_rect().bottom());
                let width = ui.cursor().left() - menus.x;
                ui.data_mut(|d| d.insert_temp(menus_id, width));
                tour::mark(ui.ctx(), "menus", egui::Rect::from_min_max(menus, end).expand(4.0));
                // TPF2's big action buttons, top right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    theme::button_group(ui, |ui| {
                    let r = theme::button(ui, "Screenshot");
                    tour::mark(ui.ctx(), "screenshot", r.rect);
                    if r
                        .on_hover_text("Make the open vehicle's in-game icons: store picture, small icon, list icon and their recolour masks")
                        .clicked()
                    {
                        cmd = Some(Cmd::MakeIcons);
                    }
                    let r = theme::button(ui, "Validate");
                    tour::mark(ui.ctx(), "validate", r.rect);
                    if r.clicked() {
                        cmd = Some(Cmd::Validate);
                    }
                    });
                    let r = theme::primary(ui, "Livery Wizard");
                    tour::mark(ui.ctx(), "wizard", r.rect);
                    if r.clicked() {
                        cmd = Some(Cmd::LiveryWizard);
                    }
                    ui.add_space(12.0);
                    if let Some(name) = find_name(bar.find) {
                        let r = theme::button(ui, RichText::new(name).color(theme::p().muted));
                        tour::mark(ui.ctx(), "find", r.rect);
                        if r
                            .on_hover_text("Find any command by its name and run it")
                            .clicked()
                        {
                            cmd = Some(Cmd::CommandMenu);
                        }
                    }
                });
            });
        });
        if let Some(r) = open_recent {
            self.open_path(&r);
        }
        if check_updates {
            self.log.used(UPDATES);
            self.updates.check_now(ui.ctx());
        }
        match menu_action {
            Some(true) => self.add_to_app_menu(),
            Some(false) => self.remove_from_app_menu(),
            None => {}
        }
        cmd
    }

    fn add_to_app_menu(&mut self) {
        match desktop::install() {
            Ok(p) => {
                crashlog::action("added app menu entry");
                self.status = format!("Added to the app menu: {}", p.display());
            }
            Err(e) => self.status = format!("Couldn't add to the app menu: {e}"),
        }
        self.menu_entry = desktop::status();
        self.menu_banner = false;
    }

    fn remove_from_app_menu(&mut self) {
        match desktop::uninstall() {
            Ok(()) => self.status = "Removed from the app menu.".into(),
            Err(e) => self.status = format!("Couldn't remove the app menu entry: {e}"),
        }
        self.menu_entry = desktop::status();
    }

    fn banners(&mut self, ui: &mut egui::Ui) {
        if self.crash_banner.is_none() && !self.menu_banner {
            return;
        }
        egui::Panel::top("banners")
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                if let Some(log) = self.crash_banner.clone() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(
                            theme::p().warn,
                            "The editor crashed last time. A detailed log was saved:",
                        );
                        ui.monospace(log.display().to_string());
                        theme::button_group(ui, |ui| {
if theme::button(ui, "Report it…").clicked() {
                            self.open_bug_report(true);
                        }
                        if theme::button(ui, "Open log").clicked() {
                            platform::open(&log);
                        }
                        if theme::button(ui, "Dismiss").clicked() {
                            self.cfg.last_seen_crash = Some(log.clone());
                            self.crash_banner = None;
                            self.save_config();
                        }
});
                    });
                }
                if self.menu_banner {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            "Add Modular Creation Engine to your app menu, with its own icon in the launcher and taskbar?",
                        );
                        if theme::primary(ui, "Add to app menu").clicked() {
                            self.add_to_app_menu();
                        }
                        if theme::button(ui, "Not now").clicked() {
                            self.menu_banner = false;
                            self.cfg.app_menu_declined = true;
                            self.save_config();
                        }
                    })
                    .response
                    .on_hover_text("You can do this later from Help.");
                }
            });
    }

    fn problems_panel(&mut self, ui: &mut egui::Ui) {
        if !self.show_problems {
            return;
        }
        let mut open_file = None;
        let mut repair = None;
        let mut audience = None;
        let may_choose = self.mod_locked().is_none();
        let may_repair = self.repairing.is_none() && self.mod_locked().is_none();
        // Set out for fingers, a tool's panel needs the height more. Tapping a count
        // still lists them.
        let brief = theme::touch::active()
            && (self.other_tool_open() || self.wizard.is_some())
            && self.problem_filter.is_none();
        let panel = if brief {
            egui::Panel::bottom("problems-brief").resizable(false)
        } else {
            egui::Panel::bottom("problems")
                .resizable(true)
                .default_size(160.0)
        };
        let panel = panel
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                let key = self
                    .report
                    .as_ref()
                    .map_or(0, |r| hash(&(r.issues.len(), self.validated_at)));
                theme::change_sweep(ui, "problems-sweep", key, ui.max_rect());
                ui.horizontal(|ui| {
                    theme::section_label(ui, "Problems");
                    if self.validating.is_some() {
                        ui.spinner();
                    }
                    if let Some(r) = &self.report {
                        let c = theme::p();
                        let done = self.validated_at;
                        // Those of the chosen kind may all have been put right.
                        self.problem_filter =
                            (self.problem_filter).filter(|k| r.issues.iter().any(|i| i.kind() == *k));
                        let shown = self.problem_filter;
                        let mut picked = None;
                        for (kind, one, many, col, hint) in [
                            (IssueKind::Error, "error", "errors", c.err, ""),
                            (IssueKind::Warning, "warning", "warnings", c.warn, ""),
                            (IssueKind::Note(About::Game), "note", "notes", c.info, ""),
                            (IssueKind::Note(About::ModIo), "for Mod.io", "for Mod.io", about_colour(About::ModIo), "Mod.io will probably complain about these when you upload the mod. In your own game it works as it is."),
                            (IssueKind::Note(About::Consoles), "for consoles", "for consoles", about_colour(About::Consoles), "Only the versions for PlayStation and Xbox will probably be refused for these."),
                            (IssueKind::Note(About::Speed), "for speed", "for speed", about_colour(About::Speed), "These models take the game longer to draw than the TPF3 wiki recommends."),
                        ] {
                            let n = r.issues.iter().filter(|i| i.kind() == kind).count();
                            let text = format!("{n} {}", if n == 1 { one } else { many });
                            if n == 0 {
                                // The first three always say that there are none.
                                if hint.is_empty() {
                                    theme::pill(ui, text, c.muted, c.raised);
                                }
                                continue;
                            }
                            let chosen = shown == Some(kind);
                            let chip =
                                theme::pill_choice(ui, &text, col, chosen, shown.is_some() && !chosen);
                            theme::stamp(ui, one, done, chip.rect, col);
                            let chip = chip.on_hover_ui(|ui| {
                                ui.set_max_width(320.0);
                                if !hint.is_empty() {
                                    ui.label(hint);
                                }
                                ui.weak(if chosen {
                                    "Click to list everything again."
                                } else {
                                    "Click to list only these."
                                });
                            });
                            if chip.clicked() {
                                picked = Some((!chosen).then_some(kind));
                            }
                        }
                        if let Some(kind) = picked {
                            self.problem_filter = kind;
                        }
                    }
                    if let Some(root) = self.mod_root.clone().filter(|_| may_choose) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let now = self.cfg.audience(&root);
                            if let Some(a) = meant_for_box(ui, 190.0, now) {
                                audience = Some((root, a));
                            }
                            ui.weak("Meant for").on_hover_text(MEANT_FOR);
                        });
                    }
                });
                if brief {
                    return;
                }
                ui.add_space(4.0);
                let filter = self.problem_filter;
                // Each kind keeps its own place in the list.
                egui::ScrollArea::vertical()
                    .id_salt(("problems", filter))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let Some(r) = &self.report else {
                            ui.weak("Nothing validated yet.");
                            return;
                        };
                        if r.issues.is_empty() {
                            ui.colored_label(theme::p().ok, "No problems found.");
                        }
                        let at = self.validated_at;
                        let shown = r.of_kind(filter);
                        theme::visible_uneven_rows(ui, "problems", at, shown.len(), |ui, i| {
                            let i = &r.issues[shown[i]];
                            let (label, col) = match i.severity {
                                Severity::Error => ("ERROR", theme::p().err),
                                Severity::Warning => ("WARN ", theme::p().warn),
                                Severity::Info => (i.about.tag(), about_colour(i.about)),
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(label).color(col).monospace());
                                if let Some(f) = &i.file {
                                    let place = match i.line {
                                        Some(l) => format!("{f}:{l}"),
                                        None => f.clone(),
                                    };
                                    let link = ui.link(RichText::new(place).monospace());
                                    if link.clicked() && f.ends_with(".mdl") {
                                        open_file = Some(f.clone());
                                    }
                                }
                                ui.label(&i.message);
                                if let Some(h) = &i.hint {
                                    ui.weak(format!("Fix: {h}"));
                                }
                                if let Some(how) = i.repair.filter(|_| may_repair) {
                                    if theme::small_button(ui, "Fix")
                                        .on_hover_text(how.about())
                                        .clicked()
                                    {
                                        repair = Some(how);
                                    }
                                }
                            });
                        });
                    });
            });
        tour::mark(ui.ctx(), "problems", panel.response.rect);
        if let (Some(f), Some(root)) = (open_file, self.mod_root.clone()) {
            self.open_path(&root.join(f));
        }
        if let Some(how) = repair {
            self.repair(how);
        }
        if let Some((root, a)) = audience {
            self.cfg.set_audience(&root, a);
            self.save_config();
            self.validate();
        }
    }

    /// Put right what Validate found, in the whole mod.
    fn repair(&mut self, how: Repair) {
        crashlog::action(format!("repair {how:?}"));
        let opts = tpf3_formats::write::CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(config::backup_dir()),
            protected: self.cfg.protected_dirs(),
        };
        let ws = self.ws.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        // Many large textures take a while.
        std::thread::spawn(move || {
            let done = how
                .plan(&ws)
                .and_then(|p| p.commit(&opts).map_err(|e| e.to_string()));
            let _ = tx.send(done.map(|r| r.written.len()));
        });
        self.repairing = Some(rx);
        self.status = "Correcting the files…".into();
    }

    fn poll_repair(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.repairing else {
            return;
        };
        let done = match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".into()),
            Ok(done) => done,
        };
        self.repairing = None;
        let mut fixed = false;
        self.status = match done {
            Ok(n) => {
                self.viewport.refresh();
                fixed = true;
                format!("Files corrected: {n}. The old ones are backed up.")
            }
            Err(e) => format!("Couldn't fix it: {e}"),
        };
        if fixed {
            // The open model may be one of them.
            self.after_file_change(None);
        }
        self.validate();
    }

    fn tree_panel(&mut self, ui: &mut egui::Ui) -> Option<Cmd> {
        // The mod's model list is scanned once per mod (and on Rescan).
        if let Some(root) = &self.mod_root {
            if self.mod_models.as_ref().map(|(r, _)| r) != Some(root) {
                let rows = model_rows(root, scan_models(root));
                self.mod_units = unit_panel::scan_units(root);
                self.model_tree =
                    model_tree::build(rows.iter().map(|m| (m.folder.as_str(), m.stem.as_str())));
                // Start folded, with the way to the open model shown, and a mod
                // that is all one folder opened up.
                let mut open = std::collections::HashSet::new();
                if let Some(m) = &self.model {
                    if let Some(r) = rows.iter().find(|r| r.path == m.file) {
                        model_tree::ancestors(&self.model_tree, &r.folder, &mut open);
                    }
                }
                if let [only] = self.model_tree.folders.as_slice() {
                    open.insert(only.path.clone());
                }
                self.model_tree_open = open;
                self.mod_models = Some((root.clone(), rows));
            }
        } else {
            self.mod_models = None;
            self.mod_units.clear();
        }
        // Nothing to show at a level that has nothing in it: step up.
        if (self.view == PanelView::Model && self.model.is_none())
            || (self.view == PanelView::Unit && self.unit.is_none())
        {
            self.view = PanelView::Models;
        }
        if self.view == PanelView::Models && self.mod_root.is_none() {
            self.view = PanelView::Mods;
        }
        let mut nav = Nav::None;
        let panel = egui::Panel::left("tree")
            .resizable(true)
            .default_size(300.0)
            // Room for two buttons side by side.
            .min_size(220.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                // One line per row: long paths are cut short, the full one shows on hover.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                self.breadcrumb(ui, &mut nav);
                ui.add_space(4.0);
                let key = hash(&(
                    self.view as u8,
                    &self.mod_root,
                    self.model.as_ref().map(|m| &m.file),
                ));
                theme::change_sweep(ui, "tree-sweep", key, ui.max_rect());
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.view {
                        PanelView::Mods => self.mods_list(ui, &mut nav),
                        PanelView::Models => self.models_list(ui, &mut nav),
                        PanelView::Model => self.model_summary(ui),
                        PanelView::Unit => self.unit_ui(ui, &mut nav),
                    });
            });
        tour::mark(ui.ctx(), "mods", panel.response.rect);
        match nav {
            Nav::None => None,
            Nav::To(v) => {
                self.view = v;
                None
            }
            Nav::Open(p) => {
                self.open_path(&p);
                None
            }
            Nav::Cmd(c) => Some(c),
            Nav::FileOp(op, f) => {
                self.start_file_op(op, &f);
                None
            }
            Nav::ModDetails(root) => {
                self.open_mod_details(&root);
                None
            }
            Nav::NewUnit(car) => {
                self.new_unit(car.as_deref());
                None
            }
            Nav::CopyHubMod(root) => {
                crashlog::action(format!("copy hub mod from panel: {}", root.display()));
                self.hub = Some(HubWindow::for_mod(&self.cfg, &root));
                None
            }
            Nav::Staging(root) => {
                self.open_staging(Some(&root));
                None
            }
            Nav::AddModsFolder => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    if !self.cfg.mods_dirs.contains(&d) {
                        self.cfg.mods_dirs.push(d.clone());
                        self.save_config();
                    }
                    self.refresh_workspace();
                    self.status = format!("Added mods folder {}", d.display());
                }
                None
            }
        }
    }

    /// "Mods › mod › model" along the top of the panel; each part goes to that level.
    /// An open model's own view has its name right below, so there it is left out.
    fn breadcrumb(&self, ui: &mut egui::Ui, nav: &mut Nav) {
        let c = theme::p();
        let mod_name = self.mod_root.as_deref().map(|r| self.mod_title(r));
        let model_name = match self.view {
            PanelView::Model => None,
            PanelView::Unit => self.unit.as_ref().and_then(|u| u.file.file_name()),
            _ => self.model.as_ref().and_then(|m| m.file.file_name()),
        }
        .map(|n| n.to_string_lossy().into_owned());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let up = match self.view {
                PanelView::Mods => None,
                PanelView::Models => Some(PanelView::Mods),
                PanelView::Model | PanelView::Unit => Some(PanelView::Models),
            };
            if theme::button_ex(ui, "‹", theme::Kind::Normal, up.is_some())
                .on_hover_text("Back up one level")
                .clicked()
            {
                if let Some(v) = up {
                    *nav = Nav::To(v);
                }
            }
            let font = egui::FontId::monospace(11.5);
            let crumb = |ui: &mut egui::Ui, text: &str, room: f32, here: bool| -> bool {
                let shown = theme::shorten(ui, text, &font, room);
                let cut = shown != text;
                let t = RichText::new(shown).font(font.clone());
                let r = if here {
                    ui.label(t.color(c.text))
                } else {
                    ui.add(egui::Label::new(t.color(c.accent)).sense(egui::Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                };
                let r = if cut { r.on_hover_text(text) } else { r };
                !here && r.clicked()
            };
            if crumb(ui, "MODS", f32::INFINITY, self.view == PanelView::Mods) {
                *nav = Nav::To(PanelView::Mods);
            }
            // The names share what is left of the line.
            let names = [mod_name.as_deref(), model_name.as_deref()];
            let mark = theme::text_width(ui, "›", &egui::TextStyle::Body.resolve(ui.style()));
            let marks = names.iter().flatten().count() as f32 * (mark + 8.0);
            let [mod_room, model_room] = share(
                (ui.available_width() - marks - 1.0).max(0.0),
                names.map(|n| n.map_or(0.0, |n| theme::text_width(ui, n, &font))),
            );
            if let Some(m) = &mod_name {
                ui.label(RichText::new("›").color(c.muted));
                if crumb(ui, m, mod_room, self.view == PanelView::Models) {
                    *nav = Nav::To(PanelView::Models);
                }
            }
            if let Some(m) = &model_name {
                ui.label(RichText::new("›").color(c.muted));
                if crumb(ui, m, model_room, self.view == PanelView::Unit) {
                    *nav = Nav::To(PanelView::Model);
                }
            }
        });
    }

    /// Every mod in your mods folders, to switch between them.
    /// The Mods list, built once per workspace and open mod rather than every frame.
    fn mods_rows(&mut self) -> &[ModRow] {
        let key = hash(&(self.ws_gen, &self.mod_root));
        if self.mods_rows.as_ref().map(|(k, _)| *k) != Some(key) {
            let mut mods: Vec<PathBuf> = self
                .ws
                .other_mods
                .values()
                .filter_map(|content| content.parent().map(Path::to_path_buf))
                .collect();
            if let Some(r) = &self.mod_root {
                if !mods.contains(r) {
                    mods.push(r.clone());
                }
            }
            let staging = self.cfg.staging_area();
            // The workspace knows one folder per mod id, but here both copies count.
            let game_staging = self.cfg.game_staging_area();
            for e in game_staging.iter().flat_map(std::fs::read_dir).flatten() {
                let Ok(e) = e else { continue };
                let p = e.path();
                if p.join("mod.json").is_file() && !mods.contains(&p) {
                    mods.push(p);
                }
            }
            let game = self.cfg.game_dir.clone();
            let mut rows: Vec<ModRow> = mods
                .into_iter()
                .map(|p| {
                    let name = self.mod_title(&p);
                    let hub = self.is_hub_mod(&p);
                    let group = if hub {
                        ModGroup::Hub
                    } else if staging.as_ref().is_some_and(|s| p.starts_with(s)) {
                        ModGroup::Staging
                    } else if game_staging.as_ref().is_some_and(|s| p.starts_with(s)) {
                        ModGroup::GameStaging
                    } else if game.as_ref().is_some_and(|g| p.starts_with(g)) {
                        ModGroup::Game
                    } else {
                        ModGroup::Folders
                    };
                    let folder_lc = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    let folder = if hub {
                        "Mod Hub".to_string()
                    } else {
                        p.parent()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    };
                    ModRow {
                        name_lc: name.to_lowercase(),
                        hover: p.display().to_string(),
                        path: p,
                        name,
                        folder_lc,
                        folder,
                        hub,
                        group,
                    }
                })
                .collect();
            rows.sort_by(|a, b| (a.group, &a.name_lc).cmp(&(b.group, &b.name_lc)));
            self.mods_rows = Some((key, rows));
        }
        &self.mods_rows.as_ref().unwrap().1
    }

    fn mods_list(&mut self, ui: &mut egui::Ui, nav: &mut Nav) {
        let count = self.mods_rows().len();
        theme::section_label(ui, &format!("Mods ({count})"));
        let buttons = [
            (
                "New mod…",
                "Start an empty mod of your own (Ctrl+N)",
            ),
            ("Open mod…", "Open one mod's folder (Ctrl+Shift+O)"),
            ("Add mods folder…", "A folder that holds mods, such as your staging area. Every mod inside it is listed here."),
        ];
        match theme::button_grid(ui, 2, &buttons[..2]) {
            Some(0) => *nav = Nav::Cmd(Cmd::NewMod),
            Some(_) => *nav = Nav::Cmd(Cmd::OpenMod),
            None => {}
        }
        if theme::button_grid(ui, 1, &buttons[2..]).is_some() {
            *nav = Nav::AddModsFolder;
        }
        if count == 0 {
            ui.add_space(4.0);
            ui.weak("No mods yet. Make one, or add a folder.");
            return;
        }
        if count > 8 {
            ui.add(
                egui::TextEdit::singleline(&mut self.mod_filter)
                    .hint_text("Filter mods")
                    .desired_width(f32::INFINITY),
            );
        }
        let q = self.mod_filter.to_lowercase();
        let mod_root = self.mod_root.clone();
        let rows = &self.mods_rows.as_ref().unwrap().1;
        let hits: Vec<&ModRow> = rows
            .iter()
            .filter(|r| q.is_empty() || r.name_lc.contains(&q) || r.folder_lc.contains(&q))
            .collect();
        // Grouped: staging area, mods folders, Mod Hub, game & DLC, each under a
        // header you can fold. While filtering, every group is open.
        let mut shown: Vec<ModItem> = Vec::new();
        for g in ModGroup::ALL {
            let n = hits.iter().filter(|r| r.group == g).count();
            if n == 0 {
                continue;
            }
            shown.push(ModItem::Header(g, n));
            if q.is_empty() && self.mods_folded[g as usize] {
                continue;
            }
            shown.extend(
                hits.iter()
                    .filter(|r| r.group == g)
                    .map(|r| ModItem::Row(r)),
            );
        }
        let mut fold = None;
        let folded = self.mods_folded;
        theme::list_begin(ui, "mods");
        theme::visible_rows(ui, "mods", shown.len(), |ui, i| {
            let m = match shown[i] {
                ModItem::Header(g, n) => {
                    let open = !q.is_empty() || !folded[g as usize];
                    ui.horizontal(|ui| {
                        let (_, icon) =
                            ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                        egui::collapsing_header::paint_default_icon(
                            ui,
                            if open { 1.0 } else { 0.0 },
                            &icon,
                        );
                        let r = ui
                            .selectable_label(
                                false,
                                RichText::new(format!("{} ({n})", g.label())).strong(),
                            )
                            .on_hover_text(g.hover());
                        if (r.clicked() || icon.clicked()) && q.is_empty() {
                            fold = Some(g);
                        }
                    });
                    return;
                }
                ModItem::Row(m) => m,
            };
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                let here = mod_root.as_ref() == Some(&m.path);
                let r = theme::list_row(ui, "mods", hash(&m.path), here, &m.name)
                    .on_hover_text(&m.hover);
                if m.hub {
                    theme::context_menu(&r, |ui| {
                        if theme::menu_item(
                            ui,
                            "Copy to edit it (staging area or mods folder)…",
                            "",
                        )
                        .clicked()
                        {
                            *nav = Nav::CopyHubMod(m.path.clone());
                            ui.close();
                        }
                    });
                } else if m.group != ModGroup::Game {
                    theme::context_menu(&r, |ui| {
                        if theme::menu_item(ui, "Edit name, description and creators…", "")
                            .clicked()
                        {
                            *nav = Nav::ModDetails(m.path.clone());
                            ui.close();
                        }
                        let text = match m.group {
                            ModGroup::Staging => "Compare with the game's staging area…",
                            ModGroup::GameStaging => "Compare with your staging area…",
                            _ => return,
                        };
                        if theme::menu_item(ui, text, "").clicked() {
                            *nav = Nav::Staging(m.path.clone());
                            ui.close();
                        }
                    });
                }
                if r.clicked() {
                    *nav = if here {
                        Nav::To(PanelView::Models)
                    } else {
                        Nav::Open(m.path.clone())
                    };
                }
                if m.group == ModGroup::Folders || m.group == ModGroup::Game {
                    ui.label(RichText::new(&m.folder).small().color(theme::p().muted));
                }
            });
        });
        if let Some(g) = fold {
            self.mods_folded[g as usize] ^= true;
        }
    }

    /// The models in the open mod. Click one to open it.
    fn models_list(&mut self, ui: &mut egui::Ui, nav: &mut Nav) {
        let Some((root, models)) = self.mod_models.as_ref() else {
            return;
        };
        let open_file = self.model.as_ref().map(|m| m.file.clone());
        let mut rescan = false;
        let read_only = self.is_hub_mod(root)
            || self
                .cfg
                .protected_dirs()
                .iter()
                .any(|d| root.starts_with(d));
        if self.is_hub_mod(root) {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("From the Mod Hub, read only.")
                        .small()
                        .color(theme::p().muted),
                );
                if theme::button(ui, "Copy to edit…")
                    .on_hover_text("Copy this mod into your staging area or mods folder, where you can change it")
                    .clicked()
                {
                    *nav = Nav::CopyHubMod(root.clone());
                }
            });
            ui.add_space(4.0);
        }
        if !read_only {
            let dirs = [self.cfg.staging_area(), self.cfg.game_staging_area()];
            let mut buttons = vec![(
                "Mod details…",
                "Change this mod's name, description and creators",
            )];
            if dirs.iter().flatten().any(|d| root.starts_with(d)) {
                buttons.push((
                    "Staging areas…",
                    "Compare your copy of this mod with the game's, and update either one",
                ));
            }
            match theme::button_grid(ui, 2, &buttons) {
                Some(0) => *nav = Nav::ModDetails(root.clone()),
                Some(_) => *nav = Nav::Staging(root.clone()),
                None => {}
            }
            ui.add_space(4.0);
        }
        let open_unit = self.unit.as_ref().map(|u| (u.file.clone(), u.is_dirty()));
        if !self.mod_units.is_empty() || !read_only {
            theme::section_label(ui, &format!("Multiple units ({})", self.mod_units.len()))
                .on_hover_text("Fixed train sets sold as one vehicle (.mu.lua files)");
            let content = root.join("content");
            for u in &self.mod_units {
                let name = u
                    .file_name()
                    .map(|n| n.to_string_lossy().trim_end_matches(".mu.lua").to_string())
                    .unwrap_or_default();
                let this = open_unit.as_ref().filter(|(f, _)| f == u);
                let here = this.is_some() && self.view == PanelView::Unit;
                let label = if this.is_some_and(|(_, dirty)| *dirty) {
                    format!("{name} (unsaved changes)")
                } else {
                    name
                };
                let rel = u
                    .strip_prefix(&content)
                    .unwrap_or(u)
                    .to_string_lossy()
                    .replace('\\', "/");
                if ui
                    .selectable_label(here, label)
                    .on_hover_text(rel)
                    .clicked()
                {
                    *nav = Nav::Open(u.clone());
                }
            }
            if !read_only
                && theme::button(ui, "New multiple unit…")
                    .on_hover_text(
                        "Make a new .mu.lua (right-click a model for one that starts with it)",
                    )
                    .clicked()
            {
                *nav = Nav::NewUnit(None);
            }
            ui.add_space(6.0);
        }
        theme::section_label(ui, &format!("Models ({})", models.len()));
        if models.is_empty() {
            if read_only {
                ui.weak("No .mdl files under content/.");
            } else {
                ui.weak("No models yet. Start with:");
                let start = [
                    (
                        "Import FBX…",
                        "Turn an .fbx from Blender into a model of this mod",
                    ),
                    (
                        "Livery Wizard…",
                        "Copy a vehicle of the game or another mod into this mod",
                    ),
                ];
                match theme::button_grid(ui, 2, &start) {
                    Some(0) => *nav = Nav::Cmd(Cmd::ImportFbx),
                    Some(_) => *nav = Nav::Cmd(Cmd::LiveryWizard),
                    None => {}
                }
            }
        }
        let mut open_first = false;
        if models.len() > 8 {
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut self.model_filter)
                        .hint_text("Filter models (Ctrl+F)")
                        .desired_width(f32::INFINITY),
                )
                .on_hover_text(
                    "Every word must appear somewhere in the model's path, in any order: \
                     \"474 sb et\" finds vehicle/train/db_br474/br474_4741_sb_et. \
                     Enter opens the first match, Esc clears.",
                );
            if std::mem::take(&mut self.focus_model_filter) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                open_first = true;
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.model_filter.clear();
            }
            ui.horizontal(|ui| {
                let tree = !self.models_flat;
                if theme::button(ui, if tree { "In folders" } else { "Flat list" })
                    .on_hover_text(if tree {
                        "Shown in their folders. Click for one flat list."
                    } else {
                        "Shown as one flat list. Click to group them by folder."
                    })
                    .clicked()
                {
                    self.models_flat = tree;
                }
                if tree && self.model_filter.trim().is_empty() {
                    theme::button_group(ui, |ui| {
                        if theme::button(ui, "Open all").clicked() {
                            model_tree::all_paths(&self.model_tree, &mut self.model_tree_open);
                        }
                        if theme::button(ui, "Close all").clicked() {
                            self.model_tree_open.clear();
                        }
                    });
                }
            });
        } else {
            self.focus_model_filter = false;
        }
        let terms = model_tree::terms(&self.model_filter);
        let filtering = !terms.is_empty();
        let hit: Vec<bool> = if filtering {
            models
                .iter()
                .map(|m| model_tree::matches(&m.rel_lc, &terms))
                .collect()
        } else {
            Vec::new()
        };
        let found = hit.iter().filter(|h| **h).count();
        if filtering {
            ui.label(
                RichText::new(if found == 0 {
                    "Nothing matches.".to_string()
                } else {
                    format!("{found} of {} match", models.len())
                })
                .small()
                .color(theme::p().muted),
            );
        }
        let open_model = |nav: &mut Nav, m: &ModelRow| {
            *nav = if open_file.as_ref() == Some(&m.path) {
                Nav::To(PanelView::Model)
            } else {
                Nav::Open(m.path.clone())
            };
        };
        let model_line = |ui: &mut egui::Ui, nav: &mut Nav, m: &ModelRow, show_folder: bool| {
            let here = open_file.as_ref() == Some(&m.path);
            let r =
                theme::list_row(ui, "models", hash(&m.path), here, &m.stem).on_hover_text(&m.rel);
            if r.clicked() {
                open_model(nav, m);
            }
            theme::context_menu(&r, |ui| {
                if theme::menu_item(ui, "Open", "").clicked() {
                    open_model(nav, m);
                    ui.close();
                }
                if !read_only {
                    if theme::menu_item(ui, "Copy…", "").clicked() {
                        *nav = Nav::FileOp(Op::Copy, m.path.clone());
                        ui.close();
                    }
                    if theme::menu_item(ui, "Rename…", "").clicked() {
                        *nav = Nav::FileOp(Op::Rename, m.path.clone());
                        ui.close();
                    }
                    if theme::menu_item(ui, "New multiple unit from this car…", "")
                        .on_hover_text(
                            "Start a .mu.lua beside this model, with it as the front car",
                        )
                        .clicked()
                    {
                        *nav = Nav::NewUnit(Some(m.path.clone()));
                        ui.close();
                    }
                }
            });
            if show_folder {
                ui.label(RichText::new(&m.folder).small().color(theme::p().muted));
            }
        };
        if self.models_flat {
            let shown: Vec<&ModelRow> = models
                .iter()
                .enumerate()
                .filter(|(i, _)| !filtering || hit[*i])
                .map(|(_, m)| m)
                .collect();
            if open_first {
                if let Some(m) = shown.first() {
                    open_model(nav, m);
                }
            }
            theme::list_begin(ui, "models");
            theme::visible_rows(ui, "models", shown.len(), |ui, i| {
                ui.horizontal(|ui| model_line(ui, nav, shown[i], true));
            });
        } else {
            let rows = model_tree::rows(
                &self.model_tree,
                &self.model_tree_open,
                filtering.then_some(hit.as_slice()),
            );
            if open_first {
                let first = rows.iter().find_map(|r| match r {
                    model_tree::Row::Model { index, .. } => Some(*index),
                    _ => None,
                });
                if let Some(i) = first {
                    open_model(nav, &models[i]);
                }
            }
            let indent = 14.0;
            let mut toggle = None;
            theme::list_begin(ui, "models");
            theme::visible_rows(ui, "model_tree", rows.len(), |ui, i| {
                ui.horizontal(|ui| match rows[i] {
                    model_tree::Row::Folder {
                        depth,
                        folder,
                        open,
                        count,
                    } => {
                        ui.add_space(depth as f32 * indent);
                        // A small drawn triangle: the UI font has no arrow glyphs.
                        let h = ui.spacing().interact_size.y;
                        let (rect, arrow) =
                            ui.allocate_exact_size(egui::vec2(10.0, h), egui::Sense::click());
                        let c = rect.center();
                        let pts = if open {
                            vec![
                                c + egui::vec2(-4.0, -2.0),
                                c + egui::vec2(4.0, -2.0),
                                c + egui::vec2(0.0, 3.0),
                            ]
                        } else {
                            vec![
                                c + egui::vec2(-2.0, -4.0),
                                c + egui::vec2(3.0, 0.0),
                                c + egui::vec2(-2.0, 4.0),
                            ]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(
                            pts,
                            theme::p().accent,
                            egui::Stroke::NONE,
                        ));
                        let r = ui
                            .selectable_label(
                                false,
                                RichText::new(&folder.name).color(theme::p().text),
                            )
                            .on_hover_text(&folder.path);
                        if (r.clicked() || arrow.clicked()) && !filtering {
                            toggle = Some(folder.path.clone());
                        }
                        ui.label(
                            RichText::new(count.to_string())
                                .small()
                                .color(theme::p().muted),
                        );
                    }
                    model_tree::Row::Model { depth, index } => {
                        // Line the name up under its folder's name, past the arrow.
                        ui.add_space(depth as f32 * indent + 10.0 + ui.spacing().item_spacing.x);
                        model_line(ui, nav, &models[index], false);
                    }
                });
            });
            if let Some(p) = toggle {
                if !self.model_tree_open.remove(&p) {
                    self.model_tree_open.insert(p);
                }
            }
        }
        ui.add_space(4.0);
        if theme::button(ui, "Rescan").clicked() {
            rescan = true;
        }
        if rescan {
            self.mod_models = None;
        }
    }

    /// The open model, compact: its name, the materials a repaint touches, and the
    /// individual meshes folded away until asked for.
    /// Open a `.mu.lua`: its panel on the left, the whole train in the preview.
    fn open_unit(&mut self, path: &Path) {
        if self.unit.as_ref().is_some_and(|u| u.file == path) {
            // Already open (maybe with changes): just show it again.
            self.model = None;
            self.selection = Selection::None;
            self.view = PanelView::Unit;
            self.show_unit(false);
            return;
        }
        if let Some(u) = self.unit.as_ref().filter(|u| u.is_dirty()) {
            self.status = format!(
                "{} has unsaved changes: open it and Save or Revert first.",
                u.file.file_name().unwrap_or_default().to_string_lossy()
            );
            return;
        }
        if self
            .mod_root
            .as_deref()
            .is_none_or(|r| !path.starts_with(r))
        {
            self.mod_root = tpf3_formats::scene::mod_root_of(path);
            self.refresh_workspace();
        }
        match UnitEditor::open(&self.ws, path, self.unit_read_only(path)) {
            Ok(u) => {
                self.unit = Some(u);
                self.model = None;
                self.selection = Selection::None;
                self.view = PanelView::Unit;
                self.cfg.add_recent(path);
                self.save_config();
                crashlog::set_open_files(vec![path.to_path_buf()]);
                self.show_unit(false);
                self.status = format!("Opened multiple unit {}", path.display());
            }
            Err(e) => self.status = format!("Couldn't open {}: {e}", path.display()),
        }
    }

    /// Why the editor won't write this unit, if it won't.
    fn unit_read_only(&self, path: &Path) -> Option<String> {
        let protected = self
            .cfg
            .protected_dirs()
            .iter()
            .any(|d| path.starts_with(d))
            || self.mod_root.as_deref().is_some_and(|r| self.is_hub_mod(r));
        protected.then(|| {
            "This is in the game or Mod Hub folder, which the editor never writes to. Copy the mod somewhere editable to change it.".to_string()
        })
    }

    /// Start a new unit beside `car` (as its front car), or ask where.
    fn new_unit(&mut self, car: Option<&Path>) {
        let file = match car {
            Some(c) => {
                let stem = c
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "unit".into());
                unit_panel::new_unit_path(c.parent().unwrap_or(Path::new(".")), &stem)
            }
            None => {
                let start = self
                    .mod_root
                    .as_ref()
                    .map(|r| r.join("content"))
                    .unwrap_or_default();
                let Some(mut f) = rfd::FileDialog::new()
                    .set_directory(&start)
                    .set_file_name("new_unit.mu.lua")
                    .add_filter("Multiple unit", &["lua"])
                    .save_file()
                else {
                    return;
                };
                if !tpf3_formats::mu::is_mu_file(&f) {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().trim_end_matches(".lua").to_string())
                        .unwrap_or_else(|| "unit".into());
                    f.set_file_name(format!("{name}.mu.lua"));
                }
                f
            }
        };
        if let Some(why) = self.unit_read_only(&file) {
            self.status = why;
            return;
        }
        if let Some(u) = self.unit.as_ref().filter(|u| u.is_dirty()) {
            self.status = format!(
                "{} has unsaved changes: open it and Save or Revert first.",
                u.file.file_name().unwrap_or_default().to_string_lossy()
            );
            return;
        }
        crashlog::action(format!("new multiple unit {}", file.display()));
        self.unit = Some(UnitEditor::new(&self.ws, &file, car));
        self.model = None;
        self.selection = Selection::None;
        self.view = PanelView::Unit;
        self.show_unit(false);
        self.status = format!("New multiple unit {}. Add cars, then Save.", file.display());
    }

    /// Put the open unit's train in the 3D preview.
    fn show_unit(&mut self, keep_camera: bool) {
        if let Some(u) = &self.unit {
            let cars = u.consist(&self.ws);
            self.viewport
                .set_consist(self.ws.clone(), cars, keep_camera);
        }
    }

    fn unit_ui(&mut self, ui: &mut egui::Ui, nav: &mut Nav) {
        let models: Vec<(PathBuf, String)> = self
            .mod_models
            .as_ref()
            .map(|(_, rows)| {
                rows.iter()
                    .map(|r| (r.path.clone(), r.rel.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let protected = self.cfg.protected_dirs();
        let Some(u) = self.unit.as_mut() else { return };
        match u.show(
            ui,
            &self.ws,
            &models,
            protected.clone(),
            config::backup_dir(),
        ) {
            UnitEvent::None => {}
            UnitEvent::Changed => self.show_unit(true),
            UnitEvent::OpenModel(p) => *nav = Nav::Open(p),
            UnitEvent::Status(s) => {
                self.status = s;
                // A first save makes a new file: list it.
                if !self.mod_units.contains(&u.file) && u.file.is_file() {
                    self.mod_units.push(u.file.clone());
                    self.mod_units.sort();
                }
                self.show_unit(true);
            }
            UnitEvent::Discard => {
                self.status = format!("Discarded the new unit {}", u.file.display());
                self.unit = None;
                self.viewport.clear();
                *nav = Nav::To(PanelView::Models);
            }
            UnitEvent::ModelWritten => {
                u.reload_cars(&self.ws, &protected);
                self.status = "Changed the car's .mdl (the old one is backed up).".into();
                self.viewport.refresh();
            }
        }
    }

    fn model_summary(&mut self, ui: &mut egui::Ui) {
        let mut pending: Option<(Op, PathBuf)> = None;
        self.model_summary_inner(ui, &mut pending);
        if let Some((op, f)) = pending {
            self.start_file_op(op, &f);
        }
    }

    fn model_summary_inner(&mut self, ui: &mut egui::Ui, pending: &mut Option<(Op, PathBuf)>) {
        let editable = self.editable_model();
        match self.model_summary_head(ui, pending, editable) {
            Some(Cmd::Parts) => self.open_parts(parts_window::Tab::Remove),
            Some(Cmd::Decals) => self.open_decals(),
            Some(Cmd::Materials) => self.open_materials(None),
            Some(Cmd::ModelDetails) => self.open_model_edit(),
            _ => {}
        }
        self.model_summary_body(ui, pending, editable);
    }

    fn model_summary_head(
        &mut self,
        ui: &mut egui::Ui,
        pending: &mut Option<(Op, PathBuf)>,
        editable: bool,
    ) -> Option<Cmd> {
        let m = self.model.as_ref()?;
        let c = theme::p();
        let name = m.file.file_name().unwrap_or_default().to_string_lossy();
        theme::short_label(
            ui,
            &name,
            &name,
            egui::FontId::new(14.5, theme::semibold()),
            c.text,
        );
        if let Some(at) = &m.at {
            let font = egui::TextStyle::Small.resolve(ui.style());
            // The file's name is right above.
            let at = at.to_string();
            let folder = at.strip_suffix(&*name).unwrap_or(&at);
            theme::short_label(ui, folder.trim_end_matches('/'), &at, font, c.muted);
        }
        ui.add_space(2.0);
        let mut open = None;
        if editable {
            let clicked = theme::button_grid(ui, 3, &[
                ("Edit…", "Name, years, price, power, speed, capacity, particles, LODs, nodes and every other value in the .mdl (Ctrl+M)"),
                ("Copy…", "Make a copy of this model next to it or in another folder (Ctrl+D)"),
                ("Rename…", "Rename this model and fix every path to it (F2)"),
                ("Decals…", "Put a logo or any image on the model, wrapped onto its surface (Ctrl+Shift+L)"),
                ("Parts…", "Take parts off this model, or add parts such as headlights, shoe gear and pantographs from other models (Ctrl+Shift+P)"),
                ("Materials…", "Change a material's type, textures and settings, or make a new material (Ctrl+Shift+T)"),
            ]);
            match clicked {
                Some(0) => open = Some(Cmd::ModelDetails),
                Some(1) => *pending = Some((Op::Copy, m.file.clone())),
                Some(2) => *pending = Some((Op::Rename, m.file.clone())),
                Some(3) => open = Some(Cmd::Decals),
                Some(4) => open = Some(Cmd::Parts),
                Some(5) => open = Some(Cmd::Materials),
                _ => {}
            }
        } else if m.mdl.is_ok() {
            let about = "Look at this model's name, years, power, capacity, particles and every other value (Ctrl+M). It can't be changed here.";
            if theme::button_grid(ui, 3, &[("Details…", about)]).is_some() {
                open = Some(Cmd::ModelDetails);
            }
        }
        ui.add_space(4.0);
        open
    }

    fn model_summary_body(
        &mut self,
        ui: &mut egui::Ui,
        pending: &mut Option<(Op, PathBuf)>,
        editable: bool,
    ) {
        let Some(m) = &self.model else { return };
        let mdl = match &m.mdl {
            Ok(mdl) => mdl,
            Err(e) => {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.colored_label(theme::p().err, format!("Can't read this model: {e}"));
                return;
            }
        };
        let mut facts = Vec::new();
        if let Some(n) = mdl.name() {
            facts.push(n.to_string());
        }
        let (from, to) = mdl.availability();
        let year = |v: Option<f64>| v.filter(|v| *v > 0.0).map(|v| v.to_string());
        match (year(from), year(to)) {
            (Some(a), Some(b)) => facts.push(format!("{a}–{b}")),
            (Some(a), None) => facts.push(format!("from {a}")),
            (None, Some(b)) => facts.push(format!("until {b}")),
            (None, None) => {}
        }
        if !facts.is_empty() {
            ui.label(facts.join(" · "));
        }
        if !mdl.is_tpf3() {
            ui.colored_label(theme::p().warn, "TPF2 format (no version = 2)");
        }
        let meshes = mdl.mesh_refs();
        let mats = mdl.material_refs();

        // Materials: what a repaint changes, each listed once.
        ui.add_space(6.0);
        let mut uniq: Vec<(String, usize)> = Vec::new();
        for r in &mats {
            match uniq.iter_mut().find(|(p, _)| *p == r.path) {
                Some((_, n)) => *n += 1,
                None => uniq.push((r.path.clone(), 1)),
            }
        }
        theme::section_label(ui, &format!("Materials ({})", uniq.len()));
        theme::list_begin(ui, "materials");
        let mut clicked = None;
        for (path, uses) in &uniq {
            let name = path.rsplit('/').next().unwrap_or(path);
            ui.horizontal(|ui| {
                let sel = Selection::Material(path.clone());
                let here = self.selection == sel;
                let r = theme::list_row(ui, "materials", hash(path), here, name).on_hover_text(
                    if editable {
                        format!("{path}\nRight-click to copy or rename it.")
                    } else {
                        path.clone()
                    },
                );
                if editable {
                    theme::context_menu(&r, |ui| {
                        // Only looked up while the menu is open: finding a file can
                        // mean going through archives, too slow for every frame.
                        let file = self
                            .material_file(path)
                            .filter(|f| fileops::source_of(&self.ws, f).is_ok());
                        if file.is_none() {
                            theme::menu_note(ui, "This material isn't a loose file of this mod.");
                            return;
                        }
                        if theme::menu_item(ui, "Copy…", "")
                            .on_hover_text("Copy this material, and use the copy in this model")
                            .clicked()
                        {
                            *pending = file.clone().map(|f| (Op::Copy, f));
                            ui.close();
                        }
                        if theme::menu_item(ui, "Rename…", "")
                            .on_hover_text("Rename this material and fix every path to it")
                            .clicked()
                        {
                            *pending = file.clone().map(|f| (Op::Rename, f));
                            ui.close();
                        }
                    });
                }
                if r.clicked() {
                    // Clicking the selected one again lets go of it.
                    clicked = Some(if here { Selection::None } else { sel });
                }
                ui.label(
                    RichText::new(format!("{uses} part{}", if *uses == 1 { "" } else { "s" }))
                        .small()
                        .color(theme::p().muted),
                );
            });
        }

        if let Some(sel) = clicked {
            self.selection = sel;
            self.selected_texture = None;
            self.tex_browser = None;
        }

        // Meshes: folded away, one line each, for finding a specific part.
        ui.add_space(6.0);
        let lods = mdl.lods();
        let total = meshes.len();
        egui::CollapsingHeader::new(
            RichText::new(format!("Meshes ({total} across {} LOD)", lods.len())).strong(),
        )
        .id_salt("meshes")
        .default_open(false)
        .show(ui, |ui| {
            for lod in &lods {
                let range = |v: Option<f64>| v.map_or("?".into(), |v| v.to_string());
                let parts: Vec<_> = meshes.iter().filter(|r| r.lod == lod.index).collect();
                egui::CollapsingHeader::new(format!(
                    "LOD {}  {}–{} m  ·  {} parts",
                    lod.index,
                    range(lod.visible_from),
                    range(lod.visible_to),
                    parts.len()
                ))
                .id_salt(("lod", lod.index))
                .default_open(lods.len() == 1)
                .show(ui, |ui| {
                    theme::visible_rows(ui, "parts", parts.len(), |ui, i| {
                        let mesh = parts[i];
                        // The last node name is enough to tell parts apart; the
                        // full path is in the tooltip.
                        let node = mesh.node_path.rsplit('/').next().unwrap_or(&mesh.node_path);
                        let file = mesh.path.rsplit('/').next().unwrap_or(&mesh.path);
                        let used: Vec<&str> = mats
                            .iter()
                            .filter(|r| r.lod == lod.index && r.node_path == mesh.node_path)
                            .map(|r| r.path.as_str())
                            .collect();
                        ui.horizontal(|ui| {
                            let mut shown = !self.viewport.hidden.contains(&mesh.path);
                            let cb = ui
                                .checkbox(&mut shown, "")
                                .on_hover_text("Show this mesh in the preview. Right-click the name to show only this one.");
                            if cb.changed() {
                                if shown {
                                    self.viewport.hidden.remove(&mesh.path);
                                } else {
                                    self.viewport.hidden.insert(mesh.path.clone());
                                }
                            }
                            let sel = Selection::Mesh(mesh.path.clone());
                            let r = ui
                                .selectable_label(self.selection == sel, node)
                                .on_hover_text(format!(
                                    "{}\n{}\nMaterials: {}",
                                    mesh.node_path,
                                    mesh.path,
                                    used.join(", ")
                                ));
                            if r.clicked() {
                                self.selection = if self.selection == sel {
                                    Selection::None
                                } else {
                                    sel
                                };
                            }
                            theme::context_menu(&r, |ui| {
                                if theme::menu_item(ui, "Show only this", "").clicked() {
                                    self.viewport.hidden = meshes
                                        .iter()
                                        .map(|m| m.path.clone())
                                        .filter(|p| p != &mesh.path)
                                        .collect();
                                    ui.close();
                                }
                                if theme::menu_item(ui, "Show all", "").clicked() {
                                    self.viewport.hidden.clear();
                                    ui.close();
                                }
                            });
                            ui.label(RichText::new(file).small().color(theme::p().muted));
                        });
                    });
                });
            }
        });
    }

    /// The 3D preview fills the middle of the window.
    fn preview_panel(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            let all = ui.max_rect().expand(8.0);
            tour::mark(ui.ctx(), "preview", all);
            // Where the details panel opens.
            let mut right = all;
            right.min.x = right.max.x - (all.width() / 2.0).min(340.0);
            tour::mark(ui.ctx(), "details", right);
            let importing = self.fbx.as_ref().is_some_and(|w| w.shows);
            if self.model.is_none() && self.unit.is_none() && !importing {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.heading("Modular Creation Engine");
                    ui.label("Start a mod of your own with Ctrl+N.");
                    ui.label("Open a model with Ctrl+O, or repaint a vehicle with the Livery Wizard (Ctrl+L).");
                    ui.label("Press Ctrl+K to search every command.");
                });
                return;
            }
            let highlight = match &self.selection {
                Selection::None => Highlight::None,
                Selection::Mesh(p) => Highlight::Mesh(p.clone()),
                Selection::Material(p) => Highlight::Material(p.clone()),
            };
            let own = self.fbx.as_ref().is_some_and(|w| w.shows_new_model());
            self.viewport.plate = self.name_plate().filter(|_| !own);
            self.viewport.show(ui, &highlight);
            if let Some(n) = self.viewport.clicked_label.take() {
                if self.editable_model() {
                    self.open_places(place_window::Tab::Labels);
                    if let Some(w) = self.places.as_mut() {
                        w.choose_label(n);
                    }
                } else {
                    self.open_model_edit();
                    if let Some(w) = self.model_edit.as_mut() {
                        w.open_label(n);
                    }
                }
            }
        });
    }

    /// What the preview's name plate says about the open model or multiple unit.
    fn name_plate(&self) -> Option<NamePlate> {
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let name = |f: &Path| f.file_name().map(|n| n.to_string_lossy().into_owned());
        let (title, detail) = if let Some(m) = &self.model {
            let mdl = m.mdl.as_ref().ok()?;
            let unique = |paths: Vec<String>| {
                paths
                    .into_iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
            };
            let meshes = unique(mdl.mesh_refs().into_iter().map(|r| r.path).collect());
            let mats = unique(mdl.material_refs().into_iter().map(|r| r.path).collect());
            (
                name(&m.file)?,
                format!(
                    "{}, {}",
                    if meshes == 1 {
                        "1 mesh".to_string()
                    } else {
                        format!("{meshes} meshes")
                    },
                    count(mats, "material")
                ),
            )
        } else {
            (
                name(&self.unit.as_ref()?.file)?,
                "Multiple unit".to_string(),
            )
        };
        // Validate checks the whole mod, so the label says so.
        let result = self.report.as_ref().map(|r| {
            let c = theme::p();
            let (e, w) = (r.count(Severity::Error), r.count(Severity::Warning));
            if e > 0 {
                (format!("Mod: {}", count(e, "error")), c.err)
            } else if w > 0 {
                (format!("Mod: {}", count(w, "warning")), c.warn)
            } else {
                ("Mod: OK".to_string(), c.ok)
            }
        });
        Some(NamePlate {
            title,
            detail,
            result,
            validated: self.validated_at,
        })
    }

    /// Details of the mesh or material picked in the tree, on the right.
    fn details_panel(&mut self, ui: &mut egui::Ui) {
        // The Parts, Pan well and Materials panels take its place.
        let taken = self.wizard.is_some()
            || self.parts.is_some()
            || self.splice.is_some()
            || self.pan_well.is_some()
            || self.pantographs.is_some()
            || self.lights.is_some()
            || self.materials.is_some()
            || self.tilt.is_some()
            || self.places.is_some()
            || self.fbx.is_some();
        if self.selection == Selection::None || self.model.is_none() || taken {
            return;
        }
        egui::Panel::right("details")
            .resizable(true)
            .default_size(340.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
            let key = hash(&format!("{}{:?}", self.selection_key(), self.selected_texture));
            theme::change_sweep(ui, "details-sweep", key, ui.max_rect());
            let land = theme::landing(ui, "details", hash(&self.selection_key()));
            let Some(m) = &self.model else { return };
            let from = m.at.clone();
            let mut browser_event = BrowserEvent::None;
            let mut undo = false;
            let mut to_materials = None;
            egui::ScrollArea::vertical().id_salt("details-scroll").show(ui, |ui| {
            match self.selection.clone() {
                Selection::None => {}
                Selection::Mesh(p) => {
                    if self.detail_header(ui, "Detail · Mesh", &p) {
                        return;
                    }
                    land.line(ui, 1);
                    ui.monospace(&p);
                    ui.label(describe_path(&p));
                    ui.weak("Repaints only change materials and textures. To take this part off the model, or add others, press Parts… by the model's name.");
                }
                Selection::Material(p) => {
                    if self.detail_header(ui, "Detail · Material", &p) {
                        return;
                    }
                    land.line(ui, 1);
                    ui.monospace(&p);
                    ui.label(describe_path(&p));
                    let Some(from) = from else {
                        ui.weak("This model isn't in a mod or the base game, so its material can't be found.");
                        return;
                    };
                    let key = hash(&(&p, from.to_string(), self.ws_gen));
                    if self.material_detail.as_ref().map(|(k, _)| *k) != Some(key) {
                        self.material_detail = Some((key, material_detail(&self.ws, &p, &from)));
                    }
                    let Some((_, detail)) = &self.material_detail else { return };
                    let read_only = match detail {
                        MaterialDetail::Read { file, at, .. } => self.material_read_only(file, at),
                        _ => None,
                    };
                    match detail {
                        MaterialDetail::Read { kind, file, at, textures } => {
                            land.line(ui, 2);
                            ui.label(format!("Type: {kind}"));
                            if theme::button(ui, "Change type and settings…")
                                .on_hover_text("Open this material in the Materials panel, to change its type, textures and settings, or make a new one from it")
                                .clicked()
                            {
                                to_materials = Some(p.clone());
                            }
                            ui.weak("Click a texture to swap it for another file.");
                            ui.add_space(4.0);
                            let mut toggle = None;
                            egui::Grid::new("tex").num_columns(2).striped(true).show(ui, |ui| {
                                for (i, t) in textures.iter().enumerate() {
                                    land.line(ui, i + 3);
                                    let open = self
                                        .tex_browser
                                        .as_ref()
                                        .is_some_and(|b| b.is_for(file, &t.map, &t.sampler));
                                    let sel = open
                                        || (t.file.is_some() && self.selected_texture == t.file);
                                    let hover = format!(
                                        "{}\nClick to swap it for another file.",
                                        match (&t.file, &t.doubt) {
                                            (Some(f), _) => f.display().to_string(),
                                            (None, Some(why)) => format!("Can't be checked: {why}"),
                                            (None, None) => "Not found".into(),
                                        }
                                    );
                                    let a = ui
                                        .selectable_label(sel, friendly_map_name(&t.map))
                                        .on_hover_text(&hover);
                                    let col = if t.file.is_some() || t.doubt.is_some() { theme::p().muted } else { theme::p().err };
                                    let b = ui
                                        .add(
                                            egui::Label::new(RichText::new(&t.path).monospace().color(col))
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&hover);
                                    if a.clicked() || b.clicked() {
                                        toggle = Some(i);
                                    }
                                    ui.end_row();
                                }
                            });
                            if let Some(i) = toggle {
                                let t = &textures[i];
                                self.selected_texture = t.file.clone();
                                if self
                                    .tex_browser
                                    .as_ref()
                                    .is_some_and(|b| b.is_for(file, &t.map, &t.sampler))
                                {
                                    self.tex_browser = None;
                                } else {
                                    crashlog::action(format!("Texture browser: {} {}", file.display(), t.map));
                                    self.tex_browser = Some(TexBrowser::new(
                                        &self.ws,
                                        file.clone(),
                                        at.clone(),
                                        t.map.clone(),
                                        t.sampler.clone(),
                                        t.path.clone(),
                                        t.file.clone(),
                                        t.at.clone(),
                                        read_only.clone(),
                                    ));
                                }
                            }
                            if let Some((f, s)) = &self.last_swap {
                                if f == file {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(&s.message).small().color(theme::p().ok));
                                        if theme::button(ui, "Undo")
                                            .on_hover_text("Put the material back the way it was before this swap")
                                            .clicked()
                                        {
                                            undo = true;
                                        }
                                    });
                                }
                            }
                            let mut event = BrowserEvent::None;
                            if let Some(b) = self.tex_browser.as_mut().filter(|b| &b.mtl_file == file) {
                                ui.add_space(6.0);
                                let label = friendly_map_name(&b.map).to_string();
                                event = b.show(ui, &self.ws, &label);
                            }
                            browser_event = event;
                            if self.selected_texture.is_some() {
                                ui.weak("Ctrl+E opens the selected texture in the art app.");
                            }
                        }
                        MaterialDetail::Unreadable(e) => {
                            ui.colored_label(theme::p().err, format!("Can't read: {e}"));
                        }
                        MaterialDetail::Missing(f) => {
                            ui.colored_label(theme::p().err, format!("Not found: {}", f.display()));
                        }
                        MaterialDetail::Unknown(why) => {
                            ui.weak(format!("Can't look this up: {why}"));
                        }
                        MaterialDetail::BadPath => {}
                    }
                }
            }
            });
            match browser_event {
                BrowserEvent::None => {}
                BrowserEvent::Close => self.tex_browser = None,
                BrowserEvent::Use(f) => self.swap_texture(&f),
            }
            if undo {
                self.undo_swap();
            }
            if let Some(p) = to_materials {
                self.open_materials(Some(p));
            }
        });
    }

    /// Open the Decals panel for the open model.
    fn open_decals(&mut self) {
        if !self.editable_model() {
            self.status = if self.model.is_none() {
                "Open a model first to put decals on it.".into()
            } else {
                "Decals can only go on a model in your own mod. Copy this one first (Livery Wizard, Ctrl+L, or Copy to edit).".into()
            };
            return;
        }
        let Some(OpenModel {
            file, mdl: Ok(mdl), ..
        }) = &self.model
        else {
            return;
        };
        self.viewport.decal_tool = Some(DecalTool::new(
            self.ws.clone(),
            file,
            mdl.clone(),
            self.cfg.decal_sheets.clone(),
        ));
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_pantographs();
        self.materials = None;
        self.decals_gen = self.ws_gen;
    }

    fn decals_panel(&mut self, ui: &mut egui::Ui) {
        // Follow the open model: another one closes the panel, a changed one is re-read.
        let Some(mut tool) = self.viewport.decal_tool.take() else {
            return;
        };
        let Some(OpenModel {
            file, mdl: Ok(mdl), ..
        }) = &self.model
        else {
            return;
        };
        if tool.file() != file {
            return;
        }
        if self.decals_gen != self.ws_gen {
            self.decals_gen = self.ws_gen;
            tool.refresh(self.ws.clone(), mdl.clone());
        }
        let mut event = DecalEvent::None;
        egui::Panel::right("decals")
            .resizable(true)
            .default_size(320.0)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                crate::tool_icons::clear_of_scroll_bar(ui);
                egui::Panel::bottom("decals-foot")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                    .show_separator_line(false)
                    .show(ui, |ui| tool.foot(ui, &self.viewport.hidden));
                egui::ScrollArea::vertical()
                    .id_salt("decals-scroll")
                    .show(ui, |ui| event = tool.show(ui, &self.viewport.hidden));
            });
        if tool.sheets != self.cfg.decal_sheets {
            self.cfg.decal_sheets = tool.sheets.clone();
            self.save_config();
        }
        match event {
            DecalEvent::Close => return,
            DecalEvent::None => {}
            DecalEvent::Write(message, files) => {
                crashlog::action(format!("{message}: {} files", files.len()));
                match fileops::write_files(
                    message,
                    files,
                    &config::backup_dir(),
                    self.cfg.protected_dirs(),
                ) {
                    Ok(done) => {
                        self.status = done.message.clone();
                        self.last_file_op = Some(done);
                        self.reread_model();
                        tool.written();
                        if let Some(Ok(mdl)) = self.model.as_ref().map(|m| &m.mdl) {
                            tool.refresh(self.ws.clone(), mdl.clone());
                        }
                        self.validate();
                    }
                    Err(e) => tool.fail(format!("Couldn't save: {e}")),
                }
            }
        }
        self.viewport.decal_tool = Some(tool);
    }

    /// Read the open model again after an edit, keeping the camera and the rest
    /// of the window as they are.
    fn reread_model(&mut self) {
        if let Some(m) = &mut self.model {
            m.mdl = std::fs::read_to_string(&m.file)
                .map_err(|e| e.to_string())
                .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()));
        }
        self.material_detail = None;
        self.viewport.refresh();
    }

    /// The file a material path of the open model points at, if it's on disk.
    fn material_file(&self, p: &str) -> Option<PathBuf> {
        let at = self.model.as_ref()?.at.as_ref()?;
        let r = ResPath::parse(p).ok()?.resolve(&at.content_path, &at.scope);
        match self.ws.locate(&r) {
            Location::Found(f) => Some(f),
            _ => None,
        }
    }

    /// True when the open model is a loose file of an editable mod.
    fn editable_model(&self) -> bool {
        let Some(m) = &self.model else { return false };
        fileops::source_of(&self.ws, &m.file).is_ok()
            && !self
                .cfg
                .protected_dirs()
                .iter()
                .any(|d| m.file.starts_with(d))
            && !self.mod_root.as_deref().is_some_and(|r| self.is_hub_mod(r))
    }

    /// Open the copy/rename window for `file`.
    fn start_file_op(&mut self, op: Op, file: &Path) {
        if self
            .cfg
            .protected_dirs()
            .iter()
            .any(|d| file.starts_with(d))
            || self.mod_root.as_deref().is_some_and(|r| self.is_hub_mod(r))
        {
            self.status = "This mod is in the game or Mod Hub folder, which the editor never writes to. Copy it somewhere editable first.".into();
            return;
        }
        crashlog::action(format!("{op:?} window: {}", file.display()));
        let model = self.model.as_ref().map(|m| m.file.clone());
        match FileOpWindow::new(&self.ws, op, file, model) {
            Ok(w) => self.file_op = Some(w),
            Err(e) => self.status = format!("Can't do that: {e}."),
        }
    }

    fn file_op_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.file_op.as_mut() else {
            return;
        };
        match w.show(ctx, &self.ws) {
            FileOpEvent::None => {}
            FileOpEvent::Close => self.file_op = None,
            FileOpEvent::Apply(plan) => {
                crashlog::action(format!(
                    "{:?} {} -> {}",
                    plan.op, plan.from.content_path, plan.to.content_path
                ));
                match fileops::apply(&plan, &config::backup_dir(), self.cfg.protected_dirs()) {
                    Ok(done) => {
                        self.file_op = None;
                        self.status = done.message.clone();
                        self.last_file_op = Some(done);
                        self.after_file_change(Some(&plan));
                    }
                    Err(e) => self.status = format!("Couldn't do it: {e}"),
                }
            }
        }
    }

    /// Open the Mod details window for the mod in `root`.
    fn open_mod_details(&mut self, root: &Path) {
        if self.is_hub_mod(root)
            || tpf3_formats::write::is_protected(root, &self.cfg.protected_dirs())
        {
            self.status = "This mod is in the game or Mod Hub folder, which the editor never writes to. Copy it somewhere editable first.".into();
            return;
        }
        if self.mod_details.as_ref().is_some_and(|w| w.is_dirty()) {
            self.status = "Save or close the Mod details window that's open first.".into();
            return;
        }
        crashlog::action(format!("mod details: {}", root.display()));
        match ModDetailsWindow::new(root.to_path_buf(), &self.cfg.author) {
            Ok(w) => self.mod_details = Some(w),
            Err(e) => self.status = format!("Can't edit this mod's details: {e}"),
        }
    }

    fn mod_details_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.mod_details.as_mut() else {
            return;
        };
        match w.show(ctx, config::backup_dir(), self.cfg.protected_dirs()) {
            DetailsEvent::None => {}
            DetailsEvent::Close => self.mod_details = None,
            DetailsEvent::Saved(done) => {
                self.mod_details = None;
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                // The lists show the new name, and Validate checks it.
                self.refresh_workspace();
                if self.mod_root.is_some() {
                    self.validate();
                }
            }
        }
    }

    fn new_mod_window(&mut self, ctx: &egui::Context) {
        let unsaved = self.unsaved().map(|(_, what)| what);
        let Some(w) = self.new_mod.as_mut() else {
            return;
        };
        match w.show(ctx, &self.cfg, &self.ws, unsaved) {
            NewModEvent::None => {}
            NewModEvent::Close => self.new_mod = None,
            NewModEvent::Made(m) => {
                self.new_mod = None;
                if self.cfg.author.is_empty() {
                    self.cfg.author = m.author;
                }
                // Look for mods there from now on, so that it's listed and other
                // tools offer it.
                if let Some(parent) = m.root.parent() {
                    let known = crate::hub::quick_picks(&self.cfg);
                    if !known.iter().any(|(_, d)| d == parent) {
                        self.cfg.mods_dirs.push(parent.to_path_buf());
                    }
                }
                self.cfg.set_audience(&m.root, m.meant_for);
                self.save_config();
                self.open_path(&m.root);
                self.status = format!("Made the mod {}", m.root.display());
            }
        }
    }

    /// Why sound sets can't be saved in the open mod, if they can't.
    fn mod_locked(&self) -> Option<String> {
        match &self.mod_root {
            None => Some("Open one of your mods first; this is saved in it.".into()),
            Some(r)
                if self.is_hub_mod(r)
                    || tpf3_formats::write::is_protected(r, &self.cfg.protected_dirs()) =>
            {
                Some("This mod is in the game or Mod Hub folder, which the editor never writes to. Copy it somewhere editable first.".into())
            }
            Some(_) => None,
        }
    }

    /// The open model, as the Sound sets window sees it.
    fn sound_model(&self) -> Option<sound_sets::OpenModel> {
        let m = self.model.as_ref()?;
        let set = m
            .mdl
            .as_ref()
            .ok()?
            .table()
            .get_table("metadata")
            .and_then(|t| t.get_table("soundConfig")?.get_table("soundSet"))
            .and_then(|t| t.get_str("name"))
            .map(String::from);
        let locked = if !self.editable_model() {
            Some("The open model isn't in a mod of your own. Copy it into one first (Livery Wizard, Ctrl+L, or Copy to edit).")
        } else if self.model_edit.as_ref().is_some_and(|w| w.is_dirty()) {
            Some("Save or undo your changes in the Model details window first.")
        } else {
            None
        };
        let mut at = m.at.clone()?;
        // The open mod may also be known by its own id.
        if self.ws.is_current(&at.scope) {
            at.scope = Scope::Current;
        }
        Some(sound_sets::OpenModel {
            file: m.file.clone(),
            at,
            set,
            locked,
        })
    }

    /// Open the Sound sets window on `file`, or on what the open model uses.
    fn open_sound_sets(&mut self, file: Option<&Path>) {
        let model = self.sound_model();
        if self.sound_sets.is_none() {
            let w = SoundSetsWindow::new(self.ws.clone(), self.mod_locked(), model.as_ref());
            self.sound_sets = Some((w, self.ws_gen));
        }
        let at = file.and_then(|f| self.ws.resolve_file(f)).map(|mut at| {
            if self.ws.is_current(&at.scope) {
                at.scope = Scope::Current;
            }
            at
        });
        if let (Some((w, _)), Some(at)) = (self.sound_sets.as_mut(), at) {
            w.ask_for(at);
        }
    }

    /// Open the Staging areas window, on the mod in `root` if there is one.
    fn open_staging(&mut self, root: Option<&Path>) {
        match (self.staging.as_mut(), root) {
            (Some((w, _)), Some(r)) => w.show_mod(r),
            (Some(_), None) => {}
            (None, _) => {
                self.staging = Some((StagingWindow::new(&self.cfg, root), self.ws_gen));
            }
        }
    }

    fn open_bug_report(&mut self, about_crash: bool) {
        match self.bug_report.as_mut() {
            Some((r, open)) => {
                r.reopen(about_crash);
                *open = true;
            }
            None => {
                let app = bug_report::App {
                    name: "Modular Creation Engine",
                    version: env!("CARGO_PKG_VERSION"),
                    crashes: crashlog::default_dir(),
                    sent_by: "command: report_bug",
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
            ReportEvent::CrashReported(log) => {
                // The banner has done its work.
                self.crash_banner = None;
                self.cfg.last_seen_crash = Some(log);
                self.save_config();
            }
        }
    }

    fn changes_window(&mut self, ctx: &egui::Context) {
        let show = self
            .changes
            .show(ctx, "Changes by tool", &mut self.log, place_of);
        match show.as_deref() {
            None => {}
            Some(UPDATES) => self.updates.check_now(ctx),
            Some(DISCORD) => {
                self.settings_open = true;
                self.settings_tab = SettingsTab::Discord;
            }
            Some(TOUCH) => {
                self.settings_open = true;
                self.settings_tab = SettingsTab::Touch;
            }
            Some(tool) => {
                if let Some(c) = command_for(tool) {
                    self.run(c, ctx);
                }
            }
        }
    }

    /// What you're working on, for Discord.
    fn doing(&mut self) -> discord::Doing {
        let (plain, verb, file) = if self.wizard.is_some() {
            ("Making a livery", "", None)
        } else if let Some(u) = &self.unit {
            ("Editing a multiple unit", "Editing", Some(&u.file))
        } else if let Some(m) = &self.model {
            ("Editing a model", "Editing", Some(&m.file))
        } else if self.mod_root.is_some() {
            ("Working on a mod", "", None)
        } else {
            ("No model open", "", None)
        };
        let file = file
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        // Its name is in a file, so it's read once for each mod, and only if it's shown.
        if let Some(root) = self.mod_root.as_ref().filter(|_| self.cfg.discord.names) {
            if self.discord_mod.as_ref().map(|(r, _)| r) != Some(root) {
                let name = tpf3_formats::modio::display_name(root);
                self.discord_mod = Some((root.clone(), name));
            }
        } else {
            self.discord_mod = None;
        }
        discord::Doing {
            plain,
            verb,
            file,
            in_mod: self.discord_mod.as_ref().map(|(_, name)| name.clone()),
        }
    }

    /// Takes the New mark off tools that are open, whichever way they were opened.
    fn note_used(&mut self) {
        if self.settings_open && self.settings_tab == SettingsTab::Discord {
            self.log.used(DISCORD);
        }
        if self.settings_open && self.settings_tab == SettingsTab::Touch {
            self.log.used(TOUCH);
        }
        let parts = self.parts.is_some();
        let open = [
            (self.staging.is_some(), Cmd::StagingAreas),
            (self.sound_sets.is_some(), Cmd::SoundSets),
            (self.asset_menus.is_some(), Cmd::AssetMenus),
            (self.materials.is_some(), Cmd::Materials),
            (parts, Cmd::Parts),
            (self.splice.is_some(), Cmd::Splice),
            (self.pan_well.is_some(), Cmd::PanWell),
            (self.tilt.is_some(), Cmd::Tilt),
            (self.places.is_some(), Cmd::Places),
            (self.fbx.is_some(), Cmd::ImportFbx),
            (self.port.is_some(), Cmd::PortMod),
            (self.pantographs.is_some(), Cmd::Pantographs),
            (self.lights.is_some(), Cmd::Lights),
            (self.viewport.decal_tool.is_some(), Cmd::Decals),
            (self.model_edit.is_some(), Cmd::ModelDetails),
            (self.mod_details.is_some(), Cmd::ModDetails),
            (self.new_mod.is_some(), Cmd::NewMod),
            (self.wizard.is_some(), Cmd::LiveryWizard),
            (self.hub.is_some(), Cmd::ModHub),
            (self.file_op.is_some(), Cmd::CopyFile),
            (
                self.bug_report.as_ref().is_some_and(|(_, open)| *open),
                Cmd::ReportBug,
            ),
        ];
        for (_, cmd) in open.iter().filter(|(open, _)| *open) {
            self.log.used(cmd.tool());
        }
        if std::mem::take(&mut self.viewport.labels_used) {
            self.log.used(LABELS);
        }
        self.viewport.labels_news = changelog::ui::news(&self.log, LABELS);
    }

    /// What in the open mod isn't in its files yet.
    fn unsaved(&self) -> Option<(PathBuf, &'static str)> {
        let root = self.mod_root.clone()?;
        let what = if self.model_edit.as_ref().is_some_and(|w| w.is_dirty()) {
            "The Model details window"
        } else if self.materials.as_ref().is_some_and(|w| w.is_dirty()) {
            "The Materials panel"
        } else if self.mod_details.as_ref().is_some_and(|w| w.is_dirty()) {
            "The Mod details window"
        } else if self.asset_menus.as_ref().is_some_and(|(w, _)| w.is_dirty()) {
            "The Asset menus window"
        } else if self.unit.as_ref().is_some_and(|u| u.is_dirty()) {
            "The open multiple unit"
        } else {
            return None;
        };
        Some((root, what))
    }

    fn staging_window(&mut self, ctx: &egui::Context) {
        let Some((mut w, seen)) = self.staging.take() else {
            return;
        };
        if seen != self.ws_gen {
            w.refresh(&self.cfg);
        }
        let mut seen = self.ws_gen;
        let unsaved = self.unsaved();
        match w.show(ctx, &self.cfg, unsaved.as_ref()) {
            StagingEvent::None => {}
            StagingEvent::Close => return,
            StagingEvent::SetMine(d) => {
                self.cfg.staging_dir = Some(d);
                self.save_config();
                self.refresh_workspace();
            }
            StagingEvent::SetGame(d) => {
                self.cfg.game_staging_dir = Some(d);
                self.save_config();
                self.refresh_workspace();
            }
            StagingEvent::Open(root) => self.open_path(&root),
            StagingEvent::Changed(roots, text) => {
                self.status = text;
                if self.mod_root.as_ref().is_some_and(|r| roots.contains(r)) {
                    // Loads the model again, unless that would lose changes to it.
                    if unsaved.is_none() {
                        self.after_file_change(None);
                    }
                } else {
                    self.refresh_workspace();
                }
                // The window compares again by itself.
                seen = self.ws_gen;
            }
        }
        self.staging = Some((w, seen));
    }

    /// Open the Port a mod window, on `from` if there is one.
    fn open_port(&mut self, ctx: &egui::Context, from: Option<&Path>) {
        let w = self.port.get_or_insert_with(PortWindow::default);
        if let Some(f) = from {
            w.read(ctx, f, &self.cfg);
        }
    }

    fn port_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.port.take() else {
            return;
        };
        let unsaved = self.unsaved();
        // Opening another model would lose the changes to this one.
        let open = |app: &mut App, file: &Path| match &unsaved {
            Some((_, what)) => {
                app.status = format!("{what} has unsaved changes, so it stays open.");
                false
            }
            None => {
                app.open_path(file);
                true
            }
        };
        match w.show(ctx, &self.cfg) {
            PortEvent::None => {}
            PortEvent::Close => return,
            PortEvent::Ported(first) => {
                if let Some(root) = tpf3_formats::scene::mod_root_of(&first) {
                    let a = w.meant_for.unwrap_or(self.cfg.meant_for_new);
                    self.cfg.set_audience(&root, a);
                    self.save_config();
                }
                open(self, &first);
            }
            PortEvent::Fix(first, tool) => {
                let there = self.mod_root.as_ref().is_some_and(|r| first.starts_with(r));
                if (there && self.model.is_some()) || open(self, &first) {
                    self.run(tool, ctx);
                }
            }
        }
        self.port = Some(w);
    }

    fn open_asset_menus(&mut self) {
        if self.asset_menus.is_none() {
            let w = AssetMenusWindow::new(self.ws.clone(), self.mod_locked());
            self.asset_menus = Some((w, self.ws_gen));
        }
    }

    fn asset_menus_window(&mut self, ctx: &egui::Context) {
        let Some((mut w, seen)) = self.asset_menus.take() else {
            return;
        };
        if seen != self.ws_gen {
            w.refresh(self.ws.clone(), self.mod_locked());
        }
        let file = self.model.as_ref().map(|m| m.file.clone());
        let around = asset_menus::Around {
            model: self
                .model
                .as_ref()
                .and_then(|m| m.at.clone())
                .map(|mut at| {
                    // The open mod may also be known by its own id.
                    if self.ws.is_current(&at.scope) {
                        at.scope = Scope::Current;
                    }
                    at
                }),
            busy: file
                .clone()
                .filter(|_| self.model_edit.as_ref().is_some_and(|w| w.is_dirty())),
        };
        match w.show(ctx, &around) {
            MenuEvent::None => {}
            MenuEvent::Close => return,
            MenuEvent::Write(x) => {
                crashlog::action(format!("{}: {} files", x.message, x.files.len()));
                let model = x.files.iter().any(|(p, _)| Some(p) == file.as_ref());
                match fileops::write_files(
                    x.message,
                    x.files,
                    &config::backup_dir(),
                    self.cfg.protected_dirs(),
                ) {
                    Ok(done) => {
                        self.status = done.message.clone();
                        self.last_file_op = Some(done);
                        if model {
                            self.after_file_change(None);
                        }
                        self.validate();
                        w.written(self.ws.clone(), self.mod_locked(), x.show);
                    }
                    Err(e) => w.fail(format!("Couldn't save: {e}")),
                }
            }
        }
        self.asset_menus = Some((w, self.ws_gen));
    }

    fn sound_sets_window(&mut self, ctx: &egui::Context) {
        let Some((mut w, seen)) = self.sound_sets.take() else {
            return;
        };
        if seen != self.ws_gen {
            w.refresh(self.ws.clone(), self.mod_locked());
        }
        let model = self.sound_model();
        match w.show(ctx, model.as_ref()) {
            SoundEvent::None => {}
            SoundEvent::Close => return,
            SoundEvent::Write(mut x) => {
                let notes = needs::add_to(&self.ws, &mut x.files);
                crashlog::action(format!("{}: {} files", x.message, x.files.len()));
                match fileops::write_files(
                    x.message,
                    x.files,
                    &config::backup_dir(),
                    self.cfg.protected_dirs(),
                ) {
                    Ok(done) => {
                        self.status = [vec![done.message.clone()], notes].concat().join(". ");
                        self.last_file_op = Some(done);
                        if x.model {
                            self.after_file_change(None);
                        }
                        self.validate();
                        if let Some(at) = x.show {
                            w.written(self.ws.clone(), self.mod_locked(), at);
                        }
                    }
                    Err(e) => w.fail(format!("Couldn't save: {e}")),
                }
            }
        }
        self.sound_sets = Some((w, self.ws_gen));
    }

    fn open_pan_well(&mut self) {
        // A train set opened earlier stays in memory, so only the lack of an open
        // model says that the set is what's on screen.
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle you want from it, then cut a recess into its roof.".into()
            } else {
                "Open a vehicle model first, then cut a recess into its roof.".into()
            };
            return;
        };
        let Ok(mdl) = &m.mdl else {
            self.status = "This model can't be read, so its roof can't be cut.".into();
            return;
        };
        if !self.editable_model() {
            self.status = "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Livery Wizard or Copy to edit), then cut the copy.".into();
            return;
        }
        crashlog::action(format!("pan well window: {}", m.file.display()));
        self.pan_well = Some(PanWellWindow::new(&self.ws, m.file.clone(), mdl));
        // They all take the same place, and most the same clicks.
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_parts();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
    }

    fn close_pan_well(&mut self) {
        self.pan_well = None;
        self.viewport.set_well_preview(None);
        self.viewport.well = None;
        self.viewport.well_input = None;
    }

    fn pan_well_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.pan_well.as_mut() else {
            return;
        };
        let mdl = self
            .model
            .as_ref()
            .filter(|m| m.file == w.file)
            .and_then(|m| m.mdl.as_ref().ok());
        let Some(mdl) = mdl else {
            self.close_pan_well();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            WellEvent::None => {}
            WellEvent::Close => self.close_pan_well(),
            WellEvent::Saved(done, panto) => {
                self.close_pan_well();
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                self.validate();
                if let Some((floor, parent)) = panto {
                    self.open_parts(parts_window::Tab::Pantograph);
                    if let Some(w) = &mut self.parts {
                        w.stand_on(floor, parent);
                    }
                }
            }
        }
    }

    /// A tool with a panel on the right is open, other than the Livery Wizard.
    fn other_tool_open(&self) -> bool {
        self.parts.is_some()
            || self.splice.is_some()
            || self.pan_well.is_some()
            || self.pantographs.is_some()
            || self.materials.is_some()
            || self.tilt.is_some()
            || self.places.is_some()
            || self.lights.is_some()
            || self.fbx.is_some()
            || self.viewport.decal_tool.is_some()
    }

    fn open_wizard(&mut self) {
        if self.wizard.is_some() {
            return;
        }
        if self.materials.as_ref().is_some_and(|w| w.is_dirty()) {
            self.status = "Save or close the Materials panel first.".into();
            return;
        }
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
        // Also a mod that is still empty, with no model open.
        let own = self.mod_root.as_deref();
        let own = own.filter(|_| self.mod_locked().is_none());
        self.wizard = Some(Wizard::new(&self.cfg, own));
    }

    fn wizard_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.wizard.as_mut() else {
            return;
        };
        let model = self.model.as_ref().and_then(|m| m.at.as_ref());
        match w.show(ui, &self.ws, &self.cfg, model) {
            WizardEvent::None => {}
            WizardEvent::Close => self.wizard = None,
            WizardEvent::Open(f) => self.open_path(&f),
            WizardEvent::Written(w) => {
                self.wizard = None;
                if self.cfg.author.is_empty() && !w.author.is_empty() {
                    self.cfg.author = w.author.clone();
                    self.save_config();
                }
                if let Some(a) = w.meant_for {
                    self.cfg.set_audience(&w.mod_root, a);
                    self.save_config();
                }
                self.open_path(&w.model);
                self.status = format!("Livery written to {}", w.mod_root.display());
                for n in &w.notes {
                    self.status += &format!(". {}", n.trim_end_matches('.'));
                }
                self.selected_texture = w.to_paint.first().cloned();
                if w.open_art_app && !w.to_paint.is_empty() {
                    self.start_art_app(&w.to_paint);
                }
            }
        }
    }

    fn open_tilt(&mut self) {
        // As for the Recess Cutter, a train set opened earlier stays in memory.
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle you want from it, then make it tilt."
                    .into()
            } else {
                "Open a train first, then make it tilt.".into()
            };
            return;
        };
        let Ok(mdl) = &m.mdl else {
            self.status = "This model can't be read, so it can't be made to tilt.".into();
            return;
        };
        if !self.editable_model() {
            self.status = "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Livery Wizard or Copy to edit), then make the copy tilt.".into();
            return;
        }
        crashlog::action(format!("tilt panel: {}", m.file.display()));
        self.tilt = Some(TiltWindow::new(&self.ws, m.file.clone(), mdl));
        self.close_places();
        self.close_fbx();
        self.close_parts();
        self.close_pan_well();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
    }

    /// Open the Import FBX panel, on `file` if there is one.
    fn open_fbx(&mut self, ctx: &egui::Context, file: Option<&Path>) {
        if self.fbx.is_none() {
            self.close_parts();
            self.close_pan_well();
            self.close_tilt();
            self.close_places();
            self.close_pantographs();
            self.materials = None;
            self.viewport.decal_tool = None;
        }
        let w = self.fbx.get_or_insert_with(FbxWindow::new);
        if let Some(f) = file {
            w.open(ctx, &self.ws, f);
        }
    }

    fn close_fbx(&mut self) {
        let Some(w) = self.fbx.take().filter(|w| w.shows) else {
            return;
        };
        drop(w);
        // Back from the preview to what's open.
        match &self.model {
            Some(m) => self.viewport.set_model(
                self.ws.clone(),
                m.file.clone(),
                m.mdl.as_ref().ok().cloned(),
            ),
            None if self.unit.is_some() => self.show_unit(false),
            None => self.viewport.clear(),
        }
    }

    fn fbx_panel(&mut self, ui: &mut egui::Ui) {
        if self.fbx.is_none() {
            return;
        }
        let protected = self.cfg.protected_dirs();
        let has_mod = self.mod_root.as_deref().is_some_and(|r| {
            r.join("mod.json").is_file()
                && !self.is_hub_mod(r)
                && !protected.iter().any(|d| r.starts_with(d))
        });
        let host = match &self.model {
            Some(OpenModel {
                file,
                at: Some(at),
                mdl: Ok(mdl),
            }) if self.editable_model() => Some(Host { file, at, mdl }),
            _ => None,
        };
        let around = Around {
            ws: &self.ws,
            has_mod,
            gen: self.ws_gen,
            host,
            author: &self.cfg.author,
            meant_for: self.cfg.meant_for_new,
            mods_dir: crate::wizard::mod_parents(&self.cfg)
                .into_iter()
                .next()
                .map(|(_, d)| d),
            protected,
            backup: config::backup_dir(),
        };
        let Some(w) = self.fbx.as_mut() else { return };
        match w.show(ui, &around, &mut self.viewport) {
            FbxEvent::None => {}
            FbxEvent::Close => self.close_fbx(),
            FbxEvent::NewMod(root) => {
                let a = w.meant_for.unwrap_or(self.cfg.meant_for_new);
                self.cfg.set_audience(&root, a);
                self.save_config();
                self.open_path(&root);
                self.status = format!("Made the mod {}", root.display());
            }
            FbxEvent::Saved(done, file) => {
                crashlog::action(format!("import fbx: {}", done.message));
                self.fbx = None;
                self.model_edit = None;
                self.mod_models = None;
                self.open_path(&file);
                self.status = done.message.clone();
                self.last_file_op = Some(done);
            }
        }
    }

    /// Open the Labels and seats panel.
    fn open_places(&mut self, tab: place_window::Tab) {
        if let Some(w) = &mut self.places {
            w.go_to(tab);
            return;
        }
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle you want from it, then place its labels and seats.".into()
            } else {
                "Open a vehicle model first, then place its labels and seats.".into()
            };
            return;
        };
        let Ok(mdl) = &m.mdl else {
            self.status =
                "This model can't be read, so its labels and seats can't be changed.".into();
            return;
        };
        if !self.editable_model() {
            self.status = "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Livery Wizard or Copy to edit), then change the copy.".into();
            return;
        }
        crashlog::action(format!("labels and seats: {}", m.file.display()));
        let kept = self.places_kept.take();
        let kept = kept.filter(|w| w.file == m.file && w.is_of(mdl));
        if kept.is_some() {
            self.status = "Your changes from before are still here, not saved yet.".into();
        }
        let mut w = kept.unwrap_or_else(|| PlaceWindow::new(m.file.clone(), mdl, tab));
        w.go_to(tab);
        // These take the same place and the same clicks.
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_fbx();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
        self.places = Some(w);
    }

    fn close_places(&mut self) {
        let Some(mut w) = self.places.take() else {
            return;
        };
        w.leave(&mut self.viewport);
        if w.is_changed() {
            self.status = "Labels and seats: your changes aren't saved yet. Open it again to go on with them.".into();
            self.places_kept = Some(w);
        }
    }

    fn places_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.places.as_mut() else {
            return;
        };
        let mdl = self
            .model
            .as_ref()
            .filter(|m| m.file == w.file)
            .and_then(|m| m.mdl.as_ref().ok());
        let Some(mdl) = mdl else {
            self.close_places();
            return;
        };
        match w.show(
            ui,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            PlaceEvent::None => {}
            PlaceEvent::Close => self.close_places(),
            PlaceEvent::Saved(done) => {
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                self.validate();
                // Its numbers are out of date.
                self.model_edit = None;
            }
        }
    }

    fn close_tilt(&mut self) {
        if self.tilt.take().is_some() {
            self.viewport.set_extras(&[]);
        }
        self.viewport.lean = None;
    }

    fn tilt_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.tilt.as_mut() else {
            return;
        };
        let mdl = self
            .model
            .as_ref()
            .filter(|m| m.file == w.file)
            .and_then(|m| m.mdl.as_ref().ok());
        let Some(mdl) = mdl else {
            self.close_tilt();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            TiltEvent::None => {}
            TiltEvent::Close => self.close_tilt(),
            TiltEvent::Saved(done) => {
                crashlog::action(format!("tilt: {}", done.message));
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                self.validate();
                // Its node numbers are out of date.
                self.model_edit = None;
            }
        }
    }

    /// Open the Pantographs panel, on the one made of the parts named `choose` if any.
    fn open_pantographs(&mut self, choose: Vec<String>) {
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle with the pantograph from it first."
                    .into()
            } else {
                "Open a vehicle model first.".into()
            };
            return;
        };
        let (Ok(mdl), Some(at)) = (&m.mdl, &m.at) else {
            self.status = "This model can't be read, so its pantograph can't be changed.".into();
            return;
        };
        if !self.editable_model() {
            self.status = "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Livery Wizard or Copy to edit), then change the copy.".into();
            return;
        }
        crashlog::action(format!("pantographs window: {}", m.file.display()));
        let w = PantographWindow::new(&self.ws, m.file.clone(), at.clone(), mdl, choose);
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_lights();
        self.close_places();
        self.close_fbx();
        self.materials = None;
        self.viewport.decal_tool = None;
        self.pantographs = Some(w);
    }

    /// Open the Lights panel.
    fn open_lights(&mut self) {
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle you want from it, then change its lights.".into()
            } else {
                "Open a model first, then change its lights.".into()
            };
            return;
        };
        let (Ok(mdl), Some(at)) = (&m.mdl, &m.at) else {
            self.status =
                "This model can't be read, or isn't in a mod, so its lights can't be changed."
                    .into();
            return;
        };
        if !self.editable_model() {
            self.status = "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Copy to edit), then change the copy.".into();
            return;
        }
        crashlog::action(format!("lights panel: {}", m.file.display()));
        let w = LightsWindow::new(&self.ws, m.file.clone(), at.clone(), mdl);
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
        self.lights = Some(w);
    }

    fn close_lights(&mut self) {
        if self.lights.take().is_some() {
            self.viewport.set_lights(None);
            self.viewport.set_extras(&[]);
            self.viewport.splice = None;
            self.viewport.splice_input = None;
            self.viewport.picking = false;
            self.viewport.picked = None;
        }
    }

    fn lights_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.lights.as_mut() else {
            return;
        };
        let mdl = self
            .model
            .as_ref()
            .filter(|m| m.file == w.file)
            .and_then(|m| m.mdl.as_ref().ok());
        let Some(mdl) = mdl else {
            self.close_lights();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            LightEvent::None => {}
            LightEvent::Close => self.close_lights(),
            LightEvent::Saved(done) => {
                crashlog::action(format!("lights: {}", done.message));
                self.viewport.set_lights(None);
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                // Its node numbers are out of date.
                self.model_edit = None;
                self.validate();
            }
        }
    }

    fn close_pantographs(&mut self) {
        // Whatever closes that panel is about to take this one's place too.
        self.close_lights();
        if self.pantographs.take().is_some() {
            self.viewport.set_well_preview(None);
            self.viewport.set_extras(&[]);
            self.viewport.picking = false;
            self.viewport.picked = None;
        }
    }

    fn pantograph_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.pantographs.as_mut() else {
            return;
        };
        let mdl = self
            .model
            .as_ref()
            .filter(|m| m.file == w.file)
            .and_then(|m| m.mdl.as_ref().ok());
        let Some(mdl) = mdl else {
            self.close_pantographs();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            PantoEvent::None => {}
            PantoEvent::Close => self.close_pantographs(),
            PantoEvent::Add => self.open_parts(parts_window::Tab::Pantograph),
            PantoEvent::Written(done) => {
                self.viewport.set_well_preview(None);
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                self.model_edit = None;
                self.validate();
            }
        }
    }

    fn open_parts(&mut self, tab: parts_window::Tab) {
        let Some(m) = &self.model else {
            self.status = "Open a model first to change its parts.".into();
            return;
        };
        if !self.editable_model() {
            self.status = "Parts can only be changed in a mod of your own. Copy this one somewhere editable first (Copy to edit, or the Livery Wizard).".into();
            return;
        }
        if let (Ok(mdl), Some(at)) = (&m.mdl, &m.at) {
            crashlog::action(format!("parts window: {}", m.file.display()));
            let w = PartsWindow::new(&self.ws, &m.file, at.clone(), mdl, tab);
            // Both take the same place and the same clicks.
            self.close_splice();
            self.parts = Some(w);
            self.viewport.decal_tool = None;
            self.close_pan_well();
            self.close_tilt();
            self.close_places();
            self.close_fbx();
            self.close_pantographs();
            self.materials = None;
        }
    }

    /// Open the Model Splicer. Copying works on any model; the rest needs one of
    /// the user's own.
    fn open_splice(&mut self, tab: splice_window::Tab) {
        let Some(m) = &self.model else {
            self.status = if self.unit.is_some() {
                "A whole train set is open. Open the vehicle you want from it, then cut or copy a piece of it.".into()
            } else {
                "Open a model first, then cut or copy a piece of it.".into()
            };
            return;
        };
        let (Ok(mdl), Some(at)) = (&m.mdl, &m.at) else {
            self.status = "This model can't be read, or isn't in a mod, so it can't be cut.".into();
            return;
        };
        crashlog::action(format!("splicer: {}", m.file.display()));
        let w = SpliceWindow::new(
            &self.ws,
            m.file.clone(),
            at.clone(),
            mdl,
            tab,
            self.editable_model(),
        );
        // These take the same place and the same clicks.
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_pantographs();
        self.materials = None;
        self.viewport.decal_tool = None;
        self.splice = Some(w);
    }

    fn close_splice(&mut self) {
        if self.splice.take().is_some() {
            self.viewport.set_well_preview(None);
            self.viewport.set_extras(&[]);
            self.viewport.splice = None;
            self.viewport.splice_input = None;
            self.viewport.picking = false;
            self.viewport.picked = None;
        }
    }

    fn splice_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = &self.splice else { return };
        // Another model was opened: what's in the clipboard may be meant for it.
        if self.model.as_ref().is_some_and(|m| m.file != w.file) {
            let tab = w.tab;
            self.close_splice();
            self.open_splice(tab);
        }
        let mdl = self.model.as_ref().and_then(|m| m.mdl.as_ref().ok());
        let (Some(w), Some(mdl)) = (self.splice.as_mut(), mdl) else {
            self.close_splice();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            SpliceEvent::None => {}
            SpliceEvent::Close => self.close_splice(),
            SpliceEvent::Written(done) => {
                crashlog::action(format!("splicer: {}", done.message));
                self.viewport.set_well_preview(None);
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                // Its node numbers are out of date.
                self.model_edit = None;
                self.validate();
            }
        }
    }

    fn close_parts(&mut self) {
        // Whatever closes the Parts panel is about to take the splicer's place too.
        self.close_splice();
        self.parts = None;
        self.viewport.picking = false;
        self.viewport.picked = None;
        self.viewport.set_extras(&[]);
    }

    fn parts_panel(&mut self, ui: &mut egui::Ui) {
        // The preview follows edits made elsewhere (a text editor); picks need the
        // same text here.
        if self.parts.is_some() && self.parts_loads != self.viewport.loads {
            self.parts_loads = self.viewport.loads;
            let stale = self.model.as_ref().is_some_and(|m| {
                let on_disk = std::fs::read_to_string(&m.file).ok();
                matches!(&m.mdl, Ok(mdl) if on_disk.is_some_and(|t| t != mdl.file.src))
            });
            if stale {
                self.reload_model();
            }
        }
        let Some(w) = self.parts.as_mut() else {
            return;
        };
        let Some(OpenModel { mdl: Ok(mdl), .. }) = self.model.as_ref().filter(|m| m.file == w.file)
        else {
            self.close_parts();
            return;
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            &mut self.viewport,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            PartsEvent::None => {}
            PartsEvent::Close => self.close_parts(),
            PartsEvent::Written(done) => {
                crashlog::action(format!("parts: {}", done.message));
                let fit = w.fits_next();
                let before = node_names(mdl);
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                // Its node numbers are out of date.
                self.model_edit = None;
                if fit {
                    let now = self.model.as_ref().and_then(|m| m.mdl.as_ref().ok());
                    let mut new = now.map(node_names).unwrap_or_default();
                    new.retain(|n| !before.contains(n));
                    self.open_pantographs(new);
                }
            }
        }
    }

    /// Open the Materials panel on `pick` (a material as the model names it), or on
    /// the one selected.
    fn open_materials(&mut self, pick: Option<String>) {
        let Some(m) = &self.model else {
            self.status = "Open a model first to change its materials.".into();
            return;
        };
        if self
            .materials
            .as_ref()
            .is_some_and(|w| w.file == m.file && w.is_dirty())
        {
            return;
        }
        if !self.editable_model() {
            self.status = "Materials can only be changed in a mod of your own. Copy this one somewhere editable first (Copy to edit, or the Livery Wizard).".into();
            return;
        }
        let (Ok(mdl), Some(at)) = (&m.mdl, &m.at) else {
            self.status = "This model can't be read, so its materials can't be changed.".into();
            return;
        };
        crashlog::action(format!("materials panel: {}", m.file.display()));
        let pick = pick.or_else(|| match &self.selection {
            Selection::Material(p) => Some(p.clone()),
            _ => None,
        });
        self.materials = Some(MaterialWindow::new(
            &self.ws,
            &m.file,
            at.clone(),
            mdl,
            pick,
            &self.cfg.protected_dirs(),
        ));
        self.tex_browser = None;
        self.viewport.decal_tool = None;
        self.close_parts();
        self.close_pan_well();
        self.close_tilt();
        self.close_places();
        self.close_fbx();
        self.close_pantographs();
    }

    /// Read the Materials panel's material again after Undo changed the files, so that
    /// it doesn't show what was undone. Unsaved changes in it are kept.
    fn reread_materials(&mut self) {
        let Some(w) = self.materials.take_if(|w| !w.is_dirty()) else {
            return;
        };
        let Some(OpenModel { mdl: Ok(mdl), .. }) = self.model.as_ref() else {
            return;
        };
        // A material made just now is gone from the model, so show its first one.
        let pick = mdl
            .material_refs()
            .into_iter()
            .map(|r| r.path)
            .find(|p| w.picked() == Some(p));
        self.open_materials(pick);
    }

    fn materials_panel(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.materials.as_mut() else {
            return;
        };
        let Some(OpenModel { mdl: Ok(mdl), .. }) = self.model.as_ref().filter(|m| m.file == w.file)
        else {
            self.materials = None;
            return;
        };
        let selected = match &self.selection {
            Selection::Material(p) => Some(p.as_str()),
            _ => None,
        };
        match w.show(
            ui,
            &self.ws,
            mdl,
            selected,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            MaterialEvent::None => {}
            MaterialEvent::Close => self.materials = None,
            MaterialEvent::Picked(p) => self.selection = Selection::Material(p),
            MaterialEvent::Saved(done, select) => {
                let view = w.view();
                self.materials = None;
                self.status = done.message.clone();
                self.last_file_op = Some(done);
                self.after_file_change(None);
                // Carry on with the same material, read again from disk.
                if let Some(p) = select {
                    self.selection = Selection::Material(p.clone());
                    self.open_materials(Some(p));
                    if let Some(w) = self.materials.as_mut() {
                        w.set_view(view);
                    }
                }
                self.validate();
            }
        }
    }

    /// Open the Edit model window on the open model, or only to look if it can't be
    /// changed.
    fn open_model_edit(&mut self) {
        let Some(m) = &self.model else {
            self.status = "Open a model first to edit its details.".into();
            return;
        };
        let Ok(mdl) = &m.mdl else {
            self.status = "This model can't be read, so its details can't be edited.".into();
            return;
        };
        if self
            .model_edit
            .as_ref()
            .is_some_and(|w| w.file == m.file && w.is_dirty())
        {
            return;
        }
        let read_only = (!self.editable_model()).then(|| {
            "this model is in the game, the Mod Hub or a packed mod, which the editor never changes. Copy it into your own mod to edit it.".to_string()
        });
        self.model_edit = Some(ModelEditWindow::new(&m.file, m.at.clone(), mdl, read_only));
    }

    fn model_edit_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.model_edit.as_mut() else {
            return;
        };
        let Some(m) = self.model.as_ref().filter(|m| m.file == w.file) else {
            self.model_edit = None;
            return;
        };
        let Ok(mdl) = &m.mdl else {
            self.model_edit = None;
            return;
        };
        match w.show(
            ctx,
            &self.ws,
            mdl,
            self.cfg.protected_dirs(),
            config::backup_dir(),
        ) {
            EditEvent::None => {}
            EditEvent::Close => self.model_edit = None,
            ev @ (EditEvent::Written(_) | EditEvent::Saved(_)) => {
                match ev {
                    EditEvent::Written(status) => self.status = status,
                    EditEvent::Saved(done) => {
                        self.status = done.message.clone();
                        self.last_file_op = Some(done);
                    }
                    _ => {}
                }
                self.after_file_change(None);
                if let (Some(w), Some(Ok(mdl))) = (
                    self.model_edit.as_mut(),
                    self.model.as_ref().map(|m| &m.mdl),
                ) {
                    w.refresh(mdl);
                }
                self.validate();
            }
        }
    }

    /// Pick up files changed by a copy, rename or undo: the models list, the open
    /// model (following it if it was renamed or copied) and the selected material.
    fn after_file_change(&mut self, plan: Option<&fileops::Plan>) {
        let status = self.status.clone();
        self.mod_models = None;
        self.material_detail = None;
        self.tex_browser = None;
        self.last_swap = None;
        let open = self.model.as_ref().map(|m| m.file.clone());
        let selected = match &self.selection {
            Selection::Material(p) => self.material_file(p),
            _ => None,
        };
        let is_mdl = plan.is_some_and(|p| p.to.content_path.to_ascii_lowercase().ends_with(".mdl"));
        let next = match (plan, &open) {
            // A model copy opens the copy; a renamed model is followed.
            (Some(p), _) if is_mdl && (p.op == Op::Copy || open.as_ref() == Some(&p.from_file)) => {
                Some(p.to_file.clone())
            }
            (_, Some(f)) if f.is_file() => Some(f.clone()),
            _ => None,
        };
        match &next {
            Some(f) => self.open_path(f),
            None => {
                self.model = None;
                self.viewport.clear();
                self.view = PanelView::Models;
                self.refresh_workspace();
                self.validate();
            }
        }
        // Select the material again, under its new name if it has one.
        let want = match (plan, selected) {
            (Some(p), Some(s)) if s == p.from_file && !is_mdl => {
                let moved =
                    p.op == Op::Rename || p.edits.iter().any(|e| Some(&e.file) == next.as_ref());
                Some(if moved { p.to_file.clone() } else { s })
            }
            (_, s) => s,
        };
        if let (Some(want), Some(Ok(mdl))) = (want, self.model.as_ref().map(|m| &m.mdl)) {
            let refs: Vec<String> = mdl.material_refs().into_iter().map(|r| r.path).collect();
            if let Some(p) = refs
                .into_iter()
                .find(|p| self.material_file(p).as_ref() == Some(&want))
            {
                self.selection = Selection::Material(p);
            }
        }
        self.status = status;
    }

    fn undo_file_op(&mut self) {
        let Some(done) = self.last_file_op.take() else {
            return;
        };
        match fileops::undo(&done, &config::backup_dir(), self.cfg.protected_dirs()) {
            Ok(_) => {
                self.status = format!("Undone: {}", done.message);
                self.after_file_change(None);
                self.reread_materials();
                self.status = format!("Undone: {}", done.message);
            }
            Err(e) => self.status = format!("Couldn't undo: {e}"),
        }
    }

    /// Why icons can't be written beside the model at `file`, if they can't.
    fn icons_read_only(&self, file: &Path) -> Option<String> {
        let protected = self
            .cfg
            .protected_dirs()
            .iter()
            .any(|d| file.starts_with(d))
            || file.starts_with(tpf3_formats::archive::cache_dir())
            || self.mod_root.as_deref().is_some_and(|r| self.is_hub_mod(r));
        protected.then(|| {
            "This model is in the game or Mod Hub files, which the editor never writes to. Copy it to your staging area first (Livery Wizard or Copy to edit), then make its icons there."
                .into()
        })
    }

    /// Why the material at `at` can't be changed here, if it can't.
    fn material_read_only(&self, file: &Path, at: &Resolved) -> Option<String> {
        if !self.ws.is_current(&at.scope) {
            return Some(format!(
                "This material belongs to {}. Copy the model into your own mod (Livery Wizard, Ctrl+L) to change its textures.",
                at.scope
            ));
        }
        if self
            .cfg
            .protected_dirs()
            .iter()
            .any(|d| file.starts_with(d))
            || self.mod_root.as_deref().is_some_and(|r| self.is_hub_mod(r))
        {
            return Some(
                "This mod is in the game or Mod Hub folder, which the editor never writes to. Copy it somewhere editable first."
                    .into(),
            );
        }
        None
    }

    /// Point the open texture browser's slot at `file`.
    fn swap_texture(&mut self, file: &Path) {
        let Some(b) = &self.tex_browser else { return };
        crashlog::action(format!(
            "Swap texture: {} {} -> {}",
            b.mtl_file.display(),
            b.map,
            file.display()
        ));
        match tex_browser::apply(
            &self.ws,
            b,
            file,
            &config::backup_dir(),
            self.cfg.protected_dirs(),
        ) {
            Ok(s) => {
                self.status = format!("{}: {}", friendly_map_name(&b.map), s.message);
                self.selected_texture = Some(file.to_path_buf());
                self.last_swap = Some((b.mtl_file.clone(), s));
                self.tex_browser = None;
                self.material_detail = None;
                self.viewport.refresh();
            }
            Err(e) => self.status = format!("Couldn't swap the texture: {e}"),
        }
    }

    fn undo_swap(&mut self) {
        let Some((file, s)) = self.last_swap.take() else {
            return;
        };
        let now = std::fs::read_to_string(&file).unwrap_or_default();
        if now != s.after {
            self.status = "The material changed since the swap, so Undo was skipped (the editor's backups still have the old one).".into();
            return;
        }
        let mut plan = tpf3_formats::write::WritePlan::new();
        plan.add(file.clone(), s.before.into_bytes());
        match plan.commit(&tpf3_formats::write::CommitOptions {
            allow_overwrite: true,
            backup_dir: Some(config::backup_dir()),
            protected: self.cfg.protected_dirs(),
        }) {
            Ok(_) => {
                self.status = format!("Put {} back the way it was", file.display());
                self.tex_browser = None;
                self.material_detail = None;
                self.viewport.refresh();
                self.reread_materials();
            }
            Err(e) => self.status = format!("Couldn't undo: {e}"),
        }
    }

    /// The details panel's heading with a close button. True if it was closed.
    fn detail_header(&mut self, ui: &mut egui::Ui, title: &str, path: &str) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            theme::section_label(ui, title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = theme::button(ui, "×")
                    .on_hover_text("Close (Esc)")
                    .clicked();
            });
        });
        let name = path.rsplit('/').next().unwrap_or(path);
        theme::title_band(ui, "details", hash(&self.selection_key()), name);
        if close {
            self.selection = Selection::None;
            self.selected_texture = None;
            self.tex_browser = None;
        }
        close
    }

    fn selection_key(&self) -> String {
        match &self.selection {
            Selection::None => String::new(),
            Selection::Mesh(p) => format!("mesh:{p}"),
            Selection::Material(p) => format!("mat:{p}"),
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .frame(theme::chrome_frame())
            .show(ui, |ui| {
                let touch = theme::touch::wants_bar(ui.ctx());
                ui.horizontal(|ui| {
                    // They share a row, as a small screen has none to spare.
                    if touch {
                        self.touch_bar(ui);
                        ui.add_space(6.0);
                    }
                    let key = hash(&self.status);
                    theme::tag(ui, "status-tag", key, "STATUS", theme::p().ok);
                    let showing = self
                        .last_file_op
                        .as_ref()
                        .is_some_and(|d| d.message == self.status);
                    let undo = |ui: &mut egui::Ui| {
                        showing
                            && theme::button(ui, "Undo")
                                .on_hover_text("Put the files back the way they were before")
                                .clicked()
                    };
                    let text = RichText::new(&self.status)
                        .size(12.0)
                        .color(theme::p().muted);
                    let undone = if touch {
                        // Before the text, which may need all that is left.
                        let undone = undo(ui);
                        ui.add(egui::Label::new(text).truncate())
                            .on_hover_text(&self.status);
                        undone
                    } else {
                        ui.label(text);
                        undo(ui)
                    };
                    if undone {
                        self.undo_file_op();
                    }
                });
            });
    }

    fn palette_window(&mut self, ctx: &egui::Context) -> Option<Cmd> {
        let pal = self.palette.as_mut()?;
        let mut chosen = None;
        let mut close = false;
        let mut matches: Vec<(usize, Cmd)> = Cmd::ALL
            .iter()
            .filter(|c| **c != Cmd::CommandMenu)
            .filter_map(|c| c.score(&pal.query).map(|s| (s, *c)))
            .collect();
        matches.sort_by_key(|(s, _)| *s);
        egui::Window::new("Command menu")
            .title_bar(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
            .fixed_size([480.0, 0.0])
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut pal.query)
                        .hint_text("Type a command…")
                        .desired_width(f32::INFINITY),
                );
                r.request_focus();
                ui.input(|i| {
                    if i.key_pressed(egui::Key::ArrowDown) {
                        pal.selected += 1;
                    }
                    if i.key_pressed(egui::Key::ArrowUp) {
                        pal.selected = pal.selected.saturating_sub(1);
                    }
                    if i.key_pressed(egui::Key::Escape) {
                        close = true;
                    }
                });
                pal.selected = pal.selected.min(matches.len().saturating_sub(1));
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                for (i, (_, c)) in matches.iter().enumerate() {
                    ui.horizontal(|ui| {
                        c.icon().show(ui, 16.0, theme::p().accent);
                        if ui.selectable_label(i == pal.selected, c.label()).clicked() {
                            chosen = Some(*c);
                        }
                        if self.log.news(c.tool()).is_some() {
                            theme::new_tag(ui);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak(c.shortcut_text(&self.cfg.keybindings));
                        });
                    });
                }
                if enter {
                    chosen = matches.get(pal.selected).map(|(_, c)| *c);
                }
            });
        if close || chosen.is_some() {
            self.palette = None;
        }
        chosen
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let doing = self.doing();
        let form = self.settings_text.get_or_insert_with(|| SettingsForm {
            game_dir: self
                .cfg
                .game_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            mods_dirs: self
                .cfg
                .mods_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            hub_dirs: self
                .cfg
                .hub_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            staging_dir: self
                .cfg
                .staging_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            game_staging_dir: self
                .cfg
                .game_staging_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            author: self.cfg.author.clone(),
            art_app: self.cfg.art_app.clone(),
            keys: Cmd::ALL
                .iter()
                .map(|c| (*c, c.shortcut_text(&self.cfg.keybindings)))
                .collect(),
        });
        let staging_hint = {
            let mut c = self.cfg.clone();
            c.staging_dir = None;
            c.staging_area()
                .map(|p| format!("found: {}", p.display()))
                .unwrap_or_else(|| "…/staging_area".into())
        };
        let game_staging_hint = {
            let mut c = self.cfg.clone();
            c.game_staging_dir = None;
            c.game_staging_area()
                .map(|p| format!("found: {}", p.display()))
                .unwrap_or_else(|| "…/3493540/local/staging_area".into())
        };
        let mut open = true;
        let mut save = false;
        let tab = &mut self.settings_tab;
        let mut fx = Embellishments {
            motion: self.cfg.embellishments,
            wireframe: self.viewport.load_animation(),
            replay: false,
            flare: None,
        };
        let before = fx;
        let presence = &self.discord;
        let mut shown = self.cfg.discord;
        let mut discord_changed = false;
        let mut touch = self.cfg.touch;
        let mut touch_changed = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(tab, SettingsTab::General, "General");
                    ui.selectable_value(tab, SettingsTab::Embellishments, "Embellishments");
                    ui.selectable_value(tab, SettingsTab::Touch, "Touch");
                    if presence.available() {
                        ui.selectable_value(tab, SettingsTab::Discord, DISCORD);
                    }
                });
                ui.separator();
                if *tab == SettingsTab::Embellishments {
                    fx.show(ui);
                    return;
                }
                if *tab == SettingsTab::Touch {
                    touch_changed = theme::touch::settings(ui, &mut touch);
                    return;
                }
                if *tab == SettingsTab::Discord {
                    let app = "Modular Creation Engine";
                    discord_changed = presence.settings(ui, app, &mut shown, &doing);
                    return;
                }
                egui::Grid::new("settings")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Game folder");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut form.game_dir)
                                    .desired_width(300.0)
                                    .hint_text("…/steamapps/common/Transport Fever 3"),
                            );
                            if theme::button(ui, "Browse…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    form.game_dir = d.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Mods folders\n(one per line)");
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut form.mods_dirs)
                                    .desired_rows(3)
                                    .desired_width(300.0),
                            );
                            if theme::button(ui, "Add folder…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    if !form.mods_dirs.is_empty() {
                                        form.mods_dirs.push('\n');
                                    }
                                    form.mods_dirs.push_str(&d.display().to_string());
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Mod Hub (mod.io)\nfolders, read only");
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut form.hub_dirs)
                                    .desired_rows(2)
                                    .desired_width(300.0)
                                    .hint_text(if cfg!(windows) {
                                        r"C:\Users\Public\mod.io\10640\mods"
                                    } else {
                                        "~/mod.io/common/10640/mods"
                                    }),
                            );
                            if theme::button(ui, "Add folder…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    if !form.hub_dirs.is_empty() {
                                        form.hub_dirs.push('\n');
                                    }
                                    form.hub_dirs.push_str(&d.display().to_string());
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Staging area")
                            .on_hover_text("Where the mods you're working on live. New liveries and Mod Hub copies go here.");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut form.staging_dir)
                                    .desired_width(300.0)
                                    .hint_text(&staging_hint),
                            );
                            if theme::button(ui, "Browse…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    form.staging_dir = d.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Game's staging area")
                            .on_hover_text("The staging area the game itself reads, if it isn't the one above. Tools › Staging areas compares the two.");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut form.game_staging_dir)
                                    .desired_width(300.0)
                                    .hint_text(&game_staging_hint),
                            );
                            if theme::button(ui, "Browse…").clicked() {
                                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                    form.game_staging_dir = d.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                        ui.label("Your name");
                        ui.text_edit_singleline(&mut form.author);
                        ui.end_row();
                        ui.label("Art app command");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut form.art_app).hint_text(
                                if cfg!(windows) {
                                    r"e.g. C:\Tools\Malen.org.exe"
                                } else {
                                    "e.g. flatpak run org.example.ArtApp"
                                },
                            ));
                            if cfg!(windows) && theme::button(ui, "Browse…").clicked() {
                                let pick = rfd::FileDialog::new().add_filter("Programs", &["exe"]);
                                if let Some(f) = pick.pick_file() {
                                    form.art_app = f.display().to_string();
                                }
                            }
                        });
                        ui.end_row();
                    });
                ui.add_space(6.0);
                egui::CollapsingHeader::new("Keyboard shortcuts").show(ui, |ui| {
                    egui::Grid::new("keys").num_columns(2).show(ui, |ui| {
                        for (c, text) in form.keys.iter_mut() {
                            ui.label(c.label());
                            let ok =
                                text.is_empty() || crate::commands::parse_shortcut(text).is_some();
                            let mut te = egui::TextEdit::singleline(text).desired_width(140.0);
                            if !ok {
                                te = te.text_color(theme::p().err);
                            }
                            ui.add(te);
                            ui.end_row();
                        }
                    });
                    ui.weak(
                        "Write shortcuts like Ctrl+K, Ctrl+Shift+O or F5. Leave empty for none.",
                    );
                });
                ui.add_space(6.0);
                if theme::primary(ui, "Save").clicked() {
                    save = true;
                }
            });
        if touch_changed {
            self.cfg.touch = touch;
            self.save_config();
        }
        if discord_changed {
            self.cfg.discord = shown;
            self.save_config();
        }
        if fx.motion != before.motion {
            self.cfg.embellishments = fx.motion;
            theme::set_motion(ctx, fx.motion);
            self.save_config();
        }
        if fx.wireframe != before.wireframe {
            self.viewport.set_load_animation(fx.wireframe);
        }
        if fx.replay {
            self.viewport.replay();
        }
        if let Some(outcome) = fx.flare {
            self.viewport.play_flare(Some(outcome));
        }
        if save {
            let f = self.settings_text.clone().unwrap();
            self.cfg.game_dir = Some(f.game_dir.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            self.cfg.mods_dirs = f
                .mods_dirs
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect();
            self.cfg.hub_dirs = f
                .hub_dirs
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect();
            self.cfg.staging_dir = Some(f.staging_dir.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            self.cfg.game_staging_dir = Some(f.game_staging_dir.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            self.cfg.author = f.author.trim().to_string();
            self.cfg.art_app = f.art_app.trim().to_string();
            self.cfg.keybindings = f
                .keys
                .iter()
                .filter(|(c, t)| {
                    *t != c.default_shortcut()
                        && (t.is_empty() || crate::commands::parse_shortcut(t).is_some())
                })
                .map(|(c, t)| (c.id().to_string(), t.clone()))
                .collect();
            self.save_config();
            self.refresh_workspace();
            self.status = "Settings saved.".into();
            open = false;
        }
        if !open {
            self.settings_open = false;
            self.settings_text = None;
        }
    }
}

impl App {
    /// The first start. Returns whether it hides everything else.
    fn welcome_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mut w) = self.first_start.take() else {
            return false;
        };
        if let Some(outcome) = w.show(ui, &self.menu_entry) {
            if let welcome::Outcome::Finished { cfg, add_to_menu } = outcome {
                self.cfg = *cfg;
                self.refresh_workspace();
                if self.menu_banner {
                    // Asked and answered on the last page.
                    self.menu_banner = false;
                    self.cfg.app_menu_declined = !add_to_menu;
                }
                if add_to_menu {
                    self.add_to_app_menu();
                }
            }
            self.cfg.welcomed = true;
            self.save_config();
        }
        let covers = w.covers_app();
        if w.is_done() {
            let cmd = if w.tour { Some(Cmd::Tour) } else { w.then };
            if let Some(cmd) = cmd {
                self.run(cmd, ui.ctx());
            }
        } else {
            self.first_start = Some(w);
        }
        covers
    }
}

impl App {
    /// What a mouse does with its other buttons and the keyboard, for one finger.
    fn touch_bar(&self, ui: &mut egui::Ui) {
        use theme::touch::{self, Held, Item};
        let none = Held::default();
        let turn = Item::Plain(
            "Turn",
            "One finger turns the model, and moves decals and handles",
        );
        let pan = Item::Hold(
            "Move view",
            "One finger moves the view, like the right mouse button",
            Held {
                right: true,
                ..none
            },
        );
        let sun = Item::Hold(
            "Sun",
            "One finger moves the sun, like Ctrl with a mouse",
            Held { ctrl: true, ..none },
        );
        let shift = Item::Hold(
            "Shift",
            "Holds Shift: adds to what is picked, and turns in steps",
            Held {
                shift: true,
                ..none
            },
        );
        let esc = Item::Press(
            "Esc",
            "Presses Esc: lets go of what is picked",
            egui::Key::Escape,
        );
        touch::bar(ui, &[&[turn, pan, sun], &[Item::Zoom], &[shift], &[esc]]);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        theme::touch::hook(ctx, raw, self.cfg.touch);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.updates.poll(&ctx);
        if self.welcome_ui(ui) {
            return;
        }
        // Keys wait for the wipe and the tour.
        if self.first_start.is_none() && self.tour.is_none() {
            self.handle_shortcuts(&ctx);
        }
        self.poll_validate(&ctx);
        self.poll_repair(&ctx);
        self.check_dependencies(&ctx);
        if let Some(c) = self.top_bar(ui) {
            self.run(c, &ctx);
        }
        self.updates.show(ui);
        self.banners(ui);
        self.status_bar(ui);
        self.problems_panel(ui);
        if let Some(c) = self.tree_panel(ui) {
            self.run(c, &ctx);
        }
        // It stands where they do, so it gives way to any of them.
        if self.other_tool_open() {
            self.wizard = None;
        }
        if self.viewport.decal_tool.is_some() {
            self.decals_panel(ui);
        } else {
            self.wizard_panel(ui);
            self.pan_well_panel(ui);
            self.tilt_panel(ui);
            self.places_panel(ui);
            self.fbx_panel(ui);
            self.pantograph_panel(ui);
            self.lights_panel(ui);
            self.parts_panel(ui);
            self.splice_panel(ui);
            self.materials_panel(ui);
            self.details_panel(ui);
        }
        let edited = self.materials.as_ref().and_then(|w| w.preview());
        self.viewport.preview_material(edited);
        self.preview_panel(ui);

        if let Some(c) = self.palette_window(&ctx) {
            self.run(c, &ctx);
        }
        self.settings_window(&ctx);
        let doing = self.doing();
        self.discord.show(self.cfg.discord, doing);
        self.hub_window(&ctx);
        self.deps_window(&ctx);
        self.file_op_window(&ctx);
        self.model_edit_window(&ctx);
        self.viewport.emitters = self
            .model_edit
            .as_mut()
            .map(|w| w.marks())
            .unwrap_or_default();
        self.mod_details_window(&ctx);
        self.new_mod_window(&ctx);
        self.sound_sets_window(&ctx);
        self.asset_menus_window(&ctx);
        self.staging_window(&ctx);
        self.port_window(&ctx);
        self.bug_report_window(&ctx);
        self.changes_window(&ctx);
        self.note_used();

        if let Some(mut t) = self.tour.take() {
            if t.show(&ctx) {
                self.tour = Some(t);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.viewport.destroy();
    }
}

/// What the details panel shows for a material.
enum MaterialDetail {
    Read {
        kind: String,
        /// The material file, and where it sits.
        file: PathBuf,
        at: Resolved,
        textures: Vec<TexRow>,
    },
    Unreadable(String),
    Missing(PathBuf),
    Unknown(String),
    BadPath,
}

/// One texture slot of a material, as the details panel lists it.
struct TexRow {
    map: String,
    sampler: String,
    /// The path as written in the material.
    path: String,
    /// Where that points, and the file if it was found.
    at: Option<Resolved>,
    file: Option<PathBuf>,
    /// Not found, but why that may be no fault of the mod's.
    doubt: Option<String>,
}

fn material_detail(ws: &Workspace, p: &str, from: &Resolved) -> MaterialDetail {
    let Ok(rp) = ResPath::parse(p) else {
        return MaterialDetail::BadPath;
    };
    let target = rp.resolve(&from.content_path, &from.scope);
    match ws.locate(&target) {
        Location::Found(file) => match std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| Mtl::parse(t).map_err(|e| e.to_string()))
        {
            Ok(mtl) => MaterialDetail::Read {
                kind: mtl.material_type().unwrap_or("(none)").to_string(),
                // Unpacked archive files count as their real place in the game.
                at: ws.resolve_file(&file).unwrap_or_else(|| target.clone()),
                textures: mtl
                    .textures()
                    .into_iter()
                    .map(|t| {
                        let rp = ResPath::parse(&t.path).ok();
                        let at = rp
                            .as_ref()
                            .map(|r| r.resolve(&target.content_path, &target.scope));
                        let file = rp.as_ref().zip(at.as_ref()).and_then(|(rp, r)| {
                            match ws.locate(r) {
                                Location::Found(f) => Some(f),
                                // Old TPF2 paths and Windows-style mixed case.
                                _ => ws
                                    .locate_loosely(r, (!rp.absolute).then_some(rp.path.as_str()))
                                    .map(|(f, _)| f),
                            }
                        });
                        let doubt = match (&file, &at) {
                            (None, Some(at)) => ws.lookup_doubt(at),
                            _ => None,
                        };
                        TexRow {
                            map: t.map.to_string(),
                            sampler: t.sampler.to_string(),
                            path: t.path.to_string(),
                            at,
                            file,
                            doubt,
                        }
                    })
                    .collect(),
                file,
            },
            Err(e) => MaterialDetail::Unreadable(e),
        },
        Location::Missing(f) => MaterialDetail::Missing(f),
        Location::Unknown(why) => MaterialDetail::Unknown(why),
    }
}

/// The Mods list's groups, in the order shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ModGroup {
    Staging = 0,
    GameStaging = 1,
    Folders = 2,
    Hub = 3,
    Game = 4,
}

impl ModGroup {
    const ALL: [ModGroup; 5] = [
        Self::Staging,
        Self::GameStaging,
        Self::Folders,
        Self::Hub,
        Self::Game,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Staging => "Staging area",
            Self::GameStaging => "Game's staging area",
            Self::Folders => "Mods folders",
            Self::Hub => "Mod Hub",
            Self::Game => "Game & DLC",
        }
    }

    fn hover(self) -> &'static str {
        match self {
            Self::Staging => {
                "Mods you're working on, in the staging area set in Settings. Click to fold."
            }
            Self::GameStaging => "Mods in the staging area the game itself reads. Click to fold.",
            Self::Folders => "Mods in your other mods folders. Click to fold.",
            Self::Hub => {
                "Downloaded from the Mod Hub. Read only: copy one to edit it. Click to fold."
            }
            Self::Game => "Inside the game install. Read only. Click to fold.",
        }
    }
}

enum ModItem<'a> {
    Header(ModGroup, usize),
    Row(&'a ModRow),
}

/// One line of the Mods list, with what filtering and drawing need worked out once.
struct ModRow {
    path: PathBuf,
    name: String,
    name_lc: String,
    /// The mod's own folder name, lower-case (a mod.io id for Mod Hub mods).
    folder_lc: String,
    /// What's shown beside the name: the folder it's in, or "Mod Hub".
    folder: String,
    hover: String,
    hub: bool,
    group: ModGroup,
}

/// One line of the Models list.
struct ModelRow {
    path: PathBuf,
    stem: String,
    /// Path below content/, and the folder part of it.
    rel: String,
    rel_lc: String,
    folder: String,
}

fn model_rows(root: &Path, models: Vec<PathBuf>) -> Vec<ModelRow> {
    let content = root.join("content");
    models
        .into_iter()
        .map(|m| {
            let rel = m.strip_prefix(&content).unwrap_or(&m).to_path_buf();
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            ModelRow {
                stem: m
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                folder: rel
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default(),
                rel_lc: rel_s.to_lowercase(),
                rel: rel_s,
                path: m,
            }
        })
        .collect()
}

/// Every .mdl file under the mod's content folder, sorted by path.
fn scan_models(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 12 {
                    walk(&p, out, depth + 1);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mdl")) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("content"), &mut out, 0);
    out.sort();
    out
}

fn hash(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

impl App {
    /// Open the current model again, e.g. after a dependency was found, so its
    /// meshes and textures load.
    fn reload_model(&mut self) {
        if let Some(f) = self.model.as_ref().map(|m| m.file.clone()) {
            self.open_path(&f);
        }
    }

    /// When a mod is opened, look for its dependencies in the background and say
    /// in the status bar if any are missing.
    fn check_dependencies(&mut self, ctx: &egui::Context) {
        let root = self.ws.current.root.clone();
        if self.dep_check.as_ref().is_none_or(|(r, _)| *r != root) {
            // Checked only when the mod changes, not on every frame.
            if !self.ws.current.mod_json_path().is_file() {
                return;
            }
            let ws = self.ws.clone();
            let hub_dirs = self.cfg.hub_dirs.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let hub = tpf3_formats::deps::hub_index(&hub_dirs);
                let _ = tx.send(tpf3_formats::deps::find(&ws, &hub));
            });
            self.dep_check = Some((root, Some(rx)));
            return;
        }
        let Some((_, Some(rx))) = &self.dep_check else {
            return;
        };
        match rx.try_recv() {
            Ok(d) => {
                let missing: Vec<String> = d
                    .iter()
                    .filter(|x| !x.found() && !x.optional)
                    .map(|x| x.title())
                    .collect();
                if !missing.is_empty() {
                    self.status = format!(
                        "Needs {} mod(s) that aren't on this machine ({}): see Tools → Dependencies ({})",
                        missing.len(),
                        missing.join(", "),
                        Cmd::Dependencies.shortcut_text(&self.cfg.keybindings)
                    );
                } else if !d.is_empty() {
                    crashlog::action(format!("all {} dependencies found", d.len()));
                }
                if let Some(c) = self.dep_check.as_mut() {
                    c.1 = None;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(250))
            }
            Err(_) => {
                if let Some(c) = self.dep_check.as_mut() {
                    c.1 = None;
                }
            }
        }
    }

    fn deps_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.deps.as_mut() else {
            return;
        };
        w.upload_notes =
            (self.report.as_ref()).map_or(0, |r| r.notes(About::ModIo) + r.notes(About::Consoles));
        // Follow the mod that's open.
        if w_root_changed(w, &self.ws) {
            w.rescan(&self.ws, &self.cfg);
        }
        match w.show(ctx, &self.ws, &self.cfg) {
            DepsEvent::None => {}
            DepsEvent::Close => self.deps = None,
            DepsEvent::Locate(p) => match tpf3_formats::workspace::ModFolder::new(&p).mod_id() {
                Some(id) => {
                    self.cfg.extra_mods.retain(|r| {
                        r != &p
                            && tpf3_formats::workspace::ModFolder::new(r)
                                .mod_id()
                                .as_deref()
                                != Some(id.as_str())
                    });
                    self.cfg.extra_mods.push(p.clone());
                    self.save_config();
                    self.refresh_workspace();
                    self.reload_model();
                    self.validate();
                    if let Some(w) = self.deps.as_mut() {
                        w.rescan(&self.ws, &self.cfg);
                    }
                    self.dep_check = None;
                    self.status = format!("Using {} for mod '{id}'", p.display());
                }
                None => {
                    self.status =
                        format!("{} has no mod.json, so it isn't a mod folder", p.display())
                }
            },
            DepsEvent::SetExportDir(d) => {
                self.cfg.export_dir = Some(d);
                self.save_config();
            }
            DepsEvent::ModJsonChanged => {
                self.refresh_workspace();
                self.validate();
                if let Some(w) = self.deps.as_mut() {
                    w.rescan(&self.ws, &self.cfg);
                }
            }
        }
    }

    fn hub_window(&mut self, ctx: &egui::Context) {
        let Some(h) = self.hub.as_mut() else {
            return;
        };
        let event = h.show(ctx, &self.cfg);
        match event {
            HubEvent::None => {}
            HubEvent::Close => self.hub = None,
            HubEvent::OpenModel(p) => self.open_path(&p),
            HubEvent::Repaint(model) => {
                let at = crate::wizard::parse_resolved(&model).map(|at| self.ws.locate(&at));
                match at {
                    Some(Location::Found(f)) => {
                        self.hub = None;
                        self.open_path(&f);
                        self.open_wizard();
                    }
                    _ => self.status = format!("{model} can't be found."),
                }
            }
            HubEvent::SetHubDir(d) => {
                self.cfg.hub_dirs = vec![d];
                self.save_config();
                self.refresh_workspace();
                if let Some(h) = self.hub.as_mut() {
                    h.rescan(&self.cfg);
                }
            }
            HubEvent::Ported(dest, source) => {
                // Remember the folder for next time, and make sure the editor
                // looks for mods there. Remember the original too, so an export
                // can leave out what the copy still shares with it.
                self.cfg.copied_from.insert(dest.clone(), source);
                let a = h.meant_for.unwrap_or(self.cfg.meant_for_new);
                self.cfg.set_audience(&dest, a);
                self.save_config();
                if let Some(parent) = dest.parent() {
                    self.cfg.port_dir = Some(parent.to_path_buf());
                    if !self.cfg.mods_dirs.iter().any(|d| d == parent) {
                        self.cfg.mods_dirs.push(parent.to_path_buf());
                    }
                    self.save_config();
                }
                self.open_path(&dest);
                self.status = format!("Copied the Mod Hub mod to {}", dest.display());
            }
        }
    }
}

fn w_root_changed(w: &DepsWindow, ws: &Workspace) -> bool {
    w.mod_root() != ws.current.root.as_path()
}

/// Splits the art app command into the program and its arguments. Quotes keep
/// words together, and a path to an existing program may have spaces without
/// them, e.g. `C:\Program Files\paint.net\paintdotnet.exe`.
fn command_words(cmd: &str) -> Vec<String> {
    if Path::new(cmd).is_file() {
        return vec![cmd.to_string()];
    }
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    for c in cmd.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => out.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    out.retain(|w| !w.is_empty());
    out
}

fn describe_path(p: &str) -> String {
    match ResPath::parse(p) {
        Ok(r) => format!(
            "In {}{}.",
            r.scope,
            if r.absolute {
                ""
            } else {
                ", relative to the model"
            }
        ),
        Err(e) => format!("Problem with this path: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{command_words, place_of, share, Cmd, Find, TopBar, CHANGELOG};

    #[test]
    fn two_names_share_a_line() {
        assert_eq!(share(100.0, [30.0, 40.0]), [30.0, 40.0]);
        assert_eq!(share(100.0, [30.0, 400.0]), [30.0, 70.0]);
        assert_eq!(share(100.0, [400.0, 30.0]), [70.0, 30.0]);
        assert_eq!(share(100.0, [400.0, 300.0]), [50.0, 50.0]);
    }

    #[test]
    fn the_top_bar_gives_way_step_by_step() {
        let width = |b: &TopBar| {
            let find = match b.find {
                Find::Named => 150.0,
                Find::Short => 60.0,
                Find::None => 0.0,
            };
            500.0 + b.title.len() as f32 * 7.0 + find
        };
        let titles: Vec<_> = [900.0, 730.0, 590.0, 565.0, 300.0]
            .map(|room| TopBar::fitting(room, width))
            .into();
        assert_eq!(titles, TopBar::STEPS);
    }

    #[test]
    fn settings_are_in_the_help_menu() {
        assert_eq!(Cmd::Settings.place(), "Help › Settings");
    }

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

    #[test]
    fn art_app_commands_split_into_words() {
        assert_eq!(command_words("flatpak run a.b"), ["flatpak", "run", "a.b"]);
        assert_eq!(
            command_words(r#""C:\Program Files\Malen.exe"  --new"#),
            [r"C:\Program Files\Malen.exe", "--new"]
        );
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("my paint app.exe");
        std::fs::write(&app, "").unwrap();
        let app = app.display().to_string();
        assert_eq!(command_words(&app), [app.as_str()]);
    }
}
