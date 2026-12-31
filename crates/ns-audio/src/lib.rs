//! Real-time audio output, and recording.
//!
//! The audio callback owns a [`Transport`] and is driven through lock-free
//! queues. Replaced plans are sent back so they are never freed in it.

mod clock;
mod measure;
mod record;
mod wav;

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use cpal::{
    BufferSize, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use ns_core::{Plan, Transport};
use rtrb::{Consumer, Producer, RingBuffer};

pub use clock::Clock;
/// What the sound system refuses.
pub use cpal::ErrorKind as DeviceError;
pub use measure::measure;
pub use record::{Microphone, Over, Recorder, Take, microphones};

const COMMANDS: usize = 64;
const CHANNELS: u16 = 2;
/// Frames asked for at a time, about 20 ms: low enough to follow the settings.
const BUFFER: u32 = 1024;

enum Command {
    Plan(Box<Plan>),
    Play,
    Pause,
    Stop,
    Seek(u64),
    Region(Option<(u64, u64)>),
}

/// What the callback reports to the interface.
#[derive(Default)]
struct Status {
    position: AtomicU64,
    playing: AtomicBool,
    failed: AtomicBool,
}

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no audio output device")]
    NoDevice,
    #[error("{0}")]
    Device(#[from] cpal::Error),
}

/// The open output device.
pub struct Player {
    commands: Producer<Command>,
    retired: Consumer<Box<Plan>>,
    status: Arc<Status>,
    clock: Arc<Clock>,
    /// Playback stops when this is dropped.
    _stream: cpal::Stream,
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
        let (commands, mut receiver) = RingBuffer::new(COMMANDS);
        // Twice as large, so it cannot fill up between two `collect` calls.
        let (mut retire, retired) = RingBuffer::new(2 * COMMANDS);
        let status = Arc::new(Status::default());
        let (shared, errors) = (status.clone(), status.clone());
        let mut transport = Transport::new(sample_rate);
        let clock = Arc::new(Clock::default());
        let told = clock.clone();

        let stream = device.build_output_stream(
            config,
            move |output: &mut [f32], info| {
                while let Ok(command) = receiver.pop() {
                    match command {
                        Command::Plan(plan) => {
                            if let Some(old) = transport.set_plan(plan) {
                                // Cannot be full, see above.
                                let _ = retire.push(old);
                            }
                        }
                        Command::Play => transport.play(),
                        Command::Pause => transport.pause(),
                        Command::Stop => transport.stop(),
                        Command::Seek(position) => transport.seek(position),
                        Command::Region(region) => transport.set_region(region),
                    }
                }
                transport.process(output, CHANNELS.into());
                if transport.playing() {
                    let time = info.timestamp();
                    let delay = time.playback.duration_since(time.callback);
                    let frames = (output.len() / usize::from(CHANNELS)) as i64;
                    let first = transport.position() as i64 - frames;
                    told.heard(first, sample_rate, delay);
                } else {
                    told.clear();
                }
                if let Some(old) = transport.take_retired() {
                    // A plan sent for each one handed back: cannot be full.
                    let _ = retire.push(old);
                }
                shared
                    .position
                    .store(transport.position(), Ordering::Relaxed);
                shared.playing.store(transport.playing(), Ordering::Relaxed);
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
            commands,
            retired,
            status,
            clock,
            _stream: stream,
        })
    }

    /// Frees the plans the callback no longer uses. Call it regularly.
    pub fn collect(&mut self) {
        while self.retired.pop().is_ok() {}
    }

    /// Returns false if the callback is too far behind to accept the plan.
    #[must_use]
    pub fn set_plan(&mut self, plan: Plan) -> bool {
        self.collect();
        self.commands.push(Command::Plan(Box::new(plan))).is_ok()
    }

    pub fn play(&mut self) {
        // Shown at once, until the callback reports.
        self.status.playing.store(true, Ordering::Relaxed);
        let _ = self.commands.push(Command::Play);
    }

    pub fn pause(&mut self) {
        let _ = self.commands.push(Command::Pause);
    }

    /// Pauses and returns to the start.
    pub fn stop(&mut self) {
        let _ = self.commands.push(Command::Stop);
    }

    pub fn seek(&mut self, position: u64) {
        self.status.position.store(position, Ordering::Relaxed);
        let _ = self.commands.push(Command::Seek(position));
    }

    /// Repeats a part of the sound, or no longer does. Returns false if the
    /// callback is too far behind to know.
    #[must_use]
    pub fn set_region(&mut self, region: Option<(u64, u64)>) -> bool {
        self.commands.push(Command::Region(region)).is_ok()
    }

    /// When the start of the sound was heard, while it plays.
    pub fn clock(&self) -> Arc<Clock> {
        self.clock.clone()
    }

    pub fn position(&self) -> u64 {
        self.status.position.load(Ordering::Relaxed)
    }

    pub fn playing(&self) -> bool {
        self.status.playing.load(Ordering::Relaxed)
    }

    /// The device is gone: drop this player and open a new one.
    pub fn failed(&self) -> bool {
        self.status.failed.load(Ordering::Relaxed)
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

    /// Needs a sound card: `cargo test -p ns-audio -- --ignored`.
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
        assert!(player.set_plan(Plan::new(&graph, &clips, RATE).unwrap()));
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
