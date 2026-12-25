//! Undo and redo, as successive states of the graph.

use std::collections::VecDeque;

use ns_core::Graph;

/// Most changes that can be undone.
const LIMIT: usize = 200;

#[derive(Default)]
pub struct History {
    past: VecDeque<Graph>,
    current: Graph,
    future: Vec<Graph>,
}

impl History {
    /// Forgets everything and starts from `graph`.
    pub fn reset(&mut self, graph: Graph) {
        *self = Self {
            current: graph,
            ..Self::default()
        };
    }

    /// Notes the state of the graph, a new step if it changed.
    pub fn record(&mut self, graph: Graph) {
        if graph == self.current {
            return;
        }
        if self.past.len() == LIMIT {
            self.past.pop_front();
        }
        self.past
            .push_back(std::mem::replace(&mut self.current, graph));
        self.future.clear();
    }

    /// Changes every state, past and undone ones too.
    pub fn change_all(&mut self, change: impl FnMut(&mut Graph)) {
        let states = self.past.iter_mut().chain(&mut self.future);
        states.chain([&mut self.current]).for_each(change);
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// The state before the last change.
    pub fn undo(&mut self) -> Option<&Graph> {
        let previous = self.past.pop_back()?;
        self.future
            .push(std::mem::replace(&mut self.current, previous));
        Some(&self.current)
    }

    /// The state before the last undo.
    pub fn redo(&mut self) -> Option<&Graph> {
        let next = self.future.pop()?;
        self.past
            .push_back(std::mem::replace(&mut self.current, next));
        Some(&self.current)
    }
}

#[cfg(test)]
mod tests {
    use ns_core::{Node, NodeKind};

    use super::*;

    fn graph(nodes: u32) -> Graph {
        Graph {
            nodes: (0..nodes)
                .map(|id| Node {
                    id,
                    kind: NodeKind::Output,
                    pos: [0.0, 0.0],
                    disabled: false,
                })
                .collect(),
            connections: vec![],
            ..Graph::default()
        }
    }

    #[test]
    fn goes_back_and_forth() {
        let mut history = History::default();
        history.record(graph(1));
        history.record(graph(1));
        history.record(graph(2));
        assert_eq!(history.undo(), Some(&graph(1)));
        assert_eq!(history.undo(), Some(&graph(0)));
        assert_eq!(history.undo(), None);
        assert_eq!(history.redo(), Some(&graph(1)));
        // A new change discards what was undone.
        history.record(graph(3));
        assert!(!history.can_redo());
        assert_eq!(history.undo(), Some(&graph(1)));
    }

    #[test]
    fn keeps_a_limited_number_of_steps() {
        let mut history = History::default();
        for nodes in 1..=LIMIT as u32 + 5 {
            history.record(graph(nodes));
        }
        assert_eq!(
            std::iter::from_fn(|| history.undo().cloned()).count(),
            LIMIT
        );
    }
}
