//! Turns a graph into sound.
//!
//! A [`Plan`] is built from the graph on the interface thread. Rendering it
//! does not allocate or lock, so it can run in the audio callback.

use std::{collections::HashMap, sync::Arc};

use crate::{AudioBuffer, Graph, GraphError, NodeKind};

/// Longest block rendered at once.
pub const MAX_BLOCK: usize = 1024;

/// Time taken by a level change, to avoid clicks.
const RAMP_SECONDS: f32 = 0.01;

/// A stereo block.
type Block = [Vec<f32>; 2];

enum Operation {
    Source(Option<Arc<AudioBuffer>>),
    Gain {
        current: f32,
        target: f32,
    },
    /// Adds the inputs together; also what an output node does.
    Sum,
}

struct Step {
    node: u32,
    operation: Operation,
    /// Indices of earlier steps.
    inputs: Vec<usize>,
}

pub struct Plan {
    /// In processing order: a step only reads steps before it.
    steps: Vec<Step>,
    buffers: Vec<Block>,
    outputs: Vec<usize>,
    frames: u64,
    /// Largest level change from one sample to the next.
    ramp: f32,
}

impl Plan {
    /// Prepares the nodes that lead to an output. `clips` gives the decoded
    /// audio of file nodes; a file node without one is silent.
    pub fn new(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
    ) -> Result<Self, GraphError> {
        graph.validate()?;
        let kinds: HashMap<_, _> = graph.nodes.iter().map(|n| (n.id, &n.kind)).collect();
        let mut sources: HashMap<u32, Vec<u32>> = HashMap::new();
        for connection in &graph.connections {
            sources
                .entry(connection.to.node)
                .or_default()
                .push(connection.from.node);
        }

        // Depth first from the outputs, so inputs come before their users.
        let mut order = Vec::new();
        let mut visited = HashMap::new();
        let mut stack: Vec<(u32, bool)> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Output)
            .map(|n| (n.id, false))
            .collect();
        while let Some((node, inputs_done)) = stack.pop() {
            if visited.contains_key(&node) {
                continue;
            }
            if inputs_done {
                visited.insert(node, order.len());
                order.push(node);
            } else {
                stack.push((node, true));
                for &source in sources.get(&node).into_iter().flatten() {
                    stack.push((source, false));
                }
            }
        }

        let mut frames = 0;
        let mut outputs = Vec::new();
        let steps: Vec<_> = order
            .iter()
            .enumerate()
            .map(|(index, &node)| {
                let operation = match kinds[&node] {
                    NodeKind::File { .. } => {
                        let clip = clips.get(&node).cloned();
                        if let Some(clip) = &clip {
                            frames = frames.max(clip.frames() as u64);
                        }
                        Operation::Source(clip)
                    }
                    NodeKind::Gain { db } => {
                        let target = 10f32.powf(db / 20.0);
                        Operation::Gain {
                            current: target,
                            target,
                        }
                    }
                    NodeKind::Mixer => Operation::Sum,
                    NodeKind::Output => {
                        outputs.push(index);
                        Operation::Sum
                    }
                };
                let inputs = sources
                    .get(&node)
                    .into_iter()
                    .flatten()
                    .map(|source| visited[source])
                    .collect();
                Step {
                    node,
                    operation,
                    inputs,
                }
            })
            .collect();

        let buffers = steps
            .iter()
            .map(|_| [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]])
            .collect();
        Ok(Self {
            steps,
            buffers,
            outputs,
            frames,
            ramp: 1.0 / (RAMP_SECONDS * sample_rate as f32),
        })
    }

    /// Length of the longest source heard.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The file nodes that can be heard.
    pub fn sources(&self) -> impl Iterator<Item = u32> + '_ {
        self.steps
            .iter()
            .filter(|step| matches!(step.operation, Operation::Source(_)))
            .map(|step| step.node)
    }

    /// Continues the level changes of the plan this one replaces.
    pub fn take_over(&mut self, previous: &Plan) {
        for step in &mut self.steps {
            if let Operation::Gain { current, .. } = &mut step.operation {
                let old = previous.steps.iter().find(|old| old.node == step.node);
                if let Some(Operation::Gain { current: level, .. }) = old.map(|s| &s.operation) {
                    *current = *level;
                }
            }
        }
    }

    /// Writes the sound starting at frame `position`. Both slices have the same
    /// length, at most [`MAX_BLOCK`].
    pub fn render(&mut self, position: u64, left: &mut [f32], right: &mut [f32]) {
        let length = left.len();
        debug_assert!(length <= MAX_BLOCK && right.len() == length);
        let ramp = self.ramp;
        for (index, step) in self.steps.iter_mut().enumerate() {
            let (earlier, rest) = self.buffers.split_at_mut(index);
            let output = &mut rest[0];
            for (channel, samples) in output.iter_mut().enumerate() {
                let samples = &mut samples[..length];
                samples.fill(0.0);
                for &input in &step.inputs {
                    for (sum, value) in samples.iter_mut().zip(&earlier[input][channel]) {
                        *sum += value;
                    }
                }
            }
            match &mut step.operation {
                Operation::Source(Some(clip)) => {
                    let start = usize::try_from(position)
                        .unwrap_or(usize::MAX)
                        .min(clip.frames());
                    let count = length.min(clip.frames() - start);
                    for (channel, samples) in output.iter_mut().enumerate() {
                        // A mono clip feeds both sides.
                        let source = &clip.channels[channel.min(clip.channels.len() - 1)];
                        samples[..count].copy_from_slice(&source[start..start + count]);
                    }
                }
                Operation::Gain { current, target } => {
                    let [first, second] = output;
                    for (a, b) in first[..length].iter_mut().zip(&mut second[..length]) {
                        *current += (*target - *current).clamp(-ramp, ramp);
                        *a *= *current;
                        *b *= *current;
                    }
                }
                Operation::Source(None) | Operation::Sum => {}
            }
        }
        left.fill(0.0);
        right.fill(0.0);
        for &output in &self.outputs {
            let [a, b] = &self.buffers[output];
            left.iter_mut()
                .zip(a)
                .for_each(|(sum, value)| *sum += value);
            right
                .iter_mut()
                .zip(b)
                .for_each(|(sum, value)| *sum += value);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Connection, Node, Port};

    pub(crate) const RATE: u32 = 48_000;

    pub(crate) fn graph(kinds: &[NodeKind], wires: &[(u32, u32, usize)]) -> Graph {
        Graph {
            nodes: kinds
                .iter()
                .zip(0..)
                .map(|(kind, id)| Node {
                    id,
                    kind: kind.clone(),
                    pos: [0.0, 0.0],
                })
                .collect(),
            connections: wires
                .iter()
                .map(|&(from, to, port)| Connection {
                    from: Port {
                        node: from,
                        port: 0,
                    },
                    to: Port { node: to, port },
                })
                .collect(),
        }
    }

    pub(crate) fn file() -> NodeKind {
        NodeKind::File {
            path: String::new(),
        }
    }

    pub(crate) fn constant(value: f32, frames: usize) -> Arc<AudioBuffer> {
        Arc::new(AudioBuffer {
            sample_rate: RATE,
            channels: vec![vec![value; frames]],
        })
    }

    fn render(plan: &mut Plan, position: u64) -> (Vec<f32>, Vec<f32>) {
        let (mut left, mut right) = (vec![9.0; 8], vec![9.0; 8]);
        plan.render(position, &mut left, &mut right);
        (left, right)
    }

    #[test]
    fn mixes_files_through_gain() {
        let graph = graph(
            &[
                file(),
                file(),
                NodeKind::Gain { db: -20.0 },
                NodeKind::Mixer,
                NodeKind::Output,
            ],
            &[(0, 2, 0), (2, 3, 0), (1, 3, 1), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, constant(0.5, 20)), (1, constant(0.25, 4))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(plan.frames(), 20);
        let (left, right) = render(&mut plan, 0);
        assert_eq!(left, right);
        assert!((left[0] - 0.3).abs() < 1e-6, "{left:?}");
        // The short file has ended.
        assert!((left[4] - 0.05).abs() < 1e-6, "{left:?}");
        // Past the end of everything.
        assert_eq!(render(&mut plan, 100).0, vec![0.0; 8]);
    }

    #[test]
    fn a_source_can_feed_two_inputs() {
        let graph = graph(
            &[file(), NodeKind::Mixer, NodeKind::Output],
            &[(0, 1, 0), (0, 1, 1), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, constant(0.25, 8))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(render(&mut plan, 0).0, vec![0.5; 8]);
    }

    #[test]
    fn nodes_not_leading_to_an_output_are_ignored() {
        let graph = graph(&[file(), NodeKind::Output], &[]);
        let clips = HashMap::from([(0, constant(0.5, 8))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(plan.frames(), 0);
        assert_eq!(render(&mut plan, 0).0, vec![0.0; 8]);
    }

    #[test]
    fn gain_changes_are_gradual() {
        let clips = HashMap::from([(0, constant(1.0, 4096))]);
        let plan = |db| {
            let graph = graph(
                &[file(), NodeKind::Gain { db }, NodeKind::Output],
                &[(0, 1, 0), (1, 2, 0)],
            );
            Plan::new(&graph, &clips, RATE).unwrap()
        };
        let mut old = plan(0.0);
        render(&mut old, 0);
        let mut new = plan(-60.0);
        new.take_over(&old);
        let (mut left, mut right) = (vec![0.0; 1024], vec![0.0; 1024]);
        new.render(8, &mut left, &mut right);
        assert!(left[0] > 0.99, "starts where the old plan was");
        assert!((left[1023] - 0.001).abs() < 1e-5, "reaches the new level");
    }
}
