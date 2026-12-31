//! The audio and video files used by the project, decoded in background threads.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    panic::{self, AssertUnwindSafe},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, SystemTime},
};

use eframe::egui;
use ns_core::{DEFAULT_SAMPLE_RATE, Stop};
use ns_media::{Clip, MediaError};

pub enum State {
    Loading,
    Ready(Clip),
    Failed(MediaError),
}

/// How many times a file that another program is writing is read, and how long
/// to wait between two of them.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(1);

/// Tells a file from what it becomes once another program changed it: its date
/// and its size.
#[derive(Clone, Copy, PartialEq)]
struct Look(SystemTime, u64);

impl Look {
    /// None if it cannot be found.
    fn at(path: &str) -> Option<Self> {
        let data = fs::metadata(path).ok()?;
        Some(Self(data.modified().ok()?, data.len()))
    }
}

struct Entry {
    /// Tells apart successive loads of the same path.
    generation: u64,
    state: State,
    /// The file as it was read. None if it was not there, or is loading.
    look: Option<Look>,
    stop: Stop,
}

impl Drop for Entry {
    /// Nobody wants the file any more, or it is to be read again.
    fn drop(&mut self) {
        self.stop.ask();
    }
}

/// A path, and whether it is loaded as a video.
type Key = (String, bool);

struct Loaded {
    key: Key,
    generation: u64,
    look: Option<Look>,
    result: Result<Clip, MediaError>,
}

/// A load, and how its file was then.
type Seen = (Key, u64, Option<Look>);

/// A file to load.
struct Job {
    key: Key,
    generation: u64,
    stop: Stop,
    sender: Sender<Loaded>,
    ctx: egui::Context,
}

impl Job {
    /// Does the `work`. An error inside it goes to the error log: the next files
    /// are not to suffer from it, and nobody is to wait for this one.
    fn attempt(self, work: impl FnOnce(Self)) {
        let (sender, ctx) = (self.sender.clone(), self.ctx.clone());
        let failed = Loaded {
            key: self.key.clone(),
            generation: self.generation,
            look: Look::at(&self.key.0),
            result: Err(MediaError::Internal),
        };
        if panic::catch_unwind(AssertUnwindSafe(|| work(self))).is_err() {
            let _ = sender.send(failed);
            ctx.request_repaint();
        }
    }

    fn run(self) {
        let (path, video) = &self.key;
        let load = || {
            let load = if *video {
                ns_media::load_video_until
            } else {
                ns_media::load_until
            };
            load(Path::new(path), DEFAULT_SAMPLE_RATE, &self.stop)
        };
        if self.stop.asked() {
            return;
        }
        let mut look = Look::at(path);
        let mut result = load();
        for _ in 1..TRIES {
            if self.stop.asked() {
                return;
            }
            let now = Look::at(path);
            if now == look {
                break;
            }
            // Another program is writing it.
            drop(result);
            thread::sleep(PAUSE);
            look = Look::at(path);
            result = load();
        }
        // Failing to send only means the window is closing.
        let _ = self.sender.send(Loaded {
            key: self.key,
            generation: self.generation,
            look,
            result,
        });
        self.ctx.request_repaint();
    }
}

#[derive(Default)]
struct Waiting {
    jobs: VecDeque<Job>,
    /// Threads at work.
    threads: usize,
}

/// Loads a few files at a time, in the order in which they came. More would take
/// the memory that each one saw free, and would not be faster.
#[derive(Clone, Default)]
struct Queue(Arc<Mutex<Waiting>>);

impl Queue {
    /// How many files are loaded at a time.
    fn most() -> usize {
        thread::available_parallelism().map_or(2, |cores| cores.get().clamp(2, 4))
    }

    fn lock(&self) -> MutexGuard<'_, Waiting> {
        // Nothing is left half done under the lock.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, job: Job) {
        let mut waiting = self.lock();
        // Those that nobody wants any more would only take room.
        waiting.jobs.retain(|job| !job.stop.asked());
        waiting.jobs.push_back(job);
        if waiting.threads < Self::most() {
            waiting.threads += 1;
            let queue = self.clone();
            thread::spawn(move || queue.work());
        }
    }

    /// Loads what is waiting, until there is nothing left.
    fn work(&self) {
        loop {
            let job = {
                let mut waiting = self.lock();
                let Some(job) = waiting.jobs.pop_front() else {
                    waiting.threads -= 1;
                    return;
                };
                job
            };
            job.attempt(Job::run);
        }
    }
}

pub struct Library {
    queue: Queue,
    entries: HashMap<Key, Entry>,
    generation: u64,
    sender: Sender<Loaded>,
    receiver: Receiver<Loaded>,
    /// The files being looked at, in the background: gives those that changed.
    check: Option<Receiver<Vec<Seen>>>,
}

impl Default for Library {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self {
            queue: Queue::default(),
            entries: HashMap::new(),
            generation: 0,
            sender,
            receiver,
            check: None,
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
        let stop = Stop::default();
        self.entries.insert(
            key.clone(),
            Entry {
                generation,
                stop: stop.clone(),
                state: State::Loading,
                look: None,
            },
        );
        let job = Job {
            key,
            generation,
            stop,
            sender: self.sender.clone(),
            ctx,
        };
        self.queue.add(job);
    }

    /// Collects the files that finished loading. Gives those that another
    /// program changed: they are to be read again.
    pub fn poll(&mut self) -> Vec<String> {
        while let Ok(loaded) = self.receiver.try_recv() {
            if let Some(entry) = self.entries.get_mut(&loaded.key)
                && entry.generation == loaded.generation
            {
                entry.state = match loaded.result {
                    Ok(clip) => State::Ready(clip),
                    Err(error) => State::Failed(error),
                };
                entry.look = loaded.look;
            }
        }
        match self.check.as_ref().map(Receiver::try_recv) {
            Some(Ok(changed)) => {
                self.check = None;
                self.drop_changed(changed)
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.check = None;
                Vec::new()
            }
            Some(Err(TryRecvError::Empty)) | None => Vec::new(),
        }
    }

    /// The files that are read, or could not be.
    fn seen(&self) -> Vec<Seen> {
        self.entries
            .iter()
            .filter(|(_, entry)| !matches!(entry.state, State::Loading))
            .map(|(key, entry)| (key.clone(), entry.generation, entry.look))
            .collect()
    }

    /// Looks in the background for files that other programs changed: a disk may
    /// be slow to answer. [`Self::poll`] gives them.
    pub fn check(&mut self, ctx: &egui::Context) {
        let mut seen = self.seen();
        if self.check.is_some() || seen.is_empty() {
            return;
        }
        let (sender, receiver) = channel();
        self.check = Some(receiver);
        let ctx = ctx.clone();
        thread::spawn(move || {
            seen.retain(changed);
            // Failing to send only means the window is closing.
            let _ = sender.send(seen);
            ctx.request_repaint();
        });
    }

    /// The same at once, for what must not use an old sound.
    pub fn check_now(&mut self) -> Vec<String> {
        let mut seen = self.seen();
        seen.retain(changed);
        self.drop_changed(seen)
    }

    /// Makes the next `get` read these files again, unless this was done
    /// meanwhile.
    fn drop_changed(&mut self, changed: Vec<Seen>) -> Vec<String> {
        let mut paths = Vec::new();
        for (key, generation, _) in changed {
            let same = |entry: &Entry| entry.generation == generation;
            if self.entries.get(&key).is_some_and(same) {
                self.entries.remove(&key);
                paths.push(key.0);
            }
        }
        paths
    }

    /// Makes the next `get` read the file again.
    pub fn forget(&mut self, path: &str) {
        self.entries.retain(|(known, _), _| known != path);
    }

    /// Reads again the files that were missing and are back, also those of a disk
    /// that stopped answering.
    pub fn retry_missing(&mut self, ctx: &egui::Context) {
        self.entries.retain(
            |_, entry| !matches!(&entry.state, State::Failed(error) if error.is_interrupted()),
        );
        // Those that are back are among the changed ones.
        self.check(ctx);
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

/// Whether another program changed the file. If it is gone, what was read of it
/// is still of use.
fn changed((key, _, look): &Seen) -> bool {
    Look::at(&key.0).is_some_and(|now| Some(now) != *look)
}

#[cfg(test)]
pub mod tests {
    use std::time::Instant;

    use super::*;

    /// Writes a sound of so many frames, all at `level`.
    pub fn write_sound(path: &Path, frames: u32, level: i16) {
        let size = frames * 2;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        // Samples as they are, one channel.
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        for _ in 0..frames {
            bytes.extend(level.to_le_bytes());
        }
        fs::write(path, bytes).unwrap();
    }

    /// The length of a sound, once loaded. None if it cannot be read.
    fn frames(library: &mut Library, path: &str, ctx: &egui::Context) -> Option<usize> {
        let start = Instant::now();
        loop {
            library.poll();
            match library.get(path, false, ctx) {
                State::Loading => {}
                State::Ready(clip) => return Some(clip.audio.frames()),
                State::Failed(_) => return None,
            }
            assert!(start.elapsed() < Duration::from_secs(20), "never loaded");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn files_changed_by_others_are_read_again() {
        let folder = std::env::temp_dir().join(format!("nodesound-{}-look", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.wav");
        let path = file.to_str().unwrap();
        let ctx = egui::Context::default();
        let mut library = Library::default();
        // Looks, and waits for the answer.
        let look = |library: &mut Library| {
            library.check(&ctx);
            let start = Instant::now();
            let mut changed = Vec::new();
            while library.check.is_some() {
                assert!(start.elapsed() < Duration::from_secs(20), "no answer");
                changed.extend(library.poll());
            }
            changed
        };
        // It comes back, as from a disk that is plugged in.
        assert_eq!(frames(&mut library, path, &ctx), None);
        assert!(look(&mut library).is_empty());
        write_sound(&file, 1000, 100);
        assert_eq!(look(&mut library), [path]);
        assert_eq!(frames(&mut library, path, &ctx), Some(1000));
        assert!(look(&mut library).is_empty(), "nothing changed");
        assert!(library.check_now().is_empty());

        write_sound(&file, 2000, 100);
        assert_eq!(library.check_now(), [path]);
        assert_eq!(frames(&mut library, path, &ctx), Some(2000));
        // The same size: only the date tells.
        write_sound(&file, 2000, 200);
        let later = SystemTime::now() + Duration::from_secs(5);
        let opened = fs::File::options().write(true).open(&file).unwrap();
        opened.set_modified(later).unwrap();
        assert_eq!(look(&mut library), [path]);
        assert_eq!(frames(&mut library, path, &ctx), Some(2000));

        // Gone: the sound that was read stays.
        fs::remove_file(&file).unwrap();
        assert!(look(&mut library).is_empty());
        assert_eq!(frames(&mut library, path, &ctx), Some(2000));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_few_files_are_loaded_at_a_time() {
        let folder = std::env::temp_dir().join(format!("nodesound-{}-queue", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.wav");
        write_sound(&file, 480_000, 100);
        // The same file under many names.
        let paths: Vec<String> = (0..40)
            .map(|number| {
                let link = folder.join(format!("{number}.wav"));
                std::os::unix::fs::symlink(&file, &link).unwrap();
                link.to_str().unwrap().to_owned()
            })
            .collect();
        let ctx = egui::Context::default();
        let mut library = Library::default();
        let start = Instant::now();
        loop {
            let ready = paths
                .iter()
                .filter(|path| matches!(library.get(path, false, &ctx), State::Ready(_)))
                .count();
            assert!(library.queue.lock().threads <= Queue::most());
            if ready == paths.len() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{ready} loaded");
            thread::sleep(Duration::from_millis(1));
            library.poll();
        }

        // Those that are not wanted any more are given up, and the next one is
        // loaded.
        library.clear();
        for path in &paths {
            library.get(path, false, &ctx);
        }
        let stops: Vec<Stop> = library.entries.values().map(|e| e.stop.clone()).collect();
        library.retain(&HashSet::from([(paths[39].as_str(), false)]));
        assert_eq!(stops.iter().filter(|stop| !stop.asked()).count(), 1);
        assert_eq!(frames(&mut library, &paths[39], &ctx), Some(480_000));
        while library.queue.lock().threads > 0 {
            assert!(start.elapsed() < Duration::from_secs(60), "still at work");
            thread::sleep(Duration::from_millis(1));
        }
        library.poll();
        assert_eq!(library.entries.len(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_internal_error_is_a_failure() {
        let mut library = Library::default();
        let ctx = egui::Context::default();
        let key = ("/nonexistent/sound.wav".to_owned(), false);
        let entry = Entry {
            generation: 7,
            state: State::Loading,
            look: None,
            stop: Stop::default(),
        };
        library.entries.insert(key.clone(), entry);
        let job = Job {
            key: key.clone(),
            generation: 7,
            stop: Stop::default(),
            sender: library.sender.clone(),
            ctx: ctx.clone(),
        };
        job.attempt(|_| panic!("on purpose"));
        library.poll();
        let state = library.get(&key.0, false, &ctx);
        assert!(matches!(state, State::Failed(MediaError::Internal)));
        // It can be tried again.
        library.forget(&key.0);
        assert!(matches!(library.get(&key.0, false, &ctx), State::Loading));
    }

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
