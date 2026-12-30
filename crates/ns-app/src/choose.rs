//! The windows of the desktop that choose files. They are waited for in the
//! background: a window that does not answer looks frozen, and some desktops
//! then offer to end the program.
//!
//! One at a time is open. Whoever asked gives the same key to get the answer.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use eframe::egui::{self, Event, Id};
use rust_i18n::t;

use crate::job::{Job, Progress};

enum Choice {
    Open(Job<Vec<PathBuf>>),
    Made(Vec<PathBuf>),
}

type Slot = Arc<Mutex<Option<(Id, Choice)>>>;

/// Looks at the choice, which is kept with the window.
fn with<R>(ctx: &egui::Context, look: impl FnOnce(&mut Option<(Id, Choice)>) -> R) -> R {
    let slot = ctx.data_mut(|data| data.get_temp_mut_or_default::<Slot>(Id::NULL).clone());
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, choice)) = &mut *slot
        && let Choice::Open(job) = choice
    {
        match job.poll() {
            Progress::Working => {}
            Progress::Done(paths) => *choice = Choice::Made(paths),
            Progress::Stopped | Progress::Failed => *choice = Choice::Made(Vec::new()),
        }
    }
    look(&mut slot)
}

/// Opens a window with `dialog`, which gives nothing if the user gives up.
pub fn ask(ctx: &egui::Context, key: Id, dialog: impl FnOnce() -> Vec<PathBuf> + Send + 'static) {
    with(ctx, |slot| {
        // An answer that nobody took is of no use any more.
        if !matches!(slot, Some((_, Choice::Open(_)))) {
            *slot = Some((key, Choice::Open(Job::start(ctx, |_| Some(dialog())))));
        }
    });
}

/// The same for a single file or folder.
pub fn ask_one(
    ctx: &egui::Context,
    key: Id,
    dialog: impl FnOnce() -> Option<PathBuf> + Send + 'static,
) {
    ask(ctx, key, || dialog().into_iter().collect());
}

/// What was chosen, once: nothing inside if the user gave up.
pub fn answer(ctx: &egui::Context, key: Id) -> Option<Vec<PathBuf>> {
    with(ctx, |slot| {
        match slot.take_if(|(id, choice)| *id == key && matches!(choice, Choice::Made(_)))? {
            (_, Choice::Made(paths)) => Some(paths),
            (_, Choice::Open(_)) => None,
        }
    })
}

/// The same for a single file or folder.
pub fn answer_one(ctx: &egui::Context, key: Id) -> Option<PathBuf> {
    answer(ctx, key)?.into_iter().next()
}

pub fn is_open(ctx: &egui::Context) -> bool {
    with(ctx, |slot| matches!(slot, Some((_, Choice::Open(_)))))
}

/// Nothing can be done in this window until the other one is closed.
pub fn block(ctx: &egui::Context, input: &mut egui::RawInput) {
    if !is_open(ctx) {
        return;
    }
    input.dropped_files.clear();
    // What was held when the other window opened may be released.
    input.events.retain(|event| {
        matches!(
            event,
            Event::WindowFocused(_)
                | Event::PointerGone
                | Event::PointerButton { pressed: false, .. }
                | Event::Key { pressed: false, .. }
        )
    });
}

/// Tells why nothing answers.
pub fn show(ctx: &egui::Context) {
    if is_open(ctx) {
        egui::Modal::new(Id::unique("choosing")).show(ctx, |ui| {
            ui.label(t!("choose.waiting"));
        });
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc::channel,
        thread,
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn the_window_waits_for_the_choice() {
        let ctx = egui::Context::default();
        let (key, other) = (Id::unique("one"), Id::unique("other"));
        let (choose, chosen) = channel::<Vec<PathBuf>>();
        ask(&ctx, key, move || chosen.recv().unwrap_or_default());
        // Only one is open.
        ask(&ctx, other, || panic!("opened"));
        assert!(is_open(&ctx) && answer(&ctx, key).is_none());

        let click = |pressed| Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let input = || egui::RawInput {
            events: vec![click(true), click(false), Event::Text("a".into())],
            ..Default::default()
        };
        let mut blocked = input();
        block(&ctx, &mut blocked);
        assert_eq!(blocked.events, [click(false)]);

        choose.send(vec!["/a".into(), "/b".into()]).unwrap();
        let start = Instant::now();
        while is_open(&ctx) {
            assert!(start.elapsed() < Duration::from_secs(10), "still open");
            thread::yield_now();
        }
        let mut free = input();
        block(&ctx, &mut free);
        assert_eq!(free.events.len(), 3);
        assert_eq!(answer(&ctx, other), None);
        assert_eq!(answer(&ctx, key), Some(vec!["/a".into(), "/b".into()]));
        assert_eq!(answer(&ctx, key), None);

        // Given up.
        ask_one(&ctx, key, || None);
        while is_open(&ctx) {
            thread::yield_now();
        }
        assert_eq!(answer(&ctx, key), Some(Vec::new()));
    }
}
