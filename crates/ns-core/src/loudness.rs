//! Loudness after ITU-R BS.1770-4 and EBU R 128, measured as the sound goes: a
//! long one does not have to be held in memory.

use std::f64::consts::PI;

use crate::{AudioBuffer, Stop, engine::MAX_BLOCK};

/// Below this, in LUFS, a block is silence.
const SILENCE: f64 = -70.0;
/// Hops in the momentary (400 ms) and short-term (3 s) windows.
const MOMENTARY: usize = 4;
const SHORT_TERM: usize = 30;
/// Hops measured each second.
pub const HOPS_PER_SECOND: usize = 10;

fn level(energy: f64) -> f64 {
    -0.691 + 10.0 * energy.log10()
}

/// The level of the blocks together, leaving out silence and those more than
/// `quiet` LU under the others. None if nothing is left.
fn gate(blocks: &mut Vec<f64>, quiet: f64) -> Option<f64> {
    let mean = |blocks: &[f64]| blocks.iter().sum::<f64>() / blocks.len() as f64;
    blocks.retain(|&energy| level(energy) > SILENCE);
    if blocks.is_empty() {
        return None;
    }
    let least = level(mean(blocks)) - quiet;
    blocks.retain(|&energy| level(energy) > least);
    Some(level(mean(blocks)))
}

/// Second order filter, with its memory.
struct Biquad {
    /// b then a.
    coefficients: [f64; 5],
    first: f64,
    second: f64,
}

impl Biquad {
    fn new(coefficients: [f64; 5]) -> Self {
        Self {
            coefficients,
            first: 0.0,
            second: 0.0,
        }
    }

    fn next(&mut self, input: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = self.coefficients;
        let output = b0 * input + self.first;
        self.first = b1 * input - a1 * output + self.second;
        self.second = b2 * input - a2 * output;
        output
    }
}

/// The two filters that ITU-R BS.1770 hears through: the head raises the
/// treble, and bass counts for little. The standard gives them at 48 kHz; these
/// formulas give the same there, and their like at other rates.
fn weighting(sample_rate: u32) -> [[f64; 5]; 2] {
    let warp = |hertz: f64| (PI * hertz / f64::from(sample_rate)).tan();
    let k = warp(1_681.974_450_955_533);
    let q = 0.707_175_236_955_419_6;
    let high = 10f64.powf(3.999_843_853_973_347 / 20.0);
    let middle = high.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = [
        (high + middle * k / q + k * k) / a0,
        2.0 * (k * k - high) / a0,
        (high - middle * k / q + k * k) / a0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ];
    let k = warp(38.135_470_876_024_44);
    let q = 0.500_327_037_323_877_3;
    let a0 = 1.0 + k / q + k * k;
    let high_pass = [
        1.0,
        -2.0,
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ];
    [shelf, high_pass]
}

/// The weighted energy of each tenth of a second.
pub(crate) struct Energies {
    /// Of each side.
    filters: [[Biquad; 2]; 2],
    /// Samples in a hop.
    hop: usize,
    /// Sums over whole hops.
    hops: Vec<f64>,
    /// The hop under way.
    sum: f64,
    filled: usize,
}

impl Energies {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let side = || weighting(sample_rate).map(Biquad::new);
        Self {
            filters: [side(), side()],
            hop: (sample_rate as usize / HOPS_PER_SECOND).max(1),
            hops: Vec::new(),
            sum: 0.0,
            filled: 0,
        }
    }

    pub(crate) fn push(&mut self, left: &[f32], right: &[f32]) {
        for (&a, &b) in left.iter().zip(right) {
            for ([shelf, high_pass], sample) in self.filters.iter_mut().zip([a, b]) {
                let heard = high_pass.next(shelf.next(f64::from(sample)));
                self.sum += heard * heard;
            }
            self.filled += 1;
            if self.filled == self.hop {
                self.hops.push(self.sum);
                (self.sum, self.filled) = (0.0, 0);
            }
        }
    }

    /// The mean energy of the last `length` hops, at the end of each hop. There
    /// is silence before the start.
    fn windows(&self, length: usize) -> impl Iterator<Item = f64> + '_ {
        (1..=self.hops.len()).map(move |end| {
            let hops = &self.hops[end.saturating_sub(length)..end];
            hops.iter().sum::<f64>() / (length * self.hop) as f64
        })
    }

    pub(crate) fn integrated(&self) -> Option<f64> {
        let mut blocks: Vec<f64> = self.windows(MOMENTARY).skip(MOMENTARY - 1).collect();
        if blocks.is_empty() {
            // Shorter than a block.
            let frames = self.hops.len() * self.hop + self.filled;
            let whole = self.hops.iter().sum::<f64>() + self.sum;
            blocks.push(whole / frames.max(1) as f64);
        }
        gate(&mut blocks, 10.0)
    }

    /// The loudness range of EBU Tech 3342, in LU.
    fn range(&self) -> Option<f64> {
        let mut blocks: Vec<f64> = self.windows(SHORT_TERM).skip(SHORT_TERM - 1).collect();
        gate(&mut blocks, 20.0)?;
        blocks.sort_unstable_by(f64::total_cmp);
        let at = |part: f64| level(blocks[((blocks.len() - 1) as f64 * part).round() as usize]);
        Some(at(0.95) - at(0.10))
    }
}

/// Computes three points between two samples, where converters and lossy formats
/// go.
pub(crate) struct Interpolator {
    phases: [[f32; Self::TAPS]; 3],
    /// The most a point can exceed the samples around it.
    pub(crate) most: f32,
}

impl Interpolator {
    /// Samples that make a point.
    pub(crate) const TAPS: usize = 32;
    /// The points are between this sample and the next one.
    pub(crate) const MIDDLE: usize = Self::TAPS / 2 - 1;

    pub(crate) fn new() -> Self {
        let phases = [0.25, 0.5, 0.75].map(|offset| {
            let taps: [f64; Self::TAPS] = std::array::from_fn(|tap| {
                let x = tap as f64 - Self::MIDDLE as f64 - offset;
                // Blackman window, centred on the point.
                let w = 2.0 * PI * x / (Self::TAPS as f64 + 1.0);
                let window = 0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos();
                (PI * x).sin() / (PI * x) * window
            });
            let sum: f64 = taps.iter().sum();
            taps.map(|tap| (tap / sum) as f32)
        });
        let most = phases
            .iter()
            .map(|taps| taps.iter().map(|tap| tap.abs()).sum::<f32>())
            .fold(1.0, f32::max);
        Self { phases, most }
    }

    /// The highest of the points in the middle of `window`, which has
    /// [`Self::TAPS`] samples.
    pub(crate) fn highest(&self, window: &[f32]) -> f32 {
        let points = self.phases.iter().map(|taps| {
            // Summed in lanes, for the compiler to compute several at once.
            let mut lanes = [0.0; 8];
            for (samples, taps) in window
                .as_chunks::<8>()
                .0
                .iter()
                .zip(taps.as_chunks::<8>().0)
            {
                for ((lane, sample), tap) in lanes.iter_mut().zip(samples).zip(taps) {
                    *lane += sample * tap;
                }
            }
            lanes.iter().sum::<f32>().abs()
        });
        points.fold(0.0, f32::max)
    }
}

/// The highest level of one side, between its samples too.
struct TruePeak {
    interpolator: Interpolator,
    /// The last samples heard, then those being measured.
    samples: Vec<f32>,
    peak: f32,
}

impl TruePeak {
    /// Points measured or passed over together.
    const GROUP: usize = 64;

    fn new() -> Self {
        Self {
            interpolator: Interpolator::new(),
            samples: vec![0.0; Interpolator::TAPS - 1],
            peak: 0.0,
        }
    }

    fn push(&mut self, samples: &[f32]) {
        self.samples.extend_from_slice(samples);
        let points = self.samples.len() - (Interpolator::TAPS - 1);
        for start in (0..points).step_by(Self::GROUP) {
            let end = (start + Self::GROUP).min(points);
            let around = &self.samples[start..end + Interpolator::TAPS - 1];
            let highest = around.iter().fold(0.0f32, |high, s| high.max(s.abs()));
            // Most of a sound is too low to matter.
            if highest * self.interpolator.most <= self.peak {
                continue;
            }
            self.peak = self.peak.max(highest);
            for window in around.windows(Interpolator::TAPS) {
                self.peak = self.peak.max(self.interpolator.highest(window));
            }
        }
        self.samples.drain(..points);
    }

    fn finish(mut self) -> f32 {
        self.push(&[0.0; Interpolator::TAPS]);
        self.peak
    }
}

/// What was measured of a whole sound, in LUFS unless said otherwise.
#[derive(Debug, Clone, PartialEq)]
pub struct Loudness {
    /// Of the whole, without its silences and quiet passages. None if there is
    /// nothing else.
    pub integrated: Option<f32>,
    /// Between the quiet and the loud passages, in LU. None under 3 seconds.
    pub range: Option<f32>,
    /// Over the last 400 ms and the last 3 seconds, at the end of each tenth of
    /// a second.
    pub momentary: Vec<f32>,
    pub short_term: Vec<f32>,
    /// The highest level, between samples too; 1 is full scale.
    pub true_peak: f32,
}

impl Loudness {
    /// The highest momentary level. None under 400 ms.
    pub fn highest_momentary(&self) -> Option<f32> {
        highest(&self.momentary, MOMENTARY)
    }

    /// The highest short-term level. None under 3 seconds.
    pub fn highest_short_term(&self) -> Option<f32> {
        highest(&self.short_term, SHORT_TERM)
    }
}

fn highest(levels: &[f32], length: usize) -> Option<f32> {
    levels
        .iter()
        .skip(length - 1)
        .copied()
        .reduce(f32::max)
        .filter(|level| f64::from(*level) > SILENCE)
}

/// Measures a sound given block by block.
pub struct Meter {
    energies: Energies,
    peaks: [TruePeak; 2],
}

impl Meter {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            energies: Energies::new(sample_rate),
            peaks: [TruePeak::new(), TruePeak::new()],
        }
    }

    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        self.energies.push(left, right);
        for (peak, side) in self.peaks.iter_mut().zip([left, right]) {
            peak.push(side);
        }
    }

    pub fn finish(self) -> Loudness {
        let levels = |length| {
            let windows = self.energies.windows(length);
            windows.map(|energy| level(energy) as f32).collect()
        };
        let [left, right] = self.peaks.map(TruePeak::finish);
        Loudness {
            integrated: self.energies.integrated().map(|level| level as f32),
            range: self.energies.range().map(|range| range as f32),
            momentary: levels(MOMENTARY),
            short_term: levels(SHORT_TERM),
            true_peak: left.max(right),
        }
    }
}

/// How loud the whole sound seems, in LUFS: silences and quiet passages do not
/// count. None if there is nothing but silence. A mono sound counts as both
/// sides, as it is played.
pub fn integrated(audio: &AudioBuffer, stop: &Stop) -> Option<f32> {
    let left = audio.channels.first()?;
    let right = audio.channels.get(1).unwrap_or(left);
    let mut energies = Energies::new(audio.sample_rate);
    for (left, right) in left.chunks(MAX_BLOCK).zip(right.chunks(MAX_BLOCK)) {
        if stop.asked() {
            return None;
        }
        energies.push(left, right);
    }
    energies.integrated().map(|level| level as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Tones of 997 Hz, each with its level in dB and its seconds.
    fn tones(parts: &[(f32, f32)]) -> Vec<f32> {
        let levels = parts.iter().flat_map(|&(db, seconds)| {
            let level = 10f32.powf(db / 20.0);
            std::iter::repeat_n(level, (seconds * RATE as f32) as usize)
        });
        let step = 2.0 * PI * 997.0 / f64::from(RATE);
        levels
            .enumerate()
            .map(|(i, level)| level * (i as f64 * step).sin() as f32)
            .collect()
    }

    fn measure(samples: &[f32]) -> Loudness {
        let mut meter = Meter::new(RATE);
        // Blocks of any size.
        for block in samples.chunks(1_000) {
            meter.push(block, block);
        }
        meter.finish()
    }

    #[test]
    fn measures_the_range_as_ebu_does() {
        // The first cases of EBU Tech 3342, with their tolerance of 1 LU.
        for (parts, expected) in [
            (&[(-20.0, 20.0), (-30.0, 20.0)][..], 10.0),
            (&[(-20.0, 20.0), (-15.0, 20.0)], 5.0),
            (&[(-40.0, 20.0), (-20.0, 20.0)], 20.0),
            (
                &[
                    (-50.0, 20.0),
                    (-35.0, 20.0),
                    (-20.0, 20.0),
                    (-35.0, 20.0),
                    (-50.0, 20.0),
                ],
                15.0,
            ),
        ] {
            let samples = tones(parts);
            let mut energies = Energies::new(RATE);
            energies.push(&samples, &samples);
            let range = energies.range().unwrap() as f32;
            assert!((range - expected).abs() < 1.0, "{range}, {expected}");
        }
    }

    #[test]
    fn follows_the_sound() {
        let found = measure(&tones(&[(-20.0, 5.0), (-30.0, 5.0)]));
        assert_eq!(found.momentary.len(), 100);
        assert_eq!(found.short_term.len(), 100);
        let near = |found: f32, expected: f32| {
            assert!((found - expected).abs() < 0.1, "{found}, {expected}");
        };
        near(found.momentary[49], -20.0);
        near(found.momentary[54], -30.0);
        near(found.short_term[49], -20.0);
        near(found.short_term[80], -30.0);
        near(found.highest_momentary().unwrap(), -20.0);
        near(found.highest_short_term().unwrap(), -20.0);
        // Rises from the silence before.
        assert!(found.short_term[5] < -26.0);
    }

    #[test]
    fn short_and_silent_sounds_have_less_to_tell() {
        let short = measure(&tones(&[(-20.0, 1.0)]));
        assert!(short.integrated.is_some() && short.highest_momentary().is_some());
        assert_eq!((short.range, short.highest_short_term()), (None, None));
        for silence in [&[0.0; 200_000][..], &[]] {
            let found = measure(silence);
            assert_eq!((found.integrated, found.range), (None, None));
            assert_eq!(found.highest_momentary(), None);
            assert_eq!(found.true_peak, 0.0);
        }
    }

    #[test]
    fn sees_peaks_between_the_samples() {
        // A quarter of the rate, with samples on both sides of each crest.
        let samples: Vec<f32> = (0..RATE)
            .map(|i| {
                let turn = PI * (f64::from(i % 4) / 2.0 + 0.25);
                // Starts and ends gradually.
                let edge = f64::from(i.min(RATE - 1 - i)) / 4_800.0;
                (0.5 * turn.sin() * edge.min(1.0)) as f32
            })
            .collect();
        let highest = samples.iter().fold(0.0f32, |high, s| high.max(s.abs()));
        assert!((highest - 0.3536).abs() < 1e-3);
        let peak = measure(&samples).true_peak;
        assert!((peak - 0.5).abs() < 0.005, "{peak}");
        // A sample on its own is its own peak, even the last one.
        let mut last = vec![0.0; 100];
        last[99] = -0.8;
        assert!((measure(&last).true_peak - 0.8).abs() < 1e-6);
    }
}
