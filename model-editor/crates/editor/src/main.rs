//! TF3 model editor window.
//!
//! `tf3-model-editor [--wizard | --hub] [path/to/model.mdl | path/to/mod]`

mod app;
mod commands;
mod config;
mod deps_window;
mod hub;
mod theme;
mod view;
mod viewport;
mod wizard;

fn main() -> eframe::Result {
    crashlog::install("tf3-model-editor", env!("CARGO_PKG_VERSION"), None);
    crashlog::action("start");
    let view = view::ViewSettings::load();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("TF3 model editor")
            .with_app_id("io.github.thequartzite.TF3ModelEditor")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        // The 3D preview needs a depth buffer.
        depth_buffer: 24,
        multisampling: view.anti_aliasing,
        ..Default::default()
    };
    let msaa = options.multisampling;
    let mut fallback = options.clone();
    let r = eframe::run_native(
        "TF3 model editor",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    // Not every driver offers multisampling, and asking for it can stop the window
    // opening at all: try again without it.
    if r.is_err() && msaa > 0 {
        crashlog::action(format!(
            "window failed with {msaa}x anti-aliasing, retrying without"
        ));
        fallback.multisampling = 0;
        return eframe::run_native(
            "TF3 model editor",
            fallback,
            Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
        );
    }
    r
}
