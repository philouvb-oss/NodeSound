//! Copying, pasting and removing nodes.

use std::collections::{HashMap, HashSet};

use eframe::egui::{Pos2, Vec2, pos2};
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use ns_core::{Connection, Graph};

use crate::{
    convert::{EditorNode, to_graph},
    splitter,
};

/// How far a copy goes from what it would hide.
const STEP: Vec2 = Vec2::splat(30.0);

/// What to do with nodes, asked by a menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Cut,
    Copy,
    Duplicate,
    Remove,
}

/// These nodes and the wires between them.
pub fn extract(snarl: &Snarl<EditorNode>, nodes: &[NodeId]) -> Graph {
    let kept: HashSet<_> = nodes.iter().map(|node| node.0).collect();
    let kept = |node: u32| kept.contains(&(node as usize));
    let mut graph = to_graph(snarl);
    graph.nodes.retain(|node| kept(node.id));
    graph
        .connections
        .retain(|wire| kept(wire.from.node) && kept(wire.to.node));
    graph
}

/// The top left corner of the nodes. None if there are none.
fn corner(graph: &Graph) -> Option<Pos2> {
    let corners = graph.nodes.iter().map(|node| Pos2::from(node.pos));
    corners.reduce(Pos2::min)
}

/// Adds a copy of a validated graph with its top left corner at `position`, or
/// a little further if it would exactly cover a node.
pub fn insert(snarl: &mut Snarl<EditorNode>, graph: &Graph, position: Pos2) {
    let Some(corner) = corner(graph) else {
        return;
    };
    let mut offset = position - corner;
    let covers = |snarl: &Snarl<EditorNode>, offset: Vec2| {
        graph.nodes.iter().any(|node| {
            let copy = Pos2::from(node.pos) + offset;
            let mut others = snarl.nodes_info();
            others.any(|other| (other.pos - copy).abs().max_elem() < 1.0)
        })
    };
    while covers(snarl, offset) {
        offset += STEP;
    }
    let ids: HashMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| {
            let pos = pos2(node.pos[0], node.pos[1]) + offset;
            (node.id, snarl.insert_node(pos, node.into()))
        })
        .collect();
    for Connection { from, to } in &graph.connections {
        snarl.connect(
            OutPinId {
                node: ids[&from.node],
                output: from.port,
            },
            InPinId {
                node: ids[&to.node],
                input: to.port,
            },
        );
    }
}

/// Adds a copy of these nodes next to them.
pub fn duplicate(snarl: &mut Snarl<EditorNode>, nodes: &[NodeId]) {
    let graph = extract(snarl, nodes);
    if let Some(corner) = corner(&graph) {
        insert(snarl, &graph, corner + STEP);
    }
}

/// Removes these nodes. The sound goes on without a removed splitter.
pub fn remove(snarl: &mut Snarl<EditorNode>, nodes: &[NodeId]) {
    for &node in nodes {
        if splitter::is_splitter(snarl, node) {
            splitter::remove(snarl, node);
        } else {
            snarl.remove_node(node);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ns_core::{NodeKind, from_text, to_text};

    fn wire(snarl: &mut Snarl<EditorNode>, from: NodeId, to: NodeId) {
        let from = OutPinId {
            node: from,
            output: 0,
        };
        snarl.connect(from, InPinId { node: to, input: 0 });
    }

    /// A chain of three nodes, the last one disabled.
    fn chain() -> (Snarl<EditorNode>, [NodeId; 3]) {
        let mut snarl = Snarl::new();
        let kinds = [NodeKind::Reverse, NodeKind::Waveform, NodeKind::Output];
        let mut x = 0.0;
        let nodes = kinds.map(|kind| {
            x += 200.0;
            snarl.insert_node(pos2(x, 50.0), kind.into())
        });
        wire(&mut snarl, nodes[0], nodes[1]);
        wire(&mut snarl, nodes[1], nodes[2]);
        snarl[nodes[2]].disabled = true;
        (snarl, nodes)
    }

    #[test]
    fn only_inner_wires_are_copied() {
        let (snarl, nodes) = chain();
        let graph = extract(&snarl, &nodes[1..]);
        assert_eq!(graph.nodes.len(), 2);
        assert_eq!(graph.connections.len(), 1);
        assert!(graph.validate().is_ok());
    }

    #[test]
    fn pasted_nodes_keep_their_layout_and_settings() {
        let (snarl, nodes) = chain();
        let text = to_text(&extract(&snarl, &nodes[1..])).unwrap();
        let mut other = Snarl::new();
        other.insert_node(pos2(0.0, 0.0), NodeKind::Meter.into());
        insert(&mut other, &from_text(&text).unwrap(), pos2(10.0, 20.0));
        let graph = to_graph(&other);
        let nodes = &graph.nodes[1..];
        assert_eq!(nodes[0].pos, [10.0, 20.0]);
        assert_eq!(nodes[1].pos, [210.0, 20.0]);
        assert!(!nodes[0].disabled && nodes[1].disabled);
        let wire = graph.connections[0];
        assert_eq!((wire.from.node, wire.to.node), (nodes[0].id, nodes[1].id));
    }

    #[test]
    fn copies_never_hide_each_other() {
        let (mut snarl, nodes) = chain();
        for _ in 0..3 {
            duplicate(&mut snarl, &nodes);
        }
        let places: HashSet<_> = snarl
            .nodes_info()
            .map(|node| (node.pos.x as i32, node.pos.y as i32))
            .collect();
        assert_eq!(places.len(), 12);
    }

    #[test]
    fn a_removed_splitter_lets_the_sound_through() {
        let (mut snarl, nodes) = chain();
        let from = snarl.in_pin(InPinId {
            node: nodes[1],
            input: 0,
        });
        splitter::insert(&mut snarl, (from.remotes[0], from.id), pos2(0.0, 0.0));
        let dot = snarl
            .node_ids()
            .find(|(_, node)| node.kind == NodeKind::Splitter)
            .map(|(id, _)| id)
            .unwrap();
        remove(&mut snarl, &[dot]);
        assert_eq!(snarl.wires().count(), 2);
        remove(&mut snarl, &nodes);
        assert_eq!(snarl.nodes().count(), 0);
    }

    #[test]
    fn other_texts_are_refused() {
        let (snarl, nodes) = chain();
        let text = to_text(&extract(&snarl, &nodes)).unwrap();
        assert!(from_text(&text).is_some());
        let newer = text.replace("nodes\":1", "nodes\":2");
        assert_ne!(newer, text);
        // The wires no longer lead anywhere.
        let broken = text.replace("\"id\":1", "\"id\":7");
        assert_ne!(broken, text);
        for other in ["", "hello", "{}", "[1, 2]", &newer, &broken] {
            assert_eq!(from_text(other), None, "{other}");
        }
    }
}
