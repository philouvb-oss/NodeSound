//! Brings a whole sound to a level.

use crate::{
    AudioBuffer, Measure, Stop,
    analysis::{Normalization, decibels, normalization},
    effects::{Limiter, limiter_lookahead},
    engine::MAX_BLOCK,
    loudness::{Energies, Meter},
};

/// Release of the limiter that holds the peaks, in milliseconds.
const RELEASE: f32 = 100.0;
/// Close enough to the loudness asked for, in LU.
const CLOSE: f32 = 0.05;
/// The most that is added to make up for what the limiter takes, in dB: more
/// would crush the sound.
const MOST: f32 = 6.0;
/// Times the sound is measured to find the gain.
const TRIES: usize = 5;

fn from_decibels(decibels: f32) -> f32 {
    10f32.powf(decibels / 20.0)
}

/// Brings `audio` to `peak` dB or to `lufs`. In loudness, a limiter holds the
/// true peak under `ceiling` dB; without one, the gain stops where the samples
/// would exceed 0 dB. Once `stop` is asked, the sound is left half done.
pub fn normalize(
    audio: &mut AudioBuffer,
    measure: Measure,
    peak: f32,
    lufs: f32,
    ceiling: Option<f32>,
    stop: &Stop,
) -> Normalization {
    if let (Measure::Loudness, Some(ceiling)) = (measure, ceiling) {
        return hold(audio, lufs, ceiling.clamp(-24.0, 0.0), stop);
    }
    let found = normalization(audio, measure, peak, lufs, stop);
    amplify(audio, found.gain);
    found
}

fn amplify(audio: &mut AudioBuffer, gain: f32) {
    for sample in audio.channels.iter_mut().flatten() {
        // Rounding could exceed 0 dB by a hair.
        *sample = (*sample * gain).clamp(-1.0, 1.0);
    }
}

fn hold(audio: &mut AudioBuffer, lufs: f32, ceiling: f32, stop: &Stop) -> Normalization {
    let mut found = Normalization {
        gain: 1.0,
        limited: false,
        reduction: 0.0,
    };
    let mut meter = Meter::new(audio.sample_rate);
    if let Some(left) = audio.channels.first() {
        let right = audio.channels.get(1).unwrap_or(left);
        for (left, right) in left.chunks(MAX_BLOCK).zip(right.chunks(MAX_BLOCK)) {
            if stop.asked() {
                return found;
            }
            meter.push(left, right);
        }
    }
    let before = meter.finish();
    let Some(loudness) = before.integrated else {
        return found;
    };
    let wanted = lufs - loudness;
    let highest = decibels(before.true_peak);
    if highest + wanted <= ceiling {
        found.gain = from_decibels(wanted);
        amplify(audio, found.gain);
        return found;
    }
    let mut gain = wanted;
    let mut missing = 0.0;
    for _ in 0..TRIES {
        let reached = limit(audio, gain, ceiling, false, stop).unwrap_or(lufs);
        missing = lufs - reached;
        let next = (gain + missing).clamp(wanted, wanted + MOST);
        if missing.abs() <= CLOSE || next == gain {
            break;
        }
        gain = next;
    }
    limit(audio, gain, ceiling, true, stop);
    found.gain = from_decibels(gain);
    found.limited = missing > 0.5;
    found.reduction = highest + gain - ceiling;
    found
}

/// The loudness of `audio` with `gain` dB more, held under `ceiling`; `write`
/// changes the sound into that one. Nothing else is kept in memory: a sound can
/// be long.
fn limit(
    audio: &mut AudioBuffer,
    gain: f32,
    ceiling: f32,
    write: bool,
    stop: &Stop,
) -> Option<f32> {
    let rate = audio.sample_rate;
    let frames = audio.frames();
    let gain = from_decibels(gain);
    // What goes in comes out that much later.
    let late = limiter_lookahead(rate);
    let mut limiter = Limiter::new(ceiling, RELEASE, true, rate);
    let mut energies = Energies::new(rate);
    let mut sides = [[0.0f32; MAX_BLOCK]; 2];
    for start in (0..frames + late).step_by(MAX_BLOCK) {
        if stop.asked() {
            return None;
        }
        let length = MAX_BLOCK.min(frames + late - start);
        for (index, side) in sides.iter_mut().enumerate() {
            let channel = audio.channels.get(index).or(audio.channels.first())?;
            for (at, sample) in side[..length].iter_mut().enumerate() {
                *sample = channel.get(start + at).map_or(0.0, |s| s * gain);
            }
        }
        let [left, right] = &mut sides;
        limiter.process(&mut left[..length], &mut right[..length]);
        // Silence comes out before the first sample.
        let skipped = late.saturating_sub(start).min(length);
        energies.push(&left[skipped..length], &right[skipped..length]);
        if write && skipped < length {
            // Behind what was read.
            let to = start + skipped - late;
            for (channel, side) in audio.channels.iter_mut().zip(&sides) {
                channel[to..to + length - skipped].copy_from_slice(&side[skipped..length]);
            }
        }
    }
    energies.integrated().map(|level| level as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Syllables of a tone at `level`, each with a peak at `peak`.
    fn voice(level: f32, peak: f32) -> Vec<f32> {
        (0..2 * RATE)
            .map(|i| {
                let turn = std::f32::consts::TAU * (i % 480) as f32 / 480.0;
                // One period out of eighty.
                let level = if i % 9_600 < 120 { peak } else { level };
                level * (4.0 * turn).sin()
            })
            .collect()
    }

    fn sound(channels: Vec<Vec<f32>>) -> AudioBuffer {
        AudioBuffer {
            sample_rate: RATE,
            channels,
        }
    }

    fn measure(audio: &AudioBuffer) -> (f32, f32) {
        let mut meter = Meter::new(RATE);
        meter.push(&audio.channels[0], audio.channels.last().unwrap());
        let found = meter.finish();
        (found.integrated.unwrap(), decibels(found.true_peak))
    }

    #[test]
    fn reaches_the_loudness_under_the_ceiling() {
        let quiet: Vec<f32> = voice(0.1, 0.8).iter().map(|s| s * 0.7).collect();
        for channels in [vec![voice(0.1, 0.8), quiet], vec![voice(0.1, 0.8)]] {
            for lufs in [-23.0, -16.0, -14.0] {
                let mut audio = sound(channels.clone());
                let found = normalize(
                    &mut audio,
                    Measure::Loudness,
                    0.0,
                    lufs,
                    Some(-1.0),
                    &Stop::default(),
                );
                let (loudness, peak) = measure(&audio);
                assert!((loudness - lufs).abs() < 0.15, "{loudness}, {lufs}");
                assert!(peak <= -0.95, "{peak}");
                assert!(!found.limited, "{found:?}");
                assert_eq!(audio.frames(), channels[0].len());
                assert_eq!(audio.channels.len(), channels.len());
                // The peaks only have to be held for the loudest.
                assert_eq!(found.reduction > 0.0, lufs > -20.0, "{lufs}: {found:?}");
            }
        }
    }

    #[test]
    fn keeps_the_time() {
        let mut samples = vec![0.0; 48_000];
        samples[20_000] = 0.5;
        samples[47_999] = -0.5;
        for sample in &mut samples[30_000..40_000] {
            *sample = 0.01;
        }
        let mut audio = sound(vec![samples]);
        let found = normalize(
            &mut audio,
            Measure::Loudness,
            0.0,
            -20.0,
            Some(-6.0),
            &Stop::default(),
        );
        assert!(found.reduction > 0.0);
        let out = &audio.channels[0];
        assert!(out[20_000] > 0.4 && out[47_999] < -0.4);
        assert!(out[19_999] == 0.0 && out[20_001] == 0.0 && out[29_999] == 0.0);
    }

    #[test]
    fn says_when_it_would_crush_the_sound() {
        let mut audio = sound(vec![voice(0.1, 0.1)]);
        let found = normalize(
            &mut audio,
            Measure::Loudness,
            0.0,
            -5.0,
            Some(-12.0),
            &Stop::default(),
        );
        assert!(found.limited, "{found:?}");
        assert!(measure(&audio).1 <= -11.95);
    }

    #[test]
    fn leaves_silence_alone() {
        for samples in [vec![0.0; 48_000], vec![]] {
            let mut audio = sound(vec![samples.clone(), samples.clone()]);
            let found = normalize(
                &mut audio,
                Measure::Loudness,
                0.0,
                -16.0,
                Some(-1.0),
                &Stop::default(),
            );
            assert_eq!(found.gain, 1.0);
            assert_eq!(audio.channels[0], samples);
        }
    }
}
