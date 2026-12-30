//! The nodes that cannot work as the sound goes: what feeds them is rendered,
//! transformed whole, and then read like a file.

use std::{collections::HashMap, sync::Arc};

use ffmpeg_next::{ChannelLayout, frame, software::resampling};
use ns_core::{
    AudioBuffer, DenoiseMode, Graph, NodeKind, Plan, Stop,
    analysis::Normalization,
    denoise::{Print, reduce},
    normalize::normalize,
};
use rubberband::{Options, Stretcher};

use crate::{
    MAX_SAMPLES, MediaError, PLANAR_F32, denoise,
    memory::{self, INPUT},
};

/// Samples given to Rubber Band at once.
const BLOCK: usize = 4096;

/// Computes every node rendered ahead, adding its result to `clips`, which
/// holds the decoded files.
pub fn prepare(
    graph: &Graph,
    clips: &mut HashMap<u32, Arc<AudioBuffer>>,
    sample_rate: u32,
) -> Result<(), MediaError> {
    for node in graph.rendered_ahead() {
        let rendered = render_ahead(graph, node, clips, sample_rate, &Stop::default())?;
        clips.insert(node, Arc::new(rendered.audio));
    }
    Ok(())
}

/// The result of a node.
pub struct Rendered {
    pub audio: AudioBuffer,
    /// What was done to it, if the node normalizes.
    pub normalization: Option<Normalization>,
}

/// The result of node `id`. `clips` holds the decoded files and the results of
/// the nodes rendered ahead that come before it. Given up with
/// [`MediaError::Cancelled`] once `stop` is asked.
pub fn render_ahead(
    graph: &Graph,
    id: u32,
    clips: &HashMap<u32, Arc<AudioBuffer>>,
    sample_rate: u32,
    stop: &Stop,
) -> Result<Rendered, MediaError> {
    let kind = graph
        .nodes
        .iter()
        .find(|node| node.id == id)
        .map(|node| &node.kind)
        .ok_or(ns_core::GraphError::UnknownNode(id))?;
    let mut input = match graph.connections.iter().find(|wire| wire.to.node == id) {
        Some(wire) => {
            let mut plan = Plan::probe(graph, clips, sample_rate, wire.from.node)?;
            memory::whole(&mut plan, sample_rate, stop)?
        }
        // Nothing comes out of nothing.
        None => AudioBuffer {
            sample_rate,
            channels: vec![Vec::new(), Vec::new()],
        },
    };
    let mut applied = None;
    let audio = match *kind {
        NodeKind::Pitch {
            semitones,
            cents,
            formants,
        } => {
            let semitones = semitones.clamp(-24.0, 24.0) + cents.clamp(-100.0, 100.0) / 100.0;
            let scale = 2f64.powf(f64::from(semitones) / 12.0);
            stretch(input, 1.0, scale, formants, stop)?
        }
        NodeKind::Speed { speed } => resample(input, f64::from(speed.clamp(0.25, 4.0)), stop)?,
        NodeKind::Tempo { tempo } => {
            let time = 1.0 / f64::from(tempo.clamp(0.5, 2.0));
            stretch(input, time, 1.0, false, stop)?
        }
        NodeKind::Reverse => {
            for channel in &mut input.channels {
                channel.reverse();
            }
            input
        }
        NodeKind::Normalize {
            measure,
            peak,
            lufs,
            ceiling,
        } => {
            applied = Some(normalize(&mut input, measure, peak, lufs, ceiling, stop));
            input
        }
        NodeKind::Denoise {
            mode: DenoiseMode::Voice,
            strength,
            ..
        } => denoise::voice(input, strength, stop)?,
        NodeKind::Denoise {
            mode: DenoiseMode::Print,
            reduction,
            sensitivity,
            from,
            to,
            ..
        } => {
            let print = Print {
                from,
                to,
                reduction,
                sensitivity,
            };
            reduce(&mut input, print, stop);
            input
        }
        // The engine repeats it: once is enough in memory.
        NodeKind::Loop { .. } => input,
        _ => input,
    };
    // Some of these leave their sound half done.
    if stop.asked() {
        return Err(MediaError::Cancelled);
    }
    Ok(Rendered {
        audio,
        normalization: applied,
    })
}

/// Tells how far the computation of a node is, its input being there.
pub(crate) fn tell(stop: &Stop, at: usize, frames: usize) {
    stop.reached(INPUT + (1.0 - INPUT) * (at as f64 / frames as f64) as f32);
}

/// Plays `audio` `speed` times as fast, pitch included: its samples are read
/// as if recorded at another rate, then converted back.
pub(crate) fn resample(
    audio: AudioBuffer,
    speed: f64,
    stop: &Stop,
) -> Result<AudioBuffer, MediaError> {
    let frames = audio.frames();
    if frames == 0 || speed == 1.0 {
        return Ok(audio);
    }
    let length = (frames as f64 / speed).round() as usize;
    let channels = audio.channels.len();
    if length.saturating_mul(channels) > MAX_SAMPLES {
        return Err(MediaError::TooLong);
    }
    memory::room(length.saturating_mul(channels))?;
    ffmpeg_next::init()?;
    let rate = audio.sample_rate;
    let read_at = (f64::from(rate) * speed).round() as u32;
    let layout = ChannelLayout::default(channels as i32);
    let mut resampler =
        resampling::Context::get(PLANAR_F32, layout, read_at, PLANAR_F32, layout, rate)?;
    let mut output: Vec<Vec<f32>> = vec![Vec::with_capacity(length); channels];
    let mut append = |converted: &frame::Audio| {
        for (index, samples) in output.iter_mut().enumerate() {
            samples.extend_from_slice(&converted.plane::<f32>(index)[..converted.samples()]);
        }
    };
    for from in (0..frames).step_by(BLOCK) {
        if stop.asked() {
            return Err(MediaError::Cancelled);
        }
        tell(stop, from, frames);
        let count = BLOCK.min(frames - from);
        let mut block = frame::Audio::new(PLANAR_F32, count, layout);
        block.set_rate(read_at);
        for (index, channel) in audio.channels.iter().enumerate() {
            block
                .plane_mut::<f32>(index)
                .copy_from_slice(&channel[from..from + count]);
        }
        let pending = resampler.delay().map_or(0, |delay| delay.output.max(0));
        let capacity = (count as f64 / speed).ceil() as usize + pending as usize + 32;
        let mut converted = frame::Audio::new(PLANAR_F32, capacity, layout);
        resampler.run(&block, &mut converted)?;
        append(&converted);
    }
    // What the resampler still holds.
    loop {
        let mut converted = frame::Audio::new(PLANAR_F32, BLOCK, layout);
        resampler.flush(&mut converted)?;
        if converted.samples() == 0 {
            break;
        }
        append(&converted);
    }
    for samples in &mut output {
        samples.resize(length, 0.0);
    }
    Ok(AudioBuffer {
        sample_rate: rate,
        channels: output,
    })
}

/// Makes `audio` `time` times as long, with its frequencies multiplied by
/// `pitch`.
fn stretch(
    audio: AudioBuffer,
    time: f64,
    pitch: f64,
    formants: bool,
    stop: &Stop,
) -> Result<AudioBuffer, MediaError> {
    let frames = audio.frames();
    if frames == 0 || (time == 1.0 && pitch == 1.0) {
        return Ok(audio);
    }
    let length = (frames as f64 * time).round() as usize;
    if length.saturating_mul(audio.channels.len()) > MAX_SAMPLES {
        return Err(MediaError::TooLong);
    }
    memory::room(length.saturating_mul(audio.channels.len()))?;
    let mut options = Options::PROCESS_OFFLINE
        | Options::ENGINE_FINER
        | Options::CHANNELS_TOGETHER
        | Options::PITCH_HIGH_QUALITY;
    if formants {
        options |= Options::FORMANT_PRESERVED;
    }
    // A mono source fills both sides alike: one is enough, twice as fast.
    let alike = audio.channels.windows(2).all(|pair| pair[0] == pair[1]);
    let input = &audio.channels[..if alike { 1 } else { audio.channels.len() }];
    let channels = input.len();
    let mut stretcher = Stretcher::new(audio.sample_rate, channels as u32, options, time, pitch);
    stretcher.set_expected_input_duraction(u32::try_from(frames).map_err(|_| MediaError::TooLong)?);
    stretcher.set_max_process_size(BLOCK as u32);

    let block = |from: usize| -> Vec<&[f32]> {
        let to = (from + BLOCK).min(frames);
        input.iter().map(|c| &c[from..to]).collect()
    };
    // Offline, the whole sound is looked at first, then processed.
    for from in (0..frames).step_by(BLOCK) {
        if stop.asked() {
            return Err(MediaError::Cancelled);
        }
        tell(stop, from / 5, frames);
        stretcher.study(&block(from), from + BLOCK >= frames);
    }
    let mut output = vec![Vec::with_capacity(length); channels];
    let mut buffers = vec![vec![0.0; BLOCK]; channels];
    for from in (0..frames).step_by(BLOCK) {
        if stop.asked() {
            return Err(MediaError::Cancelled);
        }
        tell(stop, frames / 5 + from / 5 * 4, frames);
        stretcher.process(&block(from), from + BLOCK >= frames);
        // No more than what is ready, else Rubber Band complains.
        while let Some(ready) = stretcher.available().filter(|&ready| ready > 0) {
            let wanted = (ready as usize).min(BLOCK);
            let mut slices: Vec<&mut [f32]> =
                buffers.iter_mut().map(|b| &mut b[..wanted]).collect();
            let got = stretcher.retrieve(&mut slices) as usize;
            if got == 0 {
                break;
            }
            for (samples, buffer) in output.iter_mut().zip(&buffers) {
                samples.extend_from_slice(&buffer[..got]);
            }
        }
    }
    // Exactly the expected length, whatever the rounding inside.
    for samples in &mut output {
        samples.resize(length, 0.0);
    }
    if alike {
        output = vec![output.swap_remove(0); audio.channels.len()];
    }
    Ok(AudioBuffer {
        sample_rate: audio.sample_rate,
        channels: output,
    })
}

#[cfg(test)]
mod tests {
    use ns_core::{Connection, LoopLength, Measure, Node, Port, Waveshape};

    use super::*;

    const RATE: u32 = 48_000;

    fn pitch(semitones: f32) -> NodeKind {
        NodeKind::Pitch {
            semitones,
            cents: 0.0,
            formants: false,
        }
    }

    /// A 440 Hz tone of two seconds through these nodes, one after the other.
    fn chain(kinds: &[NodeKind]) -> Graph {
        let tone = NodeKind::Oscillator {
            wave: Waveshape::Sine,
            frequency: 440.0,
            level: -6.0,
            duration: 2.0,
            pitch: 0.0,
            depth: 0.0,
        };
        let kinds = [&[tone], kinds].concat();
        let nodes = (0..)
            .zip(&kinds)
            .map(|(id, kind)| Node {
                id,
                kind: kind.clone(),
                pos: [0.0, 0.0],
                disabled: false,
            })
            .collect();
        let connections = (1..kinds.len() as u32)
            .map(|id| Connection {
                from: Port {
                    node: id - 1,
                    port: 0,
                },
                to: Port { node: id, port: 0 },
            })
            .collect();
        Graph {
            nodes,
            connections,
            ..Graph::default()
        }
    }

    /// The frequency of a tone, from its upward zero crossings in the middle.
    fn hertz(audio: &AudioBuffer) -> f64 {
        let samples = &audio.channels[0];
        let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
        let crossings = middle
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count();
        crossings as f64 * f64::from(RATE) / middle.len() as f64
    }

    fn result(graph: &Graph) -> Arc<AudioBuffer> {
        let mut clips = HashMap::new();
        prepare(graph, &mut clips, RATE).expect("computed");
        let last = graph.nodes.last().expect("a node").id;
        clips.remove(&last).expect("a result")
    }

    #[test]
    fn an_octave_doubles_the_frequency_and_keeps_the_duration() {
        for (semitones, expected) in [(12.0, 880.0), (-12.0, 220.0), (0.0, 440.0)] {
            let audio = result(&chain(&[pitch(semitones)]));
            assert_eq!(audio.frames(), 2 * RATE as usize);
            let found = hertz(&audio);
            assert!((found - expected).abs() < 5.0, "{semitones}: {found} Hz");
        }
        let kept = NodeKind::Pitch {
            semitones: 12.0,
            cents: 0.0,
            formants: true,
        };
        assert_eq!(result(&chain(&[kept])).frames(), 2 * RATE as usize);
    }

    #[test]
    fn speed_changes_the_frequency_and_the_duration_together() {
        for speed in [2.0, 0.5, 0.25, 4.0, 1.0] {
            let audio = result(&chain(&[NodeKind::Speed { speed }]));
            let expected = (2.0 * f64::from(RATE) / f64::from(speed)).round() as usize;
            assert_eq!(audio.frames(), expected, "{speed}");
            let found = hertz(&audio);
            let wanted = 440.0 * f64::from(speed);
            assert!(
                (found - wanted).abs() < wanted / 100.0,
                "{speed}: {found} Hz"
            );
        }
    }

    #[test]
    fn tempo_changes_the_duration_and_keeps_the_frequency() {
        for tempo in [2.0, 0.5, 1.25, 1.0] {
            let audio = result(&chain(&[NodeKind::Tempo { tempo }]));
            let expected = (2.0 * f64::from(RATE) / f64::from(tempo)).round() as usize;
            assert_eq!(audio.frames(), expected, "{tempo}");
            let found = hertz(&audio);
            assert!((found - 440.0).abs() < 5.0, "{tempo}: {found} Hz");
        }
    }

    /// What reaches the last node of a graph.
    fn heard(graph: &Graph) -> AudioBuffer {
        let mut clips = HashMap::new();
        prepare(graph, &mut clips, RATE).expect("computed");
        let last = graph.nodes.last().expect("a node").id;
        Plan::probe(graph, &clips, RATE, last)
            .expect("a valid graph")
            .render_all(RATE, u64::MAX)
            .expect("a sound")
    }

    #[test]
    fn reverse_plays_from_the_end_to_the_start() {
        // Cut and moved to one side, to tell the ends and the sides apart.
        let uneven = [
            NodeKind::Trim {
                head: 0.1,
                tail: 0.25,
            },
            NodeKind::Fade {
                fade_in: 1.0,
                fade_out: 0.0,
            },
            NodeKind::Pan {
                pan: 0.5,
                depth: 1.0,
            },
        ];
        let forward = heard(&chain(&uneven));
        assert_ne!(forward.channels[0], forward.channels[1]);
        let mut expected = forward.channels.clone();
        expected.iter_mut().for_each(|channel| channel.reverse());
        assert_ne!(expected, forward.channels);
        let once = [&uneven[..], &[NodeKind::Reverse]].concat();
        assert_eq!(heard(&chain(&once)).channels, expected);
        let twice = [&once[..], &[NodeKind::Reverse]].concat();
        assert_eq!(heard(&chain(&twice)).channels, forward.channels);
    }

    #[test]
    fn a_reversed_sound_can_be_followed_by_another() {
        let mut graph = chain(&[
            NodeKind::Reverse,
            NodeKind::Concat {
                inputs: 2,
                crossfade: 0.0,
            },
        ]);
        // The tone itself after its reverse.
        graph.connections.push(Connection {
            from: Port { node: 0, port: 0 },
            to: Port { node: 2, port: 1 },
        });
        let sound = &heard(&graph).channels[0];
        let (first, second) = sound.split_at(2 * RATE as usize);
        assert_eq!(first.len(), second.len());
        assert!(first.iter().rev().eq(second));
    }

    #[test]
    fn nodes_rendered_ahead_follow_each_other() {
        let graph = chain(&[pitch(7.0), pitch(5.0)]);
        assert_eq!(graph.rendered_ahead(), [1, 2]);
        let found = hertz(&result(&graph));
        assert!((found - 880.0).abs() < 10.0, "{found} Hz");
    }

    fn twice() -> NodeKind {
        NodeKind::Loop {
            length: LoopLength::Times,
            times: 2,
            seconds: 0.0,
            crossfade: 0.0,
        }
    }

    #[test]
    fn loops_repeat_the_sound_and_each_other() {
        let once = heard(&chain(&[NodeKind::Meter])).channels;
        let sound = heard(&chain(&[twice(), twice()])).channels;
        for (sound, once) in sound.iter().zip(&once) {
            assert_eq!(*sound, once.repeat(4));
        }
    }

    fn normalize(peak: f32) -> NodeKind {
        NodeKind::Normalize {
            measure: Measure::Peak,
            peak,
            lufs: -14.0,
            ceiling: None,
        }
    }

    #[test]
    fn normalizing_only_changes_the_level() {
        let before = heard(&chain(&[NodeKind::Meter])).channels;
        let after = heard(&chain(&[normalize(-6.0)])).channels;
        let peak = |sound: &[f32]| sound.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        let wanted = 10f32.powf(-6.0 / 20.0);
        assert!((peak(&after[0]) - wanted).abs() < 1e-6);
        let gain = wanted / peak(&before[0]);
        assert_eq!(after[0].len(), before[0].len());
        for (after, before) in after[0].iter().zip(&before[0]) {
            assert!((after - before * gain).abs() < 1e-5);
        }
    }

    #[test]
    fn an_unwired_node_gives_nothing() {
        let denoise = |mode| NodeKind::Denoise {
            mode,
            strength: 1.0,
            reduction: 15.0,
            sensitivity: 6.0,
            from: 0.0,
            to: 1.0,
        };
        for kind in [
            pitch(3.0),
            NodeKind::Reverse,
            twice(),
            normalize(0.0),
            denoise(DenoiseMode::Voice),
            denoise(DenoiseMode::Print),
        ] {
            let mut graph = chain(&[kind]);
            graph.connections.clear();
            assert_eq!(result(&graph).frames(), 0);
        }
    }

    #[test]
    fn a_node_no_longer_needed_is_given_up() {
        // Ten minutes, different on each side.
        let side = |level: f32| (0..600 * RATE).map(move |i| level * ((i % 109) as f32 / 109.0));
        let sound = AudioBuffer {
            sample_rate: RATE,
            channels: vec![side(0.5).collect(), side(0.25).collect()],
        };
        let stop = Stop::default();
        stop.ask();
        let print = Print {
            from: 0.0,
            to: 600.0,
            reduction: 12.0,
            sensitivity: 6.0,
        };
        let mut left = [sound.clone(), sound.clone(), sound.clone()];
        let start = std::time::Instant::now();
        let cancelled = |result| matches!(result, Err(MediaError::Cancelled));
        assert!(cancelled(stretch(sound.clone(), 1.0, 1.5, true, &stop)));
        assert!(cancelled(resample(sound.clone(), 1.5, &stop)));
        assert!(cancelled(denoise::voice(sound.clone(), 1.0, &stop)));
        reduce(&mut left[0], print, &stop);
        for (sound, ceiling) in left[1..].iter_mut().zip([None, Some(-1.0)]) {
            ns_core::normalize::normalize(sound, Measure::Loudness, 0.0, -14.0, ceiling, &stop);
        }
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());

        // Whatever the node, nothing half done comes out.
        let nodes = [pitch(3.0), NodeKind::Reverse, normalize(-6.0)];
        for graph in nodes.map(|kind| chain(&[kind])) {
            let rendered = render_ahead(&graph, 1, &HashMap::new(), RATE, &stop);
            assert!(matches!(rendered, Err(MediaError::Cancelled)));
        }
    }
}
