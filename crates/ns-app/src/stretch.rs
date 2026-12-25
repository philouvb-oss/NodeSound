//! Computes in the background the nodes rendered ahead, and keeps their results.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread,
};

use eframe::egui;
use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Graph, analysis::Normalization};

use ns_media::MediaError;

use crate::{
    crash,
    playback::{Clips, Sound},
};

/// How far the result of a node is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Rendering {
    #[default]
    Pending,
    Ready,
    Failed,
    /// There was no room for it.
    NoMemory,
}

type Computed = (Arc<AudioBuffer>, Option<Normalization>);

#[derive(Default)]
struct Entry {
    /// The input of the newest computation.
    sound: Option<Sound>,
    /// Gives why it could not be computed, if it could not.
    job: Option<Receiver<Result<Computed, Rendering>>>,
    /// The last result, used until the next one is there.
    result: Option<Computed>,
    state: Rendering,
}

#[derive(Default)]
pub struct Stretches {
    entries: HashMap<u32, Entry>,
}

impl Stretches {
    pub fn state(&self, node: u32) -> Rendering {
        self.entries
            .get(&node)
            .map_or_else(Default::default, |e| e.state)
    }

    /// The duration of the result of a node, once computed.
    pub fn seconds(&self, node: u32) -> Option<f64> {
        let entry = self.entries.get(&node)?;
        let (result, _) = entry.result.as_ref()?;
        (entry.state == Rendering::Ready).then(|| result.seconds())
    }

    /// How a node normalized its sound, once computed.
    pub fn normalization(&self, node: u32) -> Option<Normalization> {
        let entry = self.entries.get(&node)?;
        let (_, normalization) = entry.result.as_ref()?;
        normalization.filter(|_| entry.state == Rendering::Ready)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Forgets the results of the nodes that are not in `graph`, which holds the
    /// disabled ones too: a node enabled again finds its result.
    pub fn retain(&mut self, graph: &Graph) {
        self.entries.retain(|id, _| {
            graph
                .nodes
                .iter()
                .any(|node| node.id == *id && node.kind.renders_ahead())
        });
    }

    /// Adds the results to `clips`, which holds the decoded files, and
    /// computes again what changed, one computation per node at a time.
    pub fn update(&mut self, graph: &Graph, clips: &mut Clips, ctx: &egui::Context) {
        let order = graph.rendered_ahead();
        for id in order {
            let upstream = graph.upstream(id);
            let used: Clips = clips
                .iter()
                .filter(|(clip, _)| upstream.nodes.iter().any(|n| n.id == **clip))
                .map(|(&clip, audio)| (clip, audio.clone()))
                .collect();
            // Computing from a result about to change would be wasted.
            let waiting = upstream
                .nodes
                .iter()
                .any(|n| n.id != id && self.entries.get(&n.id).is_some_and(|e| e.job.is_some()));
            let entry = self.entries.entry(id).or_default();
            if let Some(job) = &entry.job {
                match job.try_recv() {
                    Ok(result) => {
                        entry.state = result.as_ref().err().copied().unwrap_or(Rendering::Ready);
                        entry.result = result.ok();
                        entry.job = None;
                    }
                    Err(TryRecvError::Disconnected) => {
                        entry.state = Rendering::Failed;
                        entry.job = None;
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            let stale = entry
                .sound
                .as_ref()
                .is_none_or(|sound| !sound.matches(&upstream, &used));
            if stale {
                entry.state = Rendering::Pending;
                if entry.job.is_none() && !waiting {
                    entry.sound = Some(Sound::new(&upstream, used.clone()));
                    let (sender, job) = channel();
                    entry.job = Some(job);
                    let ctx = ctx.clone();
                    thread::spawn(move || {
                        let result =
                            ns_media::render_ahead(&upstream, id, &used, DEFAULT_SAMPLE_RATE);
                        // Failing to send only means the node is gone.
                        let result = result
                            .inspect_err(|error| crash::note("A node could not be computed", error))
                            .map_err(|error| match error {
                                MediaError::Memory => Rendering::NoMemory,
                                _ => Rendering::Failed,
                            });
                        let _ = sender.send(result.map(|r| (Arc::new(r.audio), r.normalization)));
                        ctx.request_repaint();
                    });
                }
            }
            if let Some((result, _)) = &entry.result {
                clips.insert(id, result.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use ns_core::{Node, NodeKind};

    use super::*;

    #[test]
    fn computes_and_follows_changes() {
        let ctx = egui::Context::default();
        let mut graph = Graph {
            nodes: vec![Node {
                id: 0,
                kind: NodeKind::Pitch {
                    semitones: 1.0,
                    cents: 0.0,
                    formants: false,
                },
                pos: [0.0, 0.0],
                disabled: false,
            }],
            connections: vec![],
            ..Graph::default()
        };
        let mut stretches = Stretches::default();
        let wait = |graph: &Graph, stretches: &mut Stretches| {
            let start = Instant::now();
            loop {
                let mut clips = Clips::new();
                stretches.update(graph, &mut clips, &ctx);
                if stretches.state(0) == Rendering::Ready {
                    return clips;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "not computed");
                thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(wait(&graph, &mut stretches).contains_key(&0));
        graph.nodes[0].kind = NodeKind::Pitch {
            semitones: 2.0,
            cents: 0.0,
            formants: false,
        };
        let mut clips = Clips::new();
        stretches.update(&graph, &mut clips, &ctx);
        assert_eq!(stretches.state(0), Rendering::Pending);
        // The previous result meanwhile.
        assert!(clips.contains_key(&0));
        assert!(wait(&graph, &mut stretches).contains_key(&0));
        // Disabled, then enabled again: the result is still there.
        stretches.update(&Graph::default(), &mut Clips::new(), &ctx);
        stretches.retain(&graph);
        stretches.update(&graph, &mut Clips::new(), &ctx);
        assert_eq!(stretches.state(0), Rendering::Ready);
        stretches.retain(&Graph::default());
        assert!(stretches.entries.is_empty());
    }
}
