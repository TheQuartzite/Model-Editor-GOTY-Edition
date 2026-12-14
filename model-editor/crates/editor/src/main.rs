//! TF3 model editor window.
//!
//! `tf3-model-editor [--wizard | --hub] [path/to/model.mdl | path/to/mod]`

mod app;
mod commands;
mod config;
mod hub;
mod viewport;
mod wizard;

fn main() -> eframe::Result {
    crashlog::install("tf3-model-editor", env!("CARGO_PKG_VERSION"), None);
    crashlog::action("start");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("TF3 model editor")
            .with_app_id("io.github.thequartzite.TF3ModelEditor")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        // The 3D preview needs a depth buffer. Multisampling is left off: not every
        // driver offers it, and asking for it can stop the window opening at all.
        depth_buffer: 24,
        ..Default::default()
    };
    eframe::run_native(
        "TF3 model editor",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
