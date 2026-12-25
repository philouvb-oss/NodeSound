//! Between the editor's graph (`Snarl`) and the stored one (`ns_core::Graph`).

use std::collections::HashMap;

use eframe::egui::pos2;
use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use ns_core::{Connection, Graph, Node, NodeKind, Port};

/// A node as the editor holds it.
#[derive(Clone)]
pub struct EditorNode {
    pub kind: NodeKind,
    /// Left out of what is heard and exported.
    pub disabled: bool,
}

impl From<NodeKind> for EditorNode {
    fn from(kind: NodeKind) -> Self {
        Self {
            kind,
            disabled: false,
        }
    }
}

impl From<&Node> for EditorNode {
    fn from(node: &Node) -> Self {
        Self {
            kind: node.kind.clone(),
            disabled: node.disabled,
        }
    }
}

pub fn to_graph(snarl: &Snarl<EditorNode>) -> Graph {
    let id = |node: NodeId| u32::try_from(node.0).expect("node id fits in u32");
    let nodes = snarl
        .nodes_pos_ids()
        .map(|(number, pos, node)| Node {
            id: id(number),
            kind: node.kind.clone(),
            pos: [pos.x, pos.y],
            disabled: node.disabled,
        })
        .collect();
    let mut connections: Vec<_> = snarl
        .wires()
        .map(|(from, to)| Connection {
            from: Port {
                node: id(from.node),
                port: from.output,
            },
            to: Port {
                node: id(to.node),
                port: to.input,
            },
        })
        .collect();
    // Wires are unordered in the editor: sort them so graphs can be compared.
    connections.sort_unstable();
    Graph {
        nodes,
        connections,
        ..Graph::default()
    }
}

/// Rebuilds a graph that came from the editor, keeping the numbers of its
/// nodes, so that it compares equal to what it was.
pub fn restore(graph: &Graph) -> Snarl<EditorNode> {
    let mut nodes: Vec<_> = graph.nodes.iter().collect();
    nodes.sort_unstable_by_key(|node| node.id);
    let mut snarl = Snarl::new();
    // The editor numbers nodes in order: fill the gaps, then empty them.
    let mut gaps = Vec::new();
    let mut next = 0;
    for node in nodes {
        for _ in next..node.id {
            gaps.push(snarl.insert_node(pos2(0.0, 0.0), NodeKind::Output.into()));
        }
        next = node.id + 1;
        snarl.insert_node(pos2(node.pos[0], node.pos[1]), node.into());
    }
    for gap in gaps {
        snarl.remove_node(gap);
    }
    for Connection { from, to } in &graph.connections {
        snarl.connect(
            OutPinId {
                node: NodeId(from.node as usize),
                output: from.port,
            },
            InPinId {
                node: NodeId(to.node as usize),
                input: to.port,
            },
        );
    }
    snarl
}

/// Builds the editor's graph from a validated one.
pub fn from_graph(graph: &Graph) -> Snarl<EditorNode> {
    let mut snarl = Snarl::new();
    let ids: HashMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| {
            let pos = pos2(node.pos[0], node.pos[1]);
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
    snarl
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_keeps_node_numbers() {
        let mut snarl: Snarl<EditorNode> = Snarl::new();
        let first = snarl.insert_node(pos2(0.0, 0.0), NodeKind::Meter.into());
        let second = snarl.insert_node(pos2(1.0, 2.0), NodeKind::Waveform.into());
        let third = snarl.insert_node(pos2(3.0, 4.0), NodeKind::Output.into());
        snarl.connect(
            OutPinId {
                node: second,
                output: 0,
            },
            InPinId {
                node: third,
                input: 0,
            },
        );
        snarl[third].disabled = true;
        snarl.remove_node(first);
        let graph = to_graph(&snarl);
        assert_eq!(to_graph(&restore(&graph)), graph);
    }

    #[test]
    fn round_trip() {
        let graph = Graph {
            nodes: vec![
                Node {
                    id: 0,
                    kind: NodeKind::File {
                        path: "a.wav".into(),
                    },
                    pos: [0.0, 0.0],
                    disabled: false,
                },
                Node {
                    id: 1,
                    kind: NodeKind::Output,
                    pos: [200.0, 40.0],
                    disabled: true,
                },
            ],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        assert_eq!(to_graph(&from_graph(&graph)), graph);
    }
}
