//! The window with the title, the author and the chapters of the project.

use eframe::egui::{self, Id, Ui};
use ns_core::{Chapter, Info};
use rust_i18n::t;

use crate::{format::clock, playback::Playback};

/// Longest time of a chapter, in seconds.
const LONGEST: f64 = 360_000.0;

#[derive(Default)]
pub struct InfoWindow {
    open: bool,
    /// The window must come in front of the others.
    raise: bool,
}

impl InfoWindow {
    pub fn open(&mut self) {
        self.open = true;
        self.raise = true;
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
