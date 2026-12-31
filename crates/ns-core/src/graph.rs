//! The node graph, independent of how it is displayed.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Info, synth::MAX_DURATION};

/// Most inputs a mixer or a concatenation can have.
pub const MAX_INPUTS: usize = 16;
/// Longest fade or cut, in seconds.
pub const MAX_TIME: f64 = 36_000.0;
/// Longest crossfade, in seconds.
pub const MAX_CROSSFADE: f64 = 60.0;
/// Longest silence added, in seconds.
pub const MAX_OFFSET: f64 = 3_600.0;
/// Most repetitions, and longest loop in seconds.
pub const MAX_LOOPS: u32 = 1_000;
pub const MAX_LOOP: f64 = 3_600.0;

fn two() -> usize {
    2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    LowPass,
    HighPass,
    BandPass,
    Notch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waveshape {
    Sine,
    Square,
    Saw,
    Triangle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoiseColor {
    White,
    Pink,
}

/// What a normalized sound is measured by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Its highest sample.
    Peak,
    /// How loud it seems, in LUFS.
    Loudness,
}

/// The settings of a noise reduction that has no print yet, in dB.
fn print_reduction() -> f32 {
    15.0
}

fn print_sensitivity() -> f32 {
    3.0
}

/// How a noise is told from the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenoiseMode {
    /// Everything but a voice is noise.
    #[default]
    Voice,
    /// The noise is steady, and learned from a part of the sound.
    Print,
}

/// What says how long a loop lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopLength {
    Times,
    Seconds,
}

/// What a wire carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    Audio,
    /// A signal that changes a setting.
    Control,
    /// Pictures.
    Video,
}

fn full() -> f32 {
    1.0
}

fn two_octaves() -> f32 {
    2.0
}

/// What a node does, with its settings. Times are in seconds, frequencies in
/// hertz and levels in decibels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    /// Plays an audio file.
    File {
        path: String,
    },
    /// Plays a video file from `start` to `end`, or to its end if unset.
    /// Its first output carries the pictures, its second the sound.
    Video {
        path: String,
        #[serde(default)]
        start: f64,
        #[serde(default)]
        end: Option<f64>,
    },
    /// Changes the level, in decibels.
    Gain {
        db: f32,
        /// How much the volume follows its control.
        #[serde(default = "full")]
        depth: f32,
    },
    /// Raises the level from silence at the start, lowers it at the end.
    Fade {
        fade_in: f64,
        fade_out: f64,
    },
    /// Removes the start and the end.
    Trim {
        head: f64,
        tail: f64,
    },
    /// Adds silence before and after, in seconds.
    Offset {
        before: f64,
        after: f64,
    },
    /// Repeats the sound, a number of `times` or for some `seconds`.
    Loop {
        length: LoopLength,
        times: u32,
        seconds: f64,
        /// How long the end is still heard under the start, in seconds.
        #[serde(default)]
        crossfade: f64,
    },
    /// Moves the sound to the left (-1) or to the right (1).
    Pan {
        pan: f32,
        #[serde(default = "full")]
        depth: f32,
    },
    /// Turns the wave upside down on the chosen sides.
    Invert {
        left: bool,
        right: bool,
    },
    /// Plays its inputs one after the other.
    Concat {
        #[serde(default = "two")]
        inputs: usize,
        /// How long each sound is still heard under the next, in seconds.
        #[serde(default)]
        crossfade: f64,
    },
    /// Adds its inputs together.
    Mixer {
        #[serde(default = "two")]
        inputs: usize,
    },
    /// Hands the sound on as it is, to gather wires in one place.
    Splitter,
    Filter {
        mode: FilterMode,
        frequency: f32,
        q: f32,
        /// How far the control moves the frequency.
        #[serde(default = "two_octaves")]
        octaves: f32,
    },
    /// Three bands: bass, a movable middle and treble.
    Equalizer {
        low: f32,
        mid: f32,
        mid_frequency: f32,
        high: f32,
    },
    /// Turns down by `reduction` dB what stays under the threshold. Attack, hold
    /// and release in milliseconds.
    Gate {
        threshold: f32,
        reduction: f32,
        attack: f32,
        hold: f32,
        release: f32,
    },
    /// Turns down its first input by `reduction` dB while its second one, a
    /// voice, is over the threshold. Attack, hold and release in milliseconds.
    Duck {
        threshold: f32,
        reduction: f32,
        attack: f32,
        hold: f32,
        release: f32,
    },
    /// Turns down the highs, from `frequency`, by up to `reduction` dB while
    /// they exceed the threshold.
    DeEsser {
        frequency: f32,
        threshold: f32,
        reduction: f32,
    },
    /// Turns down what exceeds the threshold. Attack and release in
    /// milliseconds.
    Compressor {
        threshold: f32,
        ratio: f32,
        attack: f32,
        release: f32,
        makeup: f32,
    },
    /// Never lets a sample exceed the ceiling, nor what is between samples if
    /// `true_peak`. Release in milliseconds.
    Limiter {
        ceiling: f32,
        release: f32,
        /// Projects made before it keep their sound.
        #[serde(default)]
        true_peak: bool,
    },
    /// Brings the whole sound to a `peak` in dB or to a loudness in `lufs`, in
    /// which case a limiter can hold the true peak under `ceiling`, in dB.
    Normalize {
        measure: Measure,
        peak: f32,
        lufs: f32,
        /// Projects made before it keep their sound.
        #[serde(default)]
        ceiling: Option<f32>,
    },
    /// Removes a noise. `strength`, from 0 to 1, is for the voice mode. The rest
    /// is for the print: how much it lowers the noise and how far above the print
    /// it does, in dB, and where only the noise is heard, in seconds.
    Denoise {
        #[serde(default)]
        mode: DenoiseMode,
        strength: f32,
        #[serde(default = "print_reduction")]
        reduction: f32,
        #[serde(default = "print_sensitivity")]
        sensitivity: f32,
        #[serde(default)]
        from: f64,
        #[serde(default)]
        to: f64,
    },
    /// Echoes. `mix` and `feedback` go from 0 to 1.
    Delay {
        time: f32,
        feedback: f32,
        mix: f32,
    },
    /// Reverberation of a room; `decay` is how long it lasts.
    Reverb {
        decay: f32,
        damping: f32,
        mix: f32,
    },
    /// Raises or lowers the pitch without changing the duration.
    Pitch {
        semitones: f32,
        /// Added to the semitones; a hundred make one.
        #[serde(default)]
        cents: f32,
        /// Keeps the timbre of voices and instruments.
        #[serde(default)]
        formants: bool,
    },
    /// Plays faster or slower, the pitch following as on a tape.
    Speed {
        /// 1 changes nothing, 2 is twice as fast and an octave higher.
        speed: f32,
    },
    /// Plays faster or slower without changing the pitch.
    Tempo {
        /// 1 changes nothing, 2 is twice as fast.
        tempo: f32,
    },
    /// Plays from the end to the start.
    Reverse,
    /// A periodic wave. `pitch` is in octaves per unit of its control.
    Oscillator {
        wave: Waveshape,
        frequency: f32,
        level: f32,
        duration: f64,
        pitch: f32,
        depth: f32,
    },
    Noise {
        color: NoiseColor,
        level: f32,
        duration: f64,
    },
    /// A slow wave from -1 to 1, to drive settings.
    Lfo {
        wave: Waveshape,
        rate: f32,
    },
    /// A level from 0 to 1 over time, to drive settings: it rises during
    /// `attack`, falls to `sustain` during `decay`, stays for `hold`, then
    /// falls to silence during `release`.
    Envelope {
        attack: f32,
        decay: f32,
        sustain: f32,
        hold: f32,
        release: f32,
    },
    /// The next five pass the sound through and show it.
    Meter,
    Loudness,
    Waveform,
    Spectrum,
    Spectrogram,
    /// What is heard and exported as audio.
    Output,
    /// Pictures on its first input and their sound on its second. When it has
    /// pictures, it is what is heard, instead of the outputs.
    VideoOutput,
}

impl NodeKind {
    /// The file the node reads, empty if none was chosen yet.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::File { path } | Self::Video { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn path_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::File { path } | Self::Video { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn inputs(&self) -> usize {
        match self {
            Self::File { .. }
            | Self::Video { .. }
            | Self::Noise { .. }
            | Self::Lfo { .. }
            | Self::Envelope { .. } => 0,
            Self::Fade { .. }
            | Self::Trim { .. }
            | Self::Offset { .. }
            | Self::Invert { .. }
            | Self::Splitter
            | Self::Equalizer { .. }
            | Self::Gate { .. }
            | Self::DeEsser { .. }
            | Self::Compressor { .. }
            | Self::Limiter { .. }
            | Self::Normalize { .. }
            | Self::Denoise { .. }
            | Self::Delay { .. }
            | Self::Reverb { .. }
            | Self::Meter
            | Self::Loudness
            | Self::Waveform
            | Self::Spectrum
            | Self::Spectrogram
            | Self::Pitch { .. }
            | Self::Speed { .. }
            | Self::Tempo { .. }
            | Self::Reverse
            | Self::Loop { .. }
            | Self::Output => 1,
            // Sound and control.
            Self::Gain { .. } | Self::Pan { .. } | Self::Filter { .. } => 2,
            // Music and voice.
            Self::Duck { .. } => 2,
            // Pitch and volume controls.
            Self::Oscillator { .. } => 2,
            Self::VideoOutput => 2,
            Self::Concat { inputs, .. } | Self::Mixer { inputs } => *inputs,
        }
    }

    /// Brings the settings that decide how long the sound lasts back to what the
    /// interface allows: a file may say anything, and the longest sounds would
    /// fill the disk. The engine takes care of the others.
    fn limit(&mut self) {
        let within = |most: f64, times: &mut [&mut f64]| {
            for time in times {
                **time = time.clamp(0.0, most);
            }
        };
        match self {
            Self::Offset { before, after } => within(MAX_OFFSET, &mut [before, after]),
            Self::Loop {
                times,
                seconds,
                crossfade,
                ..
            } => {
                *times = (*times).min(MAX_LOOPS);
                within(MAX_LOOP, &mut [seconds]);
                within(MAX_CROSSFADE, &mut [crossfade]);
            }
            Self::Concat { crossfade, .. } => within(MAX_CROSSFADE, &mut [crossfade]),
            Self::Fade { fade_in, fade_out } => within(MAX_TIME, &mut [fade_in, fade_out]),
            Self::Trim { head, tail } => within(MAX_TIME, &mut [head, tail]),
            Self::Denoise { from, to, .. } => within(MAX_TIME, &mut [from, to]),
            Self::Oscillator { duration, .. } | Self::Noise { duration, .. } => {
                within(MAX_DURATION, &mut [duration]);
            }
            _ => {}
        }
    }

    /// Whether the node cannot work as the sound goes: what feeds it is
    /// rendered and transformed whole beforehand, and the engine reads the
    /// result as it reads a file.
    pub fn renders_ahead(&self) -> bool {
        matches!(
            self,
            Self::Pitch { .. }
                | Self::Speed { .. }
                | Self::Tempo { .. }
                | Self::Reverse
                | Self::Loop { .. }
                | Self::Normalize { .. }
                | Self::Denoise { .. }
        )
    }

    /// Whether what comes out does not keep the time of what goes in.
    pub fn changes_time(&self) -> bool {
        matches!(
            self,
            Self::Speed { .. } | Self::Tempo { .. } | Self::Reverse | Self::Loop { .. }
        )
    }

    pub fn outputs(&self) -> usize {
        match self {
            Self::Output | Self::VideoOutput => 0,
            Self::Video { .. } => 2,
            _ => 1,
        }
    }

    /// The place of input `port` among those that drive the node, or none for
    /// a sound that goes through it.
    pub fn control(&self, port: usize) -> Option<usize> {
        match self {
            Self::Oscillator { .. } => Some(port),
            Self::Gain { .. } | Self::Pan { .. } | Self::Filter { .. } | Self::Duck { .. } => {
                port.checked_sub(1)
            }
            _ => None,
        }
    }

    pub fn input_kind(&self, port: usize) -> PortKind {
        if *self == Self::VideoOutput && port == 0 {
            return PortKind::Video;
        }
        // Driven by a sound.
        if matches!(self, Self::Duck { .. }) {
            return PortKind::Audio;
        }
        match self.control(port) {
            Some(_) => PortKind::Control,
            None => PortKind::Audio,
        }
    }

    pub fn output_kind(&self, port: usize) -> PortKind {
        match self {
            Self::Video { .. } if port == 0 => PortKind::Video,
            Self::Lfo { .. } | Self::Envelope { .. } => PortKind::Control,
            _ => PortKind::Audio,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub kind: NodeKind,
    /// Position in the editor.
    pub pos: [f32; 2],
    /// Left out of what is heard and exported: see [`Graph::active`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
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
    /// About the result, for the exported files.
    #[serde(default, skip_serializing_if = "Info::is_empty")]
    pub info: Info,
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
    #[error("node {0} has an invalid number of inputs")]
    InputCount(u32),
    #[error("these two ports carry different things and cannot be wired together")]
    PortKind,
    #[error("the graph is too complex to be processed")]
    TooComplex,
}

impl Graph {
    /// The files of the project: those its nodes read, then its cover.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        let nodes = self.nodes.iter().filter_map(|node| node.kind.path());
        nodes
            .chain([self.info.cover.as_str()])
            .filter(|path| !path.is_empty())
    }

    pub fn paths_mut(&mut self) -> impl Iterator<Item = &mut String> {
        let nodes = self.nodes.iter_mut().filter_map(|n| n.kind.path_mut());
        nodes
            .chain([&mut self.info.cover])
            .filter(|path| !path.is_empty())
    }

    /// The video output in use: the first one that pictures are wired to.
    /// Returns it with the node the pictures come from.
    pub fn video_output(&self) -> Option<(u32, u32)> {
        self.connections
            .iter()
            .filter(|wire| wire.to.port == 0)
            .filter(|wire| {
                self.nodes
                    .iter()
                    .any(|n| n.id == wire.to.node && n.kind == NodeKind::VideoOutput)
            })
            .map(|wire| (wire.to.node, wire.from.node))
            .min()
    }

    /// The graph without its disabled nodes, which is the one to play and
    /// export: the rest of the program does not look at `disabled`. The sound
    /// that reaches the first wired sound input of a disabled node goes on to
    /// what the node feeds; a node without one gives nothing.
    pub fn active(&self) -> Graph {
        let disabled: HashMap<u32, &NodeKind> = self
            .nodes
            .iter()
            .filter(|node| node.disabled)
            .map(|node| (node.id, &node.kind))
            .collect();
        // Where the sound going out of `from` comes from.
        let origin = |mut from: Port| {
            // A valid graph has no loop: this only guards against others.
            for _ in 0..=disabled.len() {
                let Some(kind) = disabled.get(&from.node) else {
                    return Some(from);
                };
                if kind.output_kind(from.port) != PortKind::Audio {
                    return None;
                }
                from = self
                    .connections
                    .iter()
                    .filter(|wire| wire.to.node == from.node)
                    .filter(|wire| kind.input_kind(wire.to.port) == PortKind::Audio)
                    .filter(|wire| kind.control(wire.to.port).is_none())
                    .min_by_key(|wire| wire.to.port)?
                    .from;
            }
            None
        };
        Graph {
            nodes: self.nodes.iter().filter(|n| !n.disabled).cloned().collect(),
            connections: self
                .connections
                .iter()
                .filter(|wire| !disabled.contains_key(&wire.to.node))
                .filter_map(|wire| origin(wire.from).map(|from| Connection { from, to: wire.to }))
                .collect(),
            info: self.info.clone(),
        }
    }

    /// The part of the graph that node `id` depends on, itself included.
    pub fn upstream(&self, id: u32) -> Graph {
        let mut kept = HashSet::from([id]);
        let mut stack = vec![id];
        while let Some(node) = stack.pop() {
            for wire in self.connections.iter().filter(|w| w.to.node == node) {
                if kept.insert(wire.from.node) {
                    stack.push(wire.from.node);
                }
            }
        }
        Graph {
            nodes: self
                .nodes
                .iter()
                .filter(|n| kept.contains(&n.id))
                .cloned()
                .collect(),
            connections: self
                .connections
                .iter()
                .filter(|w| kept.contains(&w.to.node))
                .copied()
                .collect(),
            ..Graph::default()
        }
    }

    /// The nodes rendered ahead, each after those it depends on.
    pub fn rendered_ahead(&self) -> Vec<u32> {
        let mut nodes: Vec<(usize, u32)> = self
            .nodes
            .iter()
            .filter(|node| node.kind.renders_ahead())
            .map(|node| {
                let upstream = self.upstream(node.id);
                let before = upstream.nodes.iter().filter(|n| n.kind.renders_ahead());
                (before.count(), node.id)
            })
            .collect();
        nodes.sort_unstable();
        nodes.into_iter().map(|(_, id)| id).collect()
    }

    /// Brings back absurd settings read from a file.
    pub(crate) fn limit(&mut self) {
        for node in &mut self.nodes {
            node.kind.limit();
        }
    }

    /// Checks that the graph can be processed.
    pub fn validate(&self) -> Result<(), GraphError> {
        let mut kinds = HashMap::new();
        for node in &self.nodes {
            if kinds.insert(node.id, &node.kind).is_some() {
                return Err(GraphError::DuplicateNode(node.id));
            }
            if let NodeKind::Concat { inputs, .. } | NodeKind::Mixer { inputs } = node.kind
                && !(2..=MAX_INPUTS).contains(&inputs)
            {
                return Err(GraphError::InputCount(node.id));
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
            if kind(from.node)?.output_kind(from.port) != kind(to.node)?.input_kind(to.port) {
                return Err(GraphError::PortKind);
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
            disabled: false,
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
            .map(|id| {
                node(
                    id,
                    NodeKind::Gain {
                        db: 0.0,
                        depth: 1.0,
                    },
                )
            })
            .collect();
        Graph {
            nodes,
            connections,
            ..Graph::default()
        }
    }

    #[test]
    fn a_disabled_duck_lets_the_music_through_and_never_the_voice() {
        let duck = NodeKind::Duck {
            threshold: -35.0,
            reduction: 12.0,
            attack: 100.0,
            hold: 500.0,
            release: 800.0,
        };
        // 0 is the music, 1 the voice.
        let mut graph = gains(vec![wire(0, 3, 0), wire(1, 3, 1), wire(3, 2, 0)]);
        graph.nodes.push(node(3, duck));
        assert_eq!(graph.validate(), Ok(()));
        graph.nodes[3].disabled = true;
        assert_eq!(graph.active().connections, [wire(0, 2, 0)]);
        graph.connections.remove(0);
        assert_eq!(graph.active().connections, []);
    }

    #[test]
    fn a_splitter_takes_one_sound_and_feeds_many() {
        let mut graph = gains(vec![wire(0, 3, 0), wire(3, 1, 0), wire(3, 2, 0)]);
        graph.nodes.push(node(3, NodeKind::Splitter));
        assert_eq!(graph.validate(), Ok(()));
        let stored = serde_json::to_string(&graph).unwrap();
        assert_eq!(serde_json::from_str::<Graph>(&stored).unwrap(), graph);

        graph.connections.push(wire(1, 3, 0));
        let taken = Port { node: 3, port: 0 };
        assert_eq!(graph.validate(), Err(GraphError::InputTaken(taken)));
        // Its output is not a control, and it does not take one.
        graph.connections = vec![wire(3, 1, 1)];
        assert_eq!(graph.validate(), Err(GraphError::PortKind));
        let lfo = NodeKind::Lfo {
            wave: Waveshape::Sine,
            rate: 1.0,
        };
        graph.nodes.push(node(4, lfo));
        graph.connections = vec![wire(4, 3, 0)];
        assert_eq!(graph.validate(), Err(GraphError::PortKind));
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
            gains(vec![wire(0, 1, 2)]).validate(),
            Err(GraphError::UnknownPort(_))
        ));
        assert!(matches!(
            gains(vec![wire(0, 2, 0), wire(1, 2, 0)]).validate(),
            Err(GraphError::InputTaken(_))
        ));
    }

    #[test]
    fn mixers_without_a_count_have_two_inputs() {
        let mixer: NodeKind = serde_json::from_str(r#"{"type": "mixer"}"#).unwrap();
        assert_eq!(mixer.inputs(), 2);
        let graph = Graph {
            nodes: vec![node(0, NodeKind::Mixer { inputs: 1000 })],
            connections: vec![],
            ..Graph::default()
        };
        assert_eq!(graph.validate(), Err(GraphError::InputCount(0)));
    }

    #[test]
    fn sound_and_control_do_not_mix() {
        // The second input of a gain is a control.
        assert_eq!(
            gains(vec![wire(0, 1, 1)]).validate(),
            Err(GraphError::PortKind)
        );
    }

    #[test]
    fn a_video_gives_pictures_then_sound() {
        let video: NodeKind = serde_json::from_str(r#"{"type": "video", "path": "a"}"#).unwrap();
        assert_eq!((video.inputs(), video.outputs()), (0, 2));
        let wired = |port| Graph {
            nodes: vec![node(0, video.clone()), node(1, NodeKind::Output)],
            connections: vec![Connection {
                from: Port { node: 0, port },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        assert_eq!(wired(0).validate(), Err(GraphError::PortKind));
        let mut shown = wired(0);
        assert_eq!(shown.video_output(), None);
        shown.nodes[1].kind = NodeKind::VideoOutput;
        assert_eq!(shown.validate(), Ok(()));
        assert_eq!(shown.video_output(), Some((1, 0)));
        assert_eq!(wired(1).validate(), Ok(()));
    }

    /// Disables `ids` and gives the wires left, as (from, to, input).
    fn wires_without(mut graph: Graph, ids: &[u32]) -> Vec<(u32, u32, usize)> {
        for node in &mut graph.nodes {
            node.disabled = ids.contains(&node.id);
        }
        assert_eq!(graph.validate(), Ok(()));
        let active = graph.active();
        assert_eq!(active.validate(), Ok(()));
        assert_eq!(active.nodes.len(), graph.nodes.len() - ids.len());
        let wires = active.connections.iter();
        wires.map(|w| (w.from.node, w.to.node, w.to.port)).collect()
    }

    #[test]
    fn sound_goes_through_disabled_nodes() {
        let chain = gains(vec![wire(0, 1, 0), wire(1, 2, 0)]);
        assert_eq!(wires_without(chain.clone(), &[]), [(0, 1, 0), (1, 2, 0)]);
        assert_eq!(wires_without(chain.clone(), &[1]), [(0, 2, 0)]);
        assert_eq!(wires_without(chain.clone(), &[0, 1]), []);
        let mut longer = chain;
        longer.nodes.push(node(3, NodeKind::Output));
        longer.connections.push(wire(2, 3, 0));
        assert_eq!(wires_without(longer.clone(), &[1, 2]), [(0, 3, 0)]);
        assert_eq!(wires_without(longer, &[3]), [(0, 1, 0), (1, 2, 0)]);
    }

    #[test]
    fn a_disabled_mixer_keeps_its_first_wired_input() {
        let mut graph = gains(vec![wire(1, 3, 2), wire(0, 3, 1), wire(3, 2, 0)]);
        graph.nodes.push(node(3, NodeKind::Mixer { inputs: 3 }));
        assert_eq!(wires_without(graph.clone(), &[3]), [(0, 2, 0)]);
        // A disabled source leaves the mixer.
        assert_eq!(wires_without(graph, &[0]), [(1, 3, 2), (3, 2, 0)]);
    }

    #[test]
    fn disabled_controls_and_controlled_nodes() {
        let mut graph = gains(vec![wire(0, 1, 0), wire(3, 1, 1), wire(1, 2, 0)]);
        let wave = Waveshape::Sine;
        graph.nodes.push(node(3, NodeKind::Lfo { wave, rate: 1.0 }));
        assert_eq!(wires_without(graph.clone(), &[3]), [(0, 1, 0), (1, 2, 0)]);
        // The control does not go on as a sound.
        assert_eq!(wires_without(graph.clone(), &[1]), [(0, 2, 0)]);
        graph.connections.remove(0);
        assert_eq!(wires_without(graph, &[1]), []);
    }

    #[test]
    fn a_disabled_video_or_video_output_shows_nothing() {
        let video = NodeKind::Video {
            path: "a".into(),
            start: 0.0,
            end: None,
        };
        let mut graph = Graph {
            nodes: vec![node(0, video), node(1, NodeKind::VideoOutput)],
            connections: vec![wire(0, 1, 0)],
            ..Graph::default()
        };
        assert_eq!(graph.active().video_output(), Some((1, 0)));
        for id in 0..2 {
            graph.nodes[id].disabled = true;
            assert_eq!(graph.active().video_output(), None);
            graph.nodes[id].disabled = false;
        }
    }

    #[test]
    fn older_settings_get_defaults() {
        let gain: NodeKind = serde_json::from_str(r#"{"type": "gain", "db": -3}"#).unwrap();
        assert_eq!(
            gain,
            NodeKind::Gain {
                db: -3.0,
                depth: 1.0
            }
        );
        let concat: NodeKind = serde_json::from_str(r#"{"type": "concat"}"#).unwrap();
        assert_eq!(
            concat,
            NodeKind::Concat {
                inputs: 2,
                crossfade: 0.0
            }
        );
    }

    #[test]
    fn rejects_duplicate_ids() {
        let graph = Graph {
            nodes: vec![node(1, NodeKind::Output), node(1, NodeKind::Output)],
            connections: vec![],
            ..Graph::default()
        };
        assert_eq!(graph.validate(), Err(GraphError::DuplicateNode(1)));
    }
}
