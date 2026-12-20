//! Between the editor's graph (`Snarl`) and the stored one (`ns_core::Graph`).

use std::collections::HashMap;

use eframe::egui::pos2;
use egui_snarl::{InPinId, OutPinId, Snarl};
use ns_core::{Connection, Graph, Node, NodeKind, Port};

pub fn to_graph(snarl: &Snarl<NodeKind>) -> Graph {
    let id = |node: egui_snarl::NodeId| u32::try_from(node.0).expect("node id fits in u32");
    let nodes = snarl
        .nodes_pos_ids()
        .map(|(node, pos, kind)| Node {
            id: id(node),
            kind: kind.clone(),
            pos: [pos.x, pos.y],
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
    Graph { nodes, connections }
}

/// Builds the editor's graph from a validated one.
pub fn from_graph(graph: &Graph) -> Snarl<NodeKind> {
    let mut snarl = Snarl::new();
    let ids: HashMap<_, _> = graph
        .nodes
        .iter()
        .map(|node| {
            let pos = pos2(node.pos[0], node.pos[1]);
            (node.id, snarl.insert_node(pos, node.kind.clone()))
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
    fn round_trip() {
        let graph = Graph {
            nodes: vec![
                Node {
                    id: 0,
                    kind: NodeKind::File {
                        path: "a.wav".into(),
                    },
                    pos: [0.0, 0.0],
                },
                Node {
                    id: 1,
                    kind: NodeKind::Output,
                    pos: [200.0, 40.0],
                },
            ],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
        };
        assert_eq!(to_graph(&from_graph(&graph)), graph);
    }
}
