//! Processors that remember what they heard: filters, equalizer, gate,
//! ducking, de-esser, compressor, limiter, delay and reverberation.

use std::{
    collections::VecDeque,
    f32::consts::{FRAC_1_SQRT_2, TAU},
};

use crate::{FilterMode, NodeKind, loudness::Interpolator, synth::MAX_OCTAVES};

/// Longest delay between two echoes, in seconds.
pub const MAX_DELAY: f32 = 5.0;
/// Longest decay of the reverberation, in seconds.
pub const MAX_DECAY: f32 = 10.0;
pub const MAX_FEEDBACK: f32 = 0.95;
/// How far ahead a limiter or a gate listens, in seconds.
const LOOKAHEAD: f64 = 0.005;
/// How far ahead a ducking listens to the voice, in seconds.
const DUCK_LOOKAHEAD: f64 = 0.1;
/// How far under the threshold a voice has to fall to be over, in dB: a level
/// around the threshold does not make a gate flutter.
const HYSTERESIS: f32 = 6.0;
/// In milliseconds. Shorter, a low voice would be over within one of its waves.
const SHORTEST_HOLD: f32 = 10.0;
/// Longest tail kept after the end of a sound, in seconds.
const MAX_TAIL: f32 = 20.0;

/// Removes values too small to hear, which are very slow to compute with.
fn flush(value: f32) -> f32 {
    if value.abs() < 1e-20 { 0.0 } else { value }
}

fn from_decibels(decibels: f32) -> f32 {
    10f32.powf(decibels / 20.0)
}

/// Kind of one band.
#[derive(Clone, Copy, PartialEq)]
enum Band {
    Filter(FilterMode),
    Peak(f32),
    LowShelf(f32),
    HighShelf(f32),
}

/// The settings of a filter.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    band: Band,
    hertz: f32,
    q: f32,
}

impl Shape {
    fn new(band: Band, hertz: f32, q: f32, sample_rate: u32) -> Self {
        Self {
            band,
            hertz: hertz.clamp(10.0, sample_rate as f32 * 0.45),
            q: q.clamp(0.1, 20.0),
        }
    }

    /// `b0, b1, b2, a1, a2`, with `a0` already divided out. After the Audio EQ
    /// Cookbook by Robert Bristow-Johnson.
    fn coefficients(&self, sample_rate: u32) -> [f32; 5] {
        let rate = sample_rate as f32;
        let angle = TAU * self.hertz / rate;
        let (sin, cos) = angle.sin_cos();
        let alpha = sin / (2.0 * self.q);
        let [b0, b1, b2, a0, a1, a2] = match self.band {
            Band::Filter(mode) => {
                let [b0, b1, b2] = match mode {
                    FilterMode::LowPass => [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                    FilterMode::HighPass => [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                    FilterMode::BandPass => [alpha, 0.0, -alpha],
                    FilterMode::Notch => [1.0, -2.0 * cos, 1.0],
                };
                [b0, b1, b2, 1.0 + alpha, -2.0 * cos, 1.0 - alpha]
            }
            Band::Peak(db) => {
                let a = 10f32.powf(db / 40.0);
                [
                    1.0 + alpha * a,
                    -2.0 * cos,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos,
                    1.0 - alpha / a,
                ]
            }
            Band::LowShelf(db) | Band::HighShelf(db) => {
                let a = 10f32.powf(db / 40.0);
                let root = 2.0 * a.sqrt() * alpha;
                // The high shelf mirrors the low one.
                let sign = if matches!(self.band, Band::LowShelf(_)) {
                    1.0
                } else {
                    -1.0
                };
                let (plus, minus) = (a + 1.0, sign * (a - 1.0));
                [
                    a * (plus - minus * cos + root),
                    2.0 * a * (sign * (a - 1.0) - plus * cos),
                    a * (plus - minus * cos - root),
                    plus + minus * cos + root,
                    -2.0 * (sign * (a - 1.0) + plus * cos),
                    plus + minus * cos - root,
                ]
            }
        };
        [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
    }

    /// On the way to `other`: 0 is this one, 1 the other.
    fn towards(&self, other: &Self, way: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * way;
        // In octaves, as they are heard.
        let ratio = |a: f32, b: f32| a * (b / a).powf(way);
        Self {
            band: match (self.band, other.band) {
                (Band::Peak(a), Band::Peak(b)) => Band::Peak(mix(a, b)),
                (Band::LowShelf(a), Band::LowShelf(b)) => Band::LowShelf(mix(a, b)),
                (Band::HighShelf(a), Band::HighShelf(b)) => Band::HighShelf(mix(a, b)),
                (_, band) => band,
            },
            hertz: ratio(self.hertz, other.hertz),
            q: ratio(self.q, other.q),
        }
    }
}

/// Second order filter.
pub struct Biquad {
    shape: Shape,
    /// Those of `shape`.
    coefficients: [f32; 5],
    /// What it was before the last change of a setting.
    before: Shape,
    /// How far each channel has gone from `before` to `shape`, up to 1.
    change: [Glide; 2],
    sample_rate: u32,
    /// Memory of each channel.
    state: [[f32; 2]; 2],
}

impl Biquad {
    fn new(band: Band, hertz: f32, q: f32, sample_rate: u32) -> Self {
        let shape = Shape::new(band, hertz, q, sample_rate);
        let samples = RAMP_SECONDS * sample_rate as f32;
        Self {
            shape,
            coefficients: shape.coefficients(sample_rate),
            before: shape,
            change: [0, 1].map(|_| Glide::new(1.0, 1.0, samples)),
            sample_rate,
            state: [[0.0; 2]; 2],
        }
    }

    /// Changes at once what a control moves.
    fn set(&mut self, band: Band, hertz: f32, q: f32) {
        self.shape = Shape::new(band, hertz, q, self.sample_rate);
        self.coefficients = self.shape.coefficients(self.sample_rate);
    }

    fn process(&mut self, channel: usize, samples: &mut [f32]) {
        let mut coefficients = self.coefficients;
        let [mut first, mut second] = self.state[channel];
        let mut changing = self.change[channel].value < 1.0;
        for sample in samples {
            if changing {
                self.change[channel].next();
                changing = self.change[channel].value < 1.0;
                // Computed for every sample: larger steps are heard.
                coefficients = if changing {
                    self.heard(channel).coefficients(self.sample_rate)
                } else {
                    self.coefficients
                };
            }
            let [b0, b1, b2, a1, a2] = coefficients;
            let input = *sample;
            let output = b0 * input + first;
            first = flush(b1 * input - a1 * output + second);
            second = flush(b2 * input - a2 * output);
            *sample = output;
        }
        self.state[channel] = [first, second];
    }

    /// The settings in use, maybe on their way to the new ones.
    fn heard(&self, channel: usize) -> Shape {
        let done = self.change[channel].value;
        if done >= 1.0 {
            return self.shape;
        }
        // Leaves and arrives slowly.
        let way = done * done * (3.0 - 2.0 * done);
        self.before.towards(&self.shape, way)
    }

    /// Goes on from `old`, little by little if it had other settings.
    fn take_memory(&mut self, old: &Self, same_settings: bool) {
        self.state = old.state;
        if same_settings {
            self.before = old.before;
            for (new, old) in self.change.iter_mut().zip(&old.change) {
                new.take_memory(old);
            }
        } else {
            self.before = old.heard(0);
            self.change.iter_mut().for_each(|change| change.value = 0.0);
        }
    }
}

/// Time taken by a change of a setting.
const RAMP_SECONDS: f32 = 0.01;
/// Time taken to let the sound into an effect: that of the fades of the
/// playback.
const FADE_SECONDS: f32 = 0.005;

/// A setting that goes to its new value in small steps, to avoid clicks.
pub(crate) struct Glide {
    value: f32,
    target: f32,
    /// Largest change from one sample to the next.
    step: f32,
}

impl Glide {
    /// Already at `target`. A change of `range` takes `samples`.
    pub(crate) fn new(target: f32, range: f32, samples: f32) -> Self {
        Self {
            value: target,
            target,
            step: range / samples.max(1.0),
        }
    }

    pub(crate) fn next(&mut self) -> f32 {
        self.value += (self.target - self.value).clamp(-self.step, self.step);
        self.value
    }

    /// Starts from where the same setting was.
    pub(crate) fn take_memory(&mut self, old: &Self) {
        self.value = old.value;
    }
}

/// Goes on from the last value of a level that is computed anew with other
/// settings: the difference fades away.
pub(crate) struct Bridge {
    last: Option<f32>,
    /// The next value is the first with new settings.
    joining: bool,
    /// What is left of the difference.
    left: f32,
    step: f32,
    /// Time taken, in samples.
    samples: f32,
}

impl Bridge {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            last: None,
            joining: false,
            left: 0.0,
            step: 0.0,
            samples: RAMP_SECONDS * sample_rate as f32,
        }
    }

    /// The level to use instead of `value`: the same if no setting moved.
    pub(crate) fn cross(&mut self, value: f32) -> f32 {
        if std::mem::take(&mut self.joining)
            && let Some(last) = self.last
        {
            self.left = last - value;
            self.step = self.left.abs() / self.samples;
        }
        let level = if self.left == 0.0 {
            value
        } else {
            self.left -= self.left.clamp(-self.step, self.step);
            value + self.left
        };
        self.last = Some(level);
        level
    }

    pub(crate) fn reset(&mut self) {
        (self.last, self.joining, self.left) = (None, false, 0.0);
    }

    pub(crate) fn take_memory(&mut self, old: &Self, same_settings: bool) {
        (self.last, self.left, self.step) = (old.last, old.left, old.step);
        self.joining = old.joining || !same_settings;
    }
}

/// Lets the sound into an effect that repeats it. Closed around a cut, else
/// the cut would be heard again in the echoes.
struct Entry([Glide; 2]);

impl Entry {
    fn new(sample_rate: u32) -> Self {
        let samples = FADE_SECONDS * sample_rate as f32;
        Self([0, 1].map(|_| Glide::new(1.0, 1.0, samples)))
    }

    fn open(&mut self, open: bool) {
        for side in &mut self.0 {
            side.target = if open { 1.0 } else { 0.0 };
        }
    }

    /// Opens from nothing.
    fn restart(&mut self) {
        for side in &mut self.0 {
            (side.value, side.target) = (0.0, 1.0);
        }
    }
}

pub struct Compressor {
    threshold: f32,
    /// Part of the excess, in dB, that is removed.
    slope: f32,
    attack: f32,
    release: f32,
    makeup: Glide,
    /// For the threshold and the slope.
    bridge: Bridge,
    /// Level followed, linear.
    envelope: f32,
}

impl Compressor {
    /// Both channels are turned down together, to keep the stereo image.
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (a, b) in left.iter_mut().zip(right) {
            let level = a.abs().max(b.abs());
            let speed = if level > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope = flush(level + speed * (self.envelope - level));
            let over = 20.0 * self.envelope.log10() - self.threshold;
            let gain = if over > 0.0 {
                from_decibels(-over * self.slope)
            } else {
                1.0
            };
            let gain = self.bridge.cross(gain) * self.makeup.next();
            *a *= gain;
            *b *= gain;
        }
    }
}

/// Tells whether somebody speaks.
struct Detector {
    /// Levels from which there is a sound, and under which it is over.
    starts: f32,
    ends: f32,
    /// How many samples it lasts once the sound is too low.
    hold: u32,
    /// Samples left of them.
    left: u32,
}

impl Detector {
    fn new(threshold: f32, hold: u32) -> Self {
        let threshold = threshold.clamp(-80.0, 0.0);
        Self {
            starts: from_decibels(threshold),
            ends: from_decibels(threshold - HYSTERESIS),
            hold,
            left: 0,
        }
    }

    fn hears(&mut self, level: f32) -> bool {
        if level >= self.starts || (self.left > 0 && level >= self.ends) {
            self.left = self.hold;
        } else {
            self.left = self.left.saturating_sub(1);
        }
        self.left > 0
    }

    fn take_memory(&mut self, old: &Self) {
        self.left = old.left.min(self.hold);
    }
}

/// A level that goes from one value to another at a steady pace, in dB.
struct Ramp {
    /// Largest changes from one sample to the next.
    rise: f32,
    fall: f32,
    level: f32,
    /// The same as a factor.
    gain: f32,
}

impl Ramp {
    /// Covers `range` dB in `rise` or `fall` samples.
    fn new(range: f32, rise: f32, fall: f32, level: f32) -> Self {
        Self {
            rise: range.max(1.0) / rise,
            fall: range.max(1.0) / fall,
            level,
            gain: from_decibels(level),
        }
    }

    fn towards(&mut self, target: f32) -> f32 {
        if self.level != target {
            self.level += (target - self.level).clamp(-self.fall, self.rise);
            self.gain = from_decibels(self.level);
        }
        self.gain
    }

    fn set(&mut self, level: f32) {
        self.level = level;
        self.gain = from_decibels(level);
    }

    fn take_memory(&mut self, old: &Self) {
        (self.level, self.gain) = (old.level, old.gain);
    }
}

/// Listens ahead, so that it is already open when a word starts.
pub struct Gate {
    detector: Detector,
    ramp: Ramp,
    /// Level when closed, in dB.
    floor: f32,
    lines: [Line; 2],
}

impl Gate {
    /// Both channels are turned down together, to keep the stereo image. What
    /// comes out is what came in a lookahead earlier.
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (a, b) in left.iter_mut().zip(right) {
            let open = self.detector.hears(a.abs().max(b.abs()));
            let gain = self.ramp.towards(if open { 0.0 } else { self.floor });
            for (line, sample) in self.lines.iter_mut().zip([a, b]) {
                let passed = line.read();
                line.write(*sample);
                *sample = passed * gain;
            }
        }
    }

    /// Closed.
    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::reset);
        self.detector.left = 0;
        self.ramp.set(self.floor);
    }

    fn take_memory(&mut self, old: &mut Gate) {
        for (new, old) in self.lines.iter_mut().zip(&mut old.lines) {
            new.take_memory(old);
        }
        self.detector.take_memory(&old.detector);
        self.ramp.take_memory(&old.ramp);
    }
}

/// Turns music down while a voice speaks. The voice is given a
/// [`duck_lookahead`] early.
pub struct Duck {
    detector: Detector,
    ramp: Ramp,
    /// Level under the voice, in dB.
    floor: f32,
    /// Holds the voice back, so that the music starts to go down only as early
    /// as the attack needs.
    voice: Line,
}

impl Duck {
    fn process(&mut self, left: &mut [f32], right: &mut [f32], voice: Option<[&[f32]; 2]>) {
        for (index, (a, b)) in left.iter_mut().zip(right).enumerate() {
            let level = voice.map_or(0.0, |[a, b]| a[index].abs().max(b[index].abs()));
            let heard = self.voice.read();
            self.voice.write(level);
            let speaks = self.detector.hears(heard);
            let gain = self.ramp.towards(if speaks { self.floor } else { 0.0 });
            *a *= gain;
            *b *= gain;
        }
    }

    fn reset(&mut self) {
        self.voice.reset();
        self.detector.left = 0;
        self.ramp.set(0.0);
    }

    fn take_memory(&mut self, old: &mut Duck) {
        self.voice.take_memory(&mut old.voice);
        self.detector.take_memory(&old.detector);
        self.ramp.take_memory(&old.ramp);
    }
}

/// How many samples early a ducking hears the voice.
pub fn duck_lookahead(sample_rate: u32) -> usize {
    (DUCK_LOOKAHEAD * f64::from(sample_rate)).round() as usize
}

/// Turns the highs down while there are too many of them.
pub struct DeEsser {
    /// Keeps only the highs, to measure them.
    highs: Biquad,
    /// Turns them down in the sound.
    shelf: Biquad,
    hertz: f32,
    threshold: f32,
    reduction: f32,
    attack: f32,
    release: f32,
    /// Level of the highs, linear.
    envelope: f32,
}

impl DeEsser {
    /// Samples between two changes of level.
    const STEP: usize = 16;
    /// The shelf starts lower than what is measured, to be down there.
    const SHELF: f32 = 0.7;
    /// In milliseconds.
    const ATTACK: f32 = 1.0;
    const RELEASE: f32 = 60.0;

    /// Both channels are turned down together, to keep the stereo image.
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let blocks = left
            .chunks_mut(Self::STEP)
            .zip(right.chunks_mut(Self::STEP));
        for (left, right) in blocks {
            let mut highs = [[0.0; Self::STEP]; 2];
            let length = left.len();
            for (channel, sound) in [&*left, &*right].into_iter().enumerate() {
                highs[channel][..length].copy_from_slice(sound);
                self.highs.process(channel, &mut highs[channel][..length]);
            }
            for (a, b) in highs[0][..length].iter().zip(&highs[1]) {
                let level = a.abs().max(b.abs());
                let speed = if level > self.envelope {
                    self.attack
                } else {
                    self.release
                };
                self.envelope = flush(level + speed * (self.envelope - level));
            }
            let over = 20.0 * self.envelope.log10() - self.threshold;
            let band = Band::HighShelf(-over.clamp(0.0, self.reduction));
            self.shelf
                .set(band, self.hertz * Self::SHELF, FRAC_1_SQRT_2);
            self.shelf.process(0, left);
            self.shelf.process(1, right);
        }
    }

    fn reset(&mut self) {
        self.highs.state = [[0.0; 2]; 2];
        self.shelf.state = [[0.0; 2]; 2];
        self.envelope = 0.0;
    }

    fn take_memory(&mut self, old: &DeEsser) {
        let same = self.hertz == old.hertz;
        self.highs.take_memory(&old.highs, same);
        let same = same && self.threshold == old.threshold && self.reduction == old.reduction;
        self.shelf.take_memory(&old.shelf, same);
        self.envelope = old.envelope;
    }
}

/// Listens ahead, so that the level is already down when a peak comes.
pub struct Limiter {
    ceiling: f32,
    /// Nothing comes out above it. After the ceiling is lowered, it comes down
    /// with the gain, during a lookahead.
    highest: Glide,
    release: f64,
    /// Computes the levels between samples, if they count.
    interpolator: Option<Interpolator>,
    /// The last samples of each side.
    recent: [Recent; 2],
    /// Samples left during which something between them may exceed the ceiling.
    loud: usize,
    /// The sound, waiting for what comes after it to be heard.
    lines: [Line; 2],
    /// Peaks heard ahead that no later one exceeds, with their times, the
    /// highest first.
    peaks: VecDeque<(u64, f32)>,
    time: u64,
    /// Gain that falls at once and rises slowly: too slowly for `f32`, in
    /// which it would stop before 1.
    gain: f64,
    /// The last gains, averaged so that the level moves smoothly. Each is low
    /// enough for the sample coming out, and so is their mean.
    gains: Vec<f32>,
    sum: f64,
}

impl Limiter {
    pub(crate) fn new(ceiling: f32, release: f32, true_peak: bool, sample_rate: u32) -> Self {
        let window = lookahead(sample_rate) + 1;
        let held = limiter_lookahead(sample_rate) + 1;
        let release = f64::from(release.clamp(1.0, 5_000.0)) * 0.001 * f64::from(sample_rate);
        let ceiling = from_decibels(ceiling.clamp(-60.0, 0.0));
        Self {
            ceiling,
            highest: Glide::new(ceiling, 0.0, window as f32),
            release: (-1.0 / release).exp(),
            interpolator: true_peak.then(Interpolator::new),
            recent: [Recent::default(), Recent::default()],
            loud: 0,
            lines: [Line::new(held, held), Line::new(held, held)],
            peaks: VecDeque::with_capacity(window + 2),
            time: 0,
            gain: 1.0,
            gains: vec![1.0; window],
            sum: window as f64,
        }
    }

    /// Takes the next samples. Gives the level of the ones [`Recent::LATE`]
    /// earlier and of what follows them, up to the next ones.
    fn level(&mut self, a: f32, b: f32) -> f32 {
        self.recent[0].push(a);
        self.recent[1].push(b);
        let [first, second] = self.recent.each_ref().map(Recent::samples);
        let middle = Interpolator::MIDDLE;
        let level = first[middle].abs().max(second[middle].abs());
        let Some(interpolator) = &self.interpolator else {
            return level;
        };
        if a.abs().max(b.abs()) * interpolator.most > self.ceiling {
            self.loud = Interpolator::TAPS;
        }
        if self.loud == 0 {
            return level;
        }
        self.loud -= 1;
        let between = interpolator
            .highest(first)
            .max(interpolator.highest(second));
        level.max(between)
    }

    /// What comes out is what came in a lookahead earlier. Both channels are
    /// turned down together, to keep the stereo image.
    pub(crate) fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let window = self.gains.len() as u64;
        // What is between two samples holds for both: one sample more.
        let held = window + u64::from(self.interpolator.is_some());
        for (a, b) in left.iter_mut().zip(right) {
            let level = self.level(*a, *b);
            while self.peaks.back().is_some_and(|peak| peak.1 <= level) {
                self.peaks.pop_back();
            }
            self.peaks.push_back((self.time, level));
            while self.peaks.front().is_some_and(|p| p.0 + held <= self.time) {
                self.peaks.pop_front();
            }
            let highest = self.peaks.front().map_or(0.0, |peak| peak.1);
            let needed = if highest > self.ceiling {
                f64::from(self.ceiling / highest)
            } else {
                1.0
            };
            let risen = 1.0 - self.release * (1.0 - self.gain);
            // Back to exactly 1 in the end, to leave the sound untouched.
            let risen = if risen > 0.99999 { 1.0 } else { risen };
            self.gain = risen.min(needed);
            let oldest = &mut self.gains[(self.time % window) as usize];
            let newest = self.gain as f32;
            self.sum += f64::from(newest) - f64::from(*oldest);
            *oldest = newest;
            self.time += 1;
            let gain = (self.sum / window as f64) as f32;
            let most = self.highest.next();
            for (line, sample) in self.lines.iter_mut().zip([a, b]) {
                line.write(*sample);
                // Rounding could still exceed it.
                *sample = (line.read() * gain).clamp(-most, most);
            }
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::reset);
        self.recent = [Recent::default(), Recent::default()];
        self.loud = 0;
        self.peaks.clear();
        self.time = 0;
        self.gain = 1.0;
        self.highest.value = self.ceiling;
        self.gains.fill(1.0);
        self.sum = self.gains.len() as f64;
    }

    fn take_memory(&mut self, old: &mut Limiter) {
        if self.gains.len() != old.gains.len() {
            return;
        }
        for (new, old) in self.lines.iter_mut().zip(&mut old.lines) {
            new.take_memory(old);
        }
        std::mem::swap(&mut self.recent, &mut old.recent);
        // The gain takes a lookahead to come down to a lower ceiling.
        self.highest.value = old.highest.value.max(self.ceiling);
        self.highest.step = if self.ceiling == old.ceiling {
            old.highest.step
        } else {
            (self.highest.value - self.ceiling) / self.gains.len() as f32
        };
        self.loud = Interpolator::TAPS;
        std::mem::swap(&mut self.peaks, &mut old.peaks);
        std::mem::swap(&mut self.gains, &mut old.gains);
        (self.time, self.gain, self.sum) = (old.time, old.gain, old.sum);
    }
}

/// The last samples of a side, in one piece.
struct Recent {
    /// Each is written twice, so that they follow each other from any place.
    samples: [f32; 2 * Interpolator::TAPS],
    cursor: usize,
}

impl Default for Recent {
    fn default() -> Self {
        Self {
            samples: [0.0; 2 * Interpolator::TAPS],
            cursor: 0,
        }
    }
}

impl Recent {
    /// How long ago the sample in the middle came.
    const LATE: usize = Interpolator::TAPS - 1 - Interpolator::MIDDLE;

    fn push(&mut self, sample: f32) {
        self.samples[self.cursor] = sample;
        self.samples[self.cursor + Interpolator::TAPS] = sample;
        self.cursor = (self.cursor + 1) % Interpolator::TAPS;
    }

    /// The oldest first.
    fn samples(&self) -> &[f32] {
        &self.samples[self.cursor..self.cursor + Interpolator::TAPS]
    }
}

/// How many samples later a limiter gives what it hears: it needs the next
/// samples to know what is between two of them.
pub fn limiter_lookahead(sample_rate: u32) -> usize {
    lookahead(sample_rate) + Recent::LATE
}

/// How many samples later a gate gives what it hears.
pub fn lookahead(sample_rate: u32) -> usize {
    (LOOKAHEAD * f64::from(sample_rate)).round() as usize
}

/// A ring of past samples.
struct Line {
    samples: Vec<f32>,
    /// Where the next sample goes.
    cursor: usize,
    /// How many samples later it comes out.
    delay: usize,
}

impl Line {
    fn new(capacity: usize, delay: usize) -> Self {
        Self {
            samples: vec![0.0; capacity.max(1)],
            cursor: 0,
            delay: delay.clamp(1, capacity.max(1)),
        }
    }

    fn read(&self) -> f32 {
        let length = self.samples.len();
        self.samples[(self.cursor + length - self.delay) % length]
    }

    fn write(&mut self, value: f32) {
        self.samples[self.cursor] = flush(value);
        self.cursor = (self.cursor + 1) % self.samples.len();
    }

    fn reset(&mut self) {
        self.samples.fill(0.0);
    }

    /// Continues with the memory of another line of the same size.
    fn take_memory(&mut self, old: &mut Line) {
        if self.samples.len() == old.samples.len() {
            std::mem::swap(&mut self.samples, &mut old.samples);
            self.cursor = old.cursor;
        }
    }
}

pub struct Delay {
    lines: [Line; 2],
    feedback: [Glide; 2],
    mix: [Glide; 2],
    entry: Entry,
}

impl Delay {
    fn process(&mut self, channel: usize, samples: &mut [f32]) {
        let line = &mut self.lines[channel];
        for sample in samples {
            let echo = line.read();
            line.write(
                *sample * self.entry.0[channel].next() + echo * self.feedback[channel].next(),
            );
            let mix = self.mix[channel].next();
            *sample = *sample * (1.0 - mix) + echo * mix;
        }
    }
}

/// Delay lengths of the Freeverb reverberation, at 44.1 kHz.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALL_PASSES: [usize; 4] = [556, 441, 341, 225];
/// Added to the right side so that both sides differ.
const SPREAD: usize = 23;

struct Comb {
    line: Line,
    feedback: Glide,
    /// Low-pass in the loop: high frequencies die first.
    damped: f32,
}

struct Channel {
    combs: Vec<Comb>,
    all_passes: Vec<Line>,
}

pub struct Reverb {
    channels: [Channel; 2],
    damping: f32,
    mix: [Glide; 2],
    entry: Entry,
}

impl Reverb {
    fn new(decay: f32, damping: f32, mix: [Glide; 2], sample_rate: u32) -> Self {
        let decay = decay.clamp(0.1, MAX_DECAY);
        let ramp = RAMP_SECONDS * sample_rate as f32;
        let scale = |length: usize| length * sample_rate as usize / 44_100;
        let channel = |spread: usize| Channel {
            combs: COMBS
                .iter()
                .map(|&length| {
                    let length = scale(length + spread);
                    // Down by 60 dB after `decay` seconds.
                    let turns = decay * sample_rate as f32 / length as f32;
                    Comb {
                        line: Line::new(length, length),
                        feedback: Glide::new(10f32.powf(-3.0 / turns), 1.0, ramp),
                        damped: 0.0,
                    }
                })
                .collect(),
            all_passes: ALL_PASSES
                .iter()
                .map(|&length| Line::new(scale(length + spread), scale(length + spread)))
                .collect(),
        };
        Self {
            channels: [channel(0), channel(SPREAD)],
            damping: damping.clamp(0.0, 1.0) * 0.7,
            mix,
            entry: Entry::new(sample_rate),
        }
    }

    fn process(&mut self, channel: usize, samples: &mut [f32]) {
        let (entry, mix) = (&mut self.entry.0[channel], &mut self.mix[channel]);
        let channel = &mut self.channels[channel];
        for sample in samples {
            let input = *sample * entry.next() * 0.03;
            let mut wet = 0.0;
            for comb in &mut channel.combs {
                let out = comb.line.read();
                comb.damped = flush(out + (comb.damped - out) * self.damping);
                comb.line.write(input + comb.damped * comb.feedback.next());
                wet += out;
            }
            for line in &mut channel.all_passes {
                let held = line.read();
                line.write(wet + held * 0.5);
                wet = held - wet;
            }
            let mix = mix.next();
            *sample = *sample * (1.0 - mix) + wet * mix;
        }
    }
}

/// What is needed to move the frequency of a filter.
#[derive(PartialEq)]
pub struct Sweep {
    mode: FilterMode,
    hertz: f32,
    q: f32,
    /// Octaves per unit of the control.
    octaves: f32,
}

impl Sweep {
    /// Samples between two changes of frequency.
    const STEP: usize = 32;
}

pub enum Effect {
    /// Several bands in series: the equalizer.
    Bands(Vec<Biquad>),
    /// A filter and how its control moves it.
    Filter(Biquad, Sweep),
    Gate(Gate),
    Duck(Duck),
    DeEsser(DeEsser),
    Compressor(Compressor),
    Limiter(Box<Limiter>),
    Delay(Delay),
    Reverb(Box<Reverb>),
}

impl Effect {
    /// The processor of an effect node.
    pub fn new(kind: &NodeKind, sample_rate: u32) -> Option<Self> {
        let rate = sample_rate as f32;
        let samples = |milliseconds: f32| milliseconds.clamp(0.1, 5_000.0) * 0.001 * rate;
        let ramp = RAMP_SECONDS * rate;
        let mixed = |mix: f32| [0, 1].map(|_| Glide::new(mix.clamp(0.0, 1.0), 1.0, ramp));
        Some(match *kind {
            NodeKind::Filter {
                mode,
                frequency,
                q,
                octaves,
            } => Self::Filter(
                Biquad::new(Band::Filter(mode), frequency, q, sample_rate),
                Sweep {
                    mode,
                    hertz: frequency,
                    q,
                    octaves: octaves.clamp(-MAX_OCTAVES, MAX_OCTAVES),
                },
            ),
            NodeKind::Equalizer {
                low,
                mid,
                mid_frequency,
                high,
            } => {
                let band = |band, hertz, q| Biquad::new(band, hertz, q, sample_rate);
                let db = |db: f32| db.clamp(-24.0, 24.0);
                Self::Bands(vec![
                    band(Band::LowShelf(db(low)), 200.0, FRAC_1_SQRT_2),
                    band(Band::Peak(db(mid)), mid_frequency, 1.0),
                    band(Band::HighShelf(db(high)), 4_000.0, FRAC_1_SQRT_2),
                ])
            }
            NodeKind::Gate {
                threshold,
                reduction,
                attack,
                hold,
                release,
            } => {
                let reduction = reduction.clamp(0.0, 80.0);
                let line = || Line::new(lookahead(sample_rate), lookahead(sample_rate));
                Self::Gate(Gate {
                    detector: Detector::new(threshold, samples(hold.max(SHORTEST_HOLD)) as u32),
                    ramp: Ramp::new(reduction, samples(attack), samples(release), -reduction),
                    floor: -reduction,
                    lines: [line(), line()],
                })
            }
            NodeKind::Duck {
                threshold,
                reduction,
                attack,
                hold,
                release,
            } => {
                let reduction = reduction.clamp(0.0, 80.0);
                let ahead = duck_lookahead(sample_rate);
                // Down when the voice starts, if the attack is short enough.
                let early = (samples(attack) as usize).min(ahead);
                let hold = samples(hold.max(SHORTEST_HOLD)) as usize + early;
                Self::Duck(Duck {
                    detector: Detector::new(threshold, hold as u32),
                    ramp: Ramp::new(reduction, samples(release), samples(attack), 0.0),
                    floor: -reduction,
                    voice: Line::new(ahead, ahead - early),
                })
            }
            NodeKind::DeEsser {
                frequency,
                threshold,
                reduction,
            } => {
                let hertz = frequency.clamp(1_000.0, 16_000.0);
                let highs = Band::Filter(FilterMode::HighPass);
                let speed = |milliseconds: f32| (-1.0 / samples(milliseconds)).exp();
                Self::DeEsser(DeEsser {
                    highs: Biquad::new(highs, hertz, FRAC_1_SQRT_2, sample_rate),
                    // Its shape is set as the sound goes.
                    shelf: Biquad::new(Band::HighShelf(0.0), hertz, FRAC_1_SQRT_2, sample_rate),
                    hertz,
                    threshold: threshold.clamp(-80.0, 0.0),
                    reduction: reduction.clamp(0.0, 24.0),
                    attack: speed(DeEsser::ATTACK),
                    release: speed(DeEsser::RELEASE),
                    envelope: 0.0,
                })
            }
            NodeKind::Compressor {
                threshold,
                ratio,
                attack,
                release,
                makeup,
            } => {
                // How much of the old level remains after each sample.
                let speed = |milliseconds: f32| (-1.0 / samples(milliseconds)).exp();
                Self::Compressor(Compressor {
                    threshold: threshold.clamp(-60.0, 0.0),
                    slope: 1.0 - 1.0 / ratio.clamp(1.0, 100.0),
                    attack: speed(attack),
                    release: speed(release),
                    makeup: {
                        let makeup = from_decibels(makeup.clamp(0.0, 36.0));
                        Glide::new(makeup, makeup, ramp)
                    },
                    bridge: Bridge::new(sample_rate),
                    envelope: 0.0,
                })
            }
            NodeKind::Limiter {
                ceiling,
                release,
                true_peak,
            } => Self::Limiter(Box::new(Limiter::new(
                ceiling,
                release,
                true_peak,
                sample_rate,
            ))),
            NodeKind::Delay {
                time,
                feedback,
                mix,
            } => {
                let capacity = (MAX_DELAY * rate) as usize;
                let delay = (time.clamp(0.0, MAX_DELAY) * rate).round() as usize;
                Self::Delay(Delay {
                    lines: [Line::new(capacity, delay), Line::new(capacity, delay)],
                    feedback: mixed(feedback.clamp(0.0, MAX_FEEDBACK)),
                    mix: mixed(mix),
                    entry: Entry::new(sample_rate),
                })
            }
            NodeKind::Reverb {
                decay,
                damping,
                mix,
            } => Self::Reverb(Box::new(Reverb::new(
                decay,
                damping,
                mixed(mix),
                sample_rate,
            ))),
            _ => return None,
        })
    }

    /// Processes the next samples of both channels. Both sides of `control`
    /// drive the effect: the frequency of a filter, or the voice of a ducking.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], control: Option<[&[f32]; 2]>) {
        match self {
            Self::Filter(band, sweep) => {
                let Some([control, _]) = control else {
                    band.process(0, left);
                    band.process(1, right);
                    return;
                };
                let blocks = left
                    .chunks_mut(Sweep::STEP)
                    .zip(right.chunks_mut(Sweep::STEP))
                    .zip(control.chunks(Sweep::STEP));
                for ((left, right), control) in blocks {
                    let hertz = sweep.hertz * 2f32.powf(control[0] * sweep.octaves);
                    band.set(Band::Filter(sweep.mode), hertz, sweep.q);
                    band.process(0, left);
                    band.process(1, right);
                }
            }
            Self::Bands(bands) => {
                for band in bands {
                    band.process(0, left);
                    band.process(1, right);
                }
            }
            Self::Gate(gate) => gate.process(left, right),
            Self::Duck(duck) => duck.process(left, right, control),
            Self::DeEsser(de_esser) => de_esser.process(left, right),
            Self::Compressor(compressor) => compressor.process(left, right),
            Self::Limiter(limiter) => limiter.process(left, right),
            Self::Delay(delay) => {
                delay.process(0, left);
                delay.process(1, right);
            }
            Self::Reverb(reverb) => {
                reverb.process(0, left);
                reverb.process(1, right);
            }
        }
    }

    /// Forgets everything heard, after a jump in time.
    pub fn reset(&mut self) {
        match self {
            Self::Bands(bands) => bands.iter_mut().for_each(|b| b.state = [[0.0; 2]; 2]),
            Self::Filter(band, _) => band.state = [[0.0; 2]; 2],
            Self::Gate(gate) => gate.reset(),
            Self::Duck(duck) => duck.reset(),
            Self::DeEsser(de_esser) => de_esser.reset(),
            Self::Compressor(compressor) => {
                compressor.envelope = 0.0;
                compressor.bridge.reset();
            }
            Self::Limiter(limiter) => limiter.reset(),
            Self::Delay(delay) => delay.lines.iter_mut().for_each(Line::reset),
            Self::Reverb(reverb) => {
                for channel in &mut reverb.channels {
                    for comb in &mut channel.combs {
                        comb.line.reset();
                        comb.damped = 0.0;
                    }
                    channel.all_passes.iter_mut().for_each(Line::reset);
                }
            }
        }
    }

    fn entry(&mut self) -> Option<&mut Entry> {
        match self {
            Self::Delay(delay) => Some(&mut delay.entry),
            Self::Reverb(reverb) => Some(&mut reverb.entry),
            _ => None,
        }
    }

    /// Lets the sound in or not, little by little, if it will be repeated.
    pub fn open_entry(&mut self, open: bool) {
        if let Some(entry) = self.entry() {
            entry.open(open);
        }
    }

    /// Lets the sound in from nothing, after a jump in its middle.
    pub fn restart_entry(&mut self) {
        if let Some(entry) = self.entry() {
            entry.restart();
        }
    }

    /// Whether this one can go on from `old` without a jump in the sound.
    pub fn continues(&self, old: &Self) -> bool {
        match (self, old) {
            (Self::Bands(new), Self::Bands(old)) => new.len() == old.len(),
            (Self::Filter(_, new), Self::Filter(_, old)) => new.mode == old.mode,
            (Self::Limiter(new), Self::Limiter(old)) => {
                new.gains.len() == old.gains.len()
                    && new.interpolator.is_some() == old.interpolator.is_some()
            }
            // Its echoes come from another place.
            (Self::Delay(new), Self::Delay(old)) => new.lines[0].delay == old.lines[0].delay,
            _ => std::mem::discriminant(self) == std::mem::discriminant(old),
        }
    }

    /// Continues where `old`, the same node with other settings, was. Does not
    /// allocate.
    pub fn take_memory(&mut self, old: &mut Effect) {
        match (&mut *self, old) {
            (Self::Bands(new), Self::Bands(old)) if new.len() == old.len() => {
                for (new, old) in new.iter_mut().zip(old) {
                    let same = new.shape == old.shape;
                    new.take_memory(old, same);
                }
            }
            (Self::Filter(new, sweep), Self::Filter(old, old_sweep)) => {
                new.take_memory(old, sweep == old_sweep);
            }
            (Self::Gate(new), Self::Gate(old)) => new.take_memory(old),
            (Self::Duck(new), Self::Duck(old)) => new.take_memory(old),
            (Self::DeEsser(new), Self::DeEsser(old)) => new.take_memory(old),
            (Self::Compressor(new), Self::Compressor(old)) => {
                new.envelope = old.envelope;
                new.makeup.take_memory(&old.makeup);
                let same = new.threshold == old.threshold && new.slope == old.slope;
                new.bridge.take_memory(&old.bridge, same);
            }
            (Self::Limiter(new), Self::Limiter(old)) => new.take_memory(old),
            (Self::Delay(new), Self::Delay(old)) => {
                for (new, old) in new.feedback.iter_mut().zip(&old.feedback) {
                    new.take_memory(old);
                }
                for (new, old) in new.mix.iter_mut().zip(&old.mix) {
                    new.take_memory(old);
                }
                for (new, old) in new.entry.0.iter_mut().zip(&old.entry.0) {
                    new.take_memory(old);
                }
                for (new, old) in new.lines.iter_mut().zip(&mut old.lines) {
                    new.take_memory(old);
                }
            }
            (Self::Reverb(new), Self::Reverb(old)) => {
                for (new, old) in new.mix.iter_mut().zip(&old.mix) {
                    new.take_memory(old);
                }
                for (new, old) in new.entry.0.iter_mut().zip(&old.entry.0) {
                    new.take_memory(old);
                }
                for (new, old) in new.channels.iter_mut().zip(&mut old.channels) {
                    for (new, old) in new.combs.iter_mut().zip(&mut old.combs) {
                        new.line.take_memory(&mut old.line);
                        new.damped = old.damped;
                        new.feedback.take_memory(&old.feedback);
                    }
                    for (new, old) in new.all_passes.iter_mut().zip(&mut old.all_passes) {
                        new.take_memory(old);
                    }
                }
            }
            // Another effect under the same number.
            _ => self.restart_entry(),
        }
    }
}

/// How long a node keeps sounding after its input ends, in seconds.
pub fn tail(kind: &NodeKind) -> f32 {
    match *kind {
        NodeKind::Delay {
            time,
            feedback,
            mix,
        } => {
            if mix <= 0.0 {
                return 0.0;
            }
            let feedback = feedback.clamp(0.0, MAX_FEEDBACK);
            // Echoes until they are 60 dB down.
            let echoes = if feedback > 0.001 {
                (0.001f32.ln() / feedback.ln()).ceil() + 1.0
            } else {
                1.0
            };
            (time.clamp(0.0, MAX_DELAY) * echoes).min(MAX_TAIL)
        }
        NodeKind::Reverb { decay, mix, .. } if mix > 0.0 => decay.clamp(0.1, MAX_DECAY),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn tone(hertz: f32, amplitude: f32) -> Vec<f32> {
        (0..RATE)
            .map(|i| amplitude * (TAU * hertz * i as f32 / RATE as f32).sin())
            .collect()
    }

    fn run(kind: &NodeKind, input: &[f32]) -> Vec<f32> {
        let mut effect = Effect::new(kind, RATE).unwrap();
        let (mut left, mut right) = (input.to_vec(), input.to_vec());
        for (left, right) in left.chunks_mut(512).zip(right.chunks_mut(512)) {
            effect.process(left, right, None);
        }
        left
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    /// Level change in dB of a steady tone.
    fn response(kind: &NodeKind, hertz: f32) -> f32 {
        // RMS: at high frequencies, samples can miss the crests.
        let rms = |samples: &[f32]| {
            let half = &samples[RATE as usize / 2..];
            (half.iter().map(|s| s * s).sum::<f32>() / half.len() as f32).sqrt()
        };
        let input = tone(hertz, 0.25);
        20.0 * (rms(&run(kind, &input)) / rms(&input)).log10()
    }

    fn filter(mode: FilterMode) -> NodeKind {
        NodeKind::Filter {
            mode,
            frequency: 1_000.0,
            q: FRAC_1_SQRT_2,
            octaves: 2.0,
        }
    }

    #[test]
    fn filters_cut_their_side() {
        let low = filter(FilterMode::LowPass);
        assert!(response(&low, 100.0).abs() < 0.1);
        assert!((response(&low, 1_000.0) + 3.0).abs() < 0.1);
        assert!(response(&low, 10_000.0) < -35.0);
        let high = filter(FilterMode::HighPass);
        assert!(response(&high, 100.0) < -35.0);
        assert!(response(&high, 10_000.0).abs() < 0.1);
        let band = filter(FilterMode::BandPass);
        assert!(response(&band, 1_000.0).abs() < 0.1);
        assert!(response(&band, 100.0) < -15.0);
        let notch = filter(FilterMode::Notch);
        assert!(response(&notch, 1_000.0) < -40.0);
        assert!(response(&notch, 100.0).abs() < 0.2);
    }

    #[test]
    fn the_slowest_release_comes_back_whole() {
        let limiter = NodeKind::Limiter {
            ceiling: -12.0,
            release: 1_000.0,
            true_peak: true,
        };
        let mut input = vec![0.1; 14 * RATE as usize];
        input[0] = 1.0;
        let output = run(&limiter, &input);
        assert!(output[RATE as usize] < 0.09);
        assert_eq!(output[output.len() - 1], 0.1);
    }

    #[test]
    fn the_limiter_holds_what_is_between_samples() {
        // Tones whose crests fall between samples, noise, and lone peaks.
        let mut seed = 1u32;
        let sound: Vec<f32> = (0..3 * RATE)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 23) as f32 - 1.0;
                let turn = f64::from(i) / f64::from(RATE);
                let tone = |hertz: f64| (std::f64::consts::TAU * (hertz * turn + 0.125)).sin();
                match i / RATE {
                    0 => 1.5 * tone(12_000.0) as f32,
                    1 => 2.0 * noise,
                    _ if i % 5_000 < 2 => 1.4,
                    _ => 0.3 * tone(7_000.0) as f32,
                }
            })
            .collect();
        let true_peak = |true_peak: bool| {
            let limiter = NodeKind::Limiter {
                ceiling: -1.0,
                release: 50.0,
                true_peak,
            };
            let output = run(&limiter, &sound);
            assert!(peak(&output) <= from_decibels(-1.0));
            let mut meter = crate::loudness::Meter::new(RATE);
            meter.push(&output, &output);
            20.0 * meter.finish().true_peak.log10()
        };
        assert!(true_peak(false) > 0.5, "{}", true_peak(false));
        assert!(true_peak(true) <= -0.95, "{}", true_peak(true));
        // Not lower than needed.
        assert!(true_peak(true) > -1.1, "{}", true_peak(true));
    }

    #[test]
    fn a_new_ceiling_holds_after_a_lookahead() {
        let limiter = |ceiling| NodeKind::Limiter {
            ceiling,
            release: 100.0,
            true_peak: false,
        };
        let mut old = Effect::new(&limiter(0.0), RATE).unwrap();
        let input = tone(440.0, 3.0);
        let (mut left, mut right) = (input.clone(), input.clone());
        old.process(&mut left, &mut right, None);
        assert!(peak(&left) <= 1.0 && peak(&left) > 0.99);
        let mut new = Effect::new(&limiter(-12.0), RATE).unwrap();
        new.take_memory(&mut old);
        let (mut left, mut right) = (input.clone(), input);
        new.process(&mut left, &mut right, None);
        // It comes down from the old one without a cut.
        assert!(peak(&left[lookahead(RATE)..]) <= from_decibels(-12.0));
        assert!(peak(&left) < 1.0);
        // It went on from what was waiting.
        assert!(peak(&left[..lookahead(RATE)]) > 0.1);
    }

    fn gate(threshold: f32, reduction: f32) -> NodeKind {
        NodeKind::Gate {
            threshold,
            reduction,
            attack: 1.0,
            hold: 100.0,
            release: 100.0,
        }
    }

    #[test]
    fn the_gate_turns_down_what_is_quiet() {
        // 0.25 is -12 dB.
        assert!(response(&gate(-20.0, 30.0), 1_000.0).abs() < 1e-3);
        assert!((response(&gate(-6.0, 30.0), 1_000.0) + 30.0).abs() < 1e-3);
        assert!(response(&gate(-6.0, 0.0), 1_000.0).abs() < 1e-3);
        // A low voice does not close it between its waves.
        assert!(response(&gate(-13.0, 30.0), 50.0).abs() < 1e-3);
    }

    #[test]
    fn the_gate_waits_then_closes_gradually() {
        let mut input = vec![0.01; RATE as usize];
        // Opens it, then stays just under the threshold, then well under.
        input[0] = 0.2;
        input[1..10_000].fill(0.08);
        let output = run(&gate(-20.0, 20.0), &input);
        let late = lookahead(RATE);
        let level = |at: usize| output[at + late] / input[at];
        assert!((level(9_000) - 1.0).abs() < 1e-3, "{}", level(9_000));
        // Held 100 ms from there, less what was heard ahead.
        let end = 10_000 + 4_800 - late;
        assert!((level(end - 10) - 1.0).abs() < 1e-3);
        // Half of the way, in dB, after half of the release.
        assert!((level(end + 2_400) - from_decibels(-10.0)).abs() < 0.01);
        assert!((level(end + 5_000) - 0.1).abs() < 1e-3);
    }

    #[test]
    fn a_gate_changed_while_open_goes_on() {
        let mut old = Effect::new(&gate(-20.0, 80.0), RATE).unwrap();
        let input = tone(440.0, 0.5);
        old.process(&mut input.clone(), &mut input.clone(), None);
        let mut new = Effect::new(&gate(-30.0, 40.0), RATE).unwrap();
        new.take_memory(&mut old);
        let (mut left, mut right) = (input.clone(), input.clone());
        new.process(&mut left, &mut right, None);
        let late = lookahead(RATE);
        assert_eq!(left[..late], input[input.len() - late..]);
        assert_eq!(left[late..], input[..input.len() - late]);
    }

    fn de_esser(threshold: f32, reduction: f32) -> NodeKind {
        NodeKind::DeEsser {
            frequency: 6_000.0,
            threshold,
            reduction,
        }
    }

    #[test]
    fn the_de_esser_turns_down_loud_highs_only() {
        // Tones at -12 dB.
        let high = response(&de_esser(-30.0, 8.0), 9_000.0);
        assert!((high + 8.0).abs() < 0.7, "{high}");
        // No more than what is over the threshold.
        let little = response(&de_esser(-15.0, 8.0), 9_000.0);
        assert!((-4.0..-1.5).contains(&little), "{little}");
        assert!(response(&de_esser(-30.0, 8.0), 300.0).abs() < 0.05);
        // Quiet highs are as they were, to the last bit.
        let quiet = tone(9_000.0, 0.02);
        assert_eq!(run(&de_esser(-30.0, 8.0), &quiet), quiet);
    }

    #[test]
    fn the_de_esser_leaves_the_low_part_of_a_hiss() {
        // Both at once: the voice under the hiss keeps its level.
        let voice = tone(300.0, 0.25);
        let hiss = tone(9_000.0, 0.25);
        let both: Vec<f32> = voice.iter().zip(&hiss).map(|(a, b)| a + b).collect();
        let output = run(&de_esser(-30.0, 12.0), &both);
        // How much there is of a tone.
        let amount = |samples: &[f32], tone: &[f32]| {
            let half = RATE as usize / 2..;
            let product = samples[half.clone()].iter().zip(&tone[half.clone()]);
            let square: f32 = tone[half].iter().map(|s| s * s).sum();
            product.map(|(a, b)| a * b).sum::<f32>() / square
        };
        assert!((amount(&output, &voice) - 1.0).abs() < 0.02);
        assert!(amount(&output, &hiss).abs() < 0.35);
        // Once the hiss is over, the highs come back.
        let mut stops = both.clone();
        stops[24_000..].copy_from_slice(&tone(9_000.0, 0.02)[24_000..]);
        let output = run(&de_esser(-30.0, 12.0), &stops);
        assert!((peak(&output[40_000..]) - 0.02).abs() < 1e-3);
    }

    #[test]
    fn the_equalizer_moves_each_band() {
        let equalizer = |low, mid, high| NodeKind::Equalizer {
            low,
            mid,
            mid_frequency: 1_000.0,
            high,
        };
        for (kind, at) in [
            (equalizer(6.0, 0.0, 0.0), 30.0),
            (equalizer(0.0, 6.0, 0.0), 1_000.0),
            (equalizer(0.0, 0.0, 6.0), 16_000.0),
        ] {
            let db = response(&kind, at);
            assert!((db - 6.0).abs() < 0.5, "{at} Hz: {db}");
        }
        assert!(response(&equalizer(-12.0, 0.0, 0.0), 30.0) < -11.0);
        assert!(response(&equalizer(-12.0, 0.0, 0.0), 8_000.0).abs() < 0.2);
        // Each shelf leaves the other side alone, and is half way at its edge.
        for db in [-12.0, 12.0] {
            let treble = equalizer(0.0, 0.0, db);
            for hertz in [50.0, 300.0, 1_000.0] {
                assert!(response(&treble, hertz).abs() < 0.2, "{hertz} Hz");
            }
            assert!((response(&treble, 4_000.0) - db / 2.0).abs() < 0.2);
            assert!((response(&treble, 12_000.0) - db).abs() < 0.2);
            assert!((response(&equalizer(db, 0.0, 0.0), 200.0) - db / 2.0).abs() < 0.2);
        }
    }

    #[test]
    fn the_compressor_turns_down_what_is_loud() {
        let compressor = NodeKind::Compressor {
            threshold: -20.0,
            ratio: 4.0,
            attack: 1.0,
            release: 500.0,
            makeup: 0.0,
        };
        // 0 dB is 20 dB over: 15 dB are removed.
        let loud = peak(&run(&compressor, &tone(1_000.0, 1.0))[24_000..]);
        assert!((20.0 * loud.log10() + 15.0).abs() < 1.0, "{loud}");
        let quiet = peak(&run(&compressor, &tone(1_000.0, 0.05))[24_000..]);
        assert!((quiet - 0.05).abs() < 0.001);
    }

    #[test]
    fn the_delay_repeats_more_and_more_quietly() {
        let delay = NodeKind::Delay {
            time: 0.01,
            feedback: 0.5,
            mix: 0.5,
        };
        let mut impulse = vec![0.0; 2000];
        impulse[0] = 1.0;
        let output = run(&delay, &impulse);
        assert_eq!(output[0], 0.5);
        assert_eq!(output[480], 0.5);
        assert_eq!(output[960], 0.25);
        assert_eq!(peak(&output[1..480]), 0.0);
        // Ten echoes down to -60 dB, and the first one.
        assert!((tail(&delay) - 0.11).abs() < 1e-6);
    }

    #[test]
    fn the_reverberation_dies_away() {
        let reverb = NodeKind::Reverb {
            decay: 0.5,
            damping: 0.0,
            mix: 1.0,
        };
        let mut burst = tone(500.0, 0.5);
        burst[2_400..].fill(0.0);
        let output = run(&reverb, &burst);
        let early = peak(&output[3_000..6_000]);
        let late = peak(&output[30_000..33_000]);
        assert!(early > 0.01, "{early}");
        assert!(late < early / 100.0, "{early} then {late}");
    }
}
