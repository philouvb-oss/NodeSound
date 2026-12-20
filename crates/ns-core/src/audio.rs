//! Audio held in memory.

/// Sample rate of a project, to which every source is converted.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Decoded audio: one buffer of samples per channel, all of the same length.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

impl AudioBuffer {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }
}
