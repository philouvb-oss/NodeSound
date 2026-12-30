//! Removes the noise under a voice, with a network trained on voices.

use std::thread;

use nnnoiseless::DenoiseState;
use ns_core::{AudioBuffer, Stop};

use crate::{
    MediaError,
    stretch::{resample, tell},
};

/// The only rate that the network knows.
const RATE: u32 = 48_000;
const FRAME: usize = DenoiseState::FRAME_SIZE;
/// What comes out is late by this much.
const DELAY: usize = FRAME;
/// The network expects 16-bit levels.
const FULL: f32 = 32_768.0;

/// Removes the noise around a voice. `strength` goes from 0, where nothing
/// changes, to 1. Given up with [`MediaError::Cancelled`] once `stop` is asked.
pub fn voice(audio: AudioBuffer, strength: f32, stop: &Stop) -> Result<AudioBuffer, MediaError> {
    let strength = strength.clamp(0.0, 1.0);
    let frames = audio.frames();
    if frames == 0 || strength == 0.0 {
        return Ok(audio);
    }
    let rate = audio.sample_rate;
    let mut audio = if rate == RATE {
        audio
    } else {
        resample(audio, f64::from(rate) / f64::from(RATE), stop)?
    };
    // A mono source fills both sides alike: one is enough.
    let alike = audio.channels.windows(2).all(|pair| pair[0] == pair[1]);
    if alike {
        let sides = audio.channels.len();
        clean(&mut audio.channels[0], strength, stop);
        audio.channels = vec![audio.channels.swap_remove(0); sides];
    } else {
        thread::scope(|scope| {
            for channel in &mut audio.channels {
                scope.spawn(|| clean(channel, strength, stop));
            }
        });
    }
    if stop.asked() {
        return Err(MediaError::Cancelled);
    }
    if rate != RATE {
        audio = resample(audio, f64::from(RATE) / f64::from(rate), stop)?;
        audio.sample_rate = rate;
        for channel in &mut audio.channels {
            channel.resize(frames, 0.0);
        }
    }
    Ok(audio)
}

fn clean(sound: &mut [f32], strength: f32, stop: &Stop) {
    let mut state = DenoiseState::new();
    let (mut input, mut output) = ([0.0; FRAME], [0.0; FRAME]);
    // What comes out at `from` belongs `DELAY` earlier, already read.
    for from in (0..sound.len() + DELAY).step_by(FRAME) {
        if stop.asked() {
            return;
        }
        tell(stop, from.min(sound.len()), sound.len());
        for (at, sample) in (from..).zip(&mut input) {
            *sample = sound.get(at).map_or(0.0, |s| s * FULL);
        }
        state.process_frame(&mut output, &input);
        for (at, sample) in (from..).zip(&output) {
            if let Some(at) = at.checked_sub(DELAY)
                && let Some(kept) = sound.get_mut(at)
            {
                *kept += (sample / FULL - *kept) * strength;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A low rumble, as a fan makes.
    fn rumble(frames: usize, seed: u32) -> Vec<f32> {
        let (mut state, mut low) = (seed, 0.0);
        let next = |_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = (state >> 8) as f32 / (1 << 24) as f32 - 0.5;
            low += (white - low) * 0.05;
            low
        };
        (0..frames).map(next).collect()
    }

    fn power(sound: &[f32]) -> f32 {
        sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32
    }

    fn cleaned(sample_rate: u32, channels: &[Vec<f32>], strength: f32) -> Vec<Vec<f32>> {
        let audio = AudioBuffer {
            sample_rate,
            channels: channels.to_vec(),
        };
        let audio = voice(audio, strength, &Stop::default()).unwrap();
        assert_eq!(audio.sample_rate, sample_rate);
        audio.channels
    }

    #[test]
    fn removes_a_rumble_as_much_as_asked() {
        for rate in [48_000, 44_100] {
            let frames = 2 * rate as usize + 123;
            let sides = [rumble(frames, 1), rumble(frames, 2)];
            let second = rate as usize..frames - 500;
            let left = |strength| {
                let clean = cleaned(rate, &sides, strength);
                assert!(clean.iter().all(|side| side.len() == frames));
                assert_ne!(clean[0], clean[1]);
                power(&clean[0][second.clone()]) / power(&sides[0][second.clone()])
            };
            // 20 dB lower at least, then half as high.
            assert!(left(1.0) < 0.01, "{}", left(1.0));
            let half = left(0.5);
            assert!((0.2..0.3).contains(&half), "{half}");
        }
        let sound = [rumble(1_000, 1)];
        assert_eq!(cleaned(RATE, &sound, 0.0), sound);
    }

    #[test]
    fn what_is_kept_stays_in_place() {
        // Pulses of a voice, with their harmonics.
        let frames = 2 * RATE as usize;
        let sample = |at: usize| {
            let time = at as f32 / RATE as f32;
            let word = (time * 3.0).fract();
            let level = if word < 0.6 { 0.1 } else { 0.0 };
            let tone = |n: u8| (time * 140.0 * f32::from(n) * std::f32::consts::TAU).sin();
            level * (1..12).map(|n| tone(n) / f32::from(n)).sum::<f32>()
        };
        let sound: Vec<f32> = (0..frames).map(sample).collect();
        let clean = &cleaned(RATE, &[sound.clone(), sound.clone()], 1.0);
        assert_eq!(clean[0], clean[1]);
        let clean = &clean[0];
        assert_eq!(clean.len(), frames);
        // Closest without any shift, give or take a tenth of a millisecond.
        let middle = RATE as usize..frames - 1_000;
        let likeness = |shift: i64| {
            let pairs = middle.clone().map(|at| (at, (at as i64 + shift) as usize));
            pairs.map(|(a, b)| sound[a] * clean[b]).sum::<f32>()
        };
        let best = (-600..=600).max_by(|&a, &b| likeness(a).total_cmp(&likeness(b)));
        assert!(best.unwrap().abs() <= 5, "{best:?}");
    }
}
