//! The help window: a general page and one page per node, in the language of
//! the interface.
//!
//! The pages are in `help/<language>/<page>.md`. Only a few marks are
//! understood: `## ` for a heading, `- ` for a list item; every other line is a
//! paragraph.

use eframe::egui::{self, Id, Ui};
use ns_core::NodeKind;
use rust_i18n::t;

use crate::viewer::{default_kinds, name};

/// The page that is not about one node.
pub const GENERAL: &str = "general";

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

pages!(
    "general",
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
}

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
            .default_size([680.0, 480.0])
            .default_pos([260.0, 80.0])
            .show(ctx, |ui| contents(ui, &mut current));
        if std::mem::take(&mut self.raise)
            && let Some(window) = window
        {
            ctx.move_to_top(window.response.layer_id);
        }
        self.shown = open.then_some(current);
    }
}

/// The list of pages on the left, the chosen one on the right.
fn contents(ui: &mut Ui, current: &mut &'static str) {
    egui::Panel::left(Id::unique("help_pages")).show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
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
                render(ui, text(current, &rust_i18n::locale()));
            });
    });
}

fn title(shown: &str) -> String {
    default_kinds()
        .iter()
        .find(|kind| page(kind) == shown)
        .map_or_else(|| t!("help.general").into_owned(), name)
}

fn render(ui: &mut Ui, text: &str) {
    for line in text.lines().filter(|line| !line.is_empty()) {
        if let Some(heading) = line.strip_prefix("## ") {
            ui.add_space(8.0);
            ui.strong(heading);
        } else if let Some(item) = line.strip_prefix("- ") {
            ui.horizontal_top(|ui| {
                ui.label("•");
                ui.add(egui::Label::new(item).wrap());
            });
        } else {
            ui.add(egui::Label::new(line).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_written_in_all_languages() {
        let pages = default_kinds().iter().map(page).collect::<Vec<_>>();
        for page in [GENERAL].into_iter().chain(pages) {
            for language in ["en", "fr", "nl"] {
                assert!(!text(page, language).trim().is_empty(), "{language} {page}");
            }
            // Not the English text copied over.
            assert_ne!(text(page, "fr"), text(page, "en"), "{page}");
            assert_ne!(text(page, "nl"), text(page, "en"), "{page}");
        }
    }
}
