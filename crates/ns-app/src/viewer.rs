//! How nodes look and react in the editor.

use std::path::Path;

use eframe::egui::{self, Color32, Pos2, Ui};
use egui_snarl::{
    InPin, NodeId, OutPin, Snarl,
    ui::{PinInfo, SnarlPin, SnarlViewer},
};
use ns_core::{NodeKind, creates_cycle};
use ns_media::Clip;
use rust_i18n::t;

use crate::library::{Library, State};

const AUDIO_PIN: Color32 = Color32::from_rgb(80, 200, 140);

/// The "add a node" entries, shared by the menu bar and the right-click menu.
pub fn add_node_menu(ui: &mut Ui) -> Option<NodeKind> {
    let kinds = [
        NodeKind::File {
            path: String::new(),
        },
        NodeKind::Gain { db: 0.0 },
        NodeKind::Mixer,
        NodeKind::Output,
    ];
    let mut chosen = None;
    for kind in kinds {
        if ui.button(name(&kind)).clicked() {
            chosen = Some(kind);
            ui.close();
        }
    }
    chosen
}

fn name(kind: &NodeKind) -> String {
    match kind {
        NodeKind::File { .. } => t!("node.file"),
        NodeKind::Gain { .. } => t!("node.gain"),
        NodeKind::Mixer => t!("node.mixer"),
        NodeKind::Output => t!("node.output"),
    }
    .into_owned()
}

fn file_body(ui: &mut Ui, path: &mut String, library: &mut Library) {
    ui.vertical(|ui| {
        // The node grows to fit its text.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.horizontal(|ui| {
            if path.is_empty() {
                ui.label(t!("node.no_file"));
            } else {
                let name = Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
                ui.label(name).on_hover_text(path.as_str());
            }
            if ui.button(t!("node.browse")).clicked()
                && let Some(chosen) = rfd::FileDialog::new()
                    .add_filter(t!("dialog.media_files"), MEDIA_EXTENSIONS)
                    .add_filter(t!("dialog.all_files"), &["*"])
                    .pick_file()
            {
                *path = chosen.to_string_lossy().into_owned();
                // Choosing a file again reloads it.
                library.forget(path);
            }
        });
        if path.is_empty() {
            return;
        }
        match library.get(path, ui.ctx()) {
            State::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("file.loading"));
                });
            }
            State::Ready(clip) => {
                ui.weak(describe(clip));
            }
            State::Failed(error) => {
                ui.colored_label(ui.visuals().error_fg_color, t!("file.unreadable"))
                    .on_hover_text(error.to_string());
            }
        }
    });
}

/// Duration, then what the file contains: `1:05.2 · 44.1 kHz · stereo · flac`.
fn describe(clip: &Clip) -> String {
    let channels = match clip.source.channels {
        1 => t!("file.mono").into_owned(),
        2 => t!("file.stereo").into_owned(),
        n => t!("file.channels", n = n).into_owned(),
    };
    format!(
        "{} · {} kHz · {channels} · {}",
        duration(clip.audio.seconds()),
        f64::from(clip.source.sample_rate) / 1000.0,
        clip.source.codec
    )
}

fn duration(seconds: f64) -> String {
    let tenths = (seconds * 10.0).round() as u64;
    let (hours, minutes) = (tenths / 36_000, tenths / 600 % 60);
    let seconds = (tenths % 600) as f64 / 10.0;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:04.1}")
    } else {
        format!("{minutes}:{seconds:04.1}")
    }
}

fn pin() -> impl SnarlPin + 'static {
    PinInfo::circle().with_fill(AUDIO_PIN)
}

/// Offered first in the file dialog; FFmpeg reads many more.
const MEDIA_EXTENSIONS: &[&str] = &[
    "wav", "flac", "mp3", "ogg", "oga", "opus", "m4a", "aac", "aiff", "aif", "wma", "wv", "ape",
    "ac3", "mka", "mp4", "mkv", "webm", "mov", "avi",
];

pub struct Viewer<'a> {
    pub library: &'a mut Library,
}

impl SnarlViewer<NodeKind> for Viewer<'_> {
    fn title(&mut self, node: &NodeKind) -> String {
        name(node)
    }

    fn inputs(&mut self, node: &NodeKind) -> usize {
        node.inputs()
    }

    fn show_input(
        &mut self,
        pin_id: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<NodeKind>,
    ) -> impl SnarlPin + 'static {
        if snarl[pin_id.id.node].inputs() > 1 {
            ui.label(t!("pin.input_n", n = pin_id.id.input + 1));
        } else {
            ui.label(t!("pin.input"));
        }
        pin()
    }

    fn outputs(&mut self, node: &NodeKind) -> usize {
        node.outputs()
    }

    fn show_output(
        &mut self,
        _: &OutPin,
        ui: &mut Ui,
        _: &mut Snarl<NodeKind>,
    ) -> impl SnarlPin + 'static {
        ui.label(t!("pin.output"));
        pin()
    }

    fn has_body(&mut self, node: &NodeKind) -> bool {
        matches!(node, NodeKind::File { .. } | NodeKind::Gain { .. })
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<NodeKind>,
    ) {
        match &mut snarl[node] {
            NodeKind::File { path } => file_body(ui, path, self.library),
            NodeKind::Gain { db } => {
                ui.add(egui::Slider::new(db, -60.0..=24.0).suffix(" dB"));
            }
            NodeKind::Mixer | NodeKind::Output => {}
        }
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<NodeKind>) {
        let wires = snarl.wires().map(|(from, to)| (from.node, to.node));
        if creates_cycle(wires, from.id.node, to.id.node) {
            return;
        }
        // One wire per input: the new one replaces the old one.
        snarl.drop_inputs(to.id);
        snarl.connect(from.id, to.id);
    }

    fn has_graph_menu(&mut self, _: Pos2, _: &mut Snarl<NodeKind>) -> bool {
        true
    }

    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut Ui, snarl: &mut Snarl<NodeKind>) {
        ui.label(t!("menu.add"));
        ui.separator();
        if let Some(kind) = add_node_menu(ui) {
            snarl.insert_node(pos, kind);
        }
    }

    fn has_node_menu(&mut self, _: &NodeKind) -> bool {
        true
    }

    fn show_node_menu(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<NodeKind>,
    ) {
        if ui.button(t!("menu.remove_node")).clicked() {
            snarl.remove_node(node);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(duration(0.0), "0:00.0");
        assert_eq!(duration(65.25), "1:05.3");
        assert_eq!(duration(59.96), "1:00.0");
        assert_eq!(duration(3_725.0), "1:02:05.0");
    }
}
