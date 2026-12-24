//! Keeps the audio output in step with the edited graph, and shows the
//! transport bar.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use eframe::egui::{self, Key, Modifiers};
use ns_audio::Player;
use ns_core::{AudioBuffer, Connection, DEFAULT_SAMPLE_RATE, Graph, NodeKind, Plan};
use rust_i18n::t;

use crate::format::duration;

pub type Clips = HashMap<u32, Arc<AudioBuffer>>;

/// What the sound depends on: moving a node changes nothing.
pub struct Sound {
    nodes: Vec<(u32, NodeKind)>,
    connections: Vec<Connection>,
    clips: Clips,
}

impl Sound {
    pub fn new(graph: &Graph, clips: Clips) -> Self {
        Self {
            nodes: graph
                .nodes
                .iter()
                .map(|node| (node.id, node.kind.clone()))
                .collect(),
            connections: graph.connections.clone(),
            clips,
        }
    }

    pub fn matches(&self, graph: &Graph, clips: &Clips) -> bool {
        self.connections == graph.connections
            && self.nodes.len() == graph.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&graph.nodes)
                .all(|((id, kind), node)| *id == node.id && *kind == node.kind)
            && self.clips.len() == clips.len()
            && self
                .clips
                .iter()
                .all(|(id, clip)| clips.get(id).is_some_and(|other| Arc::ptr_eq(clip, other)))
    }
}

#[derive(Default)]
pub struct Playback {
    /// Opened on first use, so the program starts without a sound card.
    player: Option<Player>,
    sound: Option<Sound>,
    /// Not sent to the player yet.
    plan: Option<Plan>,
    frames: u64,
    /// When each node heard is read, the first time.
    offsets: HashMap<u32, i64>,
    /// Nodes only heard through a node that changes the time.
    untimed: HashSet<u32>,
    /// Position while there is no player.
    position: u64,
}

impl Playback {
    /// Sends the graph to the player if the sound changed. Returns a message if
    /// the graph cannot be played or the device was lost.
    pub fn update(&mut self, graph: &Graph, clips: Clips) -> Option<String> {
        if !self
            .sound
            .as_ref()
            .is_some_and(|sound| sound.matches(graph, &clips))
        {
            // The editor only builds valid graphs, but they can be too complex.
            let mut failure = None;
            match Plan::new(graph, &clips, DEFAULT_SAMPLE_RATE) {
                Ok(plan) => {
                    self.frames = plan.frames();
                    self.offsets.clear();
                    for (node, offset) in plan.offsets() {
                        // The reading in step with the start, if there is one.
                        let known = self.offsets.entry(node).or_insert(offset);
                        if offset == 0 {
                            *known = 0;
                        }
                    }
                    self.untimed = graph
                        .nodes
                        .iter()
                        .filter(|node| node.kind.changes_time())
                        .flat_map(|node| {
                            let upstream = graph.upstream(node.id).nodes;
                            let own = node.id;
                            upstream
                                .into_iter()
                                .map(|n| n.id)
                                .filter(move |&n| n != own)
                        })
                        .filter(|id| !self.offsets.contains_key(id))
                        .collect();
                    self.plan = Some(plan);
                }
                Err(error) => failure = Some(format!("{}\n{error}", t!("error.graph"))),
            }
            self.sound = Some(Sound::new(graph, clips));
            if failure.is_some() {
                return failure;
            }
        }
        if self.player.as_ref().is_some_and(Player::failed) {
            self.position = self.position();
            self.player = None;
            self.sound = None;
            return Some(t!("error.device_lost").into_owned());
        }
        self.send();
        None
    }

    fn send(&mut self) {
        if let Some(player) = &mut self.player {
            player.collect();
            if let Some(plan) = self.plan.take()
                && !player.set_plan(plan)
            {
                // Build it again on the next frame.
                self.sound = None;
            }
        }
    }

    fn open(&mut self) -> Result<(), String> {
        if self.player.is_none() {
            let mut player = Player::new(DEFAULT_SAMPLE_RATE)
                .map_err(|error| format!("{}\n{error}", t!("error.device")))?;
            player.seek(self.position);
            self.player = Some(player);
            self.send();
        }
        Ok(())
    }

    fn playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::playing)
    }

    /// What to add to the position to get the time of a node. Zero for nodes
    /// that are not heard.
    pub fn offset(&self, node: u32) -> i64 {
        self.heard(node).unwrap_or(0)
    }

    /// The offset of a node, or none if it is not heard.
    pub fn heard(&self, node: u32) -> Option<i64> {
        self.offsets.get(&node).copied()
    }

    /// Whether the playback position means something in the time of a node.
    pub fn timed(&self, node: u32) -> bool {
        !self.untimed.contains(&node)
    }

    pub fn position(&self) -> u64 {
        self.player
            .as_ref()
            .map_or(self.position, Player::position)
            .min(self.frames)
    }

    pub fn seek(&mut self, position: u64) {
        let position = position.min(self.frames);
        self.position = position;
        if let Some(player) = &mut self.player {
            player.seek(position);
        }
    }

    fn toggle(&mut self) -> Result<(), String> {
        if self.frames == 0 {
            return Ok(());
        }
        let playing = self.playing();
        self.open()?;
        if let Some(player) = &mut self.player {
            if playing {
                player.pause();
            } else {
                player.play();
            }
        }
        Ok(())
    }

    /// Back to the start, silent.
    pub fn stop(&mut self) {
        self.position = 0;
        if let Some(player) = &mut self.player {
            player.stop();
        }
    }

    /// The space bar plays and pauses, unless a text is being typed.
    pub fn shortcuts(&mut self, ctx: &egui::Context) -> Result<(), String> {
        // Consumed before the widgets, so a focused button is not also pressed.
        if !ctx.text_edit_focused()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Space))
        {
            self.toggle()?;
        }
        Ok(())
    }

    pub fn transport_bar(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        let playing = self.playing();
        if playing {
            ui.ctx().request_repaint();
        } else if self.player.is_some() {
            // The callback may report a change a little after the last frame.
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let ready = self.frames > 0;
        let mut result = Ok(());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready, |ui| {
                let (icon, hint) = if playing {
                    ("⏸", t!("transport.pause"))
                } else {
                    ("▶", t!("transport.play"))
                };
                if ui.button(icon).on_hover_text(hint).clicked() {
                    result = self.toggle();
                }
                if ui.button("⏹").on_hover_text(t!("transport.stop")).clicked() {
                    self.stop();
                }
            });
            let rate = f64::from(DEFAULT_SAMPLE_RATE);
            let mut position = self.position();
            ui.monospace(format!(
                "{} / {}",
                duration(position as f64 / rate),
                duration(self.frames as f64 / rate)
            ));
            if ready {
                ui.spacing_mut().slider_width = ui.available_width() - 8.0;
                let slider = egui::Slider::new(&mut position, 0..=self.frames).show_value(false);
                if ui.add(slider).changed() {
                    self.seek(position);
                }
            } else {
                ui.weak(t!("transport.nothing"));
            }
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use ns_core::{LoopLength, Node, Port};

    use super::*;

    #[test]
    fn nodes_before_a_change_of_time_have_no_position() {
        let repeat = NodeKind::Loop {
            length: LoopLength::Times,
            times: 2,
            seconds: 0.0,
        };
        for changing in [NodeKind::Speed { speed: 2.0 }, NodeKind::Reverse, repeat] {
            let kinds = [NodeKind::Meter, changing, NodeKind::Output];
            let graph = Graph {
                nodes: (0..)
                    .zip(kinds)
                    .map(|(id, kind)| Node {
                        id,
                        kind,
                        pos: [0.0, 0.0],
                        disabled: false,
                    })
                    .collect(),
                connections: [(0, 1), (1, 2)]
                    .map(|(from, to)| Connection {
                        from: Port {
                            node: from,
                            port: 0,
                        },
                        to: Port { node: to, port: 0 },
                    })
                    .to_vec(),
            };
            let mut playback = Playback::default();
            playback.update(&graph, Clips::new());
            assert!(!playback.timed(0));
            assert!(playback.timed(1) && playback.timed(2));
        }
    }

    #[test]
    fn moving_a_node_does_not_change_the_sound() {
        let mut playback = Playback::default();
        let mut graph = Graph {
            nodes: vec![Node {
                id: 0,
                kind: NodeKind::Gain {
                    db: 0.0,
                    depth: 1.0,
                },
                pos: [0.0, 0.0],
                disabled: false,
            }],
            connections: vec![],
        };
        playback.update(&graph, Clips::new());
        playback.plan = None;
        graph.nodes[0].pos = [50.0, 0.0];
        playback.update(&graph, Clips::new());
        assert!(playback.plan.is_none());
        graph.nodes[0].kind = NodeKind::Gain {
            db: -3.0,
            depth: 1.0,
        };
        playback.update(&graph, Clips::new());
        assert!(playback.plan.is_some());
    }
}
