//! Generated signals: oscillators and noise, which are heard, and the LFO and
//! envelope, which drive settings.

use std::f32::consts::TAU;

use crate::{
    NodeKind, NoiseColor, Waveshape,
    effects::{Bridge, Glide},
};

/// Longest sound a generator can produce, in seconds.
pub const MAX_DURATION: f64 = 3_600.0;
/// Range of pitch modulation, in octaves.
pub const MAX_OCTAVES: f32 = 4.0;

/// Time taken by a change of level.
const RAMP_SECONDS: f32 = 0.01;

/// Value of a wave at `phase`, in turns from 0 to 1.
fn shape(wave: Waveshape, phase: f32) -> f32 {
    match wave {
        Waveshape::Sine => (TAU * phase).sin(),
        Waveshape::Square => {
            if phase < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Waveshape::Saw => 2.0 * phase - 1.0,
        Waveshape::Triangle => 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs(),
    }
}

/// Correction smoothing a jump at phase 0 (PolyBLEP), which limits the false
/// frequencies of square and saw waves. `step` is the phase per sample.
fn blep(phase: f32, step: f32) -> f32 {
    if step <= 0.0 {
        0.0
    } else if phase < step {
        let t = phase / step;
        t + t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn oscillate(wave: Waveshape, phase: f32, step: f32) -> f32 {
    let value = shape(wave, phase);
    match wave {
        Waveshape::Square => value + blep(phase, step) - blep((phase + 0.5).fract(), step),
        Waveshape::Saw => value - blep(phase, step),
        Waveshape::Sine | Waveshape::Triangle => value,
    }
}

/// A repeatable random value from -1 to 1: the same at every playback.
fn random(index: u64, seed: u64) -> f32 {
    // SplitMix64.
    let mut x = index
        .wrapping_add(seed.wrapping_mul(0xA076_1D64_78BD_642F))
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

/// Rows of random values held for 1, 2, 4… samples: more power in the lows.
const PINK_ROWS: u32 = 12;

fn pink(time: u64) -> f32 {
    let sum: f32 = (0..PINK_ROWS)
        .map(|row| random(time >> row, u64::from(row) + 1))
        .sum();
    sum / PINK_ROWS as f32 * 2.0
}

/// The factor applied to a volume driven by `control`: `depth` 1 follows an
/// envelope exactly, `depth` 0 ignores it.
pub fn volume_factor(control: f32, depth: f32) -> f32 {
    (1.0 + depth * (control - 1.0)).max(0.0)
}

enum Signal {
    Oscillator {
        wave: Waveshape,
        hertz: f32,
        level: Glide,
        /// Octaves per unit of the pitch control.
        octaves: f32,
        /// How much the volume follows its control.
        depth: Glide,
        /// Position in the cycle, unknown after a jump.
        phase: Option<f64>,
    },
    Noise {
        color: NoiseColor,
        level: Glide,
    },
    Lfo {
        wave: Waveshape,
        hertz: f32,
        bridge: Bridge,
    },
    /// Times are in samples.
    Envelope {
        bridge: Bridge,
        attack: f64,
        decay: f64,
        sustain: f32,
        hold: f64,
        release: f64,
    },
}

/// The processor of a node that makes its own signal.
pub struct Generator {
    signal: Signal,
    /// Samples for which it sounds, from time zero.
    length: u64,
    sample_rate: f64,
}

/// Length in seconds of what a node generates; control signals have none.
pub fn duration(kind: &NodeKind) -> Option<f64> {
    match *kind {
        NodeKind::Oscillator { duration, .. } | NodeKind::Noise { duration, .. } => {
            Some(duration.clamp(0.0, MAX_DURATION))
        }
        NodeKind::Lfo { .. } | NodeKind::Envelope { .. } => Some(0.0),
        _ => None,
    }
}

impl Generator {
    pub fn new(kind: &NodeKind, sample_rate: u32) -> Option<Self> {
        let rate = f64::from(sample_rate);
        let samples = |seconds: f32| f64::from(seconds.clamp(0.0, 3_600.0)) * rate;
        let glide = |value| Glide::new(value, 1.0, RAMP_SECONDS * sample_rate as f32);
        let amplitude = |decibels: f32| glide(10f32.powf(decibels.clamp(-90.0, 12.0) / 20.0));
        let signal = match *kind {
            NodeKind::Oscillator {
                wave,
                frequency,
                level,
                pitch,
                depth,
                ..
            } => Signal::Oscillator {
                wave,
                hertz: frequency.clamp(0.1, 20_000.0),
                level: amplitude(level),
                octaves: pitch.clamp(-MAX_OCTAVES, MAX_OCTAVES),
                depth: glide(depth.clamp(0.0, 1.0)),
                phase: None,
            },
            NodeKind::Noise { color, level, .. } => Signal::Noise {
                color,
                level: amplitude(level),
            },
            NodeKind::Lfo { wave, rate } => Signal::Lfo {
                wave,
                hertz: rate.clamp(0.01, 100.0),
                bridge: Bridge::new(sample_rate),
            },
            NodeKind::Envelope {
                attack,
                decay,
                sustain,
                hold,
                release,
            } => Signal::Envelope {
                bridge: Bridge::new(sample_rate),
                attack: samples(attack),
                decay: samples(decay),
                sustain: sustain.clamp(0.0, 1.0),
                hold: samples(hold),
                release: samples(release),
            },
            _ => return None,
        };
        Some(Self {
            signal,
            length: (duration(kind)? * rate).round() as u64,
            sample_rate: rate,
        })
    }

    /// Writes the samples from time `start`. `pitch` and `volume` are the
    /// control signals of an oscillator.
    pub fn render(
        &mut self,
        start: i64,
        output: &mut [f32],
        pitch: Option<&[f32]>,
        volume: Option<&[f32]>,
    ) {
        let rate = self.sample_rate;
        let length = self.length;
        let sounding = |time: i64| u64::try_from(time).ok().filter(|&t| t < length);
        for ((index, sample), time) in output.iter_mut().enumerate().zip(start..) {
            *sample = match &mut self.signal {
                Signal::Oscillator {
                    wave,
                    hertz,
                    level,
                    octaves,
                    depth,
                    phase,
                } => {
                    let Some(time) = sounding(time) else {
                        *sample = 0.0;
                        continue;
                    };
                    let position = phase
                        .get_or_insert_with(|| (time as f64 * f64::from(*hertz) / rate).fract());
                    let bend = pitch.map_or(1.0, |c| 2f32.powf(c[index] * *octaves));
                    let step = (f64::from(*hertz * bend) / rate).min(0.5);
                    let value = oscillate(*wave, *position as f32, step as f32);
                    *position = (*position + step).fract();
                    let factor = volume.map_or(1.0, |c| volume_factor(c[index], depth.next()));
                    value * level.next() * factor
                }
                Signal::Noise { color, level } => sounding(time).map_or(0.0, |time| {
                    level.next()
                        * match color {
                            NoiseColor::White => random(time, 0),
                            NoiseColor::Pink => pink(time),
                        }
                }),
                Signal::Lfo {
                    wave,
                    hertz,
                    bridge,
                } => {
                    let turns = time as f64 * f64::from(*hertz) / rate;
                    bridge.cross(shape(*wave, turns.rem_euclid(1.0) as f32))
                }
                Signal::Envelope {
                    bridge,
                    attack,
                    decay,
                    sustain,
                    hold,
                    release,
                } => {
                    let mut at = time as f64;
                    let level = if at < 0.0 {
                        0.0
                    } else if at < *attack {
                        (at / *attack) as f32
                    } else {
                        at -= *attack;
                        if at < *decay {
                            1.0 - (1.0 - *sustain) * (at / *decay) as f32
                        } else {
                            at -= *decay;
                            if at < *hold {
                                *sustain
                            } else {
                                at -= *hold;
                                if at < *release {
                                    *sustain * (1.0 - (at / *release) as f32)
                                } else {
                                    0.0
                                }
                            }
                        }
                    };
                    bridge.cross(level)
                }
            };
        }
    }

    /// Forgets what came before, after a jump in time.
    pub fn reset(&mut self) {
        match &mut self.signal {
            Signal::Oscillator { phase, .. } => *phase = None,
            Signal::Lfo { bridge, .. } | Signal::Envelope { bridge, .. } => bridge.reset(),
            Signal::Noise { .. } => {}
        }
    }

    /// Whether this one can go on from `old` without a jump in the sound.
    pub fn continues(&self, old: &Self) -> bool {
        match (&self.signal, &old.signal) {
            (Signal::Oscillator { wave, .. }, Signal::Oscillator { wave: old, .. })
            | (Signal::Lfo { wave, .. }, Signal::Lfo { wave: old, .. }) => wave == old,
            (Signal::Noise { color, .. }, Signal::Noise { color: old, .. }) => color == old,
            _ => std::mem::discriminant(&self.signal) == std::mem::discriminant(&old.signal),
        }
    }

    /// Samples for which it sounds, from time zero.
    pub fn length(&self) -> u64 {
        self.length
    }

    /// Continues the cycle of `old`, the same node with other settings.
    pub fn take_memory(&mut self, old: &Generator) {
        match (&mut self.signal, &old.signal) {
            (
                Signal::Oscillator {
                    phase,
                    level,
                    depth,
                    ..
                },
                Signal::Oscillator {
                    phase: previous,
                    level: old_level,
                    depth: old_depth,
                    ..
                },
            ) => {
                *phase = *previous;
                level.take_memory(old_level);
                depth.take_memory(old_depth);
            }
            (Signal::Noise { level, .. }, Signal::Noise { level: old, .. }) => {
                level.take_memory(old);
            }
            (
                Signal::Lfo { hertz, bridge, .. },
                Signal::Lfo {
                    hertz: old_hertz,
                    bridge: old,
                    ..
                },
            ) => bridge.take_memory(old, hertz == old_hertz),
            (
                Signal::Envelope {
                    bridge,
                    attack,
                    decay,
                    sustain,
                    hold,
                    release,
                },
                Signal::Envelope {
                    bridge: old,
                    attack: old_attack,
                    decay: old_decay,
                    sustain: old_sustain,
                    hold: old_hold,
                    release: old_release,
                },
            ) => {
                let times = [*attack, *decay, *hold, *release];
                let old_times = [*old_attack, *old_decay, *old_hold, *old_release];
                bridge.take_memory(old, times == old_times && sustain == old_sustain);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn run(kind: &NodeKind, length: usize) -> Vec<f32> {
        let mut output = vec![9.0; length];
        Generator::new(kind, RATE)
            .unwrap()
            .render(0, &mut output, None, None);
        output
    }

    fn rising(samples: &[f32]) -> usize {
        samples
            .windows(2)
            .filter(|p| p[0] < 0.0 && p[1] >= 0.0)
            .count()
    }

    fn oscillator(wave: Waveshape) -> NodeKind {
        NodeKind::Oscillator {
            wave,
            frequency: 100.0,
            level: 0.0,
            duration: 1.0,
            pitch: 1.0,
            depth: 1.0,
        }
    }

    #[test]
    fn oscillators_have_their_frequency_and_range() {
        for wave in [
            Waveshape::Sine,
            Waveshape::Square,
            Waveshape::Saw,
            Waveshape::Triangle,
        ] {
            let samples = run(&oscillator(wave), RATE as usize + 100);
            let cycles = rising(&samples[..RATE as usize]);
            assert!((99..=101).contains(&cycles), "{wave:?}: {cycles}");
            let peak = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            assert!((0.9..=1.01).contains(&peak), "{wave:?}: {peak}");
            // Silent after its duration.
            assert!(samples[RATE as usize..].iter().all(|&s| s == 0.0));
        }
    }

    #[test]
    fn controls_change_pitch_and_volume() {
        let mut generator = Generator::new(&oscillator(Waveshape::Sine), RATE).unwrap();
        let mut output = vec![0.0; RATE as usize];
        let up = vec![1.0; output.len()];
        generator.render(0, &mut output, Some(&up), None);
        // An octave higher.
        assert!((199..=201).contains(&rising(&output)));
        generator.reset();
        let silent = vec![0.0; output.len()];
        generator.render(0, &mut output, None, Some(&silent));
        assert!(output.iter().all(|&s| s == 0.0));
        assert_eq!(volume_factor(0.25, 1.0), 0.25);
        assert_eq!(volume_factor(0.25, 0.0), 1.0);
        assert_eq!(volume_factor(-1.0, 0.5), 0.0);
    }

    #[test]
    fn noise_is_repeatable_and_pink_is_darker() {
        let noise = |color| NodeKind::Noise {
            color,
            level: 0.0,
            duration: 1.0,
        };
        let white = run(&noise(NoiseColor::White), 48_000);
        assert_eq!(white, run(&noise(NoiseColor::White), 48_000));
        let pink = run(&noise(NoiseColor::Pink), 48_000);
        // Size of the changes from one sample to the next, against the level.
        let brightness = |s: &[f32]| {
            let changes: f32 = s.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum();
            changes / s.iter().map(|v| v * v).sum::<f32>()
        };
        assert!(brightness(&white) > 3.0 * brightness(&pink));
        assert!(white.iter().all(|s| (-1.0..=1.0).contains(s)));
    }

    #[test]
    fn the_envelope_follows_its_four_stages() {
        let samples = |n: f32| n / RATE as f32;
        let envelope = NodeKind::Envelope {
            attack: samples(2.0),
            decay: samples(2.0),
            sustain: 0.5,
            hold: samples(2.0),
            release: samples(2.0),
        };
        let expected = [0.0, 0.5, 1.0, 0.75, 0.5, 0.5, 0.5, 0.25, 0.0, 0.0];
        let output = run(&envelope, 10);
        assert!(
            output
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "{output:?}"
        );
    }

    #[test]
    fn the_lfo_swings_both_ways() {
        let lfo = NodeKind::Lfo {
            wave: Waveshape::Triangle,
            rate: 12_000.0,
        };
        // Limited to 100 Hz: a quarter of a cycle every 120 samples.
        let output = run(&lfo, 480);
        assert_eq!(output[0], 0.0);
        assert!((output[120] - 1.0).abs() < 1e-3 && (output[360] + 1.0).abs() < 1e-3);
    }
}
