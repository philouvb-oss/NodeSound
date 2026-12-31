//! Play, pause and position, on top of a [`Plan`].

use crate::engine::{MAX_BLOCK, Plan};

/// Duration of the fades around a pause, a move or a change of the graph.
const FADE_SECONDS: f32 = 0.005;

/// Least time between two changes of the graph that need a fade. One follows
/// another while a setting is dragged: more often, the fades would buzz.
const SETTLE_SECONDS: f32 = 0.1;

pub struct Transport {
    plan: Option<Box<Plan>>,
    /// A plan that cannot follow the current one without a click: it waits for
    /// a silence.
    next: Option<Box<Plan>>,
    /// A plan replaced while playing, not handed back yet.
    retired: Option<Box<Plan>>,
    position: u64,
    playing: bool,
    /// Where to go once faded out.
    jump: Option<u64>,
    /// The part to repeat, from its first frame up to its last one, excluded.
    region: Option<(u64, u64)>,
    /// Current fade level, from 0 (silent) to 1.
    level: f32,
    fade: f32,
    /// Frames to keep silent while a new plan starts.
    hold: usize,
    /// Frames before the next change of the graph that needs a fade.
    settle: usize,
    settle_frames: usize,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl Transport {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            plan: None,
            next: None,
            retired: None,
            position: 0,
            playing: false,
            jump: None,
            region: None,
            level: 0.0,
            fade: 1.0 / (FADE_SECONDS * sample_rate as f32),
            hold: 0,
            settle: 0,
            settle_frames: (SETTLE_SECONDS * sample_rate as f32) as usize,
            left: vec![0.0; MAX_BLOCK],
            right: vec![0.0; MAX_BLOCK],
        }
    }

    /// Installs a new plan, now or after a short fade, and hands back the one
    /// that it replaces, so that it can be freed outside of the audio thread.
    /// See also [`Self::take_retired`].
    pub fn set_plan(&mut self, mut plan: Box<Plan>) -> Option<Box<Plan>> {
        let audible = self.audible();
        if let Some(current) = &mut self.plan {
            if self.next.is_some() || (audible && !plan.continues(current, self.position)) {
                return self.next.replace(plan);
            }
            plan.take_over(current);
        }
        self.plan.replace(plan)
    }

    /// Hands back a plan replaced since the last call. To be called after each
    /// [`Self::process`].
    pub fn take_retired(&mut self) -> Option<Box<Plan>> {
        self.retired.take()
    }

    pub fn play(&mut self) {
        // Playing from the end starts over.
        if self.position() >= self.frames() {
            self.seek(0);
        }
        self.playing = self.frames() > 0;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Pauses, then returns to the start.
    pub fn stop(&mut self) {
        self.playing = false;
        self.seek(0);
    }

    /// Goes to `position`, once faded out if something is heard.
    pub fn seek(&mut self, position: u64) {
        if self.audible() {
            self.jump = Some(position);
        } else {
            self.position = position;
            self.jump = None;
        }
    }

    /// Repeats a part of the sound, or no longer does. Playing past its end does
    /// not go back, but moving its end before what plays does.
    pub fn set_region(&mut self, region: Option<(u64, u64)>) {
        let position = self.position();
        if let (Some((_, old)), Some((start, end))) = (self.region, region)
            && self.playing
            && position < old
            && position >= end
        {
            self.seek(start);
        }
        self.region = region;
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Where it plays, or where it is about to go.
    pub fn position(&self) -> u64 {
        self.jump.unwrap_or(self.position)
    }

    fn audible(&self) -> bool {
        self.level > 0.0
    }

    fn frames(&self) -> u64 {
        self.plan.as_ref().map_or(0, |plan| plan.frames())
    }

    /// Does what waited for a silence.
    fn change(&mut self) {
        if self.next.is_none() && self.jump.is_none() {
            return;
        }
        if self.retired.is_none()
            && let Some(mut plan) = self.next.take()
        {
            if let Some(current) = &mut self.plan {
                plan.take_over(current);
            }
            self.hold = plan.lead();
            self.settle = self.settle_frames;
            self.retired = self.plan.replace(plan);
        }
        if let Some(position) = self.jump.take() {
            self.position = position;
            // The plan listens ahead by itself after a jump.
            self.hold = 0;
        }
        if let Some(plan) = &mut self.plan {
            plan.open_entries(true);
        }
    }

    /// Fills interleaved samples with `channels` per frame.
    pub fn process(&mut self, output: &mut [f32], channels: usize) {
        output.fill(0.0);
        let mut done = 0;
        let total = output.len() / channels;
        while done < total {
            if !self.audible() {
                self.change();
            }
            if !self.playing && !self.audible() {
                return;
            }
            let Some(plan) = &mut self.plan else {
                return;
            };
            let mut length = (total - done).min(MAX_BLOCK);
            // Frames needed to fade out. Rounding must not add one, else a
            // region would last longer.
            let way_out = (self.level / self.fade - 0.01).ceil().max(1.0) as usize;
            if let Some((start, end)) = self.region
                && self.playing
                && self.jump.is_none()
                && start < end
                && start < plan.frames()
            {
                let end = end.min(plan.frames());
                // It fades out just before the end, and jumps there.
                let turn = end.saturating_sub(way_out as u64);
                if (turn..end).contains(&self.position) {
                    self.jump = Some(start);
                } else if self.position < turn {
                    let left = usize::try_from(turn - self.position).unwrap_or(length);
                    // The fade in needs longer to undo as it goes.
                    let left = if self.level < 1.0 {
                        left.div_ceil(2)
                    } else {
                        left
                    };
                    length = length.min(left);
                }
            }
            // The callback before may not have handed a plan back.
            let waiting = self.next.is_some() && self.retired.is_none();
            if waiting && self.settle > 0 {
                length = length.min(self.settle);
            }
            let leaving = self.jump.is_some() || (waiting && self.settle == 0);
            if leaving {
                plan.open_entries(false);
                // Up to the silence, no further.
                length = length.min(way_out);
            }
            let (left, right) = (&mut self.left[..length], &mut self.right[..length]);
            plan.render(self.position, left, right);
            let target = if self.playing && !leaving { 1.0 } else { 0.0 };
            let chunk = &mut output[done * channels..(done + length) * channels];
            for (frame, (a, b)) in chunk
                .chunks_exact_mut(channels)
                .zip(left.iter().zip(right.iter()))
            {
                if self.hold > 0 {
                    self.hold -= 1;
                } else {
                    self.level += (target - self.level).clamp(-self.fade, self.fade);
                }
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
            if leaving && self.level < self.fade / 2.0 {
                // Rounding may leave almost nothing.
                self.level = 0.0;
            }
            done += length;
            self.settle = self.settle.saturating_sub(length);
            self.position += length as u64;
            if self.position >= plan.frames() && self.jump.is_none() {
                self.position = plan.frames();
                self.playing = false;
                self.level = 0.0;
            }
        }
        if !self.audible() {
            self.change();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, f32::consts::TAU, sync::Arc};

    use super::*;
    use crate::{
        AudioBuffer, FilterMode, NodeKind, Waveshape,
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

    /// Files through a chain of nodes, with a smooth sound: a jump between two
    /// samples can only come from a cut.
    fn chain(kinds: &[NodeKind]) -> Box<Plan> {
        let mut nodes = vec![file()];
        nodes.extend(kinds.iter().cloned());
        nodes.push(NodeKind::Output);
        let wires: Vec<_> = (1..nodes.len() as u32).map(|to| (to - 1, to, 0)).collect();
        hum(&nodes, &wires)
    }

    /// The same sound through a node with a control.
    fn driven(kind: NodeKind, control: NodeKind) -> Box<Plan> {
        // An oscillator takes no sound, but a pitch.
        let first = matches!(kind, NodeKind::Oscillator { .. });
        let mut wires = vec![(1, 2, 0), (3, 1, 1)];
        if !first {
            wires.push((0, 1, 0));
        }
        hum(&[file(), kind, NodeKind::Output, control], &wires)
    }

    fn hum(nodes: &[NodeKind], wires: &[(u32, u32, usize)]) -> Box<Plan> {
        // It starts from nothing: a real edge would be in the echoes.
        let hum = |time: usize| {
            let start = (time as f32 / 4800.0).min(1.0);
            (time as f32 * TAU * 50.0 / RATE as f32).cos() * 0.5 * start
        };
        thread_local! {
            static HUM: std::cell::OnceCell<Arc<AudioBuffer>> = const { std::cell::OnceCell::new() };
        }
        let clip = HUM.with(|cell| {
            let samples = || (0..10 * RATE as usize).map(hum).collect();
            let sound = || AudioBuffer {
                sample_rate: RATE,
                channels: vec![samples()],
            };
            cell.get_or_init(|| Arc::new(sound())).clone()
        });
        let clips = HashMap::from([(0, clip)]);
        Box::new(Plan::new(&graph(nodes, wires), &clips, RATE).unwrap())
    }

    /// Plays `blocks` callbacks, and adds them to `heard`.
    fn listen(transport: &mut Transport, heard: &mut Vec<f32>, blocks: usize) {
        for _ in 0..blocks {
            let mut output = vec![0.0; 1024];
            transport.process(&mut output, 1);
            transport.take_retired();
            heard.extend(output);
        }
    }

    /// The largest change between two samples.
    fn jump(heard: &[f32]) -> f32 {
        let pairs = heard.windows(2);
        pairs
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max)
    }

    /// A fade changes a sample by 1/240 of the level at most, the hum itself by
    /// less than that.
    const SMOOTH: f32 = 0.008;

    fn playing(kinds: &[NodeKind]) -> (Transport, Vec<f32>) {
        let mut transport = Transport::new(RATE);
        transport.set_plan(chain(kinds));
        transport.play();
        let mut heard = Vec::new();
        listen(&mut transport, &mut heard, 20);
        assert!(jump(&heard) < SMOOTH, "{} with {kinds:?}", jump(&heard));
        (transport, heard)
    }

    fn delay(time: f32, mix: f32) -> NodeKind {
        NodeKind::Delay {
            time,
            feedback: 0.4,
            mix,
        }
    }

    #[test]
    fn moving_while_playing_does_not_click() {
        for kinds in [vec![], vec![delay(0.1, 0.5)]] {
            let (mut transport, mut heard) = playing(&kinds);
            // Half a period away, where the hum is the opposite.
            for position in [100_480, 0, 200_000] {
                transport.seek(position);
                assert_eq!(transport.position(), position, "shown at once");
                listen(&mut transport, &mut heard, 15);
                assert!(transport.playing());
                let now = transport.position() - position;
                assert!((14_000..15 * 1024).contains(&now), "{now}");
            }
            let worst = jump(&heard);
            assert!(worst < SMOOTH, "{worst} with {kinds:?}");
            assert!(heard[heard.len() - 960..].iter().any(|s| s.abs() > 0.2));
        }
    }

    #[test]
    fn changing_the_graph_while_playing_does_not_click() {
        let invert = NodeKind::Invert {
            left: true,
            right: true,
        };
        let limiter = NodeKind::Limiter {
            ceiling: -12.0,
            release: 100.0,
            true_peak: true,
        };
        let trim = |head| NodeKind::Trim { head, tail: 0.0 };
        let fade = |fade_in| NodeKind::Fade {
            fade_in,
            fade_out: 0.0,
        };
        let reverb = |mix| NodeKind::Reverb {
            decay: 1.0,
            damping: 0.5,
            mix,
        };
        for (before, after) in [
            (vec![], vec![invert.clone()]),
            (vec![limiter.clone()], vec![]),
            (vec![], vec![limiter]),
            (vec![trim(0.0)], vec![trim(0.01)]),
            (vec![fade(0.0)], vec![fade(2.0)]),
            (vec![delay(0.1, 0.5)], vec![delay(0.06, 0.5)]),
            (vec![], vec![delay(0.1, 0.5)]),
            (vec![], vec![reverb(0.5)]),
            (vec![delay(0.1, 0.5)], vec![invert, delay(0.1, 0.5)]),
        ] {
            let (mut transport, mut heard) = playing(&before);
            transport.set_plan(chain(&after));
            listen(&mut transport, &mut heard, 20);
            let worst = jump(&heard);
            assert!(worst < SMOOTH, "{worst} from {before:?} to {after:?}");
            // It took the new plan, and is not silent.
            assert!(transport.next.is_none());
            let last = heard[heard.len() - 960..].iter();
            let peak = last.fold(0.0f32, |peak, s| peak.max(s.abs()));
            // The reverb almost cancels a pure low tone.
            assert!(peak > 0.01, "{peak} from {before:?} to {after:?}");
        }
    }

    #[test]
    fn settings_change_without_a_silence() {
        let gain = |db| NodeKind::Gain { db, depth: 1.0 };
        for (before, after) in [
            (gain(0.0), gain(-6.0)),
            (delay(0.1, 0.0), delay(0.1, 0.5)),
            (
                NodeKind::Trim {
                    head: 0.0,
                    tail: 0.0,
                },
                NodeKind::Trim {
                    head: 0.0,
                    tail: 2.0,
                },
            ),
        ] {
            let (mut transport, mut heard) = playing(&[before]);
            assert!(transport.set_plan(chain(&[after])).is_some(), "at once");
            assert_eq!(transport.level, 1.0);
            listen(&mut transport, &mut heard, 10);
            assert_eq!(transport.level, 1.0);
            assert!(jump(&heard) < SMOOTH);
        }
    }

    fn filter(frequency: f32, octaves: f32) -> NodeKind {
        NodeKind::Filter {
            mode: FilterMode::LowPass,
            frequency,
            q: 0.7,
            octaves,
        }
    }

    fn equalizer(low: f32, mid: f32) -> NodeKind {
        NodeKind::Equalizer {
            low,
            mid,
            mid_frequency: 100.0,
            high: 0.0,
        }
    }

    /// Moves a setting from end to end, again and again while playing. Ends
    /// with `plan(false)`.
    fn moved(name: &str, plan: &dyn Fn(bool) -> Box<Plan>) -> (Transport, Vec<f32>) {
        let mut transport = Transport::new(RATE);
        transport.set_plan(plan(false));
        transport.play();
        let mut heard = Vec::new();
        // Changes at different places in the period, some before the end of the
        // one before.
        for turn in 0..40 {
            listen(&mut transport, &mut heard, 1 + turn % 2);
            assert!(transport.set_plan(plan(turn % 2 == 0)).is_some());
            assert_eq!(transport.level, 1.0, "{name}: without a silence");
        }
        let worst = jump(&heard);
        assert!(worst < SMOOTH, "{name}: {worst}");
        (transport, heard)
    }

    #[test]
    fn moving_an_effect_or_a_control_does_not_click() {
        let compressor = |threshold, ratio| {
            chain(&[NodeKind::Compressor {
                threshold,
                ratio,
                attack: 10.0,
                release: 100.0,
                makeup: 0.0,
            }])
        };
        let limiter = |ceiling| {
            chain(&[NodeKind::Limiter {
                ceiling,
                release: 100.0,
                true_peak: true,
            }])
        };
        let delay = |feedback| {
            chain(&[NodeKind::Delay {
                time: 0.0301,
                feedback,
                mix: 0.5,
            }])
        };
        let reverb = |decay, damping| {
            chain(&[NodeKind::Reverb {
                decay,
                damping,
                mix: 1.0,
            }])
        };
        let volume = |control| {
            let gain = NodeKind::Gain {
                db: 0.0,
                depth: 1.0,
            };
            driven(gain, control)
        };
        let lfo = |rate| {
            volume(NodeKind::Lfo {
                wave: Waveshape::Sine,
                rate,
            })
        };
        let envelope = |sustain| {
            volume(NodeKind::Envelope {
                attack: 0.0,
                decay: 0.0,
                sustain,
                hold: 100.0,
                release: 0.0,
            })
        };
        let or = |on: bool, a: f32, b: f32| if on { a } else { b };
        moved("threshold", &|on| compressor(or(on, -40.0, -10.0), 4.0));
        moved("ratio", &|on| compressor(-30.0, or(on, 1.0, 20.0)));
        moved("ceiling", &|on| limiter(or(on, -20.0, -3.0)));
        moved("feedback", &|on| delay(or(on, 0.7, 0.0)));
        moved("decay", &|on| reverb(or(on, 0.1, 10.0), 0.5));
        moved("damping", &|on| reverb(5.0, or(on, 1.0, 0.0)));
        moved("rate of an LFO", &|on| lfo(or(on, 3.0, 4.7)));
        moved("sustain", &|on| envelope(or(on, 1.0, 0.0)));
    }

    #[test]
    fn moving_a_setting_does_not_click() {
        // Always at the same place.
        let steady = NodeKind::Envelope {
            attack: 0.0,
            decay: 0.0,
            sustain: 0.25,
            hold: 100.0,
            release: 0.0,
        };
        let controlled = |kind| driven(kind, steady.clone());
        let gain = |depth| controlled(NodeKind::Gain { db: 0.0, depth });
        let pan = |pan, depth| controlled(NodeKind::Pan { pan, depth });
        let oscillator = |depth| {
            controlled(NodeKind::Oscillator {
                wave: Waveshape::Sine,
                frequency: 50.0,
                level: -6.0,
                duration: 10.0,
                pitch: 0.0,
                depth,
            })
        };
        let alone = |kind| chain(&[kind]);
        type Make<'a> = &'a dyn Fn(bool) -> Box<Plan>;
        let settings: [(&str, Make); 8] = [
            ("depth of a volume", &|on| gain(f32::from(on))),
            ("pan", &|on| pan(f32::from(on), 0.0)),
            ("depth of a pan", &|on| pan(0.0, f32::from(on))),
            ("depth of an oscillator", &|on| oscillator(f32::from(on))),
            ("frequency", &|on| {
                alone(filter(if on { 60.0 } else { 9_000.0 }, 0.0))
            }),
            ("octaves", &|on| {
                controlled(filter(200.0, if on { -8.0 } else { 8.0 }))
            }),
            ("low", &|on| {
                alone(equalizer(if on { -12.0 } else { 0.0 }, 0.0))
            }),
            ("mid", &|on| {
                alone(equalizer(0.0, if on { -12.0 } else { 0.0 }))
            }),
        ];
        for (name, plan) in settings {
            let (mut transport, mut heard) = moved(name, plan);
            // It ends as if the setting had always been there.
            listen(&mut transport, &mut heard, 40);
            let mut always = Transport::new(RATE);
            always.set_plan(plan(false));
            always.play();
            let mut expected = Vec::new();
            listen(&mut always, &mut expected, heard.len() / 1024);
            let end = heard.len() - 4_096;
            let pairs = heard[end..].iter().zip(&expected[end..]);
            let apart = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(apart < 1e-4, "{name}: {apart}");
        }
    }

    #[test]
    fn what_does_not_move_sounds_exactly_the_same() {
        let sweep = NodeKind::Lfo {
            wave: Waveshape::Sine,
            rate: 3.0,
        };
        let controlled = [
            filter(400.0, 3.0),
            NodeKind::Pan {
                pan: 0.2,
                depth: 0.7,
            },
            NodeKind::Gain {
                db: -3.0,
                depth: 0.6,
            },
        ];
        let alone = [
            NodeKind::Compressor {
                threshold: -30.0,
                ratio: 4.0,
                attack: 10.0,
                release: 100.0,
                makeup: 6.0,
            },
            NodeKind::Limiter {
                ceiling: -12.0,
                release: 100.0,
                true_peak: true,
            },
            delay(0.03, 0.5),
            NodeKind::Reverb {
                decay: 2.0,
                damping: 0.5,
                mix: 0.5,
            },
        ];
        let controlled = controlled.map(|kind| (kind, true));
        for (kind, control) in controlled
            .into_iter()
            .chain(alone.map(|kind| (kind, false)))
        {
            let plan = || {
                if control {
                    driven(kind.clone(), sweep.clone())
                } else {
                    chain(std::slice::from_ref(&kind))
                }
            };
            let sound = |replaced: bool| {
                let mut transport = Transport::new(RATE);
                transport.set_plan(plan());
                transport.play();
                let mut heard = Vec::new();
                for _ in 0..30 {
                    listen(&mut transport, &mut heard, 1);
                    if replaced {
                        transport.set_plan(plan());
                    }
                }
                heard
            };
            assert!(sound(true) == sound(false), "{kind:?}");
        }
    }

    #[test]
    fn a_region_repeats_exactly_without_clicks() {
        // Also shorter than a callback, and up to the end of the sound.
        for (start, end) in [
            (20_000, 32_345),
            (20_000, 20_700),
            (470_000, 480_000),
            (470_000, 999_999),
        ] {
            let (mut transport, mut heard) = playing(&[]);
            transport.seek(start);
            transport.set_region(Some((start, end)));
            listen(&mut transport, &mut heard, 1);
            let length = end.min(480_000) - start;
            // The fade out before the first move.
            let mut expected = transport.position() - start;
            for _ in 0..60 {
                listen(&mut transport, &mut heard, 1);
                expected = (expected + 1024) % length;
                let now = transport.position() - start;
                // Fading out, it is already said to be at the start.
                let turning = now == 0 && expected + 240 >= length;
                assert!(now == expected || turning, "{now} for {expected}");
                assert!(transport.playing());
            }
            let worst = jump(&heard);
            assert!(worst < SMOOTH, "{worst} from {start} to {end}");
        }
    }

    #[test]
    fn a_region_only_holds_what_is_before_its_end() {
        let (mut transport, mut heard) = playing(&[]);
        // Played already: goes on.
        transport.set_region(Some((0, 10_000)));
        listen(&mut transport, &mut heard, 10);
        assert_eq!(transport.position(), 30 * 1024);
        // Moved before what plays: goes back.
        transport.set_region(Some((20_000, 100_000)));
        transport.set_region(Some((20_000, 25_000)));
        assert_eq!(transport.position(), 20_000);
        // Beyond the sound: as if there were none.
        transport.set_region(Some((600_000, 700_000)));
        transport.seek(479_000);
        listen(&mut transport, &mut heard, 4);
        assert!(!transport.playing());
    }

    #[test]
    fn dragging_a_time_keeps_the_sound() {
        let trim = |head| NodeKind::Trim { head, tail: 0.0 };
        let (mut transport, mut heard) = playing(&[trim(0.0)]);
        let start = heard.len();
        let (mut sent, mut back) = (0, 0);
        for step in 0..60 {
            sent += 1;
            back += usize::from(
                transport
                    .set_plan(chain(&[trim(f64::from(step) * 0.003)]))
                    .is_some(),
            );
            let mut output = vec![0.0; 1024];
            transport.process(&mut output, 1);
            back += usize::from(transport.take_retired().is_some());
            heard.extend(output);
        }
        listen(&mut transport, &mut heard, 10);
        assert!(jump(&heard) < SMOOTH);
        assert!(sent - back <= 1, "every plan comes back to be freed");
        // Most of the time at full level.
        let loud = heard[start..].chunks(960).filter(|period| {
            let peak = period.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            peak > 0.49
        });
        assert!(loud.count() * 10 > (heard.len() - start) / 960 * 7);
    }

    #[test]
    fn does_not_start_without_sound() {
        let mut transport = Transport::new(RATE);
        transport.play();
        assert!(!transport.playing());
    }
}
