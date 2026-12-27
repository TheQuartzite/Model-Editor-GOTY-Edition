//! `tpf3me`: the command-line side of Modular Creation Engine.
//!
//! ```text
//! tpf3me validate ~/mods/quarter_br218_red_1 --game ~/.steam/steam/steamapps/common/"Transport Fever 3"
//! tpf3me inspect  ~/mods/quarter_br218_red_1/content/vehicle/br218/br218.mdl
//! tpf3me hub                       # list mods installed from the in-game Mod Hub
//! tpf3me hub port 4242 --to ~/.local/share/Steam/userdata/123/3493540/local/mods
//! ```

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use tpf3_formats::mdl::Mdl;
use tpf3_formats::mtl::{friendly_map_name, Mtl};
use tpf3_formats::path::ResPath;
use tpf3_formats::publish::Audience;
use tpf3_formats::validate::{validate_for, About, Severity};
use tpf3_formats::workspace::Workspace;

#[derive(Parser)]
#[command(
    name = "tpf3me",
    version,
    about = "Modular Creation Engine (MCE): tools for Transport Fever 3 mods"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum For {
    Me,
    Modio,
    Consoles,
}

#[derive(Subcommand)]
enum Command {
    /// Check a mod folder and list every problem at once.
    Validate {
        /// The mod folder (the one containing mod.json).
        mod_dir: PathBuf,
        /// The TPF3 install folder, so base-game references (::/...) can be checked.
        #[arg(long, env = "TPF3_GAME_DIR")]
        game: Option<PathBuf>,
        /// A folder of other mods, so references into them (mod_id::/...) can be
        /// checked. Can be given more than once.
        #[arg(long = "mods", env = "TPF3_MODS_DIR", value_delimiter = ':')]
        mods: Vec<PathBuf>,
        /// Hide notes and only show errors and warnings.
        #[arg(long, short)]
        quiet: bool,
        /// Add notes on what Mod.io, or the consoles too, will probably object to.
        #[arg(long = "for", value_enum, default_value_t = For::Me)]
        meant_for: For,
    },
    /// Show what's inside a .mdl or .mtl file in plain words.
    Inspect { file: PathBuf },
    /// Put a model together like the 3D preview does and list its parts,
    /// materials, textures and any problems.
    Scene {
        file: PathBuf,
        /// Which LOD, starting at 0.
        #[arg(long, default_value_t = 0)]
        lod: usize,
        #[arg(long, env = "TPF3_GAME_DIR")]
        game: Option<PathBuf>,
        #[arg(long = "mods", env = "TPF3_MODS_DIR", value_delimiter = ':')]
        mods: Vec<PathBuf>,
    },
    /// List the mods installed from the in-game Mod Hub (mod.io), or copy one into
    /// your own mods folder so it can be edited.
    Hub {
        /// The Mod Hub folder. Found automatically when left out.
        #[arg(long, env = "TPF3_HUB_DIR")]
        dir: Option<PathBuf>,
        #[command(subcommand)]
        action: Option<HubAction>,
    },
    /// Write a test crash log, to check crash reporting works on this machine.
    #[command(hide = true)]
    CrashTest,
}

#[derive(Subcommand)]
enum HubAction {
    /// Copy a Mod Hub mod into your mods folder. The Mod Hub folder isn't changed.
    Port {
        /// The mod's mod.io id (its folder name) or its modId.
        which: String,
        /// The folder to put the copy in (it goes in a new folder named after
        /// the mod id), e.g. your mods folder.
        #[arg(long)]
        to: PathBuf,
        /// The copy's modId. Default: the original's with `_local` added.
        /// Give the original id to keep it (then turn the Mod Hub one off in game).
        #[arg(long)]
        id: Option<String>,
    },
}

fn main() -> ExitCode {
    crashlog::install("tpf3me", env!("CARGO_PKG_VERSION"), None);
    let cli = Cli::parse();
    crashlog::action(format!(
        "command: {:?}",
        std::env::args().skip(1).collect::<Vec<_>>()
    ));
    match cli.command {
        Command::Validate {
            mod_dir,
            game,
            mods,
            quiet,
            meant_for,
        } => {
            let audience = match meant_for {
                For::Me => Audience::JustMe,
                For::Modio => Audience::ModIo,
                For::Consoles => Audience::ModIoAndConsoles,
            };
            cmd_validate(&mod_dir, game.as_deref(), &mods, quiet, audience)
        }
        Command::Inspect { file } => cmd_inspect(&file),
        Command::Scene {
            file,
            lod,
            game,
            mods,
        } => cmd_scene(&file, lod, game.as_deref(), &mods),
        Command::Hub { dir, action } => cmd_hub(dir, action),
        Command::CrashTest => {
            crashlog::set_open_files(vec![PathBuf::from(
                "/example/content/vehicle/test/test.mdl",
            )]);
            panic!("crash test requested with `tpf3me crash-test`");
        }
    }
}

struct Style {
    on: bool,
}

impl Style {
    fn paint(&self, code: &str, s: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
}

fn cmd_validate(
    mod_dir: &Path,
    game: Option<&Path>,
    mods: &[PathBuf],
    quiet: bool,
    audience: Audience,
) -> ExitCode {
    let st = Style {
        on: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
    };
    if !mod_dir.is_dir() {
        eprintln!("{} is not a folder", mod_dir.display());
        return ExitCode::from(2);
    }
    crashlog::set_open_files(vec![mod_dir.to_path_buf()]);
    let mut ws = Workspace::new(mod_dir);
    if let Some(g) = game {
        if !ws.set_game_dir(g) {
            eprintln!(
                "warning: couldn't find base/content inside {}; base-game files won't be checked",
                g.display()
            );
        }
    }
    for m in mods {
        if ws.add_hub_dir(m) == 0 {
            eprintln!(
                "warning: no mods (folders with mod.json) found in {}",
                m.display()
            );
        }
    }

    crashlog::action(format!("validate {}", mod_dir.display()));
    let report = validate_for(&ws, audience);
    println!(
        "Checked {}: {} files, {} model(s), {} material(s)\n",
        st.paint("1", &mod_dir.display().to_string()),
        report.files_seen,
        report.models_checked,
        report.materials_checked
    );
    for i in &report.issues {
        if quiet && i.severity == Severity::Info {
            continue;
        }
        let label = match i.severity {
            Severity::Error => st.paint("1;31", "error  "),
            Severity::Warning => st.paint("1;33", "warning"),
            Severity::Info if i.about == About::Game => st.paint("36", "note   "),
            Severity::Info => st.paint("36", &format!("{:<7}", i.about.tag().to_lowercase())),
        };
        let place = match (&i.file, i.line) {
            (Some(f), Some(l)) => format!("{f}:{l}  "),
            (Some(f), None) => format!("{f}  "),
            _ => String::new(),
        };
        println!("{label} {}{}", st.paint("2", &place), i.message);
        if let Some(h) = &i.hint {
            println!("        {}", st.paint("2", &format!("→ {h}")));
        }
    }
    let (e, w, n) = (
        report.count(Severity::Error),
        report.count(Severity::Warning),
        report.count(Severity::Info),
    );
    if report.issues.is_empty() {
        println!("{}", st.paint("1;32", "No problems found."));
    } else {
        println!("\n{e} error(s), {w} warning(s), {n} note(s)");
    }
    if report.has_errors() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn cmd_inspect(file: &Path) -> ExitCode {
    crashlog::set_open_files(vec![file.to_path_buf()]);
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("can't read {}: {e}", file.display());
            return ExitCode::from(2);
        }
    };
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let fail = |e: tpf3_formats::lua::ParseError| {
        let (l, c) = tpf3_formats::lua::line_col(&src, e.offset);
        eprintln!("{}:{l}:{c}: {}", file.display(), e.message);
        ExitCode::FAILURE
    };
    let show_path = |p: &str| match ResPath::parse(p) {
        Ok(r) => format!(
            "{p}   ({}{})",
            r.scope,
            if r.absolute {
                ""
            } else {
                ", relative to this file"
            }
        ),
        Err(e) => format!("{p}   (problem: {e})"),
    };
    match ext {
        "mdl" => {
            let m = match Mdl::parse(src.clone()) {
                Ok(m) => m,
                Err(e) => return fail(e),
            };
            println!("Model {}", file.display());
            println!(
                "  format: {}",
                if m.is_tpf3() {
                    "TPF3 (version 2)"
                } else {
                    "TPF2 (no version = 2)"
                }
            );
            if let Some(n) = m.name() {
                println!("  name: {n}");
            }
            let (from, to) = m.availability();
            if from.is_some() || to.is_some() {
                let y = |v: Option<f64>| {
                    v.filter(|v| *v > 0.0)
                        .map_or("-".to_string(), |v| v.to_string())
                };
                println!("  available: {} to {}", y(from), y(to));
            }
            let meshes = m.mesh_refs();
            let mats = m.material_refs();
            for lod in m.lods() {
                let range = |v: Option<f64>| v.map_or("?".to_string(), |v| v.to_string());
                println!(
                    "\n  LOD {} (visible {} to {})",
                    lod.index,
                    range(lod.visible_from),
                    range(lod.visible_to)
                );
                for mesh in meshes.iter().filter(|r| r.lod == lod.index) {
                    println!("    {}", mesh.node_path);
                    println!("      mesh: {}", show_path(&mesh.path));
                    for mat in mats
                        .iter()
                        .filter(|r| r.lod == lod.index && r.node_path == mesh.node_path)
                    {
                        println!("      material {}: {}", mat.slot + 1, show_path(&mat.path));
                    }
                }
            }
        }
        "mtl" => {
            let m = match Mtl::parse(src.clone()) {
                Ok(m) => m,
                Err(e) => return fail(e),
            };
            println!("Material {}", file.display());
            let t = m.material_type().unwrap_or("(none)");
            println!(
                "  type: {t}{}",
                if m.is_known_type() {
                    ""
                } else {
                    "  (not in the editor's list yet)"
                }
            );
            for tex in m.textures() {
                println!(
                    "  {:<28} {}",
                    friendly_map_name(&tex.map),
                    show_path(&tex.path)
                );
            }
        }
        _ => {
            eprintln!("inspect understands .mdl and .mtl files");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

fn cmd_scene(file: &Path, lod: usize, game: Option<&Path>, mods: &[PathBuf]) -> ExitCode {
    use tpf3_formats::scene::{self, ModelLocation};
    crashlog::set_open_files(vec![file.to_path_buf()]);
    let mut ws = Workspace::new(scene::mod_root_of(file).unwrap_or_default());
    if let Some(g) = game {
        ws.set_game_dir(g);
    }
    for m in mods {
        ws.add_hub_dir(m);
    }
    let mdl = match std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|t| Mdl::parse(t).map_err(|e| e.to_string()))
    {
        Ok(m) => m,
        Err(e) => {
            eprintln!("can't read {}: {e}", file.display());
            return ExitCode::from(2);
        }
    };
    let loc = ModelLocation::find(&ws, file);
    let sc = scene::build(&ws, &loc, &mdl, lod);
    println!(
        "LOD {} of {}: {} part(s), {} triangle(s), size {:.2} x {:.2} x {:.2} m",
        sc.lod,
        sc.lod_count,
        sc.parts.len(),
        sc.triangles,
        sc.bb_max[0] - sc.bb_min[0],
        sc.bb_max[1] - sc.bb_min[1],
        sc.bb_max[2] - sc.bb_min[2]
    );
    for (i, c) in sc.costs.iter().enumerate() {
        println!(
            "  LOD {i}: {}, {} triangles",
            tpf3_formats::budget::draw_calls(c.draw_calls),
            tpf3_formats::budget::thousands(c.triangles)
        );
    }
    for p in &sc.parts {
        let mat = p
            .material
            .map(|i| sc.materials[i].path.as_str())
            .unwrap_or("(no material)");
        println!(
            "  {} part {}: {} triangles, {}{}",
            p.node_path,
            p.submesh + 1,
            p.positions.len() / 3,
            mat,
            p.light
                .map(|k| format!(" [light: {}]", k.label()))
                .unwrap_or_default()
        );
    }
    println!("Materials:");
    for m in &sc.materials {
        let tex = m.albedo.as_ref().map(|t| {
            let img = &sc.textures[t];
            format!("{} ({}x{})", t.display(), img.width, img.height)
        });
        println!(
            "  {} [{}{}] base colour: {}",
            m.path,
            m.kind.as_deref().unwrap_or("?"),
            if m.transparent {
                ", see-through"
            } else if m.emissive {
                ", light"
            } else if m.interior {
                ", interior"
            } else if m.cutout {
                ", cut-out"
            } else {
                ""
            },
            tex.as_deref().unwrap_or("none")
        );
    }
    if !sc.animations.is_empty() {
        println!("Animations:");
        for (event, tracks) in &sc.animations {
            println!(
                "  {event}: {:.0} ms, moves {}",
                sc.animation_length(event),
                tracks
                    .iter()
                    .map(|(n, _)| sc.nodes[*n].path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    if sc.problems.is_empty() {
        println!("No problems.");
        ExitCode::SUCCESS
    } else {
        println!("Problems:");
        for p in &sc.problems {
            println!("  - {p}");
        }
        ExitCode::from(1)
    }
}

fn cmd_hub(dir: Option<PathBuf>, action: Option<HubAction>) -> ExitCode {
    use tpf3_formats::modio;
    let home = platform::home().unwrap_or_default();
    let dirs = match dir {
        Some(d) => vec![d],
        None => modio::detect_dirs(&home),
    };
    if dirs.is_empty() {
        eprintln!("No Mod Hub folder found. Looked in:");
        for c in modio::candidate_dirs(&home) {
            eprintln!("  {}", c.display());
        }
        eprintln!("Pass --dir if yours is somewhere else.");
        return ExitCode::from(2);
    }
    let mods: Vec<modio::HubMod> = dirs.iter().flat_map(|d| modio::scan(d)).collect();
    match action {
        None => {
            for d in &dirs {
                println!("Mod Hub folder: {}", d.display());
            }
            println!("{} mod(s)\n", mods.len());
            for m in &mods {
                println!(
                    "{:>8}  {:<32} {:<28} {} vehicle(s)",
                    m.modio_id,
                    m.title(),
                    m.mod_id,
                    m.vehicles.len()
                );
            }
            ExitCode::SUCCESS
        }
        Some(HubAction::Port { which, to, id }) => {
            let Some(m) = mods
                .iter()
                .find(|m| m.modio_id == which || m.mod_id == which)
            else {
                eprintln!("No Mod Hub mod with mod.io id or modId '{which}'. Run `tpf3me hub` to list them.");
                return ExitCode::from(2);
            };
            let opts = modio::PortOptions {
                dest_mods_dir: to,
                new_mod_id: id.unwrap_or_else(|| modio::suggest_local_id(&m.mod_id)),
            };
            let plan = match modio::plan_port(m, &opts) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            println!(
                "Copying '{}' ({} files, {})\n  from {}\n  to   {}",
                m.title(),
                plan.files,
                modio::human_size(plan.bytes),
                plan.source.display(),
                plan.dest.display()
            );
            for n in &plan.notes {
                println!("  - {n}");
            }
            match modio::port(&plan) {
                Ok(d) => {
                    println!("Done: {}", d.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
