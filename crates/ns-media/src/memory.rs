//! Keeps long sounds from filling the memory: the system would then stop
//! NodeSound, or freeze.

use std::fs;

use ns_core::{AudioBuffer, Plan, Stop, engine::MAX_BLOCK};

use crate::{MAX_SAMPLES, MediaError};

/// Left free for everything else, in bytes.
const RESERVE: u64 = 800 << 20;
/// Samples between two looks at the memory while a sound grows.
const OFTEN: usize = 1 << 24;

/// The bytes that programs can still take without the system slowing down. None
/// if it does not tell.
fn available() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    parse(&text)
}

fn parse(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kilobytes: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kilobytes * 1024)
}

/// Whether so many samples more can be held.
pub(crate) fn room(samples: usize) -> Result<(), MediaError> {
    let wanted = (samples as u64)
        .saturating_mul(size_of::<f32>() as u64)
        .saturating_add(RESERVE);
    match available() {
        Some(available) if available < wanted => Err(MediaError::Memory),
        _ => Ok(()),
    }
}

/// The same for a sound that grew from `before` to `after` samples, looked at
/// from time to time.
pub(crate) fn room_to_grow(before: usize, after: usize) -> Result<(), MediaError> {
    if before / OFTEN == after / OFTEN {
        return Ok(());
    }
    room(OFTEN)
}

/// The part that [`whole`] takes in the computation of a node.
pub(crate) const INPUT: f32 = 0.3;

/// Everything that `plan` plays. A sound with both sides alike comes with only
/// one, which takes half the memory. Given up with [`MediaError::Cancelled`]
/// once `stop` is asked.
pub fn whole(plan: &mut Plan, sample_rate: u32, stop: &Stop) -> Result<AudioBuffer, MediaError> {
    let frames = usize::try_from(plan.frames()).map_err(|_| MediaError::TooLong)?;
    if frames > MAX_SAMPLES {
        return Err(MediaError::TooLong);
    }
    let mut left = silence(frames)?;
    let mut right: Option<Vec<f32>> = None;
    let mut other = [0.0; MAX_BLOCK];
    for start in (0..frames).step_by(MAX_BLOCK) {
        if stop.asked() {
            return Err(MediaError::Cancelled);
        }
        stop.reached(INPUT * (start as f64 / frames as f64) as f32);
        let end = (start + MAX_BLOCK).min(frames);
        let block = &mut left[start..end];
        if let Some(right) = &mut right {
            plan.render(start as u64, block, &mut right[start..end]);
            continue;
        }
        let other = &mut other[..end - start];
        plan.render(start as u64, block, other);
        if block != other {
            // Both sides were alike so far.
            if frames.saturating_mul(2) > MAX_SAMPLES {
                return Err(MediaError::TooLong);
            }
            let mut side = silence(frames)?;
            side[..start].copy_from_slice(&left[..start]);
            side[start..end].copy_from_slice(other);
            right = Some(side);
        }
    }
    Ok(AudioBuffer {
        sample_rate,
        channels: [Some(left), right].into_iter().flatten().collect(),
    })
}

/// Zeros, if there is room for them.
fn silence(frames: usize) -> Result<Vec<f32>, MediaError> {
    room(frames)?;
    Ok(vec![0.0; frames])
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use ns_core::{Connection, Graph, Node, NodeKind, Port};

    use super::*;

    #[test]
    fn reads_the_memory_left() {
        let text = "MemTotal:  100 kB\nMemFree: 1 kB\nMemAvailable:    2048 kB\n";
        assert_eq!(parse(text), Some(2 << 20));
        assert_eq!(parse("MemTotal: 100 kB"), None);
        assert!(room(1000).is_ok());
        assert!(matches!(room(usize::MAX), Err(MediaError::Memory)));
    }

    #[test]
    fn a_sound_alike_on_both_sides_has_one() {
        let rate = 48_000;
        let ramp: Vec<f32> = (0..5000).map(|i| i as f32 / 5000.0).collect();
        let mut late = ramp.clone();
        late[3000] = -0.5;
        for (channels, sides) in [
            (vec![ramp.clone()], 1),
            (vec![ramp.clone(), ramp.clone()], 1),
            (vec![ramp.clone(), late.clone()], 2),
        ] {
            let node = |id, kind| Node {
                id,
                kind,
                pos: [0.0; 2],
                disabled: false,
            };
            let file = NodeKind::File {
                path: "a".to_owned(),
            };
            let graph = Graph {
                nodes: vec![node(0, file), node(1, NodeKind::Output)],
                connections: vec![Connection {
                    from: Port { node: 0, port: 0 },
                    to: Port { node: 1, port: 0 },
                }],
                ..Graph::default()
            };
            let audio = Arc::new(AudioBuffer {
                sample_rate: rate,
                channels: channels.clone(),
            });
            let clips = HashMap::from([(0, audio)]);
            let mut plan = Plan::audio(&graph, &clips, rate).unwrap();
            let found = whole(&mut plan, rate, &Stop::default()).unwrap();
            assert_eq!(found.channels, channels[..sides]);
        }
    }
}
