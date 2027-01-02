//! The Shrink UVs window: gathers what a model uses of its textures on one smaller
//! sheet, so that a spliced model has one compact texture to paint. The work itself is
//! in `tpf3_formats::shrink`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use blueprint as theme;
use eframe::egui::{self, Color32, RichText, vec2};
use image::RgbaImage;
use tpf3_formats::fileops::{self, Done};
use tpf3_formats::shrink::{self, Kind, Layout, Survey};

use crate::app::{MalenApp, file_name};
use crate::mods::EditorConfig;

/// Longest side of the pictures, in pixels.
const PICTURE: u32 = 640;
const THUMB: u32 = 192;

type Job<T> = Receiver<Result<T, String>>;

struct Plan {
    layout: Layout,
    picture: RgbaImage,
}

pub struct ShrinkWindow {
    pub model: PathBuf,
    /// Folders nothing may be written to.
    protected: Vec<PathBuf>,
    looking: Option<Job<(Survey, Vec<RgbaImage>)>>,
    survey: Option<Arc<Survey>>,
    thumbs: Vec<egui::TextureHandle>,
    picked: Vec<bool>,
    /// `None` is the smallest sheet that keeps every pixel.
    size: Option<[u32; 2]>,
    /// That smallest sheet, once known.
    whole: Option<[u32; 2]>,
    planning: Option<Job<Plan>>,
    plan: Option<(Layout, egui::TextureHandle)>,
    writing: Option<Job<(Done, PathBuf)>>,
    done: Option<(Done, PathBuf)>,
    error: Option<String>,
}

enum Event {
    None,
    Close,
    /// Written: the new colour texture.
    Made(PathBuf),
    /// Taken back: the texture that is gone.
    Undone(PathBuf),
}

/// Run `f` on a thread of its own.
fn start<T: Send + 'static>(
    ctx: &egui::Context,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Option<Job<T>> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("shrink".into())
        .spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        })
        .ok()?;
    Some(rx)
}

/// What a job came to, once it has.
fn finished<T>(job: &mut Option<Job<T>>) -> Option<Result<T, String>> {
    let r = match job.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        Ok(r) => r,
        Err(TryRecvError::Disconnected) => Err("it stopped unexpectedly".into()),
    };
    *job = None;
    Some(r)
}

fn backup_dir() -> PathBuf {
    crate::crash_log_dir().join("backups")
}

fn upload(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let size = [img.width() as usize, img.height() as usize];
    let img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    ctx.load_texture(name, img, egui::TextureOptions::LINEAR)
}

fn by(size: [u32; 2]) -> String {
    format!("{} × {}", size[0], size[1])
}

impl ShrinkWindow {
    pub fn new(ctx: &egui::Context, model: PathBuf, cfg: &EditorConfig) -> Self {
        let (cfg, file) = (cfg.clone(), model.clone());
        let protected = cfg.protected_dirs();
        ShrinkWindow {
            model,
            protected,
            looking: start(ctx, move || {
                let ws = cfg.workspace(tpf3_formats::scene::mod_root_of(&file).as_deref());
                let s = Survey::of(&ws, &file)?;
                let thumbs = (0..s.sources.len())
                    .map(|i| s.preview_source(i, THUMB))
                    .collect::<Result<_, _>>()?;
                Ok((s, thumbs))
            }),
            survey: None,
            thumbs: Vec::new(),
            picked: Vec::new(),
            size: None,
            whole: None,
            planning: None,
            plan: None,
            writing: None,
            done: None,
            error: None,
        }
    }

    fn replan(&mut self, ctx: &egui::Context) {
        self.plan = None;
        self.planning = None;
        self.error = None;
        let Some(s) = self.survey.clone() else { return };
        if !self.picked.contains(&true) {
            return;
        }
        let (picked, size) = (self.picked.clone(), self.size);
        self.planning = start(ctx, move || {
            let layout = s.layout(&picked, size)?;
            let picture = s.preview(&layout, PICTURE)?;
            Ok(Plan { layout, picture })
        });
    }

    fn take_results(&mut self, ctx: &egui::Context) -> Event {
        match finished(&mut self.looking) {
            None => {}
            Some(Err(e)) => self.error = Some(e),
            Some(Ok((s, thumbs))) => {
                self.thumbs = thumbs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| upload(ctx, &format!("shrink-{i}"), t))
                    .collect();
                // Decals are pictures of their own, and MCE still changes them as such.
                self.picked = s.sources.iter().map(|s| !s.decal).collect();
                self.survey = Some(Arc::new(s));
                self.replan(ctx);
            }
        }
        match finished(&mut self.planning) {
            None => {}
            Some(Err(e)) => self.error = Some(e),
            Some(Ok(p)) => {
                if self.size.is_none() {
                    self.whole = Some(p.layout.size);
                }
                self.plan = Some((p.layout, upload(ctx, "shrink-after", &p.picture)));
            }
        }
        match finished(&mut self.writing) {
            None => {}
            Some(Err(e)) => self.error = Some(e),
            Some(Ok((done, colour))) => {
                self.done = Some((done, colour.clone()));
                return Event::Made(colour);
            }
        }
        Event::None
    }

    /// `unsaved` tells whether a texture is open with changes that aren't saved.
    fn show(&mut self, ctx: &egui::Context, unsaved: impl Fn(&Path) -> bool) -> Event {
        let mut event = self.take_results(ctx);
        let mut open = true;
        let room = ctx.content_rect().height();
        egui::Window::new("Shrink UVs")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(760.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.set_width(760.0);
                ui.label(RichText::new(file_name(&self.model)).strong());
                if let Some((done, colour)) = &self.done {
                    ui.label(format!("{}.", done.message));
                    ui.label(format!(
                        "{} is open now. The old textures are still there, for other models that use them.",
                        file_name(colour)
                    ));
                    if let Some(e) = &self.error {
                        ui.colored_label(theme::p().err, e);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                    theme::button_group(ui, |ui| {
                        if theme::button_ex(ui, "Done", theme::Kind::Primary, true).clicked() {
                            event = Event::Close;
                        }
                        if theme::button(ui, "Undo")
                            .on_hover_text("Put the model back as it was and delete the new files")
                            .clicked()
                        {
                            match fileops::undo(done, &backup_dir(), self.protected.clone()) {
                                Ok(_) => event = Event::Undone(colour.clone()),
                                Err(e) => self.error = Some(e),
                            }
                        }
                    });
                    });
                    return;
                }
                ui.label(
                    "Puts the parts of its textures that this model uses on one smaller sheet, and moves the UVs to match. The model looks the same. Nothing is turned or redrawn.",
                );
                ui.add_space(4.0);
                let Some(s) = self.survey.clone() else {
                    match &self.error {
                        Some(e) => ui.colored_label(theme::p().err, e),
                        None => ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Looking at what the model uses…");
                        }).response,
                    };
                    return;
                };
                if s.sources.is_empty() {
                    ui.label("None of this model's textures can be gathered.");
                    left_out(ui, &s);
                    return;
                }
                let busy = self.writing.is_some();
                let mut changed = false;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(330.0);
                        theme::section_label(ui, "Textures it uses");
                        egui::ScrollArea::vertical()
                            .id_salt("shrink-sources")
                            .max_height((room - 330.0).clamp(160.0, 420.0))
                            .show(ui, |ui| {
                                ui.add_enabled_ui(!busy, |ui| {
                                    changed |= self.sources_ui(ui, &s);
                                });
                                left_out(ui, &s);
                            });
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(400.0);
                        theme::section_label(ui, "New sheet");
                        ui.add_enabled_ui(!busy, |ui| changed |= self.size_ui(ui));
                        self.picture_ui(ui, &s);
                    });
                });
                if changed {
                    self.replan(ctx);
                }

                ui.add_space(4.0);
                if !s.borrowed.is_empty() {
                    let from: Vec<&str> = s.borrowed.iter().map(String::as_str).collect();
                    ui.label(
                        RichText::new(format!(
                            "Some textures come from {}. What the model uses of them is copied into your mod, so check that you may publish it.",
                            from.join(", ")
                        ))
                        .color(theme::p().warn),
                    );
                }
                let read_only = tpf3_formats::write::is_protected(&self.model, &self.protected);
                let open_changed = s
                    .sources
                    .iter()
                    .zip(&self.picked)
                    .filter(|(_, on)| **on)
                    .flat_map(|(s, _)| s.maps.values())
                    .find(|p| unsaved(p));
                let stop = if read_only {
                    Some("This model is in the game's or the Mod Hub's folder. Copy the mod to your staging area in MCE first.".to_string())
                } else {
                    open_changed.map(|p| format!("{} has changes that aren't saved. Save it first, so that they come along.", file_name(p)))
                };
                if let Some(why) = &stop {
                    ui.colored_label(theme::p().warn, why);
                }
                if let Some(e) = &self.error {
                    ui.colored_label(theme::p().err, e);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let ready = stop.is_none() && !busy && self.plan.is_some();
                    theme::button_group(ui, |ui| {
                        if theme::button_ex(ui, "Shrink", theme::Kind::Primary, ready).clicked() {
                            self.write(ctx, &s);
                        }
                        if theme::button_ex(ui, "Cancel", theme::Kind::Normal, !busy).clicked() {
                            event = Event::Close;
                        }
                    });
                    if busy {
                        ui.spinner();
                        ui.label("Making the textures…");
                    } else {
                        ui.label(
                            RichText::new("Makes new files and changes only this model. You can undo it right after.")
                                .color(theme::p().muted),
                        );
                    }
                });
            });
        // While it writes, closing would hide how it went.
        if !open && self.writing.is_none() && matches!(event, Event::None) {
            event = Event::Close;
        }
        event
    }

    fn sources_ui(&mut self, ui: &mut egui::Ui, s: &Survey) -> bool {
        let mut changed = false;
        for (i, src) in s.sources.iter().enumerate() {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut self.picked[i], "").changed();
                let size = self.thumbs[i].size_vec2();
                let (r, _) = ui.allocate_exact_size(vec2(84.0, 84.0), egui::Sense::hover());
                let fit = size * (84.0 / size.max_elem());
                let at = egui::Rect::from_center_size(r.center(), fit);
                egui::Image::new(&self.thumbs[i]).paint_at(ui, at);
                ui.vertical(|ui| {
                    let name = file_name(&src.maps[&Kind::Colour]);
                    ui.add(egui::Label::new(RichText::new(name).size(12.0)).truncate());
                    let more = match src.maps.len() - 1 {
                        0 => String::new(),
                        1 => ", and 1 map".into(),
                        n => format!(", and {n} maps"),
                    };
                    ui.label(
                        RichText::new(format!("{}{more}", by(src.size)))
                            .size(11.0)
                            .color(theme::p().muted),
                    );
                    ui.label(
                        RichText::new(format!("{:.0} % used", (src.used * 100.0).max(1.0)))
                            .size(11.0),
                    );
                    if src.decal {
                        ui.label(RichText::new("Decal").size(11.0).color(theme::p().info))
                            .on_hover_text(
                                "Left out to begin with: MCE can swap a decal's picture only while it has one of its own",
                            );
                    }
                })
                .response
                .on_hover_text(format!("Materials: {}", src.materials.join(", ")));
            });
        }
        changed
    }

    fn size_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let before = self.size;
        let whole = match self.whole {
            Some(s) => format!("{}, every pixel kept", by(s)),
            None => "Smallest that keeps every pixel".into(),
        };
        let shown = self.size.map_or(whole.clone(), by);
        egui::ComboBox::from_id_salt("shrink-size")
            .width(260.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.size, None, whole);
                let area = |s: [u32; 2]| s[0] as u64 * s[1] as u64;
                let most = self.whole.map_or(0, area);
                for s in shrink::sizes().into_iter().rev() {
                    if area(s) < most && s[0].min(s[1]) >= 256 {
                        ui.selectable_value(&mut self.size, Some(s), by(s));
                    }
                }
            });
        self.size != before
    }

    fn picture_ui(&self, ui: &mut egui::Ui, s: &Survey) {
        let (r, _) = ui.allocate_exact_size(vec2(400.0, 300.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 0.0, theme::p().viewport);
        let Some((l, tex)) = &self.plan else {
            if self.planning.is_some() {
                let at = egui::Rect::from_center_size(r.center(), vec2(24.0, 24.0));
                ui.put(at, egui::Spinner::new());
            } else {
                ui.label("Tick at least one texture.");
            }
            return;
        };
        let size = tex.size_vec2();
        let fit = size * (r.width() / size.x).min(r.height() / size.y);
        let at = egui::Rect::from_center_size(r.center(), fit);
        // The empty parts are see-through.
        ui.painter().rect_filled(at, 0.0, Color32::from_gray(70));
        egui::Image::new(tex).paint_at(ui, at);

        let pixels = |s: [u32; 2]| s[0] as f64 * s[1] as f64;
        let old: f64 = (s.sources.iter().zip(&self.picked))
            .filter(|(_, on)| **on)
            .map(|(s, _)| pixels(s.size))
            .sum();
        let new = pixels(l.size);
        let less = if new < old {
            format!("{:.0} % fewer pixels than now", (1.0 - new / old) * 100.0)
        } else {
            "no smaller than now".into()
        };
        ui.label(format!(
            "{}: {less}, {:.0} % filled.",
            by(l.size),
            l.filled * 100.0
        ));
        if l.scale < 1.0 {
            ui.colored_label(
                theme::p().warn,
                format!("Detail goes down to {:.0} % to fit.", l.scale * 100.0),
            );
        }
    }

    fn write(&mut self, ctx: &egui::Context, s: &Arc<Survey>) {
        let Some((layout, _)) = self.plan.clone() else {
            return;
        };
        self.error = None;
        let (s, protected) = (s.clone(), self.protected.clone());
        crashlog::action(format!("shrink UVs of {}", self.model.display()));
        self.writing = start(ctx, move || {
            let (change, colour) = s.build(&layout)?;
            Ok((s.commit(change, &backup_dir(), protected)?, colour))
        });
    }
}

fn left_out(ui: &mut egui::Ui, s: &Survey) {
    if s.left_out.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(
        RichText::new(format!("{} left as they are", s.left_out.len())).size(12.0),
    )
    .id_salt("shrink-left")
    .show(ui, |ui| {
        for l in &s.left_out {
            ui.label(
                RichText::new(format!("{}: {}", l.what, l.why))
                    .size(11.0)
                    .color(theme::p().muted),
            );
        }
    });
}

impl MalenApp {
    pub fn open_shrink(&mut self, ctx: &egui::Context) {
        let Some(model) = self.wrap.model().map(Path::to_path_buf) else {
            return;
        };
        let cfg = self.mods.cfg().clone();
        self.shrink = Some(ShrinkWindow::new(ctx, model, &cfg));
    }

    pub fn shrink_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.shrink.take() else {
            return;
        };
        let docs = &self.docs;
        let event = w.show(ctx, |p| {
            docs.iter().any(|d| {
                d.is_modified()
                    && d.path
                        .as_deref()
                        .is_some_and(|q| crate::io::same_file(p, q))
            })
        });
        match event {
            Event::None => self.shrink = Some(w),
            Event::Close => {}
            Event::Made(colour) => {
                self.settings
                    .wrap_models
                    .insert(colour.clone(), w.model.clone());
                self.reload_wrap(w.model.clone());
                self.open_path(&colour);
                self.shrink = Some(w);
            }
            Event::Undone(colour) => {
                self.settings.wrap_models.remove(&colour);
                if let Some(i) = self
                    .docs
                    .iter()
                    .position(|d| d.path.as_deref() == Some(&colour))
                {
                    self.close_doc(i, true);
                }
                self.reload_wrap(w.model.clone());
                self.notify("Undone: the model has its old textures and UVs again");
            }
        }
    }

    /// Read a model that changed again, and the list of textures with it.
    fn reload_wrap(&mut self, model: PathBuf) {
        self.wrap.unload();
        self.wrap.search_again();
        self.wrap.load(model);
        self.wrap_full = true;
        self.mods.reread_textures();
    }
}
