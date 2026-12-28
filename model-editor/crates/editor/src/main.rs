//! Modular Creation Engine (MCE) window.
//!
//! `tpf3-model-editor [--wizard | --hub] [path/to/model.mdl | path/to/mod]`

// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod art_app;
mod asset_menus;
mod commands;
mod config;
mod decal_sheet;
mod decals;
mod deps_window;
mod desktop;
mod embellish;
mod fbx_window;
mod file_ops;
mod flare;
mod hub;
mod icons;
mod label_marks;
mod labels;
mod lights_window;
mod material_window;
mod memory;
mod mod_details;
mod model_details;
mod model_edit;
mod model_tree;
mod nameplate;
mod new_mod;
mod pan_well;
mod pantographs;
mod part_groups;
mod parts_window;
mod place_window;
mod placer;
mod port_window;
mod sound_sets;
mod splice_fx;
mod splice_window;
mod staging_window;
mod surroundings;
mod tex_browser;
mod theme;
mod tilt_window;
mod tool_icons;
mod unit_panel;
mod view;
mod viewport;
mod welcome;
mod wizard;

fn main() -> eframe::Result {
    memory::set_up();
    crashlog::install("tpf3-model-editor", env!("CARGO_PKG_VERSION"), None);
    crashlog::action("start");
    desktop::refresh();
    let view = view::ViewSettings::load();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Modular Creation Engine")
        .with_app_id(desktop::APP_ID)
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([800.0, 500.0]);
    if let Some(icon) = desktop::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        // The 3D preview needs a depth buffer, and a stencil buffer so the
        // ground shadow darkens each pixel only once.
        depth_buffer: 24,
        stencil_buffer: 8,
        multisampling: view.anti_aliasing,
        ..Default::default()
    };
    let msaa = options.multisampling;
    let mut fallback = options.clone();
    let r = eframe::run_native(
        "Modular Creation Engine",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    // Not every driver offers multisampling, and asking for it can stop the window
    // opening at all: try again without it.
    let r = if r.is_err() && msaa > 0 {
        crashlog::action(format!(
            "window failed with {msaa}x anti-aliasing, retrying without"
        ));
        fallback.multisampling = 0;
        eframe::run_native(
            "Modular Creation Engine",
            fallback,
            Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
        )
    } else {
        r
    };
    // "Restart now" after an update: start the new version.
    updater::relaunch_if_requested();
    // There's no console to print the reason on when Windows can't open the window.
    #[cfg(windows)]
    if let Err(e) = &r {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Modular Creation Engine couldn't start")
            .set_description(format!("{e}\n\nUpdating the graphics driver often helps."))
            .show();
    }
    r
}
