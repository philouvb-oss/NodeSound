//! Asking work done in another thread to stop, and knowing how far it is.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

/// Shared by some work and by those who may not need it any more. The work looks
/// at it from time to time, and may tell how far it is.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    asked: AtomicBool,
    /// Fraction done, as the bits of an `f32`.
    done: AtomicU32,
}

impl Stop {
    /// Asks the work to stop. This is not taken back.
    pub fn ask(&self) {
        self.0.asked.store(true, Ordering::Relaxed);
    }

    pub fn asked(&self) -> bool {
        self.0.asked.load(Ordering::Relaxed)
    }

    /// Tells the fraction done, from 0 to 1.
    pub fn reached(&self, done: f32) {
        self.0.done.store(done.to_bits(), Ordering::Relaxed);
    }

    /// The fraction last told. Not all works tell it.
    pub fn done(&self) -> f32 {
        f32::from_bits(self.0.done.load(Ordering::Relaxed))
    }
}
