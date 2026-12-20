//! How nodes look and react in the editor.

use eframe::egui::{self, Color32, Pos2, Ui};
use egui_snarl::{
    InPin, NodeId, OutPin, Snarl,
    ui::{PinInfo, SnarlPin, SnarlViewer},
};
use ns_core::{NodeKind, creates_cycle};
use rust_i18n::t;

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

fn pin() -> impl SnarlPin + 'static {
    PinInfo::circle().with_fill(AUDIO_PIN)
}

pub struct Viewer;

impl SnarlViewer<NodeKind> for Viewer {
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
            NodeKind::File { path } => {
                let label = std::path::Path::new(path).file_name().map_or_else(
                    || t!("node.no_file").into_owned(),
                    |name| name.to_string_lossy().into_owned(),
                );
                ui.label(label);
                if ui.button(t!("node.browse")).clicked()
                    && let Some(chosen) = rfd::FileDialog::new().pick_file()
                {
                    *path = chosen.to_string_lossy().into_owned();
                }
            }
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
