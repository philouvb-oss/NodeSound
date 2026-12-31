//! A copy of the unsaved work, kept aside and offered again after a crash.
//!
//! Each window with unsaved changes has its copy, and holds a lock as long as
//! it runs: a copy whose lock is free was left by a crash. One that cannot be read
//! is told, then renamed, and never removed.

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

use crate::{
    crash::{self, show_folder},
    errors::Translate,
};

/// Least time between two copies.
const INTERVAL: Duration = Duration::from_secs(5);
const EXTENSION: &str = "nsound";
/// Of the copies that cannot be read, once the user knows.
const UNREADABLE: &str = "unreadable";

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

/// A copy left by a crash that cannot be offered.
struct Unusable {
    file: PathBuf,
    /// Held until the user knows, for other windows not to tell it too.
    lock: File,
    /// The newer version of NodeSound that can read it.
    newer: Option<String>,
    /// Its content is wrong, and will not get better.
    broken: bool,
}

impl Unusable {
    fn new(file: PathBuf, lock: File, error: ProjectError) -> Self {
        let broken = match &error {
            ProjectError::Newer(_) => false,
            // The disk may answer next time, unless what it gave is not text.
            ProjectError::Io(error) => error.kind() == io::ErrorKind::InvalidData,
            ProjectError::Json(_) | ProjectError::Graph(_) | ProjectError::Version(_) => true,
        };
        crash::note(
            "A copy of unsaved work could not be read",
            &format!("{}: {error}", file.display()),
        );
        let newer = match error {
            ProjectError::Newer(version) => Some(version),
            _ => None,
        };
        Self {
            file,
            lock,
            newer,
            broken,
        }
    }

    /// The user knows: a broken copy is put aside, not to be told every time.
    fn told(self) {
        let aside = self.file.with_extension(UNREADABLE);
        if self.broken && !aside.exists() && fs::rename(&self.file, aside).is_ok() {
            let _ = fs::remove_file(lock_path(&self.file));
        }
        drop(self.lock);
    }

    fn label(&self) -> String {
        let name = self.file.file_name().unwrap_or_default().to_string_lossy();
        let mut label = format!("{name} ({})", age(&self.file));
        if let Some(version) = &self.newer {
            label = format!("{label}\n{}", t!("error.newer", version = version));
        }
        label
    }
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

    /// Takes a copy left by a crash, or none if a window still uses it.
    fn take(file: PathBuf) -> Option<Result<Self, Unusable>> {
        let lock = open_lock(&file).ok()?;
        lock.try_lock().ok()?;
        // Read once locked: its window may just have removed it.
        match ns_core::load_backup(&file) {
            Ok((graph, project, stamp)) => Some(Ok(Self {
                file,
                lock,
                graph,
                project,
                stamp,
            })),
            Err(ProjectError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_file(lock_path(&file));
                None
            }
            Err(error) => Some(Err(Unusable::new(file, lock, error))),
        }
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
        format!("{name} ({})", age(&self.file))
    }
}

/// How long ago a file was written.
fn age(file: &Path) -> String {
    let written = fs::metadata(file).and_then(|data| data.modified());
    let age = written.ok().and_then(|time| time.elapsed().ok());
    describe(age.unwrap_or_default())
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
    /// The same for those that cannot be offered, until the user knows.
    unusable: Vec<(Unusable, String)>,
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
        let (mut left, mut unusable) = (Vec::new(), Vec::new());
        for found in files.into_iter().filter_map(Backup::take) {
            match found {
                Ok(backup) => {
                    let label = backup.label();
                    left.push((backup, label));
                }
                Err(copy) => {
                    let label = copy.label();
                    unusable.push((copy, label));
                }
            }
        }
        Self {
            folder,
            left,
            unusable,
            ..Self::default()
        }
    }

    /// Whether the user is asked what to do with copies left by a crash, or told
    /// that some cannot be read.
    pub fn is_open(&self) -> bool {
        !self.left.is_empty() || !self.unusable.is_empty()
    }

    /// The window was read and closed.
    fn close(&mut self) {
        self.left.clear();
        for (copy, _) in self.unusable.drain(..) {
            copy.told();
        }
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
            if !self.unusable.is_empty() {
                self.show_unusable(ui);
            }
            if self.left.is_empty() {
                later = ui.button("OK").clicked();
                return;
            }
            if !self.unusable.is_empty() {
                ui.separator();
            }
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
            self.close();
            let recovered = (backup.graph.clone(), backup.project.clone(), backup.stamp);
            self.clear();
            self.own = Some(backup);
            return Some(recovered);
        }
        if let Some(index) = delete {
            self.left.remove(index).0.remove();
        } else if later || response.should_close() {
            self.close();
        }
        None
    }

    fn show_unusable(&self, ui: &mut egui::Ui) {
        ui.label(t!("recovery.unreadable"));
        egui::ScrollArea::vertical()
            .id_salt("unreadable copies")
            .max_height(150.0)
            .show(ui, |ui| {
                for (_, label) in &self.unusable {
                    ui.weak(label);
                }
            });
        if let Some(folder) = &self.folder
            && ui.button(t!("errors.folder")).clicked()
        {
            show_folder(folder.clone());
        }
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
    fn a_copy_that_cannot_be_read_is_told_once_and_kept() {
        let folder = folder("unreadable");
        let mut first = Recovery::new(Some(folder.clone()));
        update(&mut first, &graph(1));
        let copy = first.own.as_ref().unwrap().file.clone();
        drop(first);
        let whole = fs::read_to_string(&copy).unwrap();
        let start = || Recovery::new(Some(folder.clone()));
        let half = &whole.as_bytes()[..whole.len() / 2];
        // Cut, empty, and not text.
        for (number, content) in [half, b"", b"\xff\xfe"].into_iter().enumerate() {
            fs::write(folder.join(format!("{number}.nsound")), content).unwrap();
        }
        let mut told = start();
        assert_eq!((told.left.len(), told.unusable.len()), (1, 3));
        assert!(!start().is_open(), "told by one window at a time");
        told.close();
        assert_eq!(fs::read(folder.join("0.unreadable")).unwrap(), half);
        assert!(!folder.join("0.nsound").exists() && !folder.join("0.lock").exists());
        assert!(copy.exists());
        let again = start();
        assert_eq!((again.left.len(), again.unusable.len()), (1, 0));
        drop(again);

        // Another version can read this one: it stays as it is.
        let program = concat!("\"program\": \"", env!("CARGO_PKG_VERSION"), "\"");
        let newer = whole.replace(program, "\"program\": \"99.0.0\"");
        let newer = newer.replace("\"reverse\"", "\"teleport\"");
        assert!(newer.contains("99.0.0") && newer.contains("teleport"));
        fs::write(&copy, &newer).unwrap();
        let mut told = start();
        assert_eq!((told.left.len(), told.unusable.len()), (0, 1));
        assert!(told.unusable[0].1.contains("99.0.0"));
        told.close();
        assert_eq!(fs::read_to_string(&copy).unwrap(), newer);
        assert!(start().is_open());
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
