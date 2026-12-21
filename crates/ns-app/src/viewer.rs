//! How nodes look and react in the editor.

use std::path::Path;

use eframe::egui::{self, Color32, Pos2, Ui};
use egui_snarl::{
    InPin, InPinId, NodeId, OutPin, Snarl,
    ui::{PinInfo, SnarlPin, SnarlViewer},
};
use ns_core::{MAX_INPUTS, NodeKind, creates_cycle};
use ns_media::Clip;
use rust_i18n::t;

use crate::{
    format::duration,
    library::{Library, State},
    playback::Playback,
    views::Views,
};

const AUDIO_PIN: Color32 = Color32::from_rgb(80, 200, 140);

/// The "add a node" entries, shared by the menu bar and the right-click menu.
pub fn add_node_menu(ui: &mut Ui) -> Option<NodeKind> {
    let kinds = [
        NodeKind::File {
            path: String::new(),
        },
        NodeKind::Gain { db: 0.0 },
        NodeKind::Fade {
            fade_in: 1.0,
            fade_out: 1.0,
        },
        NodeKind::Trim {
            head: 0.0,
            tail: 0.0,
        },
        NodeKind::Pan { pan: 0.0 },
        NodeKind::Mixer { inputs: 2 },
        NodeKind::Concat { inputs: 2 },
        NodeKind::Meter,
        NodeKind::Waveform,
        NodeKind::Spectrum,
        NodeKind::Spectrogram,
        NodeKind::Output,
    ];
    let mut chosen = None;
    for kind in kinds {
        if matches!(kind, NodeKind::Meter | NodeKind::Output) {
            ui.separator();
        }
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
        NodeKind::Fade { .. } => t!("node.fade"),
        NodeKind::Trim { .. } => t!("node.trim"),
        NodeKind::Pan { .. } => t!("node.pan"),
        NodeKind::Mixer { .. } => t!("node.mixer"),
        NodeKind::Concat { .. } => t!("node.concat"),
        NodeKind::Meter => t!("node.meter"),
        NodeKind::Waveform => t!("node.waveform"),
        NodeKind::Spectrum => t!("node.spectrum"),
        NodeKind::Spectrogram => t!("node.spectrogram"),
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

/// Labelled durations, in seconds.
fn times(ui: &mut Ui, fields: [(&str, &mut f64); 2]) {
    ui.vertical(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for (label, value) in fields {
            ui.horizontal(|ui| {
                ui.label(t!(label));
                ui.add(
                    egui::DragValue::new(value)
                        .range(0.0..=36_000.0)
                        .speed(0.05)
                        .max_decimals(3)
                        .suffix(" s"),
                );
            });
        }
    });
}

/// Buttons to add or remove inputs.
fn input_count(ui: &mut Ui, inputs: &mut usize) {
    ui.horizontal(|ui| {
        let fewer = ui.add_enabled(*inputs > 2, egui::Button::new("−"));
        if fewer.on_hover_text(t!("node.remove_input")).clicked() {
            *inputs -= 1;
        }
        let more = ui.add_enabled(*inputs < MAX_INPUTS, egui::Button::new("+"));
        if more.on_hover_text(t!("node.add_input")).clicked() {
            *inputs += 1;
        }
    });
}

/// How a pan position is written: centre, or how far to one side.
fn balance(pan: f64) -> String {
    let percent = (pan.abs() * 100.0).round();
    if percent == 0.0 {
        t!("pan.center").into_owned()
    } else if pan < 0.0 {
        t!("pan.left", n = percent).into_owned()
    } else {
        t!("pan.right", n = percent).into_owned()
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
    pub views: &'a mut Views,
    pub playback: &'a Playback,
    /// Position chosen by clicking in a view.
    pub seek: Option<u64>,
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
        !matches!(node, NodeKind::Output)
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<NodeKind>,
    ) {
        let before = snarl[node].inputs();
        let id = u32::try_from(node.0).expect("node id fits in u32");
        match &mut snarl[node] {
            NodeKind::File { path } => file_body(ui, path, self.library),
            NodeKind::Gain { db } => {
                ui.add(egui::Slider::new(db, -60.0..=24.0).suffix(" dB"));
            }
            NodeKind::Fade { fade_in, fade_out } => {
                times(ui, [("fade.in", fade_in), ("fade.out", fade_out)]);
            }
            NodeKind::Trim { head, tail } => {
                times(ui, [("trim.head", head), ("trim.tail", tail)]);
            }
            NodeKind::Pan { pan } => {
                ui.add(egui::Slider::new(pan, -1.0..=1.0).custom_formatter(|v, _| balance(v)));
            }
            NodeKind::Mixer { inputs } | NodeKind::Concat { inputs } => input_count(ui, inputs),
            kind @ (NodeKind::Meter
            | NodeKind::Waveform
            | NodeKind::Spectrum
            | NodeKind::Spectrogram) => {
                let offset = self.playback.offset(id);
                let time = self.playback.position() as i64 + offset;
                if let Some(chosen) = self.views.show(ui, id, kind, time) {
                    self.seek = Some(u64::try_from(chosen - offset).unwrap_or(0));
                }
            }
            NodeKind::Output => {}
        }
        // Unplug the wires of removed inputs.
        for input in snarl[node].inputs()..before {
            snarl.drop_inputs(InPinId { node, input });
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
