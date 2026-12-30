//! The audio and video files used by the project, decoded in background threads.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use eframe::egui;
use ns_core::DEFAULT_SAMPLE_RATE;
use ns_media::{Clip, MediaError};

pub enum State {
    Loading,
    Ready(Clip),
    Failed(MediaError),
}

struct Entry {
    /// Tells apart successive loads of the same path.
    generation: u64,
    state: State,
}

/// A path, and whether it is loaded as a video.
type Key = (String, bool);

struct Loaded {
    key: Key,
    generation: u64,
    result: Result<Clip, MediaError>,
}

pub struct Library {
    entries: HashMap<Key, Entry>,
    generation: u64,
    sender: Sender<Loaded>,
    receiver: Receiver<Loaded>,
}

impl Default for Library {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            entries: HashMap::new(),
            generation: 0,
            sender,
            receiver,
        }
    }
}

impl Library {
    /// The state of a file, starting to load it if it is new.
    pub fn get(&mut self, path: &str, video: bool, ctx: &egui::Context) -> &State {
        let key = (path.to_owned(), video);
        if !self.entries.contains_key(&key) {
            self.load(key.clone(), ctx.clone());
        }
        &self.entries[&key].state
    }

    fn load(&mut self, key: Key, ctx: egui::Context) {
        self.generation += 1;
        let generation = self.generation;
        self.entries.insert(
            key.clone(),
            Entry {
                generation,
                state: State::Loading,
            },
        );
        let sender = self.sender.clone();
        thread::spawn(move || {
            let (path, video) = &key;
            let load = if *video {
                ns_media::load_video
            } else {
                ns_media::load
            };
            let result = load(Path::new(path), DEFAULT_SAMPLE_RATE);
            // Failing to send only means the window is closing.
            let _ = sender.send(Loaded {
                key,
                generation,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Collects the files that finished loading.
    pub fn poll(&mut self) {
        while let Ok(loaded) = self.receiver.try_recv() {
            if let Some(entry) = self.entries.get_mut(&loaded.key)
                && entry.generation == loaded.generation
            {
                entry.state = match loaded.result {
                    Ok(clip) => State::Ready(clip),
                    Err(error) => State::Failed(error),
                };
            }
        }
    }

    /// Makes the next `get` read the file again.
    pub fn forget(&mut self, path: &str) {
        self.entries.retain(|(known, _), _| known != path);
    }

    /// Reads again the files that were missing and are back, also those of a disk
    /// that stopped answering.
    pub fn retry_missing(&mut self) {
        self.entries.retain(|(path, _), entry| {
            let missing = matches!(&entry.state, State::Failed(error)
                if error.is_missing() || error.is_interrupted());
            !missing || !Path::new(path).exists()
        });
    }

    /// Releases the files no node uses any more.
    pub fn retain(&mut self, used: &HashSet<(&str, bool)>) {
        self.entries
            .retain(|(path, video), _| used.contains(&(path.as_str(), *video)));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn reports_the_result_of_a_load() {
        let mut library = Library::default();
        let ctx = egui::Context::default();
        let path = "/nonexistent/sound.wav";
        assert!(matches!(library.get(path, false, &ctx), State::Loading));
        let start = Instant::now();
        while matches!(library.get(path, false, &ctx), State::Loading) {
            assert!(start.elapsed() < Duration::from_secs(10), "never loaded");
            thread::yield_now();
            library.poll();
        }
        let State::Failed(error) = library.get(path, false, &ctx) else {
            panic!("loaded");
        };
        assert!(error.is_missing());
    }
}
