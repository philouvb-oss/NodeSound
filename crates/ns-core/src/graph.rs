//! The node graph, independent of how it is displayed.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// What a node does, with its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    /// Plays an audio file.
    File { path: String },
    /// Changes the level, in decibels.
    Gain { db: f32 },
    /// Adds its inputs together.
    Mixer,
    /// What is heard and exported.
    Output,
}

impl NodeKind {
    pub fn inputs(&self) -> usize {
        match self {
            Self::File { .. } => 0,
            Self::Gain { .. } | Self::Output => 1,
            Self::Mixer => 2,
        }
    }

    pub fn outputs(&self) -> usize {
        match self {
            Self::Output => 0,
            Self::File { .. } | Self::Gain { .. } | Self::Mixer => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub kind: NodeKind,
    /// Position in the editor.
    pub pos: [f32; 2],
}

/// One input or output of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Port {
    pub node: u32,
    pub port: usize,
}

/// A wire from an output port to an input port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Connection {
    pub from: Port,
    pub to: Port,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub connections: Vec<Connection>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    #[error("duplicate node id {0}")]
    DuplicateNode(u32),
    #[error("connection refers to unknown node {0}")]
    UnknownNode(u32),
    #[error("node {} has no port {}", .0.node, .0.port)]
    UnknownPort(Port),
    #[error("input {} of node {} has more than one wire", .0.port, .0.node)]
    InputTaken(Port),
    #[error("the graph contains a cycle")]
    Cycle,
}

impl Graph {
    /// Checks that the graph can be processed.
    pub fn validate(&self) -> Result<(), GraphError> {
        let mut kinds = HashMap::new();
        for node in &self.nodes {
            if kinds.insert(node.id, &node.kind).is_some() {
                return Err(GraphError::DuplicateNode(node.id));
            }
        }
        let kind = |id| kinds.get(&id).copied().ok_or(GraphError::UnknownNode(id));
        let mut taken = HashSet::new();
        let mut accepted: Vec<(u32, u32)> = Vec::new();
        for &Connection { from, to } in &self.connections {
            if from.port >= kind(from.node)?.outputs() {
                return Err(GraphError::UnknownPort(from));
            }
            if to.port >= kind(to.node)?.inputs() {
                return Err(GraphError::UnknownPort(to));
            }
            if !taken.insert(to) {
                return Err(GraphError::InputTaken(to));
            }
            if creates_cycle(accepted.iter().copied(), from.node, to.node) {
                return Err(GraphError::Cycle);
            }
            accepted.push((from.node, to.node));
        }
        Ok(())
    }
}

/// Would a wire from node `from` to node `to` close a loop, given the existing
/// `(source node, destination node)` wires?
pub fn creates_cycle<T>(wires: impl IntoIterator<Item = (T, T)>, from: T, to: T) -> bool
where
    T: Copy + Eq + std::hash::Hash,
{
    let mut next: HashMap<T, Vec<T>> = HashMap::new();
    for (source, destination) in wires {
        next.entry(source).or_default().push(destination);
    }
    let mut seen = HashSet::new();
    let mut stack = vec![to];
    while let Some(node) = stack.pop() {
        if node == from {
            return true;
        }
        if seen.insert(node) {
            stack.extend(next.get(&node).into_iter().flatten().copied());
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u32, kind: NodeKind) -> Node {
        Node {
            id,
            kind,
            pos: [0.0, 0.0],
        }
    }

    fn wire(from: u32, to: u32, port: usize) -> Connection {
        Connection {
            from: Port {
                node: from,
                port: 0,
            },
            to: Port { node: to, port },
        }
    }

    fn gains(connections: Vec<Connection>) -> Graph {
        let nodes = (0..3)
            .map(|id| node(id, NodeKind::Gain { db: 0.0 }))
            .collect();
        Graph { nodes, connections }
    }

    #[test]
    fn accepts_a_chain() {
        assert_eq!(gains(vec![wire(0, 1, 0), wire(1, 2, 0)]).validate(), Ok(()));
    }

    #[test]
    fn rejects_cycles() {
        let graph = gains(vec![wire(0, 1, 0), wire(1, 2, 0), wire(2, 0, 0)]);
        assert_eq!(graph.validate(), Err(GraphError::Cycle));
        assert!(creates_cycle([], 1, 1));
    }

    #[test]
    fn rejects_bad_wires() {
        assert_eq!(
            gains(vec![wire(0, 9, 0)]).validate(),
            Err(GraphError::UnknownNode(9))
        );
        assert!(matches!(
            gains(vec![wire(0, 1, 1)]).validate(),
            Err(GraphError::UnknownPort(_))
        ));
        assert!(matches!(
            gains(vec![wire(0, 2, 0), wire(1, 2, 0)]).validate(),
            Err(GraphError::InputTaken(_))
        ));
    }

    #[test]
    fn rejects_duplicate_ids() {
        let graph = Graph {
            nodes: vec![node(1, NodeKind::Mixer), node(1, NodeKind::Output)],
            connections: vec![],
        };
        assert_eq!(graph.validate(), Err(GraphError::DuplicateNode(1)));
    }
}
