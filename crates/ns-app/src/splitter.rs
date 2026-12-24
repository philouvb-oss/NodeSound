//! The splitter: a node without settings, drawn as a dot, that hands the one
//! sound it receives to as many inputs as wanted.

use eframe::egui::{self, Color32, Frame, Id, Painter, Pos2, Rect, Stroke, Style, Ui, Vec2, vec2};
use egui_snarl::{
    InPinId, NodeId, OutPinId, Snarl,
    ui::{AnyPins, PinInfo, PinWireInfo, SnarlPin, SnarlStyle, WireStyle},
};
use ns_core::{NodeKind, PortKind};

use crate::{convert::EditorNode, theme::Colors};

/// Side of the node, which its ring fills.
pub const SIZE: f32 = 26.0;
/// How far below the top of its neighbours it goes when the nodes are tidied
/// up, for its dot to be level with their first pins.
pub const DROP: f32 = 31.0;
const DOT_RADIUS: f32 = 7.5;
/// The room that `egui-snarl` leaves at the start of every header.
const HEADER_SPACE: f32 = 14.0;

pub type Wire = (OutPinId, InPinId);

/// The end of a wire that the user is pulling.
#[derive(Clone, Copy, PartialEq)]
pub enum Pulled {
    FromInput,
    FromOutput,
}

/// A pin of any node.
pub enum Pin {
    Usual(PinInfo),
    /// The left half of the dot is the input, the right one the output.
    Half {
        dot: Pos2,
        side: Pulled,
        pulled: Option<Pulled>,
        color: Color32,
    },
}

impl Pin {
    pub fn half(
        snarl: &Snarl<EditorNode>,
        node: NodeId,
        side: Pulled,
        pulled: Option<Pulled>,
        colors: Colors,
    ) -> Self {
        let corner = snarl.get_node_info(node).map_or(Pos2::ZERO, |n| n.pos);
        Self::Half {
            dot: corner.round() + Vec2::splat(SIZE / 2.0),
            side,
            pulled,
            color: colors.audio_pin,
        }
    }
}

impl SnarlPin for Pin {
    fn pin_rect(&self, x: f32, y0: f32, y1: f32, size: f32) -> Rect {
        match self {
            Self::Usual(pin) => pin.pin_rect(x, y0, y1, size),
            Self::Half {
                dot, side, pulled, ..
            } => {
                let toward = match side {
                    Pulled::FromInput => -1.0,
                    Pulled::FromOutput => 1.0,
                };
                let center = *dot + vec2(toward * DOT_RADIUS / 2.0, 0.0);
                match pulled {
                    None => Rect::from_center_size(center, vec2(DOT_RADIUS, 2.0 * DOT_RADIUS)),
                    // A wire can only be dropped on the other half: that one
                    // takes the whole node, as half a dot is hard to aim at.
                    Some(pulled) if pulled == side => Rect::from_center_size(center, Vec2::ZERO),
                    Some(_) => Rect::from_center_size(*dot, Vec2::splat(SIZE)),
                }
            }
        }
    }

    fn draw(
        self,
        snarl_style: &SnarlStyle,
        style: &Style,
        rect: Rect,
        painter: &Painter,
    ) -> PinWireInfo {
        match self {
            Self::Usual(pin) => pin.draw(snarl_style, style, rect, painter),
            Self::Half {
                dot, side, color, ..
            } => {
                // The input, which comes first, draws the whole dot.
                if side == Pulled::FromInput {
                    let rect = Rect::from_center_size(dot, Vec2::splat(2.0 * DOT_RADIUS));
                    let pin = PinInfo::circle().with_fill(color);
                    return pin.draw(snarl_style, style, rect, painter);
                }
                PinWireInfo {
                    color,
                    style: WireStyle::Bezier5,
                }
            }
        }
    }
}

pub fn is_splitter(snarl: &Snarl<EditorNode>, node: NodeId) -> bool {
    snarl
        .get_node(node)
        .is_some_and(|node| node.kind == NodeKind::Splitter)
}

pub const FRAME: Frame = Frame::NONE;

/// Leaves nothing of what every node shows, such as the arrow that folds it.
pub fn apply_style(style: &mut Style) {
    style.spacing.item_spacing = Vec2::ZERO;
    style.spacing.icon_width = 0.0;
    let widgets = &mut style.visuals.widgets;
    for widget in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        widget.fg_stroke = Stroke::NONE;
    }
}

/// Gives the node its width; the pins complete its height.
pub fn header(ui: &mut Ui) {
    ui.allocate_space(vec2(SIZE - HEADER_SPACE, 1.0));
}

/// The ring, which moves the node.
pub fn ring(ui: &Ui, rect: Rect) {
    let visuals = ui.visuals();
    let stroke = if ui.rect_contains_pointer(rect) {
        Stroke::new(2.0, visuals.strong_text_color())
    } else {
        Stroke::new(1.0, visuals.weak_text_color())
    };
    let center = rect.min + Vec2::splat(SIZE / 2.0);
    ui.painter()
        .circle_stroke(center, SIZE / 2.0 - stroke.width / 2.0, stroke);
}

fn pulled_id() -> Id {
    Id::unique("pulled_wire")
}

/// Which end of a wire is being pulled, if any.
pub fn pulled(ctx: &egui::Context) -> Option<Pulled> {
    ctx.dragged_id()?;
    ctx.data(|data| data.get_temp(pulled_id()))
}

/// Remembers that a wire is pulled from the pin that comes next in `ui`.
pub fn watch_pin(ui: &Ui, side: Pulled) {
    if ui.ctx().drag_started_id() == Some(ui.next_auto_id()) {
        ui.data_mut(|data| data.insert_temp(pulled_id(), side));
    }
}

/// Forgets the wire once nothing is dragged.
pub fn forget_pulled(ctx: &egui::Context) {
    if ctx.dragged_id().is_none() {
        ctx.data_mut(|data| data.remove::<Pulled>(pulled_id()));
    }
}

/// The wire carrying sound that the pointer is over, and whether it was just
/// double-clicked. `ui` is the one in which the nodes are drawn.
pub fn wire_under_pointer(ui: &Ui, snarl: &Snarl<EditorNode>) -> Option<(Wire, bool)> {
    snarl
        .wires()
        .filter(|&(from, _)| carries_sound(snarl, from))
        .find_map(|wire| {
            // `egui-snarl` tells nothing about its wires, but it gives the one
            // under the pointer an identifier made this way.
            let response = ui.ctx().read_response(ui.make_persistent_id(wire))?;
            (response.hovered() || response.double_clicked())
                .then(|| (wire, response.double_clicked()))
        })
}

fn carries_sound(snarl: &Snarl<EditorNode>, from: OutPinId) -> bool {
    snarl
        .get_node(from.node)
        .is_some_and(|node| node.kind.output_kind(from.output) == PortKind::Audio)
}

/// Adds a splitter whose dot is at `position`.
pub fn add(snarl: &mut Snarl<EditorNode>, position: Pos2) -> NodeId {
    let corner = position - Vec2::splat(SIZE / 2.0);
    snarl.insert_node(corner.round(), NodeKind::Splitter.into())
}

fn input(node: NodeId) -> InPinId {
    InPinId { node, input: 0 }
}

fn output(node: NodeId) -> OutPinId {
    OutPinId { node, output: 0 }
}

/// Puts a splitter in the middle of a wire.
pub fn insert(snarl: &mut Snarl<EditorNode>, (from, to): Wire, position: Pos2) {
    if !snarl.disconnect(from, to) {
        return;
    }
    let node = add(snarl, position);
    snarl.connect(from, input(node));
    snarl.connect(output(node), to);
}

/// Ends the wire dropped at `position` with a splitter. Only a wire that
/// carries sound gets one.
pub fn end_wire(snarl: &mut Snarl<EditorNode>, pins: &AnyPins, position: Pos2) {
    match pins {
        // It has one input.
        &AnyPins::Out(&[from]) if carries_sound(snarl, from) => {
            let node = add(snarl, position);
            snarl.connect(from, input(node));
        }
        AnyPins::In(pins)
            if !pins.is_empty()
                && pins.iter().all(|pin| {
                    snarl
                        .get_node(pin.node)
                        .is_some_and(|node| node.kind.input_kind(pin.input) == PortKind::Audio)
                }) =>
        {
            let node = add(snarl, position);
            for &to in *pins {
                snarl.drop_inputs(to);
                snarl.connect(output(node), to);
            }
        }
        _ => {}
    }
}

/// Removes a splitter and wires what fed it to all that it fed.
pub fn remove(snarl: &mut Snarl<EditorNode>, node: NodeId) {
    let source = snarl.in_pin(input(node)).remotes.first().copied();
    let targets = snarl.out_pin(output(node)).remotes;
    snarl.remove_node(node);
    if let Some(from) = source {
        for to in targets {
            snarl.connect(from, to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ns_core::Waveshape;

    fn wires(snarl: &Snarl<EditorNode>) -> Vec<(usize, usize)> {
        let mut wires: Vec<_> = snarl
            .wires()
            .map(|(from, to)| (from.node.0, to.node.0))
            .collect();
        wires.sort_unstable();
        wires
    }

    #[test]
    fn removing_a_splitter_wires_its_source_to_all_that_it_fed() {
        let mut snarl = Snarl::new();
        let [source, split, a, b] = [(); 4].map(|()| add(&mut snarl, Pos2::ZERO));
        snarl.connect(output(source), input(split));
        for node in [a, b] {
            snarl.connect(output(split), input(node));
        }
        remove(&mut snarl, split);
        assert_eq!(wires(&snarl), [(0, 2), (0, 3)]);
        // Without a source, nothing is left to wire.
        remove(&mut snarl, source);
        assert_eq!(wires(&snarl), []);
    }

    #[test]
    fn only_a_dropped_wire_with_sound_gets_a_splitter() {
        let mut snarl = Snarl::new();
        let lfo = NodeKind::Lfo {
            wave: Waveshape::Sine,
            rate: 1.0,
        };
        let gain = NodeKind::Gain {
            db: 0.0,
            depth: 1.0,
        };
        let lfo = snarl.insert_node(Pos2::ZERO, lfo.into());
        let gain = snarl.insert_node(Pos2::ZERO, gain.into());
        let control = InPinId {
            node: gain,
            input: 1,
        };
        end_wire(&mut snarl, &AnyPins::Out(&[output(lfo)]), Pos2::ZERO);
        end_wire(&mut snarl, &AnyPins::In(&[control]), Pos2::ZERO);
        end_wire(
            &mut snarl,
            &AnyPins::In(&[input(gain), control]),
            Pos2::ZERO,
        );
        assert_eq!(snarl.nodes().count(), 2);
        end_wire(&mut snarl, &AnyPins::Out(&[output(gain)]), Pos2::ZERO);
        assert_eq!(wires(&snarl), [(1, 2)]);
    }
}
