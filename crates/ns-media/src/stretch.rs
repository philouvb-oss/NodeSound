//! The nodes that cannot work as the sound goes: what feeds them is rendered,
//! transformed whole, and then read like a file.

use std::{collections::HashMap, sync::Arc};

use ns_core::{AudioBuffer, Graph, NodeKind, Plan};
use rubberband::{Options, Stretcher};

use crate::{MAX_SAMPLES, MediaError};

/// An hour: longer sounds are not transformed.
const MAX_SECONDS: u64 = 3600;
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
        let audio = render_ahead(graph, node, clips, sample_rate)?;
        clips.insert(node, Arc::new(audio));
    }
    Ok(())
}

/// The result of node `id`. `clips` holds the decoded files and the results of
/// the nodes rendered ahead that come before it.
pub fn render_ahead(
    graph: &Graph,
    id: u32,
    clips: &HashMap<u32, Arc<AudioBuffer>>,
    sample_rate: u32,
) -> Result<AudioBuffer, MediaError> {
    let kind = graph
        .nodes
        .iter()
        .find(|node| node.id == id)
        .map(|node| &node.kind)
        .ok_or(ns_core::GraphError::UnknownNode(id))?;
    let input = match graph.connections.iter().find(|wire| wire.to.node == id) {
        Some(wire) => Plan::probe(graph, clips, sample_rate, wire.from.node)?
            .render_all(sample_rate, MAX_SECONDS * u64::from(sample_rate))
            .ok_or(MediaError::TooLong)?,
        // Nothing comes out of nothing.
        None => AudioBuffer {
            sample_rate,
            channels: vec![Vec::new(), Vec::new()],
        },
    };
    match *kind {
        NodeKind::Pitch {
            semitones,
            cents,
            formants,
        } => {
            let semitones = semitones.clamp(-24.0, 24.0) + cents.clamp(-100.0, 100.0) / 100.0;
            let scale = 2f64.powf(f64::from(semitones) / 12.0);
            stretch(input, 1.0, scale, formants)
        }
        _ => Ok(input),
    }
}

/// Makes `audio` `time` times as long, with its frequencies multiplied by
/// `pitch`.
fn stretch(
    audio: AudioBuffer,
    time: f64,
    pitch: f64,
    formants: bool,
) -> Result<AudioBuffer, MediaError> {
    let frames = audio.frames();
    if frames == 0 || (time == 1.0 && pitch == 1.0) {
        return Ok(audio);
    }
    let length = (frames as f64 * time).round() as usize;
    if length.saturating_mul(audio.channels.len()) > MAX_SAMPLES {
        return Err(MediaError::TooLong);
    }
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
        stretcher.study(&block(from), from + BLOCK >= frames);
    }
    let mut output = vec![Vec::with_capacity(length); channels];
    let mut buffers = vec![vec![0.0; BLOCK]; channels];
    for from in (0..frames).step_by(BLOCK) {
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
    use ns_core::{Connection, Node, Port, Waveshape};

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
        Graph { nodes, connections }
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
    fn nodes_rendered_ahead_follow_each_other() {
        let graph = chain(&[pitch(7.0), pitch(5.0)]);
        assert_eq!(graph.rendered_ahead(), [1, 2]);
        let found = hertz(&result(&graph));
        assert!((found - 880.0).abs() < 10.0, "{found} Hz");
    }

    #[test]
    fn an_unwired_node_gives_nothing() {
        let mut graph = chain(&[pitch(3.0)]);
        graph.connections.clear();
        assert_eq!(result(&graph).frames(), 0);
    }
}
