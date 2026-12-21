//! Play, pause and position, on top of a [`Plan`].

use crate::engine::{MAX_BLOCK, Plan};

/// Duration of the fade when starting or pausing.
const FADE_SECONDS: f32 = 0.005;

pub struct Transport {
    plan: Option<Box<Plan>>,
    position: u64,
    playing: bool,
    /// Go back to the start once faded out.
    rewind: bool,
    /// Current fade level, from 0 (silent) to 1.
    level: f32,
    fade: f32,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl Transport {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            plan: None,
            position: 0,
            playing: false,
            rewind: false,
            level: 0.0,
            fade: 1.0 / (FADE_SECONDS * sample_rate as f32),
            left: vec![0.0; MAX_BLOCK],
            right: vec![0.0; MAX_BLOCK],
        }
    }

    /// Installs a new plan and hands back the old one, so that it can be freed
    /// outside of the audio thread.
    pub fn set_plan(&mut self, mut plan: Box<Plan>) -> Option<Box<Plan>> {
        if let Some(previous) = &mut self.plan {
            plan.take_over(previous);
        }
        self.plan.replace(plan)
    }

    pub fn play(&mut self) {
        self.rewind = false;
        // Playing from the end starts over.
        if self.position >= self.frames() {
            self.position = 0;
        }
        self.playing = self.frames() > 0;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Pauses, then returns to the start.
    pub fn stop(&mut self) {
        self.playing = false;
        if self.level > 0.0 {
            self.rewind = true;
        } else {
            self.position = 0;
        }
    }

    pub fn seek(&mut self, position: u64) {
        self.rewind = false;
        self.position = position;
        // Fade in from the new place.
        self.level = 0.0;
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    fn frames(&self) -> u64 {
        self.plan.as_ref().map_or(0, |plan| plan.frames())
    }

    /// Fills interleaved samples with `channels` per frame.
    pub fn process(&mut self, output: &mut [f32], channels: usize) {
        output.fill(0.0);
        for chunk in output.chunks_mut(MAX_BLOCK * channels) {
            let audible = self.playing || self.level > 0.0;
            let Some(plan) = self.plan.as_mut().filter(|_| audible) else {
                return;
            };
            let length = chunk.len() / channels;
            let (left, right) = (&mut self.left[..length], &mut self.right[..length]);
            plan.render(self.position, left, right);
            let target = if self.playing { 1.0 } else { 0.0 };
            for (frame, (a, b)) in chunk
                .chunks_exact_mut(channels)
                .zip(left.iter().zip(right.iter()))
            {
                self.level += (target - self.level).clamp(-self.fade, self.fade);
                let (a, b) = (a * self.level, b * self.level);
                match frame {
                    [mono] => *mono = ((a + b) / 2.0).clamp(-1.0, 1.0),
                    [first, second, ..] => {
                        *first = a.clamp(-1.0, 1.0);
                        *second = b.clamp(-1.0, 1.0);
                    }
                    [] => {}
                }
            }
            self.position += length as u64;
            if self.position >= plan.frames() {
                self.position = plan.frames();
                self.playing = false;
                self.level = 0.0;
            }
            if self.rewind && self.level == 0.0 {
                self.position = 0;
                self.rewind = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::{
        NodeKind,
        engine::tests::{RATE, constant, file, graph},
    };

    fn transport(frames: usize) -> Transport {
        let graph = graph(&[file(), NodeKind::Output], &[(0, 1, 0)]);
        let clips = HashMap::from([(0, constant(0.5, frames))]);
        let mut transport = Transport::new(RATE);
        let plan = Plan::new(&graph, &clips, RATE).unwrap();
        assert!(transport.set_plan(Box::new(plan)).is_none());
        transport
    }

    #[test]
    fn plays_until_the_end_then_starts_over() {
        let mut transport = transport(3000);
        let mut output = vec![9.0; 2 * 2048];
        transport.process(&mut output, 2);
        assert!(output.iter().all(|&s| s == 0.0), "silent before playing");

        transport.play();
        transport.process(&mut output, 2);
        assert!(output[0] < 0.01, "fades in");
        assert_eq!(output[2000], 0.5);
        assert_eq!(transport.position(), 2048);

        transport.process(&mut output, 2);
        assert!(!transport.playing());
        assert_eq!(transport.position(), 3000);
        assert_eq!(output[2 * 952], 0.0, "nothing after the end");

        transport.play();
        assert_eq!(transport.position(), 0);
    }

    #[test]
    fn pause_fades_out_and_holds_the_position() {
        let mut transport = transport(48_000);
        let mut output = vec![0.0; 1024];
        transport.play();
        transport.process(&mut output, 1);
        transport.pause();
        transport.process(&mut output, 1);
        assert!(output[0] > 0.4 && output[1023] == 0.0);
        let held = transport.position();
        transport.process(&mut output, 1);
        assert_eq!(transport.position(), held);
    }

    #[test]
    fn stop_fades_out_then_rewinds() {
        let mut transport = transport(48_000);
        let mut output = vec![0.0; 1024];
        transport.play();
        transport.process(&mut output, 1);
        transport.stop();
        transport.process(&mut output, 1);
        assert!(output[0] > 0.4, "no sudden cut");
        assert_eq!(transport.position(), 0);
    }

    #[test]
    fn does_not_start_without_sound() {
        let mut transport = Transport::new(RATE);
        transport.play();
        assert!(!transport.playing());
    }
}
