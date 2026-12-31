//! Finds again, by their names, the files of a project that were moved.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread,
    time::Duration,
};

use eframe::egui;
use ns_core::Graph;
use rust_i18n::t;

use crate::{
    choose,
    job::{self, Job, grace, waiting},
};

/// The new path of each missing file.
pub type Moves = HashMap<String, String>;

/// What a search gives for one missing file.
#[derive(Clone, PartialEq, Debug)]
enum Match {
    One(String),
    /// Files of this name that nothing tells apart.
    Several,
    /// Only in a folder whose name is not text, as the projects hold.
    Unusable,
}

/// Shared with the searching thread.
#[derive(Default)]
struct Progress {
    folders: AtomicUsize,
    cancelled: AtomicBool,
}

struct Search {
    progress: Arc<Progress>,
    result: Receiver<HashMap<String, Match>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.progress.cancelled.store(true, Ordering::Relaxed);
    }
}

struct Missing {
    path: String,
    /// Why the last search did not settle it, if it found files of this name.
    note: Option<&'static str>,
}

/// The files are being looked for where they were.
struct Look {
    job: Job<Vec<Missing>>,
    /// The user may go on meanwhile.
    quiet: bool,
    /// Tells also that nothing is missing.
    tell: bool,
}

#[derive(Default)]
pub struct Relink {
    look: Option<Look>,
    /// The user waited for the last look, which found every file.
    complete: bool,
    open: bool,
    missing: Vec<Missing>,
    search: Option<Search>,
    /// A search is over, and these files are still missing.
    searched: bool,
}

/// The files of a graph, each once.
fn files(graph: &Graph) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for path in graph.paths() {
        if paths.iter().all(|known| known != path) {
            paths.push(path.to_owned());
        }
    }
    paths
}

/// Those that are not there.
fn missing(paths: Vec<String>) -> Vec<Missing> {
    paths
        .into_iter()
        .filter(|path| !Path::new(path).exists())
        .map(|path| Missing { path, note: None })
        .collect()
}

/// How many names two paths share, from the last one.
fn likeness(a: &Path, b: &Path) -> usize {
    a.components()
        .rev()
        .zip(b.components().rev())
        .take_while(|(a, b)| a == b)
        .count()
}

/// Looks in `folder` and below for files named as the `wanted` ones. Of several,
/// the one whose folders look most like the old ones is taken.
fn search(folder: &Path, wanted: &[String], progress: &Progress) -> HashMap<String, Match> {
    let mut names: HashMap<_, Vec<&String>> = HashMap::new();
    for path in wanted {
        if let Some(name) = Path::new(path).file_name() {
            names.entry(name.to_owned()).or_default().push(path);
        }
    }
    let mut best: HashMap<&String, (usize, Match)> = HashMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        if progress.cancelled.load(Ordering::Relaxed) {
            return HashMap::new();
        }
        progress.folders.fetch_add(1, Ordering::Relaxed);
        // A folder that cannot be read is passed over.
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            // Links to folders are not followed: they could go round in circles.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(entry.path());
                continue;
            }
            let Some(old) = names.get(&entry.file_name()) else {
                continue;
            };
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(text) = path.to_str() else {
                // Any other one is better, as it has the same name.
                for old in old {
                    best.entry(old).or_insert((0, Match::Unusable));
                }
                continue;
            };
            for old in old {
                let score = likeness(Path::new(old), &path);
                match best.get_mut(old) {
                    Some((known, _)) if score < *known => {}
                    Some((known, found)) if score == *known => *found = Match::Several,
                    _ => {
                        best.insert(old, (score, Match::One(text.to_owned())));
                    }
                }
            }
        }
    }
    best.into_iter()
        .map(|(old, (_, found))| (old.clone(), found))
        .collect()
}

impl Relink {
    /// Asks where the missing files of a project just opened are, if any.
    pub fn check(&mut self, graph: &Graph, ctx: &egui::Context) {
        self.look(graph, ctx, true, false);
    }

    /// The same, and says so if nothing is missing.
    pub fn ask(&mut self, graph: &Graph, ctx: &egui::Context) {
        self.look(graph, ctx, false, true);
    }

    /// The same for what needs every file: [`Self::take_complete`] tells once
    /// they are all there.
    pub fn need(&mut self, graph: &Graph, ctx: &egui::Context) {
        self.look(graph, ctx, false, false);
    }

    /// Whether all the files needed are there. Told once.
    pub fn take_complete(&mut self) -> bool {
        std::mem::take(&mut self.complete)
    }

    pub fn is_open(&self) -> bool {
        self.open || self.look.as_ref().is_some_and(|look| !look.quiet)
    }

    fn look(&mut self, graph: &Graph, ctx: &egui::Context, quiet: bool, tell: bool) {
        let paths = files(graph);
        let job = Job::start(ctx, move |_| Some(missing(paths)));
        *self = Self {
            look: Some(Look { job, quiet, tell }),
            ..Self::default()
        };
        self.end_look(grace());
    }

    fn end_look(&mut self, wait: Duration) {
        let Some(look) = &self.look else {
            return;
        };
        match look.job.wait(wait) {
            job::Progress::Working => return,
            job::Progress::Done(missing) => self.missing = missing,
            job::Progress::Stopped | job::Progress::Failed => {}
        }
        self.open = look.tell || !self.missing.is_empty();
        self.complete = !look.quiet && self.missing.is_empty();
        self.look = None;
    }

    /// Searches `folder` in the background.
    pub fn start(&mut self, folder: PathBuf, ctx: &egui::Context) {
        let wanted: Vec<String> = self.missing.iter().map(|m| m.path.clone()).collect();
        let progress = Arc::new(Progress::default());
        let (sender, result) = channel();
        let shared = progress.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            // Failing to send only means the search was given up.
            let _ = sender.send(search(&folder, &wanted, &shared));
            ctx.request_repaint();
        });
        self.search = Some(Search { progress, result });
    }

    /// The files found once a search is over.
    fn poll(&mut self) -> Option<Moves> {
        let found = match self.search.as_ref()?.result.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => HashMap::new(),
        };
        self.search = None;
        self.searched = true;
        let mut moves = Moves::new();
        self.missing.retain_mut(|missing| {
            let found = found.get(&missing.path);
            if let Some(Match::One(path)) = found {
                moves.insert(missing.path.clone(), path.clone());
                return false;
            }
            missing.note = match found {
                Some(Match::Several) => Some("relink.several"),
                Some(Match::Unusable) => Some("relink.unusable"),
                Some(Match::One(_)) | None => None,
            };
            true
        });
        self.open = !self.missing.is_empty();
        Some(moves)
    }

    /// The dialog. Gives the files that were found.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Moves> {
        self.end_look(Duration::ZERO);
        if self.is_open() && self.look.is_some() {
            let response = egui::Modal::new(egui::Id::unique("relink")).show(ctx, |ui| {
                waiting(ui, &t!("relink.looking"));
                ui.button(t!("dialog.cancel")).clicked()
            });
            if response.inner || response.should_close() {
                self.look = None;
            }
        }
        if !self.open {
            return None;
        }
        if let Some(folder) = choose::answer_one(ctx, egui::Id::unique("choose search")) {
            self.start(folder, ctx);
        }
        let moves = self.poll();
        if !self.open {
            return moves;
        }
        let mut close = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("relink")).show(ctx, |ui| {
            if self.missing.is_empty() {
                ui.label(t!("relink.none"));
                close = ui.button("OK").clicked();
                return;
            }
            ui.label(if self.searched {
                t!("relink.still_missing")
            } else {
                t!("relink.missing")
            });
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for missing in &self.missing {
                        let path = Path::new(&missing.path);
                        let name = path.file_name().unwrap_or(path.as_os_str());
                        ui.horizontal(|ui| {
                            ui.strong(name.to_string_lossy())
                                .on_hover_text(&missing.path);
                            if let Some(note) = missing.note {
                                ui.weak(t!(note));
                            }
                        });
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if let Some(search) = &self.search {
                    ui.spinner();
                    let folders = search.progress.folders.load(Ordering::Relaxed);
                    ui.label(t!("relink.searching", n = folders));
                    cancel = ui.button(t!("dialog.cancel")).clicked();
                    return;
                }
                if ui.button(t!("relink.search")).clicked() {
                    choose::ask_one(ctx, egui::Id::unique("choose search"), || {
                        rfd::FileDialog::new().pick_folder()
                    });
                }
                close = ui.button(t!("relink.close")).clicked();
            });
        });
        if self.search.is_some() {
            if cancel || response.should_close() {
                self.search = None;
            }
        } else if close || response.should_close() {
            self.open = false;
        }
        moves
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new folder with these files, empty.
    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("nodesound-{}-relink-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for file in files {
            let file = folder.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        folder
    }

    fn find(folder: &Path, wanted: &str) -> Option<Match> {
        search(folder, &[wanted.to_owned()], &Progress::default()).remove(wanted)
    }

    #[test]
    fn the_file_in_the_most_similar_folders_is_taken() {
        let files = ["a.wav", "one/x/a.wav", "two/x/a.wav", "two/y/a.wav"];
        let folder = folder("similar", &files);
        let one = |file: &str| Some(Match::One(folder.join(file).to_str().unwrap().to_owned()));
        assert_eq!(find(&folder, "/old/two/x/a.wav"), one("two/x/a.wav"));
        assert_eq!(find(&folder, "/old/y/a.wav"), one("two/y/a.wav"));
        // Two are as good.
        assert_eq!(find(&folder, "/old/x/a.wav"), Some(Match::Several));
        assert_eq!(find(&folder, "/old/b.wav"), None);
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_go_round_in_circles() {
        let folder = folder("links", &["x/a.wav"]);
        std::os::unix::fs::symlink(&folder, folder.join("x/round")).unwrap();
        assert!(matches!(find(&folder, "/a.wav"), Some(Match::One(_))));
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_whose_name_is_not_text_is_told() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let folder = folder("unusable", &["other/b.wav"]);
        let odd = folder.join(OsStr::from_bytes(b"\xe9t\xe9"));
        fs::create_dir(&odd).unwrap();
        for name in ["a.wav", "b.wav"] {
            fs::write(odd.join(name), "").unwrap();
        }
        assert_eq!(find(&folder, "/old/a.wav"), Some(Match::Unusable));
        assert!(matches!(find(&folder, "/old/b.wav"), Some(Match::One(_))));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_cancelled_search_finds_nothing() {
        let folder = folder("cancelled", &["a.wav"]);
        let progress = Progress::default();
        progress.cancelled.store(true, Ordering::Relaxed);
        assert!(search(&folder, &["/a.wav".to_owned()], &progress).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }
}
