//! Real-time audio output, and recording.
//!
//! The audio callback owns a [`Transport`](ns_core::Transport) and is driven
//! through lock-free queues. Replaced plans are sent back so they are never freed
//! in it.

mod clock;
mod link;
mod measure;
mod record;
mod wav;

use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::Instant,
};

use cpal::{
    BufferSize, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use link::{Command, Link};
use ns_core::Plan;

pub use clock::Clock;
/// What the sound system refuses.
pub use cpal::ErrorKind as DeviceError;
pub use measure::measure;
pub use record::{Microphone, Over, Recorder, Take, microphones};

const CHANNELS: u16 = 2;
/// Frames asked for at a time, about 20 ms: low enough to follow the settings.
const BUFFER: u32 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no audio output device")]
    NoDevice,
    #[error("{0}")]
    Device(#[from] cpal::Error),
}

/// The open output device.
pub struct Player {
    link: Link,
    clock: Arc<Clock>,
    /// Playback stops when this is dropped.
    stream: Option<cpal::Stream>,
}

impl Drop for Player {
    fn drop(&mut self) {
        // Closing a stream waits for its thread, which may be stuck: the interface
        // is not to wait for it too.
        if self.failed() {
            let stream = self.stream.take();
            thread::spawn(move || drop(stream));
        }
    }
}

impl Player {
    pub fn new(sample_rate: u32) -> Result<Self, AudioError> {
        // PulseAudio, also provided by PipeWire, when it runs: it follows the
        // output chosen in the desktop settings. ALSA alone may open another
        // sound card directly.
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(AudioError::NoDevice)?;
        let config = StreamConfig {
            channels: CHANNELS,
            sample_rate,
            buffer_size: BufferSize::Fixed(BUFFER),
        };
        let (link, mut driver) = link::link(sample_rate);
        let errors = link.status.clone();
        let clock = Arc::new(Clock::default());
        let told = clock.clone();

        let stream = device.build_output_stream(
            config,
            move |output: &mut [f32], info| {
                driver.process(output, CHANNELS.into());
                let transport = &driver.transport;
                if transport.playing() {
                    let time = info.timestamp();
                    let delay = time.playback.duration_since(time.callback);
                    let frames = (output.len() / usize::from(CHANNELS)) as i64;
                    let first = transport.position() as i64 - frames;
                    told.heard(first, sample_rate, delay);
                } else {
                    told.clear();
                }
            },
            move |error| {
                // The other kinds leave the stream running.
                if matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                ) {
                    errors.failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )?;
        stream.play()?;
        Ok(Self {
            link,
            clock,
            stream: Some(stream),
        })
    }

    /// Frees the plans the callback no longer uses, sends what it had no room for
    /// and checks that it still runs. Call it regularly.
    pub fn collect(&mut self) {
        self.link.collect(Instant::now());
    }

    pub fn set_plan(&mut self, plan: Plan) {
        self.link.send(Command::Plan(Box::new(plan)));
    }

    pub fn play(&mut self) {
        // Shown at once, until the callback reports.
        self.link.status.playing.store(true, Ordering::Relaxed);
        self.link.send(Command::Play);
    }

    pub fn pause(&mut self) {
        self.link.send(Command::Pause);
    }

    /// Pauses and returns to the start.
    pub fn stop(&mut self) {
        self.link.send(Command::Stop);
    }

    pub fn seek(&mut self, position: u64) {
        let known = &self.link.status.position;
        known.store(position, Ordering::Relaxed);
        self.link.send(Command::Seek(position));
    }

    /// Repeats a part of the sound, or no longer does.
    pub fn set_region(&mut self, region: Option<(u64, u64)>) {
        self.link.send(Command::Region(region));
    }

    /// When the start of the sound was heard, while it plays.
    pub fn clock(&self) -> Arc<Clock> {
        self.clock.clone()
    }

    pub fn position(&self) -> u64 {
        self.link.status.position.load(Ordering::Relaxed)
    }

    pub fn playing(&self) -> bool {
        self.link.status.playing.load(Ordering::Relaxed)
    }

    /// The device is gone, or no longer answers: drop this player and open a new one.
    pub fn failed(&self) -> bool {
        self.link.status.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        thread,
        time::{Duration, Instant},
    };

    use ns_core::{AudioBuffer, Connection, Graph, Node, NodeKind, Port};

    use super::*;

    /// Needs a sound card: `cargo test -p ns-audio silence -- --ignored`.
    #[test]
    #[ignore = "needs an audio device"]
    fn plays_silence_to_the_end() {
        const RATE: u32 = 48_000;
        let node = |id, kind| Node {
            id,
            kind,
            pos: [0.0; 2],
            disabled: false,
        };
        let file = NodeKind::File {
            path: String::new(),
        };
        let graph = Graph {
            nodes: vec![node(0, file), node(1, NodeKind::Output)],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        let silence = Arc::new(AudioBuffer {
            sample_rate: RATE,
            channels: vec![vec![0.0; RATE as usize / 2]],
        });
        let clips = HashMap::from([(0, silence)]);
        let mut player = Player::new(RATE).unwrap();
        player.set_plan(Plan::new(&graph, &clips, RATE).unwrap());
        player.play();
        // Run with `--nocapture` to see which sound system is used.
        println!("host: {}", cpal::default_host().id());
        let start = Instant::now();
        while player.position() < u64::from(RATE / 2) || player.playing() {
            assert!(start.elapsed() < Duration::from_secs(5), "stuck");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!player.failed());
    }
}
