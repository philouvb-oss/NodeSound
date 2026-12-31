//! The window with the title, the author, the cover and the chapters of the
//! project.

use std::path::Path;

use eframe::egui::{self, Id, TextureHandle, Ui};
use ns_core::{Chapter, Info};
use ns_media::MediaError;
use rust_i18n::t;

use crate::{
    choose,
    errors::Translate,
    files,
    format::clock,
    job::{Job, Progress},
    playback::Playback,
};

/// Longest time of a chapter, in seconds.
const LONGEST: f64 = 360_000.0;
/// Side of the cover in the window, in points.
const COVER: f32 = 96.0;
/// Largest side that podcast stores take, in pixels.
const LARGEST: u32 = 3000;

/// The image with its real width and height, or why there is none.
type Image = Result<(TextureHandle, u32, u32), String>;

/// The cover as last read.
pub struct Shown {
    pub path: String,
    /// None while it is read.
    image: Option<Image>,
    job: Job<Image>,
}

impl Shown {
    pub fn read(path: &str, ctx: &egui::Context) -> Self {
        let side = (COVER * ctx.pixels_per_point()).ceil() as u32;
        let (file, painter) = (path.to_owned(), ctx.clone());
        let job = Job::start(ctx, move |_| {
            let image = ns_media::cover_preview(&file, side)
                .map(|(picture, width, height)| {
                    let size = [picture.width, picture.height];
                    let image = egui::ColorImage::from_rgb(size, &picture.rgb);
                    let options = egui::TextureOptions::LINEAR;
                    let texture = painter.load_texture("cover", image, options);
                    (texture, width, height)
                })
                .map_err(|error| match error {
                    // The window tells the rest.
                    MediaError::Cover { error, .. } => error.translated(),
                    error => error.translated(),
                });
            Some(image)
        });
        Self {
            path: path.to_owned(),
            image: None,
            job,
        }
    }

    /// None while it is read.
    pub fn image(&mut self) -> Option<&Image> {
        if self.image.is_none() {
            self.image = match self.job.poll() {
                Progress::Working => None,
                Progress::Done(image) => Some(image),
                Progress::Stopped | Progress::Failed => {
                    Some(Err(t!("error.internal").into_owned()))
                }
            };
        }
        self.image.as_ref()
    }
}

#[derive(Default)]
pub struct InfoWindow {
    open: bool,
    /// The window must come in front of the others.
    raise: bool,
    /// None until it is needed.
    shown: Option<Shown>,
}

impl InfoWindow {
    pub fn open(&mut self) {
        self.open = true;
        self.raise = true;
        // The file may have changed.
        self.shown = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, info: &mut Info, playback: &mut Playback) {
        let window = egui::Window::new(t!("info.title"))
            .id(Id::unique("info"))
            .open(&mut self.open)
            .default_width(460.0)
            .default_pos([360.0, 60.0])
            .show(ctx, |ui| {
                texts(ui, info);
                ui.separator();
                cover(ui, &mut info.cover, &mut self.shown);
                ui.separator();
                chapters(ui, info, playback);
            });
        if std::mem::take(&mut self.raise)
            && let Some(window) = window
        {
            ctx.move_to_top(window.response.layer_id);
        }
    }
}

/// Adds a chapter where the sound is.
pub fn add_chapter(info: &mut Info, playback: &Playback) {
    if playback.ready() {
        let title = t!("info.chapter", n = info.chapters.len() + 1);
        info.add_chapter(playback.seconds(), title.into_owned());
    }
}

fn texts(ui: &mut Ui, info: &mut Info) {
    egui::Grid::new("info_texts").num_columns(2).show(ui, |ui| {
        for (label, text) in [
            ("info.name", &mut info.title),
            ("info.artist", &mut info.artist),
            ("info.album", &mut info.album),
            ("info.year", &mut info.year),
            ("info.genre", &mut info.genre),
        ] {
            let label = ui.label(t!(label));
            let field = egui::TextEdit::singleline(text).desired_width(340.0);
            ui.add(field).labelled_by(label.id);
            ui.end_row();
        }
        let label = ui.label(t!("info.comment"));
        let field = egui::TextEdit::multiline(&mut info.comment)
            .desired_width(340.0)
            .desired_rows(2);
        ui.add(field).labelled_by(label.id);
        ui.end_row();
    });
}

fn cover(ui: &mut Ui, path: &mut String, shown: &mut Option<Shown>) {
    ui.strong(t!("info.cover"));
    if shown.as_ref().is_some_and(|shown| shown.path != *path) {
        *shown = None;
    }
    if path.is_empty() {
        ui.weak(t!("info.cover_hint"));
    } else {
        let shown = shown.get_or_insert_with(|| Shown::read(path, ui.ctx()));
        ui.horizontal(|ui| {
            let image = shown.image();
            match image {
                Some(Ok((texture, ..))) => {
                    ui.add(egui::Image::new(texture).max_size([COVER; 2].into()));
                }
                Some(Err(_)) => {}
                None => {
                    ui.spinner();
                }
            }
            ui.vertical(|ui| {
                let name = Path::new(path.as_str()).file_name().unwrap_or_default();
                ui.add(egui::Label::new(name.to_string_lossy()).truncate())
                    .on_hover_text(path.as_str());
                let warning = match image {
                    None => None,
                    Some(Ok((_, width, height))) => {
                        ui.weak(format!("{width} × {height}"));
                        advice(*width, *height).map(|key| (t!(key), None))
                    }
                    Some(Err(error)) => Some((t!("info.cover_unreadable"), Some(error))),
                };
                if let Some((text, error)) = warning {
                    let color = ui.visuals().warn_fg_color;
                    let label = ui.colored_label(color, format!("⚠ {text}"));
                    if let Some(error) = error {
                        label.on_hover_text(error);
                    }
                }
            });
        });
    }
    ui.horizontal(|ui| {
        let key = Id::unique("choose cover");
        if ui.button(t!("info.cover_choose")).clicked() {
            choose::ask_one(ui.ctx(), key, || {
                rfd::FileDialog::new()
                    .add_filter("JPEG, PNG", &["jpg", "jpeg", "png", "JPG", "JPEG", "PNG"])
                    .pick_file()
            });
        }
        if let Some(chosen) = choose::answer_one(ui.ctx(), key)
            && let Some(chosen) = files::text(ui.ctx(), &chosen)
        {
            *path = chosen;
            *shown = None;
        }
        if !path.is_empty() && ui.button(t!("info.cover_remove")).clicked() {
            path.clear();
        }
    });
}

/// What podcast stores would say against an image of this size.
fn advice(width: u32, height: u32) -> Option<&'static str> {
    if width != height {
        Some("info.cover_not_square")
    } else if width > LARGEST {
        Some("info.cover_large")
    } else {
        None
    }
}

fn chapters(ui: &mut Ui, info: &mut Info, playback: &mut Playback) {
    ui.strong(t!("info.chapters"));
    let mut removed = None;
    if info.chapters.is_empty() {
        ui.weak(t!("info.no_chapters"));
    }
    egui::ScrollArea::vertical()
        .max_height(240.0)
        .show(ui, |ui| {
            for (index, chapter) in info.chapters.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    if chapter_row(ui, chapter, playback) {
                        removed = Some(index);
                    }
                });
            }
        });
    if let Some(index) = removed {
        info.chapters.remove(index);
    }
    let add = egui::Button::new(t!("info.add")).shortcut_text("c");
    if ui.add_enabled(playback.ready(), add).clicked() {
        add_chapter(info, playback);
    }
}

/// Returns whether the chapter is to be removed.
fn chapter_row(ui: &mut Ui, chapter: &mut Chapter, playback: &mut Playback) -> bool {
    let go = ui.add_enabled(playback.ready(), egui::Button::new("▶"));
    if go.on_hover_text(t!("info.go")).clicked() {
        playback.seek_seconds(chapter.time);
    }
    let time = egui::DragValue::new(&mut chapter.time)
        .range(0.0..=LONGEST)
        .speed(0.05)
        .custom_formatter(|time, _| clock(time, 2))
        .custom_parser(read_time);
    ui.add_sized([80.0, ui.spacing().interact_size.y], time)
        .on_hover_text(t!("info.time_hint"));
    ui.add(egui::TextEdit::singleline(&mut chapter.title).desired_width(260.0));
    let removed = ui.button("🗑").on_hover_text(t!("info.remove")).clicked();
    if playback.ready() && chapter.time >= playback.length() {
        ui.colored_label(ui.visuals().warn_fg_color, "⚠")
            .on_hover_text(t!("info.after_end"));
    }
    removed
}

/// Reads `90`, `1:30` or `1:02:03.5`.
fn read_time(text: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in text.trim().replace(',', ".").split(':') {
        let part: f64 = part.trim().parse().ok()?;
        if !part.is_finite() || part < 0.0 {
            return None;
        }
        seconds = seconds * 60.0 + part;
    }
    Some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advises_on_covers() {
        assert_eq!(advice(3000, 3000), None);
        assert_eq!(advice(3000, 2000), Some("info.cover_not_square"));
        assert_eq!(advice(4000, 4000), Some("info.cover_large"));
    }

    #[test]
    fn reads_times() {
        assert_eq!(read_time("90"), Some(90.0));
        assert_eq!(read_time(" 1:30,5 "), Some(90.5));
        assert_eq!(read_time("1:02:03.5"), Some(3723.5));
        assert_eq!(read_time(&clock(3723.25, 2)), Some(3723.25));
        for wrong in ["", "a", "1:", "-3", "inf"] {
            assert_eq!(read_time(wrong), None, "{wrong}");
        }
    }
}
