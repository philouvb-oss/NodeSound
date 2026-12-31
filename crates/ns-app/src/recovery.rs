//! A copy of the unsaved work, kept aside and offered again after a crash.
//!
//! Each window with unsaved changes has its copy, and holds a lock as long as
//! it runs: a copy whose lock is free was left by a crash.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    process,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use eframe::egui;
use ns_core::{Graph, ProjectError, Stamp};
use rust_i18n::t;

use crate::errors::Translate;

/// Least time between two copies.
const INTERVAL: Duration = Duration::from_secs(5);
const EXTENSION: &str = "nsound";

/// A copy whose lock is held.
struct Backup {
    file: PathBuf,
    /// Freed when closed, even by a crash.
    lock: File,
    graph: Graph,
    /// The project it was made from, if it has a file.
    project: Option<PathBuf>,
    /// What that file held when the work on it began.
    stamp: Option<Stamp>,
}

fn lock_path(file: &Path) -> PathBuf {
    file.with_extension("lock")
}

fn open_lock(file: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    options.open(lock_path(file))
}

impl Backup {
    /// Writes a first copy in `folder`.
    fn create(
        folder: &Path,
        graph: &Graph,
        project: Option<&Path>,
        stamp: Option<Stamp>,
    ) -> Result<Self, ProjectError> {
        fs::create_dir_all(folder)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let name = format!("{}-{}.{EXTENSION}", time.as_nanos(), process::id());
        let file = folder.join(name);
        // Locked before the copy exists, so that no other window takes it.
        let lock = open_lock(&file)?;
        lock.lock()?;
        let mut backup = Self {
            file,
            lock,
            graph: Graph::default(),
            project: None,
            stamp: None,
        };
        match backup.write(graph, project, stamp) {
            Ok(()) => Ok(backup),
            Err(error) => {
                backup.remove();
                Err(error)
            }
        }
    }

    /// Takes a copy left by a crash, or none if a window still uses it or if it
    /// cannot be read.
    fn take(file: PathBuf) -> Option<Self> {
        let lock = open_lock(&file).ok()?;
        lock.try_lock().ok()?;
        // Read once locked: its window may just have removed it.
        let Ok((graph, project, stamp)) = ns_core::load_backup(&file) else {
            if !file.exists() {
                let _ = fs::remove_file(lock_path(&file));
            }
            return None;
        };
        Some(Self {
            file,
            lock,
            graph,
            project,
            stamp,
        })
    }

    fn write(
        &mut self,
        graph: &Graph,
        project: Option<&Path>,
        stamp: Option<Stamp>,
    ) -> Result<(), ProjectError> {
        ns_core::save_backup(&self.file, graph, project, stamp)?;
        self.graph = graph.clone();
        self.project = project.map(Path::to_owned);
        self.stamp = stamp;
        Ok(())
    }

    fn remove(self) {
        // The lock last: a copy without one looks left by a crash.
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_file(lock_path(&self.file));
        drop(self.lock);
    }

    /// The name of the project and the age of the copy.
    fn label(&self) -> String {
        let name = self
            .project
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || t!("project.untitled").into_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        let age = fs::metadata(&self.file)
            .and_then(|data| data.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .unwrap_or_default();
        format!("{name} ({})", describe(age))
    }
}

fn describe(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match minutes {
        0 => t!("recovery.now"),
        1..60 => t!("recovery.minutes", n = minutes),
        60..1440 => t!("recovery.hours", n = minutes / 60),
        _ => t!("recovery.days", n = minutes / 1440),
    }
    .into_owned()
}

/// Does nothing by default.
#[derive(Default)]
pub struct Recovery {
    folder: Option<PathBuf>,
    /// The copy of this window, while it has unsaved changes.
    own: Option<Backup>,
    /// When a copy was last tried.
    tried: Option<Instant>,
    /// The user knows that no copy can be written.
    failed: bool,
    /// Left by crashes, with their descriptions, the newest first.
    left: Vec<(Backup, String)>,
}

impl Recovery {
    /// Keeps the copies in `folder` and looks for those left there.
    pub fn new(folder: Option<PathBuf>) -> Self {
        let mut files: Vec<PathBuf> = folder
            .as_deref()
            .and_then(|folder| fs::read_dir(folder).ok())
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|e| e == EXTENSION))
            .collect();
        files.sort_by_cached_key(|file| {
            let time = fs::metadata(file).and_then(|data| data.modified());
            std::cmp::Reverse(time.unwrap_or(UNIX_EPOCH))
        });
        let left = files
            .into_iter()
            .filter_map(Backup::take)
            .map(|backup| {
                let label = backup.label();
                (backup, label)
            })
            .collect();
        Self {
            folder,
            left,
            ..Self::default()
        }
    }

    /// Whether the user is asked what to do with copies left by a crash.
    pub fn is_open(&self) -> bool {
        !self.left.is_empty()
    }

    /// Copies `graph` if it differs from what was `saved`, not too often, with
    /// the file of its `project` and the stamp of what is known of it. The first
    /// failure gives a message.
    pub fn update(
        &mut self,
        graph: &Graph,
        saved: &Graph,
        (project, stamp): (Option<&Path>, Option<Stamp>),
        ctx: &egui::Context,
    ) -> Option<String> {
        let folder = self.folder.as_deref()?;
        if graph == saved {
            self.clear();
            return None;
        }
        // The program may be started from another folder next time.
        let project = project.map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()));
        if let Some(own) = &self.own
            && own.graph == *graph
            && own.project == project
            && own.stamp == stamp
        {
            return None;
        }
        if let Some(rest) = self
            .tried
            .and_then(|tried| INTERVAL.checked_sub(tried.elapsed()))
            .filter(|rest| !rest.is_zero())
        {
            ctx.request_repaint_after(rest);
            return None;
        }
        self.tried = Some(Instant::now());
        let result = match &mut self.own {
            Some(own) => own.write(graph, project.as_deref(), stamp),
            None => Backup::create(folder, graph, project.as_deref(), stamp).map(|own| {
                self.own = Some(own);
            }),
        };
        match result {
            Ok(()) => {
                self.failed = false;
                None
            }
            Err(error) => {
                ctx.request_repaint_after(INTERVAL);
                (!std::mem::replace(&mut self.failed, true))
                    .then(|| format!("{}\n{}", t!("error.recovery"), error.translated()))
            }
        }
    }

    /// Removes the copy of this window: nothing is left to recover.
    pub fn clear(&mut self) {
        if let Some(own) = self.own.take() {
            own.remove();
        }
    }

    /// Asks what to do with the copies left by a crash. Gives the graph to
    /// recover, the file of its project and the stamp that it had.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<(Graph, Option<PathBuf>, Option<Stamp>)> {
        if !self.is_open() {
            return None;
        }
        let mut recover = None;
        let mut delete = None;
        let mut later = false;
        let response = egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
            ui.label(t!("recovery.found"));
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    egui::Grid::new("copies").show(ui, |ui| {
                        for (index, (backup, label)) in self.left.iter().enumerate() {
                            let label = ui.label(label);
                            if let Some(project) = &backup.project {
                                label.on_hover_text(project.display().to_string());
                            }
                            if ui.button(t!("recovery.recover")).clicked() {
                                recover = Some(index);
                            }
                            if ui.button(t!("recovery.delete")).clicked() {
                                delete = Some(index);
                            }
                            ui.end_row();
                        }
                    });
                });
            ui.separator();
            later = ui
                .button(t!("recovery.later"))
                .on_hover_text(t!("recovery.later_hint"))
                .clicked();
        });
        if let Some(index) = recover {
            // Still on the disk, it becomes the copy of this window. The others
            // are offered again next time.
            let (backup, _) = self.left.swap_remove(index);
            self.left.clear();
            let recovered = (backup.graph.clone(), backup.project.clone(), backup.stamp);
            self.clear();
            self.own = Some(backup);
            return Some(recovered);
        }
        if let Some(index) = delete {
            self.left.remove(index).0.remove();
        } else if later || response.should_close() {
            self.left.clear();
        }
        None
    }
}

#[cfg(test)]
pub mod tests {
    use ns_core::{Node, NodeKind};

    use super::*;

    pub fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("nodesound-{}-recovery-{name}", process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn graph(nodes: u32) -> Graph {
        Graph {
            nodes: (0..nodes)
                .map(|id| Node {
                    id,
                    kind: NodeKind::Reverse,
                    pos: [0.0, 0.0],
                    disabled: false,
                })
                .collect(),
            connections: vec![],
            ..Graph::default()
        }
    }

    fn files(folder: &Path) -> usize {
        fs::read_dir(folder).map_or(0, Iterator::count)
    }

    fn update(recovery: &mut Recovery, graph: &Graph) -> Option<String> {
        let project = Some(Path::new("/x/a.nsound"));
        let ctx = egui::Context::default();
        recovery.update(graph, &Graph::default(), (project, None), &ctx)
    }

    #[test]
    fn only_a_window_that_is_gone_leaves_a_copy() {
        let folder = folder("gone");
        let mut first = Recovery::new(Some(folder.clone()));
        assert!(update(&mut first, &graph(1)).is_none());
        assert!(!Recovery::new(Some(folder.clone())).is_open(), "in use");
        // As in a crash: nothing is cleared.
        drop(first);
        let second = Recovery::new(Some(folder.clone()));
        assert_eq!(second.left.len(), 1);
        assert_eq!(second.left[0].0.graph, graph(1));
        assert_eq!(
            second.left[0].0.project.as_deref(),
            Some(Path::new("/x/a.nsound"))
        );
        // Offered by one window at a time.
        assert!(!Recovery::new(Some(folder.clone())).is_open());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn copies_are_spaced_and_removed_once_saved() {
        let folder = folder("spaced");
        let mut recovery = Recovery::new(Some(folder.clone()));
        update(&mut recovery, &Graph::default());
        assert!(!folder.exists(), "nothing to copy");
        let copied = |recovery: &Recovery| {
            let own = recovery.own.as_ref().expect("a copy");
            ns_core::load_backup(&own.file).unwrap().0
        };
        update(&mut recovery, &graph(1));
        update(&mut recovery, &graph(2));
        assert_eq!(copied(&recovery), graph(1), "too early");
        recovery.tried = None;
        update(&mut recovery, &graph(2));
        assert_eq!(copied(&recovery), graph(2));
        assert_eq!(files(&folder), 2, "one copy and its lock");
        update(&mut recovery, &Graph::default());
        assert_eq!(files(&folder), 0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_failure_is_told_once() {
        let folder = folder("failure");
        // A file where the folder should be.
        fs::write(&folder, "").unwrap();
        let mut recovery = Recovery::new(Some(folder.clone()));
        assert!(update(&mut recovery, &graph(1)).is_some());
        recovery.tried = None;
        assert!(update(&mut recovery, &graph(2)).is_none());
        fs::remove_file(&folder).unwrap();
        recovery.tried = None;
        assert!(update(&mut recovery, &graph(2)).is_none());
        assert!(recovery.own.is_some(), "tries again");
        fs::remove_dir_all(folder).unwrap();
    }
}
