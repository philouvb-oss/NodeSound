//! Turns a graph into sound.
//!
//! A [`Plan`] is built from the graph on the interface thread. Rendering it
//! does not allocate or lock, so it can run in the audio callback.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{
    AudioBuffer, Graph, GraphError, LoopLength, MAX_INPUTS, NodeKind, PortKind, Stop,
    effects::{self, Effect, Glide},
    synth::{self, Generator},
};

/// Longest block rendered at once.
pub const MAX_BLOCK: usize = 1024;

/// Time taken by a level change, to avoid clicks.
const RAMP_SECONDS: f32 = 0.01;

/// Most steps a plan may have. Reading a node at different times repeats it
/// and what feeds it, which can grow quickly.
const MAX_STEPS: usize = 4096;

/// A stereo block.
type Block = [Vec<f32>; 2];

/// Times and lengths are in frames.
enum Operation {
    /// Plays `length` frames of a clip, from its frame `from`, as told by
    /// `repeat`.
    Source {
        clip: Option<Arc<AudioBuffer>>,
        from: u64,
        length: u64,
        repeat: Repeat,
    },
    /// Multiplies each side by a level: gain, pan and phase inversion.
    Level {
        current: [f32; 2],
        target: [f32; 2],
        modulation: Modulation,
    },
    /// Makes its own signal: oscillator, noise, LFO and envelope.
    Generator(Generator),
    Fade {
        fade_in: u64,
        fade_out: u64,
        length: u64,
    },
    /// Silences what is outside of `0..length`.
    Trim { length: u64 },
    /// An effect with a memory, silent outside of `0..length`.
    Effect { effect: Effect, length: u64 },
    /// Adds the inputs together: mixer, output, and concatenation whose inputs
    /// do not overlap. Also what only moves its input in time.
    Sum,
    /// A concatenation with crossfades: where each input is heard.
    Join(Vec<Part>),
}

/// A clip that starts again every `period` frames.
#[derive(Clone, Copy, PartialEq)]
struct Repeat {
    period: u64,
    /// Its last frames, after the period, are heard under the next start.
    fade: u64,
    /// How many times it is played.
    times: u64,
}

impl Repeat {
    /// Never starts again before `length`.
    fn once(length: u64) -> Self {
        Self {
            period: length.max(1),
            fade: 0,
            times: u64::MAX,
        }
    }

    /// The frames of the clip heard at `time`, with their levels.
    fn at(&self, time: u64) -> [(u64, f32); 2] {
        let (turn, frame) = (time / self.period, time % self.period);
        if turn >= self.times {
            // The end of the last time, alone.
            [(self.period + frame, 1.0), (0, 0.0)]
        } else if turn > 0 && frame < self.fade {
            let [down, up] = crossfade(frame, self.fade);
            [(frame, up), (self.period + frame, down)]
        } else {
            [(frame, 1.0), (0, 0.0)]
        }
    }
}

/// Where an input of a concatenation is heard.
struct Part {
    start: u64,
    length: u64,
    fade_in: u64,
    fade_out: u64,
}

impl Part {
    fn level(&self, time: i64) -> f32 {
        let time = u64::try_from(time)
            .ok()
            .and_then(|time| time.checked_sub(self.start))
            .filter(|&time| time < self.length);
        let Some(time) = time else {
            return 0.0;
        };
        let left = self.length - time;
        if time < self.fade_in {
            crossfade(time, self.fade_in)[1]
        } else if left <= self.fade_out {
            crossfade(self.fade_out - left, self.fade_out)[0]
        } else {
            1.0
        }
    }
}

/// The levels of what ends and of what starts, at a frame of a crossfade. Their
/// powers add up to 1.
fn crossfade(frame: u64, fade: u64) -> [f32; 2] {
    let angle = (frame as f32 + 0.5) / fade as f32 * std::f32::consts::FRAC_PI_2;
    [angle.cos(), angle.sin()]
}

/// Puts sounds one after the other, each starting `fade` frames before the end
/// of the last one, but no more than half of either. Those that are empty do not
/// count.
fn join(lengths: impl Iterator<Item = u64>, fade: u64) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut end = 0u64;
    let mut last = None;
    for length in lengths {
        let mut part = Part {
            start: end,
            length,
            fade_in: 0,
            fade_out: 0,
        };
        if length > 0 {
            if let Some(last) = last {
                let before: &mut Part = &mut parts[last];
                let fade = fade.min(before.length / 2).min(length / 2);
                before.fade_out = fade;
                part.fade_in = fade;
                part.start -= fade;
            }
            last = Some(parts.len());
            end = part.start.saturating_add(length);
        }
        parts.push(part);
    }
    parts
}

/// The level of a fade at `time`.
fn fade_level(fade_in: u64, fade_out: u64, length: u64, time: u64) -> f32 {
    let mut level = 1.0;
    if time < fade_in {
        level *= time as f32 / fade_in as f32;
    }
    // Silent on the very last frame.
    let left = length.saturating_sub(time + 1);
    if left < fade_out {
        level *= left as f32 / fade_out as f32;
    }
    level
}

impl Operation {
    /// Whether this one can go on from `old`, for the same node, without a jump
    /// in the sound at `time`.
    fn continues(&self, old: &Self, time: i64) -> bool {
        // Both sound at this time, or neither.
        let agree = |new: u64, old: u64| {
            let sounds = |length| u64::try_from(time).is_ok_and(|time| time < length);
            sounds(new) == sounds(old)
        };
        match (self, old) {
            (
                Self::Source {
                    clip,
                    from,
                    length,
                    repeat,
                },
                Self::Source {
                    clip: old_clip,
                    from: old_from,
                    length: old_length,
                    repeat: old_repeat,
                },
            ) => {
                let same_clip = match (clip, old_clip) {
                    (Some(new), Some(old)) => Arc::ptr_eq(new, old),
                    (None, None) => true,
                    _ => false,
                };
                let before = |end: u64| i64::try_from(end).map_or(true, |end| time < end);
                // The first time through is the same whatever comes next, and
                // so is each one before the last.
                let spacing = |repeat: &Repeat| (repeat.period, repeat.fade);
                let full = repeat.times.min(old_repeat.times);
                let alike = before(repeat.period.min(old_repeat.period))
                    || spacing(repeat) == spacing(old_repeat)
                        && (repeat.times == old_repeat.times
                            || before(repeat.period.saturating_mul(full)));
                same_clip && from == old_from && alike && agree(*length, *old_length)
            }
            (
                Self::Fade {
                    fade_in,
                    fade_out,
                    length,
                },
                Self::Fade {
                    fade_in: old_in,
                    fade_out: old_out,
                    length: old_length,
                },
            ) => u64::try_from(time).map_or(true, |time| {
                let new = fade_level(*fade_in, *fade_out, *length, time);
                let old = fade_level(*old_in, *old_out, *old_length, time);
                (new - old).abs() < 0.001
            }),
            (Self::Join(new), Self::Join(old)) => {
                let same =
                    |(new, old): (&Part, &Part)| (new.level(time) - old.level(time)).abs() < 0.001;
                new.len() == old.len() && new.iter().zip(old).all(same)
            }
            (Self::Trim { length }, Self::Trim { length: old }) => agree(*length, *old),
            (Self::Generator(new), Self::Generator(old)) => {
                new.continues(old) && agree(new.length(), old.length())
            }
            (
                Self::Effect { effect, length },
                Self::Effect {
                    effect: old,
                    length: old_length,
                },
            ) => effect.continues(old) && agree(*length, *old_length),
            (Self::Level { .. }, Self::Level { .. }) | (Self::Sum, Self::Sum) => true,
            _ => false,
        }
    }
}

/// How a control changes the levels of a gain or a pan.
enum Modulation {
    Volume { depth: Glide },
    Balance { pan: Glide, depth: Glide },
}

impl Modulation {
    /// Starts from where the same settings were.
    fn take_memory(&mut self, old: &Self) {
        match (self, old) {
            (Self::Volume { depth }, Self::Volume { depth: old }) => depth.take_memory(old),
            (
                Self::Balance { pan, depth },
                Self::Balance {
                    pan: old_pan,
                    depth: old_depth,
                },
            ) => {
                pan.take_memory(old_pan);
                depth.take_memory(old_depth);
            }
            _ => {}
        }
    }
}

/// The level of each side for a pan position: the far side is lowered, the
/// near one kept.
fn balance(pan: f32) -> [f32; 2] {
    let pan = pan.clamp(-1.0, 1.0);
    [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)]
}

struct Step {
    node: u32,
    /// The time of the node is the transport position plus this.
    offset: i64,
    operation: Operation,
    /// Earlier steps giving the sound.
    inputs: Vec<usize>,
    /// Earlier steps giving the controls, or the voice that ducks music.
    controls: [Option<usize>; 2],
}

pub struct Plan {
    /// In processing order: a step only reads steps before it.
    steps: Vec<Step>,
    buffers: Vec<Block>,
    outputs: Vec<usize>,
    frames: u64,
    /// Largest level change from one sample to the next.
    ramp: f32,
    /// How long before a position rendering has to start after a jump, for the
    /// limiters and gates to have heard what comes.
    lead: usize,
    /// Where the next block is expected. Effects forget after a jump.
    next: Option<u64>,
}

/// The nodes feeding each node, in the order of its inputs.
type Feeds = HashMap<u32, Vec<(usize, u32)>>;

/// The nodes leading to the roots, each after the ones that feed it.
fn processing_order(roots: &[u32], feeds: &Feeds) -> Vec<u32> {
    let mut order = Vec::new();
    let mut done = HashSet::new();
    let mut stack: Vec<(u32, bool)> = roots.iter().map(|&n| (n, false)).collect();
    while let Some((node, inputs_done)) = stack.pop() {
        if done.contains(&node) {
            continue;
        }
        if inputs_done {
            done.insert(node);
            order.push(node);
        } else {
            stack.push((node, true));
            stack.extend(feeds.get(&node).into_iter().flatten().map(|f| (f.1, false)));
        }
    }
    order
}

impl Plan {
    /// Prepares what is heard: the video output if pictures are wired to one,
    /// else the outputs. `clips` gives the decoded audio of file and video
    /// nodes, and the result of the nodes rendered ahead; such a node without
    /// one is silent and empty.
    pub fn new(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
    ) -> Result<Self, GraphError> {
        match graph.video_output() {
            Some((output, _)) => Self::compile(graph, clips, sample_rate, &[output]),
            None => Self::audio(graph, clips, sample_rate),
        }
    }

    /// Prepares what the outputs give, to export it as an audio file.
    pub fn audio(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
    ) -> Result<Self, GraphError> {
        let outputs: Vec<u32> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Output)
            .map(|n| n.id)
            .collect();
        Self::compile(graph, clips, sample_rate, &outputs)
    }

    /// Prepares what comes out of node `node` instead of the outputs, to show
    /// it in the editor.
    pub fn probe(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
        node: u32,
    ) -> Result<Self, GraphError> {
        if !graph.nodes.iter().any(|n| n.id == node) {
            return Err(GraphError::UnknownNode(node));
        }
        Self::compile(graph, clips, sample_rate, &[node])
    }

    fn compile(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
        roots: &[u32],
    ) -> Result<Self, GraphError> {
        graph.validate()?;
        let kinds: HashMap<_, _> = graph.nodes.iter().map(|n| (n.id, &n.kind)).collect();
        let mut feeds = Feeds::new();
        for connection in &graph.connections {
            feeds
                .entry(connection.to.node)
                .or_default()
                .push((connection.to.port, connection.from.node));
        }
        // What feeds a node rendered ahead is already in its clip.
        feeds.retain(|node, _| !kinds[node].renders_ahead());
        feeds.values_mut().for_each(|f| f.sort_unstable());
        let feeding = |node| feeds.get(&node).map_or(&[][..], Vec::as_slice);
        // Negative and absurdly large times count as their nearest bound.
        let frames_in =
            |seconds: f64| (seconds.clamp(0.0, 1e6) * f64::from(sample_rate)).round() as u64;

        // The part of its clip that a video plays.
        let glide = |value| Glide::new(value, 1.0, RAMP_SECONDS * sample_rate as f32);
        let part = |node: u32, start: f64, end: Option<f64>| {
            let frames = clips.get(&node).map_or(0, |c| c.frames() as u64);
            let from = frames_in(start).min(frames);
            let to = end.map_or(frames, |end| frames_in(end).min(frames));
            (from, to.saturating_sub(from))
        };

        let order = processing_order(roots, &feeds);
        let mut lengths: HashMap<u32, u64> = HashMap::new();
        for &node in &order {
            // Controls do not make a sound longer.
            let mut inputs = feeding(node)
                .iter()
                .filter(|f| kinds[&node].control(f.0).is_none())
                .map(|f| lengths[&f.1]);
            let length = match kinds[&node] {
                NodeKind::File { .. }
                | NodeKind::Pitch { .. }
                | NodeKind::Speed { .. }
                | NodeKind::Tempo { .. }
                | NodeKind::Reverse
                | NodeKind::Normalize { .. }
                | NodeKind::Denoise { .. } => clips.get(&node).map_or(0, |c| c.frames() as u64),
                // Its clip is what it repeats.
                NodeKind::Loop {
                    length,
                    times,
                    seconds,
                    crossfade,
                } => match (clips.get(&node).map_or(0, |c| c.frames() as u64), length) {
                    (0, _) => 0,
                    (once, LoopLength::Times) => {
                        let fade = frames_in(*crossfade).min(once / 2);
                        let period = once - fade;
                        match u64::from(*times) {
                            0 => 0,
                            times => period.saturating_mul(times).saturating_add(fade),
                        }
                    }
                    (_, LoopLength::Seconds) => frames_in(*seconds),
                },
                NodeKind::Video { start, end, .. } => part(node, *start, *end).1,
                // As long as its pictures, whatever its sound lasts.
                NodeKind::VideoOutput => feeding(node)
                    .iter()
                    .find(|f| f.0 == 0)
                    .map_or(0, |f| lengths[&f.1]),
                NodeKind::Trim { head, tail } => inputs
                    .next()
                    .unwrap_or(0)
                    .saturating_sub(frames_in(*head) + frames_in(*tail)),
                NodeKind::Offset { before, after } => match inputs.next().unwrap_or(0) {
                    // Nothing comes out of nothing.
                    0 => 0,
                    length => length + frames_in(*before) + frames_in(*after),
                },
                NodeKind::Concat { crossfade, .. } => join(inputs, frames_in(*crossfade))
                    .iter()
                    .map(|part| part.start.saturating_add(part.length))
                    .max()
                    .unwrap_or(0),
                kind @ (NodeKind::Oscillator { .. }
                | NodeKind::Noise { .. }
                | NodeKind::Lfo { .. }
                | NodeKind::Envelope { .. }) => frames_in(synth::duration(kind).unwrap_or(0.0)),
                kind => match inputs.max().unwrap_or(0) {
                    // Nothing comes out of nothing.
                    0 => 0,
                    length => length + frames_in(f64::from(effects::tail(kind))),
                },
            };
            lengths.insert(node, length);
        }

        // Where each input of a node is read, relative to the node itself,
        // with the port it goes to.
        let parts = |node: u32| match kinds[&node] {
            NodeKind::Concat { crossfade, .. } => {
                let inputs = feeding(node).iter().map(|f| lengths[&f.1]);
                join(inputs, frames_in(*crossfade))
            }
            _ => Vec::new(),
        };
        let read = |node: u32| -> Vec<(usize, u32, i64)> {
            let parts = parts(node);
            feeding(node)
                .iter()
                .enumerate()
                .map(|(input, &(port, source))| {
                    let shift = match kinds[&node] {
                        // The music keeps its time; the voice is heard ahead.
                        kind @ NodeKind::Duck { .. } if kind.control(port).is_some() => {
                            effects::duck_lookahead(sample_rate) as i64
                        }
                        NodeKind::Trim { head, .. } => frames_in(*head) as i64,
                        // It gives later what it hears.
                        NodeKind::Gate { .. } => effects::lookahead(sample_rate) as i64,
                        NodeKind::Limiter { .. } => effects::limiter_lookahead(sample_rate) as i64,
                        NodeKind::Offset { before, .. } => -(frames_in(*before) as i64),
                        NodeKind::Concat { .. } => -(parts[input].start as i64),
                        _ => 0,
                    };
                    (port, source, shift)
                })
                .collect()
        };

        // One step per node and time at which it is read.
        let mut steps: Vec<Step> = Vec::new();
        let mut indices: HashMap<(u32, i64), usize> = HashMap::new();
        let mut outputs = Vec::new();
        // For each step, the lookaheads of the limiters and gates up to it.
        let mut leads: Vec<usize> = Vec::new();
        let mut frames = 0;
        let mut stack: Vec<(u32, i64, bool)> = roots.iter().map(|&n| (n, 0, false)).collect();
        while let Some((node, offset, inputs_done)) = stack.pop() {
            if indices.contains_key(&(node, offset)) {
                continue;
            }
            if !inputs_done {
                stack.push((node, offset, true));
                stack.extend(
                    read(node)
                        .into_iter()
                        .map(|(_, source, shift)| (source, offset + shift, false)),
                );
                if stack.len() > MAX_STEPS * MAX_INPUTS {
                    return Err(GraphError::TooComplex);
                }
                continue;
            }
            if steps.len() == MAX_STEPS {
                return Err(GraphError::TooComplex);
            }
            let operation = match *kinds[&node] {
                NodeKind::File { .. }
                | NodeKind::Pitch { .. }
                | NodeKind::Speed { .. }
                | NodeKind::Tempo { .. }
                | NodeKind::Reverse
                | NodeKind::Normalize { .. }
                | NodeKind::Denoise { .. } => Operation::Source {
                    clip: clips.get(&node).cloned(),
                    from: 0,
                    length: lengths[&node],
                    repeat: Repeat::once(lengths[&node]),
                },
                NodeKind::Loop {
                    length,
                    times,
                    crossfade,
                    ..
                } => {
                    let once = clips.get(&node).map_or(0, |c| c.frames() as u64);
                    let fade = frames_in(crossfade).min(once / 2);
                    Operation::Source {
                        clip: clips.get(&node).cloned(),
                        from: 0,
                        length: lengths[&node],
                        repeat: Repeat {
                            period: (once - fade).max(1),
                            fade,
                            times: match length {
                                LoopLength::Times => u64::from(times),
                                LoopLength::Seconds => u64::MAX,
                            },
                        },
                    }
                }
                NodeKind::Video { start, end, .. } => Operation::Source {
                    clip: clips.get(&node).cloned(),
                    from: part(node, start, end).0,
                    length: lengths[&node],
                    repeat: Repeat::once(lengths[&node]),
                },
                NodeKind::Gain { db, depth } => {
                    let level = [10f32.powf(db.clamp(-200.0, 100.0) / 20.0); 2];
                    Operation::Level {
                        current: level,
                        target: level,
                        modulation: Modulation::Volume {
                            depth: glide(depth.clamp(0.0, 1.0)),
                        },
                    }
                }
                NodeKind::Pan { pan, depth } => {
                    let level = balance(pan);
                    Operation::Level {
                        current: level,
                        target: level,
                        modulation: Modulation::Balance {
                            pan: glide(pan),
                            depth: glide(depth.clamp(-1.0, 1.0)),
                        },
                    }
                }
                NodeKind::Invert { left, right } => {
                    let level = [left, right].map(|side| if side { -1.0 } else { 1.0 });
                    Operation::Level {
                        current: level,
                        target: level,
                        // It has no control.
                        modulation: Modulation::Volume { depth: glide(0.0) },
                    }
                }
                NodeKind::Oscillator { .. }
                | NodeKind::Noise { .. }
                | NodeKind::Lfo { .. }
                | NodeKind::Envelope { .. } => match Generator::new(kinds[&node], sample_rate) {
                    Some(generator) => Operation::Generator(generator),
                    None => Operation::Sum,
                },
                NodeKind::Fade { fade_in, fade_out } => Operation::Fade {
                    fade_in: frames_in(fade_in),
                    fade_out: frames_in(fade_out),
                    length: lengths[&node],
                },
                NodeKind::Trim { .. } | NodeKind::VideoOutput => Operation::Trim {
                    length: lengths[&node],
                },
                NodeKind::Concat { crossfade, .. } if frames_in(crossfade) > 0 => {
                    Operation::Join(parts(node))
                }
                NodeKind::Concat { .. }
                | NodeKind::Offset { .. }
                | NodeKind::Mixer { .. }
                | NodeKind::Splitter
                | NodeKind::Meter
                | NodeKind::Loudness
                | NodeKind::Waveform
                | NodeKind::Spectrum
                | NodeKind::Spectrogram
                | NodeKind::Output => Operation::Sum,
                NodeKind::Filter { .. }
                | NodeKind::Equalizer { .. }
                | NodeKind::Gate { .. }
                | NodeKind::Duck { .. }
                | NodeKind::DeEsser { .. }
                | NodeKind::Compressor { .. }
                | NodeKind::Limiter { .. }
                | NodeKind::Delay { .. }
                | NodeKind::Reverb { .. } => match Effect::new(kinds[&node], sample_rate) {
                    Some(effect) => Operation::Effect {
                        effect,
                        length: lengths[&node],
                    },
                    None => Operation::Sum,
                },
            };
            if offset == 0 && roots.contains(&node) {
                outputs.push(steps.len());
                frames = frames.max(lengths[&node]);
            }
            let mut inputs = Vec::new();
            let mut controls = [None; 2];
            for (port, source, shift) in read(node) {
                let index = indices[&(source, offset + shift)];
                match kinds[&node].control(port) {
                    Some(slot) => controls[slot] = Some(index),
                    // Pictures add no sound.
                    None if kinds[&node].input_kind(port) == PortKind::Video => {}
                    None => inputs.push(index),
                }
            }
            let before = inputs.iter().chain(controls.iter().flatten());
            let own = match kinds[&node] {
                NodeKind::Gate { .. } => effects::lookahead(sample_rate),
                NodeKind::Limiter { .. } => effects::limiter_lookahead(sample_rate),
                NodeKind::Duck { .. } => effects::duck_lookahead(sample_rate),
                _ => 0,
            };
            leads.push(own + before.map(|&index| leads[index]).max().unwrap_or(0));
            indices.insert((node, offset), steps.len());
            steps.push(Step {
                node,
                offset,
                operation,
                inputs,
                controls,
            });
        }

        let buffers = steps
            .iter()
            .map(|_| [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]])
            .collect();
        Ok(Self {
            steps,
            buffers,
            outputs,
            frames,
            lead: leads.into_iter().max().unwrap_or(0),
            ramp: 1.0 / (RAMP_SECONDS * sample_rate as f32),
            next: None,
        })
    }

    /// Every node heard, with the time it is read at: the transport position
    /// plus the offset. A node read at two times appears twice.
    pub fn offsets(&self) -> impl Iterator<Item = (u32, i64)> + '_ {
        self.steps.iter().map(|step| (step.node, step.offset))
    }

    /// The whole sound, or none if it is longer than `max_frames`.
    pub fn render_all(&mut self, sample_rate: u32, max_frames: u64) -> Option<AudioBuffer> {
        if self.frames > max_frames {
            return None;
        }
        Some(self.render_part(sample_rate, 0, self.frames, &Stop::default()))
    }

    /// The frames from `from` up to `to`, excluded. Those left once `stop` is
    /// asked are silent.
    pub fn render_part(
        &mut self,
        sample_rate: u32,
        from: u64,
        to: u64,
        stop: &Stop,
    ) -> AudioBuffer {
        let frames = to.saturating_sub(from) as usize;
        let mut channels = vec![vec![0.0; frames], vec![0.0; frames]];
        let [left, right] = &mut channels[..] else {
            unreachable!("two channels were just created");
        };
        let blocks = left.chunks_mut(MAX_BLOCK).zip(right.chunks_mut(MAX_BLOCK));
        for (index, (left, right)) in blocks.enumerate() {
            if stop.asked() {
                break;
            }
            self.render(from + (index * MAX_BLOCK) as u64, left, right);
        }
        AudioBuffer {
            sample_rate,
            channels,
        }
    }

    /// Length of the longest output.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The file nodes that can be heard, once per time they are read at.
    pub fn sources(&self) -> impl Iterator<Item = u32> + '_ {
        self.steps
            .iter()
            .filter(|step| matches!(step.operation, Operation::Source { .. }))
            .map(|step| step.node)
    }

    /// Whether this plan can replace `old` at `position` without a jump in the
    /// sound: only settings changed, or what is not playing now.
    pub fn continues(&self, old: &Plan, position: u64) -> bool {
        self.outputs == old.outputs
            && self.steps.len() == old.steps.len()
            && position < self.frames
            && self.steps.iter().zip(&old.steps).all(|(new, old)| {
                new.node == old.node
                    && new.offset == old.offset
                    && new.inputs == old.inputs
                    && new.controls == old.controls
                    && new
                        .operation
                        .continues(&old.operation, position as i64 + new.offset)
            })
    }

    /// How many frames the limiters and gates need to have heard what comes.
    pub fn lead(&self) -> usize {
        self.lead
    }

    /// Lets the sound into the echoes or not, little by little: closed before
    /// a jump, open again after.
    pub fn open_entries(&mut self, open: bool) {
        for step in &mut self.steps {
            if let Operation::Effect { effect, .. } = &mut step.operation {
                effect.open_entry(open);
            }
        }
    }

    /// Continues the level changes and the effects of the plan this one
    /// replaces, taking their memory. Does not allocate.
    pub fn take_over(&mut self, previous: &mut Plan) {
        self.next = previous.next;
        for step in &mut self.steps {
            // The same reading of the node if it still exists, else any.
            let same = |old: &Step| old.node == step.node;
            let index = previous
                .steps
                .iter()
                .position(|old| same(old) && old.offset == step.offset)
                .or_else(|| previous.steps.iter().position(same));
            let Some(old) = index.map(|i| &mut previous.steps[i]) else {
                // It enters in the middle of the sound.
                if let Operation::Effect { effect, .. } = &mut step.operation {
                    effect.restart_entry();
                }
                continue;
            };
            match (&mut step.operation, &mut old.operation) {
                (
                    Operation::Level {
                        current,
                        modulation,
                        ..
                    },
                    Operation::Level {
                        current: level,
                        modulation: old,
                        ..
                    },
                ) => {
                    *current = *level;
                    modulation.take_memory(old);
                }
                (Operation::Generator(new), Operation::Generator(old)) => new.take_memory(old),
                (Operation::Effect { effect, .. }, Operation::Effect { effect: old, .. }) => {
                    effect.take_memory(old);
                }
                // The number was that of another node.
                (Operation::Effect { effect, .. }, _) => effect.restart_entry(),
                _ => {}
            }
        }
    }

    /// Writes the sound starting at frame `position`. Both slices have the same
    /// length, at most [`MAX_BLOCK`].
    pub fn render(&mut self, position: u64, left: &mut [f32], right: &mut [f32]) {
        let length = left.len();
        debug_assert!(length <= MAX_BLOCK && right.len() == length);
        if self.next != Some(position) {
            for step in &mut self.steps {
                match &mut step.operation {
                    Operation::Effect { effect, .. } => {
                        effect.reset();
                        if position > 0 {
                            effect.restart_entry();
                        }
                    }
                    Operation::Generator(generator) => generator.reset(),
                    _ => {}
                }
            }
            // Heard by the limiters and gates, but by nobody else.
            let mut start = position as i64 - self.lead as i64;
            while start < position as i64 {
                let block = (position as i64 - start).min(MAX_BLOCK as i64);
                self.advance(start, block as usize);
                start += block;
            }
        }
        self.next = Some(position + length as u64);
        self.advance(position as i64, length);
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
        // Absurd settings can end in what is not a number: never to the ears.
        for sample in left.iter_mut().chain(right) {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
    }

    /// Computes the next `length` frames of every step, from `position`.
    fn advance(&mut self, position: i64, length: usize) {
        let ramp = self.ramp;
        for (index, step) in self.steps.iter_mut().enumerate() {
            let (earlier, rest) = self.buffers.split_at_mut(index);
            let output = &mut rest[0];
            if let Operation::Join(parts) = &step.operation {
                let [first, second] = output;
                let (first, second) = (&mut first[..length], &mut second[..length]);
                first.fill(0.0);
                second.fill(0.0);
                for (part, &input) in parts.iter().zip(&step.inputs) {
                    let [left, right] = &earlier[input];
                    let sums = first.iter_mut().zip(&mut *second);
                    let values = left.iter().zip(right);
                    for (((a, b), (left, right)), time) in
                        sums.zip(values).zip(position + step.offset..)
                    {
                        let level = part.level(time);
                        *a += left * level;
                        *b += right * level;
                    }
                }
                continue;
            }
            for (channel, samples) in output.iter_mut().enumerate() {
                let samples = &mut samples[..length];
                samples.fill(0.0);
                for &input in &step.inputs {
                    for (sum, value) in samples.iter_mut().zip(&earlier[input][channel]) {
                        *sum += value;
                    }
                }
            }
            // The time of this node at the first sample of the block.
            let start = position + step.offset;
            let [first, second] = output;
            let driving = step.controls.map(|c| {
                c.map(|index| {
                    let [left, right] = &earlier[index];
                    [&left[..length], &right[..length]]
                })
            });
            // Both sides of a control are the same.
            let [control, other] = driving.map(|c| c.map(|[left, _]| left));
            if let Operation::Generator(generator) = &mut step.operation {
                generator.render(start, &mut first[..length], control, other);
                second[..length].copy_from_slice(&first[..length]);
                continue;
            }
            if let Operation::Effect {
                effect,
                length: sounding,
            } = &mut step.operation
            {
                let (first, second) = (&mut first[..length], &mut second[..length]);
                effect.process(first, second, driving[0]);
                for ((a, b), time) in first.iter_mut().zip(second).zip(start..) {
                    if u64::try_from(time).map_or(true, |time| time >= *sounding) {
                        *a = 0.0;
                        *b = 0.0;
                    }
                }
                continue;
            }
            let frames = first[..length]
                .iter_mut()
                .zip(&mut second[..length])
                .zip(start..);
            match &mut step.operation {
                Operation::Source {
                    clip: Some(clip),
                    from,
                    length,
                    repeat,
                } => {
                    for ((a, b), time) in frames {
                        let Some(time) = u64::try_from(time).ok().filter(|t| t < length) else {
                            continue;
                        };
                        // A mono clip feeds both sides.
                        let sides = [0, 1.min(clip.channels.len() - 1)];
                        for (frame, level) in repeat.at(time) {
                            if level > 0.0 {
                                let frame = (*from + frame) as usize;
                                *a += clip.channels[sides[0]][frame] * level;
                                *b += clip.channels[sides[1]][frame] * level;
                            }
                        }
                    }
                }
                Operation::Level {
                    current,
                    target,
                    modulation,
                } => {
                    for (index, ((a, b), _)) in frames.enumerate() {
                        for (level, target) in current.iter_mut().zip(target.iter()) {
                            *level += (*target - *level).clamp(-ramp, ramp);
                        }
                        let [left, right] = match (control, &mut *modulation) {
                            (None, _) => *current,
                            (Some(control), Modulation::Volume { depth }) => {
                                let factor = synth::volume_factor(control[index], depth.next());
                                current.map(|level| level * factor)
                            }
                            (Some(control), Modulation::Balance { pan, depth }) => {
                                balance(pan.next() + control[index] * depth.next())
                            }
                        };
                        *a *= left;
                        *b *= right;
                    }
                }
                Operation::Fade {
                    fade_in,
                    fade_out,
                    length,
                } => {
                    for ((a, b), time) in frames {
                        let Ok(time) = u64::try_from(time) else {
                            continue;
                        };
                        let level = fade_level(*fade_in, *fade_out, *length, time);
                        *a *= level;
                        *b *= level;
                    }
                }
                Operation::Trim { length } => {
                    for ((a, b), time) in frames {
                        if u64::try_from(time).map_or(true, |time| time >= *length) {
                            *a = 0.0;
                            *b = 0.0;
                        }
                    }
                }
                // Effects and joins are handled above.
                Operation::Source { clip: None, .. }
                | Operation::Sum
                | Operation::Join(_)
                | Operation::Effect { .. }
                | Operation::Generator(_) => {}
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Connection, Node, Port, Waveshape};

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
                    disabled: false,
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
            ..Graph::default()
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
                NodeKind::Gain {
                    db: -20.0,
                    depth: 1.0,
                },
                NodeKind::Mixer { inputs: 2 },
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
            &[file(), NodeKind::Mixer { inputs: 2 }, NodeKind::Output],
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
                &[file(), NodeKind::Gain { db, depth: 1.0 }, NodeKind::Output],
                &[(0, 1, 0), (1, 2, 0)],
            );
            Plan::new(&graph, &clips, RATE).unwrap()
        };
        let mut old = plan(0.0);
        render(&mut old, 0);
        let mut new = plan(-60.0);
        new.take_over(&mut old);
        let (mut left, mut right) = (vec![0.0; 1024], vec![0.0; 1024]);
        new.render(8, &mut left, &mut right);
        assert!(left[0] > 0.99, "starts where the old plan was");
        assert!((left[1023] - 0.001).abs() < 1e-5, "reaches the new level");
    }

    #[test]
    fn inverts_the_chosen_sides() {
        let clips = HashMap::from([(0, constant(0.5, 8))]);
        for (left, right) in [(true, true), (true, false), (false, true), (false, false)] {
            let graph = graph(
                &[file(), NodeKind::Invert { left, right }, NodeKind::Output],
                &[(0, 1, 0), (1, 2, 0)],
            );
            let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
            assert_eq!(plan.frames(), 8);
            let side = |inverted| vec![if inverted { -0.5 } else { 0.5 }; 8];
            assert_eq!(render(&mut plan, 0), (side(left), side(right)));
        }
    }

    #[test]
    fn a_sound_and_its_inverse_cancel_out() {
        let invert = NodeKind::Invert {
            left: true,
            right: true,
        };
        let graph = graph(
            &[
                file(),
                invert,
                NodeKind::Mixer { inputs: 2 },
                NodeKind::Output,
            ],
            &[(0, 1, 0), (0, 2, 0), (1, 2, 1), (2, 3, 0)],
        );
        let clips = HashMap::from([(0, counting(1, 8))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(render(&mut plan, 0), (vec![0.0; 8], vec![0.0; 8]));
    }

    #[test]
    fn a_splitter_changes_nothing() {
        let clips = HashMap::from([(0, counting(1, 10))]);
        let nodes = [
            file(),
            trim(2, 1),
            NodeKind::Gain {
                db: -6.0,
                depth: 1.0,
            },
            CONCAT,
            NodeKind::Output,
        ];
        let after = [(1, 3, 0), (2, 3, 1), (3, 4, 0)];
        let direct = graph(&nodes, &[&[(0, 1, 0), (0, 2, 0)], &after[..]].concat());
        let split = graph(
            &[&nodes[..], &[NodeKind::Splitter]].concat(),
            &[&[(0, 5, 0), (5, 1, 0), (5, 2, 0)], &after[..]].concat(),
        );
        let [mut direct, mut split] =
            [direct, split].map(|graph| Plan::new(&graph, &clips, RATE).unwrap());
        assert_eq!(split.frames(), 17);
        assert_eq!(direct.frames(), split.frames());
        assert_eq!(whole(&mut direct), whole(&mut split));
    }

    /// A clip whose samples are their own index, to see what is read.
    fn counting(from: usize, frames: usize) -> Arc<AudioBuffer> {
        Arc::new(AudioBuffer {
            sample_rate: RATE,
            channels: vec![(from..from + frames).map(|i| i as f32).collect()],
        })
    }

    /// The duration of `frames` frames, as stored in nodes.
    fn seconds(frames: u32) -> f64 {
        f64::from(frames) / f64::from(RATE)
    }

    /// The whole left side, rendered in blocks of three frames.
    fn whole(plan: &mut Plan) -> Vec<f32> {
        let mut sound = Vec::new();
        let mut position = 0;
        while position < plan.frames() {
            let length = (plan.frames() - position).min(3) as usize;
            let (mut left, mut right) = (vec![0.0; length], vec![0.0; length]);
            plan.render(position, &mut left, &mut right);
            sound.extend(left);
            position += length as u64;
        }
        sound
    }

    fn trim(head: u32, tail: u32) -> NodeKind {
        NodeKind::Trim {
            head: seconds(head),
            tail: seconds(tail),
        }
    }

    const CONCAT: NodeKind = NodeKind::Concat {
        inputs: 2,
        crossfade: 0.0,
    };

    #[test]
    fn trim_removes_both_ends() {
        let graph = graph(
            &[file(), trim(2, 3), NodeKind::Output],
            &[(0, 1, 0), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, counting(0, 10))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [2.0, 3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn trimming_more_than_there_is_leaves_nothing() {
        let graph = graph(
            &[file(), trim(8, 8), NodeKind::Output],
            &[(0, 1, 0), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, counting(0, 10))]);
        assert_eq!(Plan::new(&graph, &clips, RATE).unwrap().frames(), 0);
    }

    #[test]
    fn concatenates_in_input_order() {
        // Wired to the second input first.
        let graph = graph(
            &[file(), file(), CONCAT, NodeKind::Output],
            &[(1, 2, 1), (0, 2, 0), (2, 3, 0)],
        );
        let clips = HashMap::from([(0, counting(10, 4)), (1, counting(20, 2))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [10.0, 11.0, 12.0, 13.0, 20.0, 21.0]);
    }

    #[test]
    fn a_node_can_be_read_at_two_times() {
        // The end of a file, followed by the whole file.
        let graph = graph(
            &[file(), trim(2, 0), CONCAT, NodeKind::Output],
            &[(0, 1, 0), (1, 2, 0), (0, 2, 1), (2, 3, 0)],
        );
        let clips = HashMap::from([(0, counting(1, 4))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [3.0, 4.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn trims_a_concatenation_across_the_join() {
        let graph = graph(
            &[file(), file(), CONCAT, trim(2, 1), NodeKind::Output],
            &[(0, 2, 0), (1, 2, 1), (2, 3, 0), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, counting(10, 3)), (1, counting(20, 3))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [12.0, 20.0, 21.0]);
    }

    fn offset(before: u32, after: u32) -> NodeKind {
        NodeKind::Offset {
            before: seconds(before),
            after: seconds(after),
        }
    }

    #[test]
    fn offset_adds_silence_around() {
        let graph = graph(
            &[file(), offset(2, 3), NodeKind::Output],
            &[(0, 1, 0), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, counting(1, 2))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0]);
        // Without a sound, there is nothing to move.
        let mut plan = Plan::new(&graph, &HashMap::new(), RATE).unwrap();
        assert!(whole(&mut plan).is_empty());
    }

    #[test]
    fn offset_delays_a_sound_in_a_mix() {
        let graph = graph(
            &[
                file(),
                file(),
                offset(2, 0),
                NodeKind::Mixer { inputs: 2 },
                NodeKind::Output,
            ],
            &[(0, 3, 0), (1, 2, 0), (2, 3, 1), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, counting(1, 3)), (1, counting(10, 2))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [1.0, 2.0, 13.0, 11.0]);
    }

    #[test]
    fn offset_spaces_a_concatenation() {
        let graph = graph(
            &[file(), offset(1, 2), file(), CONCAT, NodeKind::Output],
            &[(0, 1, 0), (1, 3, 0), (2, 3, 1), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, counting(1, 2)), (2, counting(10, 2))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [0.0, 1.0, 2.0, 0.0, 0.0, 10.0, 11.0]);
    }

    /// `counting(1, 3)` through a loop.
    fn looped(length: LoopLength, times: u32, frames: u32) -> Plan {
        let repeat = NodeKind::Loop {
            length,
            times,
            seconds: seconds(frames),
            crossfade: 0.0,
        };
        let graph = graph(&[file(), repeat, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
        // What feeds a node rendered ahead is its clip.
        let clips = HashMap::from([(1, counting(1, 3))]);
        Plan::new(&graph, &clips, RATE).unwrap()
    }

    #[test]
    fn loops_a_number_of_times_or_for_a_duration() {
        let mut plan = looped(LoopLength::Times, 2, 99);
        assert_eq!(whole(&mut plan), [1.0, 2.0, 3.0, 1.0, 2.0, 3.0]);
        let mut plan = looped(LoopLength::Seconds, 99, 5);
        assert_eq!(whole(&mut plan), [1.0, 2.0, 3.0, 1.0, 2.0]);
        // Shorter than the sound itself.
        let mut plan = looped(LoopLength::Seconds, 99, 2);
        assert_eq!(whole(&mut plan), [1.0, 2.0]);
    }

    #[test]
    fn many_loops_are_one_step_and_can_be_entered_anywhere() {
        let mut plan = looped(LoopLength::Times, 1000, 0);
        assert_eq!(plan.frames(), 3000);
        assert_eq!(plan.steps.len(), 2);
        let expected = [3.0, 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(render(&mut plan, 2996).0, expected);
    }

    /// The levels of a crossfade of `fade` frames, down then up.
    fn levels(fade: u64) -> Vec<[f32; 2]> {
        (0..fade).map(|frame| crossfade(frame, fade)).collect()
    }

    fn assert_close(found: &[f32], expected: &[f32]) {
        assert_eq!(found.len(), expected.len());
        let mut pairs = found.iter().zip(expected);
        assert!(
            pairs.all(|(a, b)| (a - b).abs() < 1e-5),
            "{found:?} for {expected:?}"
        );
    }

    fn concat(inputs: usize, crossfade: u32) -> NodeKind {
        NodeKind::Concat {
            inputs,
            crossfade: seconds(crossfade),
        }
    }

    #[test]
    fn a_concatenation_can_overlap_its_sounds() {
        let fade = levels(2);
        for [down, up] in &fade {
            assert!((down * down + up * up - 1.0).abs() < 1e-6);
        }
        assert!(fade[0][0] > fade[0][1] && fade[1][0] < fade[1][1]);
        // An input that is not wired and an empty one do not count.
        let graph = graph(
            &[file(), file(), file(), concat(4, 2), NodeKind::Output],
            &[(0, 3, 0), (1, 3, 1), (2, 3, 3), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, counting(10, 5)), (2, counting(20, 4))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        let both = |at: usize, a: f32, b: f32| a * fade[at][0] + b * fade[at][1];
        let expected = [
            10.0,
            11.0,
            12.0,
            both(0, 13.0, 20.0),
            both(1, 14.0, 21.0),
            22.0,
            23.0,
        ];
        assert_close(&whole(&mut plan), &expected);
    }

    #[test]
    fn a_crossfade_takes_half_of_the_shortest_at_most() {
        let graph = graph(
            &[file(), file(), file(), concat(3, 1000), NodeKind::Output],
            &[(0, 3, 0), (1, 3, 1), (2, 3, 2), (3, 4, 0)],
        );
        let clips = HashMap::from([
            (0, counting(1, 100)),
            (1, counting(1, 7)),
            (2, counting(1, 1)),
        ]);
        let plan = Plan::new(&graph, &clips, RATE).unwrap();
        // 3 frames shared with the middle one, which shares none with the last.
        assert_eq!(plan.frames(), 100 + 7 + 1 - 3);
    }

    #[test]
    fn a_loop_can_overlap_its_end_and_its_start() {
        let clips = HashMap::from([(1, counting(1, 6))]);
        let looped = |length, times, frames, crossfade| {
            let repeat = NodeKind::Loop {
                length,
                times,
                seconds: seconds(frames),
                crossfade: seconds(crossfade),
            };
            let graph = graph(&[file(), repeat, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
            Plan::new(&graph, &clips, RATE).unwrap()
        };
        let fade = levels(2);
        let join = [0, 1].map(|at| {
            let [down, up] = fade[at];
            (5 + at) as f32 * down + (1 + at) as f32 * up
        });
        let [a, b] = join;
        // The last time ends as the sound does.
        let expected = [1.0, 2.0, 3.0, 4.0, a, b, 3.0, 4.0, a, b, 3.0, 4.0, 5.0, 6.0];
        let mut plan = looped(LoopLength::Times, 3, 0, 2);
        assert_close(&whole(&mut plan), &expected);
        // From anywhere.
        let found = render(&mut plan, 9).0;
        assert_close(&found, &[&expected[9..], &[0.0; 3][..]].concat());
        let mut plan = looped(LoopLength::Seconds, 0, 9, 2);
        assert_close(&whole(&mut plan), &expected[..9]);
        // Once: nothing to join. And half of the sound at most.
        let mut plan = looped(LoopLength::Times, 1, 0, 2);
        assert_eq!(whole(&mut plan), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(looped(LoopLength::Times, 2, 0, 50).frames(), 9);

        // Changing it goes on without a jump only where both sound the same.
        let (short, long) = (
            looped(LoopLength::Times, 3, 0, 1),
            looped(LoopLength::Times, 3, 0, 2),
        );
        assert!(long.continues(&short, 3));
        assert!(!long.continues(&short, 4));
        let more = looped(LoopLength::Times, 5, 0, 2);
        assert!(more.continues(&long, 11));
        assert!(!more.continues(&long, 12));
    }

    #[test]
    fn changing_a_crossfade_goes_on_away_from_it() {
        let clips = HashMap::from([(0, counting(1, 40)), (1, counting(1, 40))]);
        let plan = |crossfade| {
            let graph = graph(
                &[file(), file(), concat(2, crossfade), NodeKind::Output],
                &[(0, 2, 0), (1, 2, 1), (2, 3, 0)],
            );
            Plan::new(&graph, &clips, RATE).unwrap()
        };
        // The second sound moved, which the transport hides by a fade.
        assert!(!plan(10).continues(&plan(4), 5));
        assert!(plan(10).continues(&plan(10), 35));
    }

    #[test]
    fn a_joined_loop_does_not_click() {
        // A tone cut anywhere in its wave.
        let tone: Vec<f32> = (0..10_010).map(|i| (i as f32 * 0.05).sin()).collect();
        let step = |crossfade| {
            let repeat = NodeKind::Loop {
                length: LoopLength::Times,
                times: 3,
                seconds: 0.0,
                crossfade,
            };
            let graph = graph(&[file(), repeat, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
            let clip = AudioBuffer {
                sample_rate: RATE,
                channels: vec![tone.clone()],
            };
            let clips = HashMap::from([(1, Arc::new(clip))]);
            let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
            let sound = plan.render_all(RATE, u64::MAX).unwrap().channels.remove(0);
            let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
            steps.fold(0.0, f32::max)
        };
        assert!(step(0.0) > 0.3, "{}", step(0.0));
        // Hardly more than the tone itself.
        assert!(step(0.01) < 0.08, "{}", step(0.01));
    }

    /// A mono clip through `limiters` limiters at -6 dB, releasing in 20 ms.
    fn limited(samples: &[f32], limiters: u32, true_peak: bool) -> Plan {
        let mut kinds = vec![file()];
        let limiter = NodeKind::Limiter {
            ceiling: -6.0,
            release: 20.0,
            true_peak,
        };
        kinds.extend((0..limiters).map(|_| limiter.clone()));
        kinds.push(NodeKind::Output);
        let wires: Vec<_> = (0..=limiters).map(|id| (id, id + 1, 0)).collect();
        let clip = AudioBuffer {
            sample_rate: RATE,
            channels: vec![samples.to_vec()],
        };
        let clips = HashMap::from([(0, Arc::new(clip))]);
        Plan::new(&graph(&kinds, &wires), &clips, RATE).unwrap()
    }

    /// Repeatable noise between -`level` and `level`.
    fn noise(level: f32, frames: usize) -> Vec<f32> {
        let mut seed = 1u32;
        let next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) as f32 / (1 << 23) as f32 - 1.0) * level
        };
        std::iter::repeat_with(next).take(frames).collect()
    }

    #[test]
    fn a_limiter_leaves_what_is_under_its_ceiling() {
        // Noise goes much higher between its samples.
        for (level, true_peak) in [(0.5, false), (0.15, true)] {
            let sound = noise(level, 5000);
            for limiters in 1..=3 {
                // From the first sample to the last, at the same time.
                let limited = whole(&mut limited(&sound, limiters, true_peak));
                assert!(limited == sound, "{limiters}, {true_peak}");
            }
        }
    }

    #[test]
    fn a_limiter_holds_its_ceiling() {
        let ceiling = 10f32.powf(-6.0 / 20.0);
        let mut sound = noise(8.0, 5000);
        // Quiet, then peaks at the very start and end and across blocks.
        sound.extend(vec![0.01; 15_000]);
        for at in [0, 6000, 7167, 7168, 19_999] {
            sound[at] = -20.0;
        }
        for (limiters, true_peak) in [(1, false), (2, false), (1, true), (2, true)] {
            let limited = whole(&mut limited(&sound, limiters, true_peak));
            assert_eq!(limited.len(), sound.len());
            for (at, (out, before)) in limited.iter().zip(&sound).enumerate() {
                assert!(out.abs() <= ceiling, "{at}: {out}");
                // Turned down, neither moved nor turned over.
                assert!(out * before >= 0.0 && out.abs() <= before.abs(), "{at}");
            }
            for at in [0, 6000, 19_999] {
                assert!(limited[at] < -0.95 * ceiling, "{at}: {}", limited[at]);
            }
            // Long after a peak, the sound is as it was.
            assert_eq!(limited[19_500], 0.01);
        }
    }

    #[test]
    fn a_limiter_can_be_entered_anywhere() {
        // Under the ceiling but for the peak, between samples too.
        for (level, true_peak) in [(0.4, false), (0.15, true)] {
            let mut sound = noise(level, 20_000);
            sound[9_004] = 3.0;
            let expected = whole(&mut limited(&sound, 2, true_peak));
            let mut plan = limited(&sound, 2, true_peak);
            for start in [9_000usize, 12, 15_000] {
                let (left, _) = render(&mut plan, start as u64);
                for (at, sample) in left.iter().enumerate() {
                    let expected = expected[start + at];
                    assert!(
                        (sample - expected).abs() < 1e-3,
                        "{start} + {at}, {true_peak}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_gate_keeps_the_start_of_words_and_the_time() {
        let gate = NodeKind::Gate {
            threshold: -40.0,
            reduction: 20.0,
            attack: 2.0,
            hold: 50.0,
            release: 20.0,
        };
        let graph = graph(&[file(), gate, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
        // Breath, a word, breath.
        let mut sound = noise(0.002, 30_000);
        sound[10_000..15_000].copy_from_slice(&noise(0.5, 5_000));
        let clip = AudioBuffer {
            sample_rate: RATE,
            channels: vec![sound.clone()],
        };
        let clips = HashMap::from([(0, Arc::new(clip))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        let gated = whole(&mut plan);
        assert_eq!(gated.len(), sound.len());
        // The word is whole, from its first sample.
        assert_eq!(gated[10_000..15_000], sound[10_000..15_000]);
        for at in (0..9_000).chain(20_000..30_000) {
            assert!((gated[at] - 0.1 * sound[at]).abs() < 1e-6, "{at}");
        }
        // Playback can start on the word.
        assert_eq!(render(&mut plan, 10_000).0, sound[10_000..10_008]);
    }

    #[test]
    fn a_voice_on_either_side_ducks_the_music_before_it_starts() {
        let duck = NodeKind::Duck {
            threshold: -40.0,
            reduction: 20.0,
            attack: 50.0,
            hold: 100.0,
            release: 50.0,
        };
        let graph = graph(
            &[file(), file(), duck, NodeKind::Output],
            &[(0, 2, 0), (1, 2, 1), (2, 3, 0)],
        );
        let mut voice = vec![0.0; 60_000];
        voice[20_000..30_000].fill(0.5);
        for right in [false, true] {
            let mut channels = vec![vec![0.0; 60_000]; 2];
            channels[usize::from(right)] = voice.clone();
            let voice = Arc::new(AudioBuffer {
                sample_rate: RATE,
                channels,
            });
            let clips = HashMap::from([(0, constant(0.5, 50_000)), (1, voice)]);
            let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
            // As long as the music, without the voice.
            assert_eq!(plan.frames(), 50_000);
            let music = whole(&mut plan);
            let near = |at: usize, level: f32| {
                assert!((music[at] - level).abs() < 1e-3, "{at}: {}", music[at]);
            };
            assert_eq!(music[17_500], 0.5);
            // Half of the way, in dB.
            near(18_800, 0.5 * 10f32.powf(-0.5));
            near(20_000, 0.05);
            near(34_700, 0.05);
            assert_eq!(music[37_300], 0.5);
            // Playback can start in the middle of the voice.
            for (at, sample) in render(&mut plan, 25_000).0.iter().enumerate() {
                assert!((sample - 0.05).abs() < 1e-3, "{at}: {sample}");
            }
        }
    }

    #[test]
    fn music_is_left_alone_without_a_voice() {
        let duck = NodeKind::Duck {
            threshold: -40.0,
            reduction: 20.0,
            attack: 50.0,
            hold: 100.0,
            release: 50.0,
        };
        let graph = graph(&[file(), duck, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
        let clips = HashMap::from([(0, constant(0.5, 9_000))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), vec![0.5; 9_000]);
    }

    #[test]
    fn fades_from_and_to_silence() {
        let fade = NodeKind::Fade {
            fade_in: seconds(4),
            fade_out: seconds(2),
        };
        let graph = graph(&[file(), fade, NodeKind::Output], &[(0, 1, 0), (1, 2, 0)]);
        let clips = HashMap::from([(0, constant(1.0, 8))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 0.5, 0.0]);
    }

    #[test]
    fn pan_lowers_the_far_side() {
        let sides = |pan| {
            let graph = graph(
                &[file(), NodeKind::Pan { pan, depth: 1.0 }, NodeKind::Output],
                &[(0, 1, 0), (1, 2, 0)],
            );
            let clips = HashMap::from([(0, constant(0.5, 8))]);
            let (left, right) = render(&mut Plan::new(&graph, &clips, RATE).unwrap(), 0);
            (left[0], right[0])
        };
        assert_eq!(sides(0.0), (0.5, 0.5));
        assert_eq!(sides(-1.0), (0.5, 0.0));
        assert_eq!(sides(0.5), (0.25, 0.5));
    }

    #[test]
    fn a_mixer_takes_more_than_two_inputs() {
        let graph = graph(
            &[file(), NodeKind::Mixer { inputs: 3 }, NodeKind::Output],
            &[(0, 1, 0), (0, 1, 1), (0, 1, 2), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, constant(0.25, 8))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(render(&mut plan, 0).0, vec![0.75; 8]);
    }

    #[test]
    fn probes_what_comes_out_of_a_node() {
        let graph = graph(
            &[file(), trim(2, 0), NodeKind::Waveform],
            &[(0, 1, 0), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, counting(0, 5))]);
        // Nothing reaches an output.
        assert_eq!(Plan::new(&graph, &clips, RATE).unwrap().frames(), 0);
        let mut probe = Plan::probe(&graph.upstream(2), &clips, RATE, 2).unwrap();
        let sound = probe.render_all(RATE, 100).unwrap();
        assert_eq!(sound.channels[0], [2.0, 3.0, 4.0]);
        assert!(probe.render_all(RATE, 2).is_none());
        assert_eq!(
            probe.render_part(RATE, 1, 3, &Stop::default()).channels[0],
            [3.0, 4.0]
        );
        assert_eq!(graph.upstream(1).nodes.len(), 2);
        assert_eq!(graph.upstream(1).connections.len(), 1);
    }

    fn delay(time: u32) -> NodeKind {
        NodeKind::Delay {
            time: seconds(time) as f32,
            feedback: 0.0,
            mix: 0.5,
        }
    }

    #[test]
    fn echoes_outlast_their_source_without_leaking_further() {
        let graph = graph(
            &[file(), delay(4), file(), CONCAT, NodeKind::Output],
            &[(0, 1, 0), (1, 3, 0), (2, 3, 1), (3, 4, 0)],
        );
        let clips = HashMap::from([(0, constant(1.0, 2)), (2, constant(0.25, 2))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        // The source, its tail of one echo, then the second file.
        let sound = whole(&mut plan);
        assert_eq!(sound, [0.5, 0.5, 0.0, 0.0, 0.5, 0.5, 0.25, 0.25]);
    }

    #[test]
    fn effects_keep_their_memory_until_a_jump() {
        let graph = graph(
            &[file(), delay(16), NodeKind::Output],
            &[(0, 1, 0), (1, 2, 0)],
        );
        let clips = HashMap::from([(0, constant(1.0, 8))]);
        let plan = || Plan::new(&graph, &clips, RATE).unwrap();
        let mut old = plan();
        render(&mut old, 0);
        render(&mut old, 8);
        // A new plan, as when a setting changes while playing.
        let mut new = plan();
        new.take_over(&mut old);
        assert_eq!(render(&mut new, 16).0, vec![0.5; 8]);
        // Jumping back forgets the echo.
        assert_eq!(render(&mut new, 0).0, vec![0.5; 8]);
        assert_eq!(render(&mut plan(), 16).0, vec![0.0; 8]);
    }

    fn oscillator(frames: u32) -> NodeKind {
        NodeKind::Oscillator {
            wave: Waveshape::Square,
            frequency: 1.0,
            level: 0.0,
            duration: seconds(frames),
            pitch: 1.0,
            depth: 1.0,
        }
    }

    /// Rises over four frames, then stays at its top.
    fn envelope() -> NodeKind {
        NodeKind::Envelope {
            attack: seconds(4) as f32,
            decay: 0.0,
            sustain: 1.0,
            hold: 1.0,
            release: 0.0,
        }
    }

    #[test]
    fn an_oscillator_sounds_without_any_file() {
        let graph = graph(&[oscillator(6), NodeKind::Output], &[(0, 1, 0)]);
        let mut plan = Plan::new(&graph, &HashMap::new(), RATE).unwrap();
        assert_eq!(plan.frames(), 6);
        let sound = whole(&mut plan);
        assert!(
            sound[1..].iter().all(|&s| (s - 1.0).abs() < 1e-3),
            "{sound:?}"
        );
    }

    #[test]
    fn a_control_drives_a_volume_without_lengthening() {
        let gain = NodeKind::Gain {
            db: 0.0,
            depth: 1.0,
        };
        let graph = graph(
            &[file(), envelope(), gain, NodeKind::Output],
            &[(0, 2, 0), (1, 2, 1), (2, 3, 0)],
        );
        let clips = HashMap::from([(0, constant(1.0, 6))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [0.0, 0.25, 0.5, 0.75, 1.0, 1.0]);
    }

    #[test]
    fn a_control_alone_makes_no_sound() {
        let graph = graph(
            &[envelope(), oscillator(0), NodeKind::Output],
            &[(0, 1, 1), (1, 2, 0)],
        );
        assert_eq!(
            Plan::new(&graph, &HashMap::new(), RATE).unwrap().frames(),
            0
        );
    }

    #[test]
    fn a_video_plays_the_sound_between_its_cursors() {
        let video = NodeKind::Video {
            path: String::new(),
            start: seconds(2),
            end: Some(seconds(5)),
        };
        let mut graph = graph(&[video, NodeKind::Output], &[(0, 1, 0)]);
        // The sound is the second output.
        graph.connections[0].from.port = 1;
        let ramp = (0..8).map(|i| i as f32).collect();
        let clip = AudioBuffer {
            sample_rate: RATE,
            channels: vec![ramp],
        };
        let clips = HashMap::from([(0, Arc::new(clip))]);
        let mut plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut plan), [2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_video_output_sets_the_length_and_is_what_is_heard() {
        let video = NodeKind::Video {
            path: String::new(),
            start: 0.0,
            end: Some(seconds(4)),
        };
        let mut graph = graph(
            &[
                video,
                file(),
                NodeKind::VideoOutput,
                file(),
                NodeKind::Output,
            ],
            &[(0, 2, 0), (1, 2, 1), (3, 4, 0)],
        );
        let clips = HashMap::from([
            (0, constant(1.0, 8)),
            // Longer than the pictures, and shorter.
            (1, constant(0.5, 9)),
            (3, constant(0.25, 2)),
        ]);
        let heard = |graph: &Graph| whole(&mut Plan::new(graph, &clips, RATE).unwrap());
        assert_eq!(heard(&graph), [0.5; 4]);
        // The audio file keeps to the outputs.
        let mut exported = Plan::audio(&graph, &clips, RATE).unwrap();
        assert_eq!(whole(&mut exported), [0.25; 2]);
        // A shorter sound, then silence.
        graph.connections[1].from.node = 3;
        assert_eq!(heard(&graph), [0.25, 0.25, 0.0, 0.0]);
        // No sound at all, the video is still as long.
        graph.connections.remove(1);
        assert_eq!(heard(&graph), [0.0; 4]);
        // Without pictures, the outputs are heard.
        graph.connections.remove(0);
        assert_eq!(heard(&graph), [0.25; 2]);
    }

    #[test]
    fn refuses_graphs_that_explode() {
        // Each concatenation reads the previous one twice.
        let mut kinds = vec![file()];
        let mut wires = Vec::new();
        for id in 1..=20 {
            kinds.push(CONCAT);
            wires.extend([(id - 1, id, 0), (id - 1, id, 1)]);
        }
        kinds.push(NodeKind::Output);
        wires.push((20, 21, 0));
        let graph = graph(&kinds, &wires);
        let clips = HashMap::from([(0, constant(0.5, 8))]);
        assert!(matches!(
            Plan::new(&graph, &clips, RATE),
            Err(GraphError::TooComplex)
        ));
    }
}
