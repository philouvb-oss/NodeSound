//! Computes in the background the nodes rendered ahead, and keeps their results.

use std::{collections::HashMap, sync::Arc};

use eframe::egui;
use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Graph, Stop, analysis::Normalization};

use ns_media::MediaError;

use crate::{
    crash,
    job::{Job, Progress},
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
    job: Option<Job<Result<Computed, Rendering>>>,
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

    /// Has a node computed again, though nothing changed: there may be more
    /// memory now.
    pub fn retry(&mut self, node: u32) {
        if let Some(entry) = self.entries.get_mut(&node) {
            entry.sound = None;
        }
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
                match job.poll() {
                    Progress::Working => {}
                    Progress::Done(result) => {
                        entry.state = result.as_ref().err().copied().unwrap_or(Rendering::Ready);
                        entry.result = result.ok();
                        entry.job = None;
                    }
                    Progress::Stopped => {
                        // To be computed, even if the setting is back to what
                        // it was.
                        entry.sound = None;
                        entry.job = None;
                    }
                    Progress::Failed => {
                        entry.state = Rendering::Failed;
                        entry.job = None;
                    }
                }
            }
            let stale = entry
                .sound
                .as_ref()
                .is_none_or(|sound| !sound.matches(&upstream, &used));
            if stale {
                entry.state = Rendering::Pending;
                if let Some(job) = &entry.job {
                    job.outdated(ctx);
                } else if !waiting {
                    entry.sound = Some(Sound::new(&upstream, used.clone()));
                    entry.job = Some(Job::start(ctx, move |stop| {
                        compute(&upstream, id, &used, stop)
                    }));
                }
            }
            if let Some((result, _)) = &entry.result {
                clips.insert(id, result.clone());
            }
        }
    }
}

/// Nothing if asked to stop.
fn compute(
    graph: &Graph,
    id: u32,
    clips: &Clips,
    stop: &Stop,
) -> Option<Result<Computed, Rendering>> {
    match ns_media::render_ahead(graph, id, clips, DEFAULT_SAMPLE_RATE, stop) {
        Ok(rendered) => Some(Ok((Arc::new(rendered.audio), rendered.normalization))),
        Err(MediaError::Cancelled) => None,
        Err(error) => {
            crash::note("A node could not be computed", &error);
            Some(Err(match error {
                MediaError::Memory => Rendering::NoMemory,
                _ => Rendering::Failed,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    use ns_core::{Connection, Node, NodeKind, Port, Waveshape};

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
        // After a failure, only on demand.
        stretches.entries.get_mut(&0).unwrap().state = Rendering::NoMemory;
        stretches.update(&graph, &mut Clips::new(), &ctx);
        assert_eq!(stretches.state(0), Rendering::NoMemory);
        stretches.retry(0);
        assert!(wait(&graph, &mut stretches).contains_key(&0));
        stretches.retain(&Graph::default());
        assert!(stretches.entries.is_empty());
    }

    /// Too long to be computed during the test.
    fn long(cents: f32) -> Graph {
        let tone = NodeKind::Oscillator {
            wave: Waveshape::Sine,
            frequency: 440.0,
            level: -6.0,
            duration: 3600.0,
            pitch: 0.0,
            depth: 0.0,
        };
        let pitch = NodeKind::Pitch {
            semitones: 1.0,
            cents,
            formants: true,
        };
        let node = |id, kind| Node {
            id,
            kind,
            pos: [0.0, 0.0],
            disabled: false,
        };
        Graph {
            nodes: vec![node(0, tone), node(1, pitch)],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        }
    }

    #[test]
    fn an_outdated_computation_gives_way_to_the_next() {
        let ctx = egui::Context::default();
        let mut stretches = Stretches::default();
        let update = |stretches: &mut Stretches, graph: &Graph| {
            stretches.update(graph, &mut Clips::new(), &ctx);
            assert_eq!(stretches.state(1), Rendering::Pending);
        };
        let computed = |stretches: &Stretches, graph: &Graph| {
            let entry = &stretches.entries[&1];
            let sound = entry.sound.as_ref();
            entry.job.is_some() && sound.is_some_and(|s| s.matches(graph, &Clips::new()))
        };
        let (first, second) = (long(0.0), long(10.0));
        update(&mut stretches, &first);
        assert!(computed(&stretches, &first));
        let start = Instant::now();
        while !computed(&stretches, &second) {
            update(&mut stretches, &second);
            assert!(start.elapsed() < Duration::from_secs(10), "still outdated");
            thread::sleep(Duration::from_millis(1));
        }
        // It had the time to end by itself.
        assert!(start.elapsed() >= Duration::from_millis(250));
    }
}
