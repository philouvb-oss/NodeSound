//! What the visualisation nodes show, computed from a whole sound.

use std::{f32::consts::TAU, sync::Arc};

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};

use crate::{AudioBuffer, Measure, Stop, loudness::integrated};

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

/// The lowest and highest samples of a sound, kept for slices of several
/// lengths: any part of it can be drawn without the sound itself.
pub struct Peaks {
    frames: usize,
    /// Samples in the shortest slices.
    finest: usize,
    /// For each channel, from the shortest slices to the longest, each
    /// [`Self::STEP`] times longer than the ones before.
    channels: Vec<Vec<Vec<(f32, f32)>>>,
}

impl Peaks {
    const STEP: usize = 4;
    /// Most slices kept for a channel, at the finest level.
    const MOST: usize = 1 << 20;

    pub fn new(audio: &AudioBuffer) -> Self {
        let frames = audio.frames();
        let finest = frames.div_ceil(Self::MOST).max(1).next_power_of_two();
        let around = |(low, high): (f32, f32), (a, b): (f32, f32)| (low.min(a), high.max(b));
        let channels = audio.channels.iter().map(|channel| {
            let slice = |slice: &[f32]| slice.iter().map(|&s| (s, s)).fold((0.0, 0.0), around);
            let mut levels = vec![channel.chunks(finest).map(slice).collect::<Vec<_>>()];
            while let Some(last) = levels.last()
                && last.len() > Self::STEP
            {
                let wider = last.chunks(Self::STEP);
                let wider = wider.map(|part| part.iter().copied().fold((0.0, 0.0), around));
                levels.push(wider.collect());
            }
            levels
        });
        Self {
            frames,
            finest,
            channels: channels.collect(),
        }
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Samples under which nothing more can be seen.
    pub fn finest(&self) -> usize {
        self.finest
    }

    /// Lowest and highest sample of each of `columns` slices of the `span`
    /// frames after `start`, for each channel.
    pub fn columns(&self, start: f64, span: f64, columns: usize) -> Vec<Vec<(f32, f32)>> {
        let width = span / columns.max(1) as f64;
        // Slices short enough for the ends of a column to be about right.
        let mut level = 0;
        let mut length = self.finest;
        while (length * Self::STEP * Self::STEP) as f64 <= width {
            length *= Self::STEP;
            level += 1;
        }
        let part = |levels: &Vec<Vec<(f32, f32)>>| {
            let level = level.min(levels.len() - 1);
            let length = (self.finest * Self::STEP.pow(level as u32)) as f64;
            let slices = &levels[level];
            let column = |column: usize| {
                let from = (start + column as f64 * width) / length;
                let to = (start + (column + 1) as f64 * width) / length;
                // Rounding must not take one more slice.
                let from = ((from + 1e-6) as usize).min(slices.len());
                let to = ((to - 1e-6).ceil() as usize).clamp(from, slices.len());
                let slices = slices[from..to].iter();
                slices.fold((0.0f32, 0.0f32), |(low, high), &(a, b)| {
                    (low.min(a), high.max(b))
                })
            };
            (0..columns).map(column).collect()
        };
        self.channels.iter().map(part).collect()
    }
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

/// Levels in dB over time and frequency: `columns` slices of the `span` frames
/// after `start`, each of `rows` bands from low to high, stored column after
/// column.
pub fn spectrogram(
    audio: &AudioBuffer,
    start: f64,
    span: f64,
    columns: usize,
    rows: usize,
) -> Vec<f32> {
    /// Windows looked at in a column, so long sounds are not only sampled.
    const PER_COLUMN: usize = 4;
    let mut analyzer = Analyzer::default();
    let mut levels = vec![FLOOR_DB; columns * rows];
    for (column, values) in levels.chunks_mut(rows.max(1)).enumerate() {
        let width = span / columns as f64;
        let windows = ((width / WINDOW as f64).ceil() as usize).clamp(1, PER_COLUMN);
        for window in 0..windows {
            let at = start + (column as f64 + (window as f64 + 0.5) / windows as f64) * width;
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

/// How a sound is brought to a level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalization {
    /// What its samples are multiplied by.
    pub gain: f32,
    /// Its peaks did not leave enough room for the loudness asked for.
    pub limited: bool,
    /// How far a limiter lowers the highest peak, in dB.
    pub reduction: f32,
}

/// What brings `audio` to `peak` dB or to `lufs`, without exceeding 0 dB. What
/// cannot be measured is left as it is. Means nothing once `stop` is asked.
pub fn normalization(
    audio: &AudioBuffer,
    measure: Measure,
    peak: f32,
    lufs: f32,
    stop: &Stop,
) -> Normalization {
    let from_decibels = |decibels: f32| 10f32.powf(decibels / 20.0);
    let samples = audio.channels.iter().flatten();
    let highest = samples.fold(0.0f32, |highest, s| highest.max(s.abs()));
    let untouched = Normalization {
        gain: 1.0,
        limited: false,
        reduction: 0.0,
    };
    if highest <= 0.0 {
        return untouched;
    }
    match measure {
        Measure::Peak => Normalization {
            gain: from_decibels(peak.min(0.0)) / highest,
            limited: false,
            reduction: 0.0,
        },
        Measure::Loudness => integrated(audio, stop).map_or(untouched, |loudness| {
            let wanted = from_decibels(lufs - loudness);
            Normalization {
                gain: wanted.min(1.0 / highest),
                limited: wanted > 1.0 / highest,
                reduction: 0.0,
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
        let peaks = Peaks::new(&audio);
        let drawn = |start, span, columns| peaks.columns(start, span, columns).remove(0);
        assert_eq!(drawn(0.0, 4.0, 2), [(-0.2, 0.1), (-0.4, 0.3)]);
        assert_eq!(drawn(0.0, 5.0, 1), [(-0.4, 1.5)]);
        // A part, with less than a sample in each column.
        assert_eq!(drawn(3.0, 1.0, 2), [(-0.4, 0.0); 2]);
        // Nothing after the end, nor in an empty sound.
        assert_eq!(drawn(4.0, 2.0, 2), [(0.0, 1.5), (0.0, 0.0)]);
        let empty = AudioBuffer {
            sample_rate: RATE,
            channels: vec![vec![]],
        };
        assert_eq!(Peaks::new(&empty).columns(0.0, 0.0, 1)[0], [(0.0, 0.0)]);
    }

    #[test]
    fn peaks_are_right_at_every_zoom() {
        // Every sample is different, and long enough for coarser slices.
        let frames = 3 * Peaks::MOST;
        let sample = |i: usize| (i * 7919 % 10_007) as f32 / 10_007.0 - 0.5;
        let audio = AudioBuffer {
            sample_rate: RATE,
            channels: vec![(0..frames).map(sample).collect()],
        };
        let peaks = Peaks::new(&audio);
        assert_eq!(peaks.finest(), 4);
        for (start, span) in [
            (0, frames),
            (1_000_000, 640),
            (123_456, 64_000),
            (77, 999_999),
        ] {
            let columns = peaks.columns(start as f64, span as f64, 64);
            for (column, &(low, high)) in columns[0].iter().enumerate() {
                let width = span as f64 / 64.0;
                let from = start as f64 + column as f64 * width;
                let extent = |margin: f64| {
                    let first = (from - margin).max(0.0) as usize;
                    let last = ((from + width + margin).ceil() as usize).min(frames);
                    let part = audio.channels[0][first..last].iter();
                    part.fold((0.0f32, 0.0f32), |(l, h), &s| (l.min(s), h.max(s)))
                };
                let (exact, wider) = (extent(-1.0), extent((width / 4.0).max(4.0)));
                assert!(low <= exact.0 && high >= exact.1, "misses something");
                assert!(low >= wider.0 && high <= wider.1, "shows its neighbours");
            }
        }
    }

    #[test]
    fn a_spectrogram_follows_the_tone() {
        let levels = spectrogram(&tone(1000.0, 1.0), 0.0, f64::from(RATE), 10, 30);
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
                let found = integrated(&steady(level, 3.0, rate), &Stop::default()).unwrap();
                assert!((found - expected).abs() < 0.05, "{rate}: {found}");
            }
        }
        // One channel is played on both sides.
        let mut mono = steady(0.1, 3.0, 48_000);
        mono.channels.pop();
        assert!((integrated(&mono, &Stop::default()).unwrap() + 20.0).abs() < 0.05);
        // Shorter than a block.
        let short = integrated(&steady(0.1, 0.2, 48_000), &Stop::default()).unwrap();
        assert!((short + 20.0).abs() < 0.2, "{short}");
        // Silence around does not count.
        let mut padded = steady(0.1, 10.0, 48_000);
        for channel in &mut padded.channels {
            channel.extend(vec![0.0; 480_000]);
        }
        assert!((integrated(&padded, &Stop::default()).unwrap() + 20.0).abs() < 0.1);
        for nothing in [steady(0.0, 1.0, 48_000), steady(0.0, 0.0, 48_000)] {
            assert_eq!(integrated(&nothing, &Stop::default()), None);
        }
    }

    #[test]
    fn normalizes_by_peak_or_loudness() {
        let sound = steady(0.1, 3.0, 48_000);
        let by = |measure, lufs| normalization(&sound, measure, -6.0, lufs, &Stop::default());
        let peak = by(Measure::Peak, 0.0);
        assert!((peak.gain - 5.01).abs() < 0.02, "{peak:?}");
        let loud = by(Measure::Loudness, -14.0);
        assert!((loud.gain - 2.0).abs() < 0.02 && !loud.limited, "{loud:?}");
        // Its peak would be at 5 dB.
        let limited = by(Measure::Loudness, 5.0);
        assert!((limited.gain - 10.0).abs() < 0.02 && limited.limited);
        let silence = steady(0.0, 1.0, 48_000);
        for measure in [Measure::Peak, Measure::Loudness] {
            assert_eq!(
                normalization(&silence, measure, 0.0, -14.0, &Stop::default()).gain,
                1.0
            );
        }
    }
}
