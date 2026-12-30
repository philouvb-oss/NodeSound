//! Removes a steady noise, learned from a part of the sound that has only it.

use std::f32::consts::TAU;

use realfft::{RealFftPlanner, num_complex::Complex};

use crate::{AudioBuffer, Stop};

const WINDOW: usize = 2048;
const HOP: usize = WINDOW / 4;
/// How much the past counts to tell the sound from the noise: high, so that
/// what is left of the noise does not twinkle.
const MEMORY: f32 = 0.98;

/// What a noise reduction by print does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Print {
    /// The part that has only the noise, in seconds.
    pub from: f64,
    pub to: f64,
    /// How much the noise is lowered, in dB.
    pub reduction: f32,
    /// How far above the print a sound is still taken for noise, in dB.
    pub sensitivity: f32,
}

impl Print {
    /// The frames of the print, within a sound. None if there are too few.
    fn frames(&self, sound: usize, sample_rate: u32) -> Option<(usize, usize)> {
        let frame = |time: f64| (time.max(0.0) * f64::from(sample_rate)).round() as usize;
        let (from, to) = (frame(self.from), frame(self.to).min(sound));
        (to >= from.saturating_add(WINDOW)).then_some((from, to))
    }

    /// Whether the print can be taken in a sound of this length, in seconds.
    pub fn fits(&self, seconds: f64, sample_rate: u32) -> bool {
        let sound = (seconds * f64::from(sample_rate)).round() as usize;
        self.frames(sound, sample_rate).is_some()
    }
}

/// Lowers the noise in the whole sound. Without a print, nothing changes. Once
/// `stop` is asked, the sound is left half done.
pub fn reduce(audio: &mut AudioBuffer, print: Print, stop: &Stop) {
    let frames = audio.frames();
    let Some((from, to)) = print.frames(frames, audio.sample_rate) else {
        return;
    };
    let floor = 10f32.powf(-print.reduction.clamp(0.0, 60.0) / 20.0);
    if floor >= 1.0 {
        return;
    }
    // A mono source fills both sides alike: one is enough.
    let alike = audio.channels.windows(2).all(|pair| pair[0] == pair[1]);
    let sides = if alike { 1 } else { audio.channels.len() };
    let mut spectra = Spectra::new(sides);
    let mut power = vec![0.0; WINDOW / 2 + 1];

    let mut noise = vec![0.0f64; power.len()];
    let starts = (from..=to - WINDOW).step_by(HOP);
    let count = starts.clone().count() as f64;
    for start in starts {
        if stop.asked() {
            return;
        }
        spectra.read(&audio.channels, start as i64);
        spectra.power(&mut power);
        for (noise, &power) in noise.iter_mut().zip(&power) {
            *noise += f64::from(power) / count;
        }
    }
    let above = 10f64.powf(f64::from(print.sensitivity.clamp(0.0, 24.0)) / 10.0);
    let noise: Vec<f32> = noise
        .iter()
        .map(|n| (n * above).max(1e-20) as f32)
        .collect();

    let mut past = vec![0.0f32; power.len()];
    let mut gains = vec![1.0f32; power.len()];
    let mut start = HOP as i64 - WINDOW as i64;
    while start < frames as i64 {
        if stop.asked() {
            return;
        }
        // What renders the input comes before.
        stop.reached(0.3 + 0.7 * (start.max(0) as f64 / frames as f64) as f32);
        spectra.read(&audio.channels, start);
        spectra.power(&mut power);
        for ((gain, past), (&power, &noise)) in gains
            .iter_mut()
            .zip(&mut past)
            .zip(power.iter().zip(&noise))
        {
            // The Wiener filter, twice: the second time it follows the start of
            // a sound at once.
            let ratio = (power / noise).min(1e12);
            let wiener = |signal: f32| signal / (1.0 + signal);
            let first = wiener(MEMORY * *past + (1.0 - MEMORY) * (ratio - 1.0).max(0.0));
            let clean = wiener(first * first * ratio);
            *past = clean * clean * ratio;
            *gain = clean.max(floor);
        }
        spectra.shape(&gains);
        // The next reading starts after what this one completes.
        spectra.write(&mut audio.channels, start);
        start += HOP as i64;
    }
    if alike {
        let clean = audio.channels[0].clone();
        audio.channels[1..].fill(clean);
    }
}

/// The spectra of a moment, on each side, and what they add to the result.
struct Spectra {
    forward: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    backward: std::sync::Arc<dyn realfft::ComplexToReal<f32>>,
    /// Used to read and to write: its square, four times over, adds up to 2.
    window: Vec<f32>,
    block: Vec<f32>,
    bins: Vec<Vec<Complex<f32>>>,
    /// The results that still overlap.
    pending: Vec<Vec<f32>>,
}

impl Spectra {
    fn new(sides: usize) -> Self {
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(WINDOW);
        let bins = vec![forward.make_output_vec(); sides];
        Self {
            forward,
            backward: planner.plan_fft_inverse(WINDOW),
            window: (0..WINDOW)
                .map(|i| (0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos()).sqrt())
                .collect(),
            block: vec![0.0; WINDOW],
            bins,
            pending: vec![vec![0.0; WINDOW]; sides],
        }
    }

    /// Reads the window that starts at `start`, silent outside the sound.
    fn read(&mut self, channels: &[Vec<f32>], start: i64) {
        for (bins, channel) in self.bins.iter_mut().zip(channels) {
            for ((out, window), at) in self.block.iter_mut().zip(&self.window).zip(start..) {
                let sample = usize::try_from(at).ok().and_then(|at| channel.get(at));
                *out = sample.map_or(0.0, |sample| sample * window);
            }
            // The sizes always match.
            let _ = self.forward.process(&mut self.block, bins);
        }
    }

    /// All the sides together, so that they are lowered alike and a sound stays
    /// where it is between them.
    fn power(&self, power: &mut [f32]) {
        power.fill(0.0);
        for bins in &self.bins {
            for (power, bin) in power.iter_mut().zip(bins) {
                *power += bin.norm_sqr();
            }
        }
    }

    /// Applies gains, each mixed with its neighbours.
    fn shape(&mut self, gains: &[f32]) {
        let last = gains.len() - 1;
        for bins in &mut self.bins {
            for (at, bin) in bins.iter_mut().enumerate() {
                let sides = gains[at.saturating_sub(1)] + gains[(at + 1).min(last)];
                *bin *= 0.5 * gains[at] + 0.25 * sides;
            }
            // Of a real sound.
            bins[0].im = 0.0;
            bins[last].im = 0.0;
        }
    }

    /// Adds this moment to the result, and writes the part that is complete.
    fn write(&mut self, channels: &mut [Vec<f32>], start: i64) {
        let scale = 1.0 / (2 * WINDOW) as f32;
        let sides = self.bins.iter_mut().zip(&mut self.pending);
        for ((bins, pending), channel) in sides.zip(channels) {
            let _ = self.backward.process(bins, &mut self.block);
            for ((sum, sample), window) in pending.iter_mut().zip(&self.block).zip(&self.window) {
                *sum += sample * window * scale;
            }
            for (sample, at) in pending[..HOP].iter().zip(start..) {
                let place = usize::try_from(at).ok().and_then(|at| channel.get_mut(at));
                if let Some(place) = place {
                    *place = *sample;
                }
            }
            pending.copy_within(HOP.., 0);
            pending[WINDOW - HOP..].fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const PRINT: Print = Print {
        from: 0.1,
        to: 0.9,
        reduction: 15.0,
        sensitivity: 6.0,
    };

    fn hiss(frames: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        let next = |_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0.02 * ((state >> 8) as f32 / (1 << 24) as f32 - 0.5)
        };
        (0..frames).map(next).collect()
    }

    /// Silent for a second, then a tone.
    fn tone(frames: usize) -> Vec<f32> {
        let sample = |at: usize| {
            let level = if at < RATE as usize { 0.0 } else { 0.1 };
            level * (TAU * 1_000.0 * at as f32 / RATE as f32).sin()
        };
        (0..frames).map(sample).collect()
    }

    fn mix(one: &[f32], other: &[f32]) -> Vec<f32> {
        one.iter().zip(other).map(|(a, b)| a + b).collect()
    }

    fn level(sound: &[f32]) -> f32 {
        let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
        10.0 * power.log10()
    }

    fn reduced(channels: Vec<Vec<f32>>, print: Print) -> Vec<Vec<f32>> {
        let mut audio = AudioBuffer {
            sample_rate: RATE,
            channels,
        };
        reduce(&mut audio, print, &Stop::default());
        audio.channels
    }

    #[test]
    fn lowers_the_noise_and_keeps_the_rest() {
        let frames = 2 * RATE as usize + 77;
        let (noise, tone) = (hiss(frames, 1), tone(frames));
        let clean = reduced(vec![mix(&noise, &tone)], PRINT).remove(0);
        assert_eq!(clean.len(), frames);
        // Alone: lowered as asked.
        let alone = 0..RATE as usize - WINDOW;
        let lowered = level(&noise[alone.clone()]) - level(&clean[alone]);
        assert!((14.0..15.5).contains(&lowered), "{lowered} dB");
        // Under the tone, which stays in place: what differs is the noise left.
        let under = RATE as usize + WINDOW..frames;
        let error: Vec<f32> = clean.iter().zip(&tone).map(|(a, b)| a - b).collect();
        let lowered = level(&noise[under.clone()]) - level(&error[under]);
        assert!(lowered > 12.0, "{lowered} dB");
        // Its start is not cut.
        let start = RATE as usize..RATE as usize + 480;
        let lost = level(&tone[start.clone()]) - level(&clean[start]);
        assert!(lost.abs() < 1.0, "{lost} dB");
    }

    #[test]
    fn the_sides_are_lowered_alike() {
        let frames = 2 * RATE as usize;
        let tone = tone(frames);
        let half: Vec<f32> = tone.iter().map(|s| s * 0.5).collect();
        let sides = vec![mix(&hiss(frames, 1), &tone), mix(&hiss(frames, 2), &half)];
        let clean = reduced(sides, PRINT);
        let under = RATE as usize + WINDOW..frames;
        let between = level(&clean[0][under.clone()]) - level(&clean[1][under]);
        assert!((between - 6.02).abs() < 0.1, "{between} dB");
        // The same sound on both sides stays so.
        let same = mix(&hiss(frames, 1), &tone);
        let clean = reduced(vec![same.clone(), same.clone()], PRINT);
        assert_eq!(clean[0], clean[1]);
        assert_ne!(clean[0], same);
    }

    #[test]
    fn changes_nothing_without_a_print() {
        let sound = vec![hiss(RATE as usize, 1)];
        let prints = [
            (0.0, 0.0),
            (0.5, 0.2),
            (0.5, 0.51),
            (3.0, 4.0),
            (0.99, f64::MAX),
        ];
        for (from, to) in prints {
            let print = Print { from, to, ..PRINT };
            assert!(!print.fits(1.0, RATE));
            assert_eq!(reduced(sound.clone(), print), sound);
        }
        let nothing = Print {
            reduction: 0.0,
            ..PRINT
        };
        assert_eq!(reduced(sound.clone(), nothing), sound);
        assert_eq!(reduced(vec![Vec::new()], PRINT), [Vec::<f32>::new()]);
        // A print that goes past the end stops there.
        assert!(Print { to: 5.0, ..PRINT }.fits(1.0, RATE));
    }

    #[test]
    fn a_silent_print_removes_nothing() {
        let frames = 2 * RATE as usize;
        let tone = tone(frames);
        let clean = reduced(vec![tone.clone()], PRINT).remove(0);
        let error = clean.iter().zip(&tone).map(|(a, b)| (a - b).abs());
        assert!(error.fold(0.0, f32::max) < 1e-4);
    }
}
