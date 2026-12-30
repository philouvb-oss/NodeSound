//! Something computed in a background thread, given up once not needed.

use std::{
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
    time::{Duration, Instant},
};

use eframe::egui;
use ns_core::Stop;

/// How long an outdated computation may still take to finish. While a setting
/// is moved, short ones are then heard and seen one after the other.
const PATIENCE: Duration = Duration::from_millis(300);

/// Stops when dropped.
pub struct Job<T> {
    receiver: Receiver<T>,
    stop: Stop,
    start: Instant,
}

/// How far a job is.
pub enum Progress<T> {
    Working,
    Done(T),
    /// Asked to stop, it did.
    Stopped,
    /// Ended without a result.
    Failed,
}

impl<T: Send + 'static> Job<T> {
    /// `work` looks from time to time whether it is to stop. The window is drawn
    /// again when it ends.
    pub fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&Stop) -> Option<T> + Send + 'static,
    ) -> Self {
        let (sender, receiver) = channel();
        let stop = Stop::default();
        let (asked, ctx) = (stop.clone(), ctx.clone());
        thread::spawn(move || {
            if let Some(result) = work(&asked) {
                // Failing to send only means that nobody waits for it.
                let _ = sender.send(result);
            }
            // The end is to be seen when drawn again.
            drop(sender);
            ctx.request_repaint();
        });
        Self {
            receiver,
            stop,
            start: Instant::now(),
        }
    }

    pub fn poll(&self) -> Progress<T> {
        match self.receiver.try_recv() {
            Ok(result) => Progress::Done(result),
            Err(TryRecvError::Empty) => Progress::Working,
            Err(TryRecvError::Disconnected) if self.stop.asked() => Progress::Stopped,
            Err(TryRecvError::Disconnected) => Progress::Failed,
        }
    }

    /// Tells that something else is wanted: stops, unless it is about to end.
    /// The next one is to wait for that end, which frees the memory.
    pub fn outdated(&self, ctx: &egui::Context) {
        if self.stop.asked() {
            return;
        }
        match PATIENCE.checked_sub(self.start.elapsed()) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            _ => self.stop.ask(),
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.ask();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Works until asked to stop.
    fn endless(ctx: &egui::Context) -> (Job<()>, Receiver<()>) {
        let (ended, end) = channel();
        let job = Job::start(ctx, move |stop| {
            while !stop.asked() {
                thread::sleep(Duration::from_millis(1));
            }
            let _ = ended.send(());
            None
        });
        (job, end)
    }

    #[test]
    fn an_outdated_job_has_a_moment_to_end() {
        let ctx = egui::Context::default();
        let (job, end) = endless(&ctx);
        job.outdated(&ctx);
        assert!(!job.stop.asked());
        assert!(matches!(job.poll(), Progress::Working));
        thread::sleep(PATIENCE);
        job.outdated(&ctx);
        end.recv_timeout(Duration::from_secs(10)).expect("stopped");
        let start = Instant::now();
        while matches!(job.poll(), Progress::Working) {
            assert!(start.elapsed() < Duration::from_secs(10), "never ended");
            thread::yield_now();
        }
        assert!(matches!(job.poll(), Progress::Stopped));
    }

    #[test]
    fn a_dropped_job_stops() {
        let (job, end) = endless(&egui::Context::default());
        drop(job);
        end.recv_timeout(Duration::from_secs(10)).expect("stopped");
    }
}
