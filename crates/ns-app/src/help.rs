//! The help window: a general page and one page per node, in the language of
//! the interface.
//!
//! The pages are in `help/<language>/<page>.md`. Only a few marks are
//! understood: `## ` for a heading, `- ` for a list item, `![name]` alone on its
//! line for a picture of the guide; every other line is a paragraph.

use std::collections::HashMap;

use eframe::egui::{self, Id, TextureHandle, Ui};
use ns_core::NodeKind;
use rust_i18n::t;

use crate::viewer::{default_kinds, name};

/// The page that is not about one node.
pub const GENERAL: &str = "general";
/// The guide for beginners, with pictures.
pub const FIRST: &str = "first_episode";

macro_rules! pages {
    ($($page:literal),* $(,)?) => {
        /// The text of a page, in English for an unknown language.
        fn text(page: &str, language: &str) -> &'static str {
            match page {
                $($page => match language {
                    "fr" => include_str!(concat!("../help/fr/", $page, ".md")),
                    "nl" => include_str!(concat!("../help/nl/", $page, ".md")),
                    _ => include_str!(concat!("../help/en/", $page, ".md")),
                },)*
                _ => "",
            }
        }
    };
}

macro_rules! pictures {
    ($($name:literal),* $(,)?) => {
        /// A picture of the guide, as a PNG file: the editor in `language`.
        fn picture(name: &str, language: &str) -> Option<&'static [u8]> {
            match name {
                $($name => Some(match language {
                    "fr" => include_bytes!(concat!("../help/images/fr/", $name, ".png")),
                    "nl" => include_bytes!(concat!("../help/images/nl/", $name, ".png")),
                    _ => include_bytes!(concat!("../help/images/en/", $name, ".png")),
                }),)*
                _ => None,
            }
        }
    };
}

pictures!(
    "start", "voice", "listen", "cut", "music", "chapters", "export"
);

pages!(
    "general",
    "first_episode",
    "file",
    "video",
    "oscillator",
    "noise",
    "lfo",
    "envelope",
    "gain",
    "fade",
    "trim",
    "offset",
    "loop",
    "pan",
    "invert",
    "mixer",
    "concat",
    "splitter",
    "filter",
    "equalizer",
    "denoise",
    "gate",
    "duck",
    "de_esser",
    "compressor",
    "limiter",
    "normalize",
    "delay",
    "reverb",
    "pitch",
    "speed",
    "tempo",
    "reverse",
    "meter",
    "loudness",
    "waveform",
    "spectrum",
    "spectrogram",
    "output",
    "video_output",
);

/// The page about a node.
pub fn page(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::File { .. } => "file",
        NodeKind::Video { .. } => "video",
        NodeKind::Oscillator { .. } => "oscillator",
        NodeKind::Noise { .. } => "noise",
        NodeKind::Lfo { .. } => "lfo",
        NodeKind::Envelope { .. } => "envelope",
        NodeKind::Gain { .. } => "gain",
        NodeKind::Fade { .. } => "fade",
        NodeKind::Trim { .. } => "trim",
        NodeKind::Offset { .. } => "offset",
        NodeKind::Loop { .. } => "loop",
        NodeKind::Pan { .. } => "pan",
        NodeKind::Invert { .. } => "invert",
        NodeKind::Mixer { .. } => "mixer",
        NodeKind::Concat { .. } => "concat",
        NodeKind::Splitter => "splitter",
        NodeKind::Filter { .. } => "filter",
        NodeKind::Equalizer { .. } => "equalizer",
        NodeKind::Gate { .. } => "gate",
        NodeKind::Duck { .. } => "duck",
        NodeKind::DeEsser { .. } => "de_esser",
        NodeKind::Compressor { .. } => "compressor",
        NodeKind::Limiter { .. } => "limiter",
        NodeKind::Normalize { .. } => "normalize",
        NodeKind::Denoise { .. } => "denoise",
        NodeKind::Delay { .. } => "delay",
        NodeKind::Reverb { .. } => "reverb",
        NodeKind::Pitch { .. } => "pitch",
        NodeKind::Speed { .. } => "speed",
        NodeKind::Tempo { .. } => "tempo",
        NodeKind::Reverse => "reverse",
        NodeKind::Meter => "meter",
        NodeKind::Loudness => "loudness",
        NodeKind::Waveform => "waveform",
        NodeKind::Spectrum => "spectrum",
        NodeKind::Spectrogram => "spectrogram",
        NodeKind::Output => "output",
        NodeKind::VideoOutput => "video_output",
    }
}

#[derive(Default)]
pub struct Help {
    /// The page shown, or none while the window is closed.
    shown: Option<&'static str>,
    /// The window must come in front of the others.
    raise: bool,
    pictures: Pictures,
}

/// Those shown so far, by name and language.
type Pictures = HashMap<(String, String), TextureHandle>;

impl Help {
    pub fn open(&mut self, page: &'static str) {
        self.shown = Some(page);
        self.raise = true;
    }

    #[cfg(test)]
    pub fn shown(&self) -> Option<&'static str> {
        self.shown
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let Some(mut current) = self.shown else {
            return;
        };
        let mut open = true;
        let window = egui::Window::new(t!("help.title"))
            .id(Id::unique("help"))
            .open(&mut open)
            .default_size([800.0, 560.0])
            .default_pos([260.0, 80.0])
            .show(ctx, |ui| contents(ui, &mut current, &mut self.pictures));
        if std::mem::take(&mut self.raise)
            && let Some(window) = window
        {
            ctx.move_to_top(window.response.layer_id);
        }
        self.shown = open.then_some(current);
        if !open {
            self.pictures.clear();
        }
    }
}

/// The list of pages on the left, the chosen one on the right.
fn contents(ui: &mut Ui, current: &mut &'static str, pictures: &mut Pictures) {
    egui::Panel::left(Id::unique("help_pages")).show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.selectable_value(current, FIRST, t!("help.first"));
            ui.selectable_value(current, GENERAL, t!("help.general"));
            ui.separator();
            ui.weak(t!("help.nodes"));
            for kind in default_kinds() {
                ui.selectable_value(current, page(&kind), name(&kind));
            }
        });
    });
    egui::CentralPanel::default().show(ui, |ui| {
        // One scroll position per page.
        egui::ScrollArea::vertical()
            .id_salt(*current)
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.heading(title(current));
                render(ui, text(current, &rust_i18n::locale()), pictures);
            });
    });
}

fn title(shown: &str) -> String {
    if shown == FIRST {
        return t!("help.first").into_owned();
    }
    default_kinds()
        .iter()
        .find(|kind| page(kind) == shown)
        .map_or_else(|| t!("help.general").into_owned(), name)
}

/// The name in a line that stands for a picture.
fn picture_name(line: &str) -> Option<&str> {
    line.strip_prefix("![")?.strip_suffix(']')
}

/// Shows a picture at its size, or smaller if there is not enough room.
fn show_picture(ui: &mut Ui, name: &str, pictures: &mut Pictures) {
    let language = rust_i18n::locale().to_string();
    let Some(file) = picture(name, &language) else {
        return;
    };
    let key = (name.to_owned(), language);
    if !pictures.contains_key(&key)
        && let Ok(image) = eframe::icon_data::from_png_bytes(file)
    {
        let size = [image.width as usize, image.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
        let texture = ui
            .ctx()
            .load_texture(name, image, egui::TextureOptions::LINEAR);
        pictures.insert(key.clone(), texture);
    }
    if let Some(texture) = pictures.get(&key) {
        let room = egui::vec2(ui.available_width(), f32::INFINITY);
        ui.add_space(4.0);
        ui.add(egui::Image::new(texture).max_size(room).corner_radius(4));
        ui.add_space(4.0);
    }
}

fn render(ui: &mut Ui, text: &str, pictures: &mut Pictures) {
    for line in text.lines().filter(|line| !line.is_empty()) {
        if let Some(heading) = line.strip_prefix("## ") {
            ui.add_space(8.0);
            ui.strong(heading);
        } else if let Some(item) = line.strip_prefix("- ") {
            ui.horizontal_top(|ui| {
                ui.label("•");
                ui.add(egui::Label::new(item).wrap());
            });
        } else if let Some(name) = picture_name(line) {
            show_picture(ui, name, pictures);
        } else {
            ui.add(egui::Label::new(line).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_shows_all_its_pictures() {
        let mut total = 0;
        for language in ["en", "fr", "nl"] {
            let lines = text(FIRST, language).lines();
            let names: Vec<_> = lines.filter_map(picture_name).collect();
            assert_eq!(names.len(), 7, "{language}");
            for name in names {
                let file = picture(name, language).expect(name);
                total += file.len();
                let image = eframe::icon_data::from_png_bytes(file).unwrap();
                assert!(image.width > 200 && image.height > 30, "{language} {name}");
                // The playback bar has no words.
                if language != "en" && name != "listen" {
                    assert_ne!(Some(file), picture(name, "en"), "{language} {name}");
                }
            }
        }
        // They are part of the program.
        assert!(total < 1_200_000, "{total}");
    }

    #[test]
    fn every_page_is_written_in_all_languages() {
        let pages = default_kinds().iter().map(page).collect::<Vec<_>>();
        for page in [GENERAL, FIRST].into_iter().chain(pages) {
            for language in ["en", "fr", "nl"] {
                assert!(!text(page, language).trim().is_empty(), "{language} {page}");
            }
            // Not the English text copied over.
            assert_ne!(text(page, "fr"), text(page, "en"), "{page}");
            assert_ne!(text(page, "nl"), text(page, "en"), "{page}");
        }
    }
}
