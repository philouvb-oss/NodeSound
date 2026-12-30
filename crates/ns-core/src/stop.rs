//! Asking work done in another thread to stop.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Shared by some work and by those who may not need it any more. The work looks
/// at it from time to time.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    /// Asks the work to stop. This is not taken back.
    pub fn ask(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn asked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
