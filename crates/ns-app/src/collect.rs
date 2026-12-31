//! Copies a project and the files it uses into one new folder, to archive it or
//! hand it over.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread::{self, JoinHandle},
};

use eframe::egui;
use ns_core::{Graph, Stamp, numbered};
use ns_media::MediaError;
use rust_i18n::t;

use crate::{errors::Translate, relink::Moves};

/// Where the files go, next to the project.
const MEDIA: &str = "media";
/// Bytes copied at a time.
const CHUNK: usize = 1 << 20;

/// A project that was collected.
#[derive(Debug)]
pub struct Collected {
    pub project: PathBuf,
    /// What its file holds.
    pub stamp: Stamp,
    /// Where the copy of each file is.
    pub moves: Moves,
}

#[derive(Debug)]
enum Failure {
    Cancelled,
    Error(String),
}

impl Failure {
    fn new(path: &Path, error: &dyn Translate) -> Self {
        Self::Error(format!("{}\n{}", path.display(), error.translated()))
    }
}

/// Shared with the copying thread.
#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

/// Each path of the graph with the name of its copy. A file is copied once, and
/// names differ by more than their case, which some disks ignore.
fn names(graph: &Graph) -> Vec<(String, String)> {
    let mut names: Vec<(String, String)> = Vec::new();
    let mut taken = HashSet::new();
    let mut known: HashMap<PathBuf, String> = HashMap::new();
    for path in graph.paths() {
        if names.iter().any(|(other, _)| other == path) {
            continue;
        }
        let file = fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let name = known.entry(file).or_insert_with(|| {
            // Made from text, so its parts are text too.
            let path = Path::new(path);
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
            let extension = path.extension().and_then(|e| e.to_str());
            numbered(stem, extension, |name| {
                taken.insert(name.to_lowercase()).then(|| name.to_owned())
            })
            .expect("fewer files than numbers")
        });
        names.push((path.to_owned(), name.clone()));
    }
    names
}

/// What was made so far, to remove it if the rest fails.
#[derive(Default)]
struct Made {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Made {
    /// Leaves alone what somebody else put there.
    fn remove(self) {
        for file in self.files {
            let _ = fs::remove_file(file);
        }
        for folder in self.folders.iter().rev() {
            let _ = fs::remove_dir(folder);
        }
    }
}

fn copy(from: &Path, to: &Path, made: &mut Made, progress: &Progress) -> Result<(), Failure> {
    let mut source = File::open(from).map_err(|error| Failure::new(from, &error))?;
    let mut target = File::create_new(to).map_err(|error| Failure::new(to, &error))?;
    made.files.push(to.to_owned());
    let mut chunk = vec![0; CHUNK];
    loop {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let length = match source.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(Failure::new(from, &error)),
        };
        target
            .write_all(&chunk[..length])
            .map_err(|error| Failure::new(to, &error))?;
        progress.done.fetch_add(length as u64, Ordering::Relaxed);
    }
}

fn fill(
    graph: &Graph,
    name: &str,
    folder: &Path,
    made: &mut Made,
    progress: &Progress,
) -> Result<Collected, Failure> {
    let names = names(graph);
    let media = folder.join(MEDIA);
    if !names.is_empty() {
        fs::create_dir(&media).map_err(|error| Failure::new(&media, &error))?;
        made.folders.push(media.clone());
    }
    let mut copies: Vec<(&str, PathBuf)> = Vec::new();
    let mut moves = Moves::new();
    let mut total = 0;
    for (path, name) in &names {
        let to = media.join(name);
        let text = to
            .to_str()
            .ok_or_else(|| Failure::new(&to, &MediaError::Path))?;
        moves.insert(path.clone(), text.to_owned());
        if copies.iter().all(|(_, known)| *known != to) {
            let data = fs::metadata(path).map_err(|error| Failure::new(path.as_ref(), &error))?;
            total += data.len();
            copies.push((path, to));
        }
    }
    progress.total.store(total, Ordering::Relaxed);
    for (from, to) in &copies {
        copy(Path::new(from), to, made, progress)?;
    }
    let mut graph = graph.clone();
    relocate(&mut graph, &moves);
    let project = folder.join(format!("{name}.nsound"));
    made.files.push(project.clone());
    let stamp = ns_core::save(&project, &graph).map_err(|error| Failure::new(&project, &error))?;
    Ok(Collected {
        project,
        stamp,
        moves,
    })
}

/// Has a graph use the copies.
pub fn relocate(graph: &mut Graph, moves: &Moves) {
    for path in graph.paths_mut() {
        if let Some(copy) = moves.get(path) {
            path.clone_from(copy);
        }
    }
}

/// Collects the project `name` in a new folder of that name in `parent`.
/// Nothing is left of it after a failure.
fn collect(
    graph: &Graph,
    name: &str,
    parent: &Path,
    progress: &Progress,
) -> Result<Collected, Failure> {
    let folder = numbered(name, None, |name| {
        let folder = parent.join(name);
        match fs::create_dir(&folder) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
            Err(error) => Some(Err(Failure::new(&folder, &error))),
            Ok(()) => Some(Ok(folder)),
        }
    })
    .unwrap_or_else(|| {
        Err(Failure::new(
            parent,
            &io::Error::from(io::ErrorKind::AlreadyExists),
        ))
    })?;
    let mut made = Made {
        folders: vec![folder.clone()],
        ..Made::default()
    };
    let result = fill(graph, name, &folder, &mut made, progress);
    if result.is_err() {
        made.remove();
    }
    result
}

struct Job {
    progress: Arc<Progress>,
    result: Receiver<Result<Collected, Failure>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Job {
    /// Waits for the thread to remove what it made, if it is not over.
    fn drop(&mut self) {
        self.progress.cancelled.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
pub struct Collect {
    job: Option<Job>,
    /// The folder just made, to tell where it is.
    done: Option<PathBuf>,
}

impl Collect {
    pub fn is_open(&self) -> bool {
        self.job.is_some() || self.done.is_some()
    }

    /// Collects a project in the background, in a new folder in `parent`.
    pub fn start(&mut self, graph: Graph, name: String, parent: PathBuf, ctx: &egui::Context) {
        let progress = Arc::new(Progress::default());
        let (sender, result) = channel();
        let shared = progress.clone();
        let ctx = ctx.clone();
        let thread = thread::spawn(move || {
            // Failing to send only means the window is closing.
            let _ = sender.send(collect(&graph, &name, &parent, &shared));
            ctx.request_repaint();
        });
        self.job = Some(Job {
            progress,
            result,
            thread: Some(thread),
        });
    }

    /// The dialog. Gives the project once collected, or why it could not be.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Result<Collected, String>> {
        if let Some(job) = &self.job {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => {
                    Err(Failure::Error(t!("error.internal").into_owned()))
                }
                Err(TryRecvError::Empty) => {
                    let cancelled = job.progress.cancelled.load(Ordering::Relaxed);
                    let response = egui::Modal::new(egui::Id::unique("collect")).show(ctx, |ui| {
                        ui.label(t!("collect.copying"));
                        let done = job.progress.done.load(Ordering::Relaxed);
                        let total = job.progress.total.load(Ordering::Relaxed).max(1);
                        let fraction = (done as f64 / total as f64) as f32;
                        ui.add(egui::ProgressBar::new(fraction).show_percentage());
                        ui.add_enabled(!cancelled, egui::Button::new(t!("dialog.cancel")))
                            .clicked()
                    });
                    // The thread answers once everything is removed.
                    if response.inner || response.should_close() {
                        job.progress.cancelled.store(true, Ordering::Relaxed);
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
            };
            self.job = None;
            return match result {
                Ok(collected) => {
                    self.done = collected.project.parent().map(Path::to_owned);
                    ctx.request_repaint();
                    Some(Ok(collected))
                }
                Err(Failure::Cancelled) => None,
                Err(Failure::Error(error)) => {
                    Some(Err(format!("{}\n{error}", t!("error.collect"))))
                }
            };
        }
        if let Some(folder) = &self.done {
            let response = egui::Modal::new(egui::Id::unique("collected")).show(ctx, |ui| {
                ui.label(t!("collect.done"));
                ui.strong(folder.display().to_string());
                ui.button("OK").clicked()
            });
            if response.inner || response.should_close() {
                self.done = None;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use ns_core::{Node, NodeKind};

    use super::*;

    /// A new folder with these files, holding their own names.
    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("nodesound-{}-collect-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("out")).unwrap();
        for file in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        folder
    }

    fn graph(folder: &Path, files: &[&str]) -> Graph {
        let nodes = files.iter().zip(0..).map(|(file, id)| Node {
            id,
            kind: NodeKind::File {
                path: match *file {
                    "" => String::new(),
                    file => folder.join(file).to_str().unwrap().to_owned(),
                },
            },
            pos: [0.0, 0.0],
            disabled: false,
        });
        Graph {
            nodes: nodes.collect(),
            connections: vec![],
            ..Graph::default()
        }
    }

    fn list(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn the_cover_is_collected_too() {
        let folder = folder("cover", &["a.wav", "art/cover.jpg"]);
        let mut graph = graph(&folder, &["a.wav"]);
        graph.info.cover = folder.join("art/cover.jpg").to_str().unwrap().into();
        let out = folder.join("out");
        let collected = collect(&graph, "show", &out, &Progress::default()).unwrap();
        let copy = out.join("show/media/cover.jpg");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "art/cover.jpg");
        let loaded = ns_core::load(&collected.project).unwrap();
        assert_eq!(Path::new(&loaded.info.cover), copy);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn files_are_copied_once_under_different_names() {
        let folder = folder("names", &["x/a.wav", "y/a.wav", "z/A.WAV", "b"]);
        let files = [
            "x/a.wav",
            "y/a.wav",
            "x/a.wav",
            "x/../x/a.wav",
            "z/A.WAV",
            "b",
            "",
        ];
        let graph = graph(&folder, &files);
        let out = folder.join("out");
        let run = || collect(&graph, "show", &out, &Progress::default()).unwrap();
        let project = run().project;
        assert_eq!(project, out.join("show/show.nsound"));
        assert_eq!(list(&out.join("show")), ["media", "show.nsound"]);
        assert_eq!(
            list(&out.join("show/media")),
            ["A 3.WAV", "a 2.wav", "a.wav", "b"]
        );
        // Moved elsewhere, each node still reads what it read.
        let moved = folder.join("moved");
        fs::rename(out.join("show"), &moved).unwrap();
        let loaded = ns_core::load(&moved.join("show.nsound")).unwrap();
        for (node, file) in loaded.nodes.iter().zip(files) {
            let path = node.kind.path().unwrap();
            if file.is_empty() {
                assert!(path.is_empty());
                continue;
            }
            assert!(Path::new(path).starts_with(&moved), "{path}");
            assert_eq!(fs::read_to_string(path).unwrap(), file.replace("x/../", ""));
        }
        // Nothing is replaced.
        fs::create_dir(out.join("show")).unwrap();
        assert_eq!(run().project, out.join("show 2/show.nsound"));
        assert!(list(&out.join("show")).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn nothing_is_left_of_a_failure() {
        let folder = folder("failure", &["a.wav"]);
        let out = folder.join("out");
        let cancelled = Progress::default();
        cancelled.cancelled.store(true, Ordering::Relaxed);
        let whole = graph(&folder, &["a.wav"]);
        assert!(matches!(
            collect(&whole, "show", &out, &cancelled),
            Err(Failure::Cancelled)
        ));
        assert!(list(&out).is_empty());
        let missing = graph(&folder, &["a.wav", "missing.wav"]);
        assert!(matches!(
            collect(&missing, "show", &out, &Progress::default()),
            Err(Failure::Error(error)) if error.contains("missing.wav")
        ));
        assert!(list(&out).is_empty());
        assert_eq!(fs::read_to_string(folder.join("a.wav")).unwrap(), "a.wav");
        fs::remove_dir_all(folder).unwrap();
    }
}
