//! What the visualisation nodes show, computed from a whole sound.

use std::{f32::consts::TAU, f64::consts::PI, sync::Arc};

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};

use crate::{AudioBuffer, Measure};

/// Samples in one spectrum: about 85 ms at 48 kHz.
pub const WINDOW: usize = 4096;
/// Frequency range shown.
pub const LOWEST_HERTZ: f32 = 20.0;
pub const HIGHEST_HERTZ: f32 = 20_000.0;
/// Level given to silence, in dB.
pub const FLOOR_DB: f32 = -120.0;

pub fn decibels(level: f32) -> f32 {
    (20.0 * level.log10()).max(FLOOR_DB)
}

/// The frequency at `fraction` (0 to 1) of a logarithmic axis.
pub fn frequency_at(fraction: f32) -> f32 {
    LOWEST_HERTZ * (HIGHEST_HERTZ / LOWEST_HERTZ).powf(fraction)
}

/// Lowest and highest sample of each of `columns` slices, for each channel.
pub fn peaks(audio: &AudioBuffer, columns: usize) -> Vec<Vec<(f32, f32)>> {
    let frames = audio.frames();
    audio
        .channels
        .iter()
        .map(|channel| {
            (0..columns.min(frames))
                .map(|column| {
                    let columns = columns.min(frames);
                    let slice =
                        &channel[column * frames / columns..(column + 1) * frames / columns];
                    slice.iter().fold((0.0f32, 0.0f32), |(low, high), &s| {
                        (low.min(s), high.max(s))
                    })
                })
                .collect()
        })
        .collect()
}

/// Peak and RMS level of each channel over the `length` samples before `end`.
/// Outside of the sound is silence.
pub fn levels(audio: &AudioBuffer, end: usize, length: usize) -> Vec<(f32, f32)> {
    audio
        .channels
        .iter()
        .map(|channel| {
            let from = end.saturating_sub(length).min(channel.len());
            let slice = &channel[from..end.min(channel.len())];
            let peak = slice.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            let square: f32 = slice.iter().map(|s| s * s).sum();
            (peak, (square / length.max(1) as f32).sqrt())
        })
        .collect()
}

/// Computes spectra of [`WINDOW`] samples.
pub struct Analyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
}

impl Default for Analyzer {
    fn default() -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(WINDOW);
        // Hann window.
        let window = (0..WINDOW)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos())
            .collect();
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            window,
            fft,
        }
    }
}

impl Analyzer {
    /// Level in dB of each frequency bin around sample `center`, with all
    /// channels mixed. A full-scale sine reads about 0 dB.
    pub fn spectrum(&mut self, audio: &AudioBuffer, center: usize) -> Vec<f32> {
        let count = audio.channels.len().max(1) as f32;
        let start = center as i64 - (WINDOW / 2) as i64;
        for ((value, weight), at) in self.input.iter_mut().zip(&self.window).zip(start..) {
            let sum: f32 = usize::try_from(at).map_or(0.0, |at| {
                audio.channels.iter().filter_map(|c| c.get(at)).sum()
            });
            *value = sum / count * weight;
        }
        // The buffers have the sizes the plan asks for, so this cannot fail.
        if self.fft.process(&mut self.input, &mut self.output).is_err() {
            return Vec::new();
        }
        // The window halves the level, and half of it is in negative frequencies.
        let scale = 4.0 / WINDOW as f32;
        self.output
            .iter()
            .map(|bin| decibels(bin.norm() * scale))
            .collect()
    }
}

/// The loudest level of a spectrum between two frequencies.
pub fn band(spectrum: &[f32], sample_rate: u32, low: f32, high: f32) -> f32 {
    if spectrum.is_empty() {
        return FLOOR_DB;
    }
    let bin = |hertz: f32| (hertz * WINDOW as f32 / sample_rate as f32).round() as usize;
    let first = bin(low).min(spectrum.len() - 1);
    let last = bin(high).clamp(first, spectrum.len() - 1);
    spectrum[first..=last]
        .iter()
        .fold(FLOOR_DB, |a, &b| a.max(b))
}

/// Levels in dB over time and frequency: `columns` slices of the sound, each of
/// `rows` bands from low to high, stored column after column.
pub fn spectrogram(audio: &AudioBuffer, columns: usize, rows: usize) -> Vec<f32> {
    /// Windows looked at in a column, so long sounds are not only sampled.
    const PER_COLUMN: usize = 4;
    let mut analyzer = Analyzer::default();
    let frames = audio.frames();
    let mut levels = vec![FLOOR_DB; columns * rows];
    for (column, values) in levels.chunks_mut(rows.max(1)).enumerate() {
        let width = frames as f64 / columns as f64;
        let windows = ((width / WINDOW as f64).ceil() as usize).clamp(1, PER_COLUMN);
        for window in 0..windows {
            let at = (column as f64 + (window as f64 + 0.5) / windows as f64) * width;
            let spectrum = analyzer.spectrum(audio, at as usize);
            for (row, value) in values.iter_mut().enumerate() {
                let low = frequency_at(row as f32 / rows as f32);
                let high = frequency_at((row + 1) as f32 / rows as f32);
                *value = value.max(band(&spectrum, audio.sample_rate, low, high));
            }
        }
    }
    levels
}

/// Second order filter on one channel, as coefficients b then a.
fn biquad(samples: &mut [f64], [b0, b1, b2, a1, a2]: [f64; 5]) {
    let (mut first, mut second) = (0.0, 0.0);
    for sample in samples {
        let input = *sample;
        let output = b0 * input + first;
        first = b1 * input - a1 * output + second;
        second = b2 * input - a2 * output;
        *sample = output;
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

/// How loud the whole sound seems, in LUFS, after ITU-R BS.1770-4: silences
/// and quiet passages do not count. None if there is nothing but silence. A
/// mono sound counts as both sides, as it is played.
pub fn loudness(audio: &AudioBuffer) -> Option<f32> {
    /// Below this, a block is silence.
    const SILENCE: f64 = -70.0;
    /// Blocks this much under the others do not count, in LU.
    const QUIET: f64 = -10.0;
    let level = |energy: f64| -0.691 + 10.0 * energy.log10();
    let mean = |blocks: &[f64]| blocks.iter().sum::<f64>() / blocks.len() as f64;

    // Blocks last 400 ms, one starting every 100 ms.
    let hop = (audio.sample_rate as usize / 10).max(1);
    let frames = audio.frames();
    let mut energies = vec![0.0; frames / hop];
    let mut whole = 0.0;
    let sides = if audio.channels.len() == 1 { 2.0 } else { 1.0 };
    for channel in &audio.channels {
        let mut samples: Vec<f64> = channel.iter().map(|&s| f64::from(s)).collect();
        for coefficients in weighting(audio.sample_rate) {
            biquad(&mut samples, coefficients);
        }
        let energy = |samples: &[f64]| samples.iter().map(|s| s * s).sum::<f64>() * sides;
        whole += energy(&samples);
        for (sum, samples) in energies.iter_mut().zip(samples.chunks_exact(hop)) {
            *sum += energy(samples);
        }
    }
    let mut blocks: Vec<f64> = energies
        .windows(4)
        .map(|parts| parts.iter().sum::<f64>() / (4 * hop) as f64)
        .collect();
    if blocks.is_empty() {
        // Shorter than a block.
        blocks.push(whole / frames.max(1) as f64);
    }
    blocks.retain(|&energy| level(energy) > SILENCE);
    if blocks.is_empty() {
        return None;
    }
    let least = level(mean(&blocks)) + QUIET;
    blocks.retain(|&energy| level(energy) > least);
    Some(level(mean(&blocks)) as f32)
}

/// How a sound is brought to a level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalization {
    /// What its samples are multiplied by.
    pub gain: f32,
    /// Its peaks did not leave enough room for the loudness asked for.
    pub limited: bool,
}

/// What brings `audio` to `peak` dB or to `lufs`, without exceeding 0 dB. What
/// cannot be measured is left as it is.
pub fn normalization(audio: &AudioBuffer, measure: Measure, peak: f32, lufs: f32) -> Normalization {
    let from_decibels = |decibels: f32| 10f32.powf(decibels / 20.0);
    let samples = audio.channels.iter().flatten();
    let highest = samples.fold(0.0f32, |highest, s| highest.max(s.abs()));
    let untouched = Normalization {
        gain: 1.0,
        limited: false,
    };
    if highest <= 0.0 {
        return untouched;
    }
    match measure {
        Measure::Peak => Normalization {
            gain: from_decibels(peak.min(0.0)) / highest,
            limited: false,
        },
        Measure::Loudness => loudness(audio).map_or(untouched, |loudness| {
            let wanted = from_decibels(lufs - loudness);
            Normalization {
                gain: wanted.min(1.0 / highest),
                limited: wanted > 1.0 / highest,
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn tone(hertz: f32, amplitude: f32) -> AudioBuffer {
        let samples = (0..RATE)
            .map(|i| amplitude * (TAU * hertz * i as f32 / RATE as f32).sin())
            .collect();
        AudioBuffer {
            sample_rate: RATE,
            channels: vec![samples],
        }
    }

    #[test]
    fn a_tone_shows_at_its_frequency_and_level() {
        // Exactly on a bin.
        let hertz = 100.0 * RATE as f32 / WINDOW as f32;
        let spectrum = Analyzer::default().spectrum(&tone(hertz, 0.5), 24_000);
        let loudest = (0..spectrum.len())
            .max_by(|&a, &b| spectrum[a].total_cmp(&spectrum[b]))
            .unwrap();
        assert_eq!(loudest, 100);
        assert!((spectrum[100] - decibels(0.5)).abs() < 0.1);
        assert!(band(&spectrum, RATE, 8_000.0, 9_000.0) < -80.0);
        assert!(band(&spectrum, RATE, 1_000.0, 1_300.0) > -7.0);
    }

    #[test]
    fn measures_levels() {
        let audio = tone(1000.0, 0.5);
        let (peak, rms) = levels(&audio, 4800, 4800)[0];
        assert!((peak - 0.5).abs() < 0.001);
        assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.001);
        assert_eq!(levels(&audio, 0, 4800)[0], (0.0, 0.0));
        assert_eq!(levels(&audio, 1_000_000, 4800)[0].0, 0.0);
    }

    #[test]
    fn peaks_cover_the_whole_sound() {
        let audio = AudioBuffer {
            sample_rate: RATE,
            channels: vec![vec![0.1, -0.2, 0.3, -0.4, 1.5]],
        };
        assert_eq!(peaks(&audio, 2)[0], [(-0.2, 0.1), (-0.4, 1.5)]);
        // Not more columns than samples.
        assert_eq!(peaks(&audio, 100)[0].len(), 5);
    }

    #[test]
    fn a_spectrogram_follows_the_tone() {
        let levels = spectrogram(&tone(1000.0, 1.0), 10, 30);
        let column = &levels[5 * 30..6 * 30];
        let loudest = (0..30)
            .max_by(|&a, &b| column[a].total_cmp(&column[b]))
            .unwrap();
        let low = frequency_at(loudest as f32 / 30.0);
        let high = frequency_at((loudest + 1) as f32 / 30.0);
        assert!(low < 1100.0 && high > 900.0, "{low}..{high}");
    }

    /// A 997 Hz tone on both sides.
    fn steady(level: f32, seconds: f32, sample_rate: u32) -> AudioBuffer {
        let frames = (seconds * sample_rate as f32) as u32;
        let step = f64::from(TAU) * 997.0 / f64::from(sample_rate);
        let samples: Vec<f32> = (0..frames)
            .map(|i| level * (f64::from(i) * step).sin() as f32)
            .collect();
        AudioBuffer {
            sample_rate,
            channels: vec![samples.clone(), samples],
        }
    }

    #[test]
    fn measures_loudness() {
        // By definition, a full tone on one side is -3.01 LUFS: 0 on both.
        for rate in [44_100, 48_000, 96_000] {
            for (level, expected) in [(1.0, 0.0), (0.1, -20.0)] {
                let found = loudness(&steady(level, 3.0, rate)).unwrap();
                assert!((found - expected).abs() < 0.05, "{rate}: {found}");
            }
        }
        // One channel is played on both sides.
        let mut mono = steady(0.1, 3.0, 48_000);
        mono.channels.pop();
        assert!((loudness(&mono).unwrap() + 20.0).abs() < 0.05);
        // Shorter than a block.
        let short = loudness(&steady(0.1, 0.2, 48_000)).unwrap();
        assert!((short + 20.0).abs() < 0.2, "{short}");
        // Silence around does not count.
        let mut padded = steady(0.1, 10.0, 48_000);
        for channel in &mut padded.channels {
            channel.extend(vec![0.0; 480_000]);
        }
        assert!((loudness(&padded).unwrap() + 20.0).abs() < 0.1);
        for nothing in [steady(0.0, 1.0, 48_000), steady(0.0, 0.0, 48_000)] {
            assert_eq!(loudness(&nothing), None);
        }
    }

    #[test]
    fn normalizes_by_peak_or_loudness() {
        let sound = steady(0.1, 3.0, 48_000);
        let by = |measure, lufs| normalization(&sound, measure, -6.0, lufs);
        let peak = by(Measure::Peak, 0.0);
        assert!((peak.gain - 5.01).abs() < 0.02, "{peak:?}");
        let loud = by(Measure::Loudness, -14.0);
        assert!((loud.gain - 2.0).abs() < 0.02 && !loud.limited, "{loud:?}");
        // Its peak would be at 5 dB.
        let limited = by(Measure::Loudness, 5.0);
        assert!((limited.gain - 10.0).abs() < 0.02 && limited.limited);
        let silence = steady(0.0, 1.0, 48_000);
        for measure in [Measure::Peak, Measure::Loudness] {
            assert_eq!(normalization(&silence, measure, 0.0, -14.0).gain, 1.0);
        }
    }
}
