//! Measures the delay that the sound system does not tell about: beeps are
//! played, and looked for in what the microphone hears.

use std::{
    collections::HashMap,
    f64::consts::{PI, TAU},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use ns_core::{AudioBuffer, Connection, Graph, Node, NodeKind, Plan, Port};

use crate::{AudioError, Microphone, Over, Player, Recorder};

/// When the beeps start, in seconds. Not regular, so that none is taken for
/// another.
const BEEPS: [f64; 8] = [0.4, 0.93, 1.55, 2.08, 2.75, 3.31, 3.86, 4.52];
const BEEP: f64 = 0.1;
/// Where a beep is looked for around its place, in seconds.
const EARLIEST: f64 = -0.05;
const LATEST: f64 = 0.35;
/// Beeps found at the same place, within this time, are not there by chance.
const SAME: f64 = 0.001;
const ENOUGH: usize = 3;
/// A sound card that does not play at all.
const STUCK: Duration = Duration::from_secs(10);

/// A sound that rises: easy to find, even when it is weak.
fn beep(sample_rate: u32) -> Vec<f32> {
    let rate = f64::from(sample_rate);
    let length = (BEEP * rate) as usize;
    let sample = |i: usize| {
        let time = i as f64 / rate;
        let level = 0.5 * (PI * time / BEEP).sin();
        (level * (TAU * (500.0 + 27_500.0 * time) * time).sin()) as f32
    };
    (0..length).map(sample).collect()
}

fn beeps(sample_rate: u32) -> Vec<f32> {
    let rate = f64::from(sample_rate);
    let mut sound = vec![0.0; ((LATEST + 5.0) * rate) as usize];
    for start in BEEPS {
        let start = (start * rate) as usize;
        for (out, sample) in sound[start..].iter_mut().zip(beep(sample_rate)) {
            *out = sample;
        }
    }
    sound
}

/// How late the beeps are in `heard`, which starts at `at`, in seconds.
fn delay(heard: &[f32], at: f64, sample_rate: u32) -> Option<f64> {
    let rate = f64::from(sample_rate);
    let beep = beep(sample_rate);
    let mut found: Vec<f64> = Vec::new();
    for start in BEEPS {
        let first = ((start + EARLIEST - at) * rate).round().max(0.0) as usize;
        let last = ((start + LATEST - at) * rate).round().max(0.0) as usize;
        let last = last.min(heard.len().saturating_sub(beep.len()));
        // Less than a quarter of the shortest wave between two tries.
        let likeness = |&place: &usize| {
            let there = heard[place..].iter().zip(&beep);
            there.map(|(a, b)| a * b).sum::<f32>().abs()
        };
        let best = (first..last)
            .step_by(2)
            .map(|place| (place, likeness(&place)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((place, likeness)) = best
            && likeness > 0.0
        {
            found.push(place as f64 / rate + at - start);
        }
    }
    found.sort_by(f64::total_cmp);
    let around = |&center: &f64| {
        let near = found.iter().filter(|&&f| (f - center).abs() <= SAME);
        near.count()
    };
    let center = found.iter().max_by_key(|center| around(center))?;
    (around(center) >= ENOUGH).then_some(*center)
}

/// Plays beeps for some seconds and listens. Returns how late they are, in
/// seconds, compared to what the sound system tells. None if they are not heard.
pub fn measure(microphone: &Microphone, sample_rate: u32) -> Result<Option<f64>, AudioError> {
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
    let sound = AudioBuffer {
        sample_rate,
        channels: vec![beeps(sample_rate)],
    };
    let clips = HashMap::from([(0, Arc::new(sound))]);
    let Ok(plan) = Plan::new(&graph, &clips, sample_rate) else {
        return Ok(None);
    };

    let recorder = Recorder::new(microphone, 1, sample_rate)?;
    let mut player = Player::new(sample_rate)?;
    let start = Instant::now();
    player.set_plan(plan);
    // The delays told are wrong when a stream has just started.
    thread::sleep(Duration::from_millis(500));
    recorder.listen(Over {
        clock: player.clock(),
        from: 0.0,
        correction: 0.0,
    });
    player.play();
    while player.playing() {
        if start.elapsed() > STUCK || player.failed() || recorder.failed() {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    }
    let take = recorder.stop();
    Ok(take.at.and_then(|at| delay(&take.samples, at, sample_rate)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn noise(length: usize) -> Vec<f32> {
        let mut state = 1u32;
        let next = |_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        (0..length).map(next).collect()
    }

    #[test]
    fn finds_beeps_weaker_than_the_noise() {
        let mut heard = noise(5 * RATE as usize);
        // From 30 ms on, 77 ms late.
        let late = 47 * 48;
        for (out, beep) in heard[late..].iter_mut().zip(beeps(RATE)) {
            *out = *out * 0.02 + beep * 0.01;
        }
        let found = delay(&heard, 0.03, RATE).unwrap();
        assert!((found - 0.077).abs() < 0.000_1, "{found}");
    }

    /// Plays beeps, which the preferred microphone must hear. CI has a virtual one:
    /// see `ci.yml`.
    #[test]
    #[ignore = "needs an audio output and a microphone that hears it"]
    fn hears_what_it_plays() {
        let microphones = crate::microphones().unwrap();
        let preferred = microphones.iter().find(|m| m.preferred);
        let preferred = preferred.expect("a microphone");
        // As the program asks: a busy computer may miss some beeps.
        let heard = (1..=3).any(|_| {
            let found = measure(preferred, RATE).unwrap();
            println!("{}: {found:?}", preferred.id);
            found.is_some()
        });
        assert!(heard);
    }

    #[test]
    fn finds_nothing_in_noise_or_silence() {
        assert_eq!(delay(&noise(3 * RATE as usize), 0.03, RATE), None);
        assert_eq!(delay(&vec![0.0; RATE as usize], 0.03, RATE), None);
        assert_eq!(delay(&[], 0.0, RATE), None);
    }
}
