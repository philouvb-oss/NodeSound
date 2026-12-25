//! Tells when a stream is heard or captured, from one stream to another.

use std::{
    sync::{
        LazyLock,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// The start of the time shared by all the streams.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

const NONE: i64 = i64::MIN;

/// When the first frame of something is, was or would be heard or captured, in
/// nanoseconds.
pub struct Clock(AtomicI64);

impl Default for Clock {
    fn default() -> Self {
        // Not to be done in an audio callback.
        LazyLock::force(&START);
        Self(AtomicI64::new(NONE))
    }
}

pub fn nanoseconds(frames: i64, sample_rate: u32) -> i64 {
    (i128::from(frames) * 1_000_000_000 / i128::from(sample_rate)) as i64
}

fn length(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX)
}

impl Clock {
    /// `frame` is heard in `delay` from now.
    pub fn heard(&self, frame: i64, sample_rate: u32, delay: Duration) {
        self.set(length(START.elapsed()) + length(delay) - nanoseconds(frame, sample_rate));
    }

    /// `frame` was captured `delay` ago.
    pub fn captured(&self, frame: i64, sample_rate: u32, delay: Duration) {
        self.set(length(START.elapsed()) - length(delay) - nanoseconds(frame, sample_rate));
    }

    pub fn set(&self, origin: i64) {
        self.0.store(origin, Relaxed);
    }

    /// Nothing is heard.
    pub fn clear(&self) {
        self.set(NONE);
    }

    pub fn get(&self) -> Option<i64> {
        Some(self.0.load(Relaxed)).filter(|&origin| origin != NONE)
    }
}
