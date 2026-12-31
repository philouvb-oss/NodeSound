//! The window that passes several files through the project, and the thread
//! doing it.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};

use eframe::egui::{self, Ui};
use ns_core::{DEFAULT_SAMPLE_RATE, Graph};
use ns_media::{Batch, Damaged, Format, Outcome, Settings, replaceable, run_batch};
use rust_i18n::t;

use crate::{
    choose, crash,
    errors::Translate,
    export::{buttons, overshoot_text, settings_grid},
    viewer::{MEDIA_EXTENSIONS, damage_text},
};

#[derive(Default)]
struct Progress {
    /// Files that are over.
    over: AtomicUsize,
    /// Fraction done of the next one, as the bits of an `f32`.
    done: AtomicU32,
    cancelled: AtomicBool,
}

struct Job {
    names: Vec<String>,
    folder: PathBuf,
    progress: Arc<Progress>,
    /// Taken once the thread is waited for.
    thread: Option<JoinHandle<Vec<Outcome>>>,
}

impl Job {
    fn start(batch: Batch, ctx: egui::Context) -> Self {
        let progress = Arc::new(Progress::default());
        let shared = progress.clone();
        let names = batch.files.iter().map(|file| name(file)).collect();
        let folder = batch.folder.clone();
        let thread = thread::spawn(move || {
            let outcomes = run_batch(&batch, DEFAULT_SAMPLE_RATE, &mut |over, done| {
                shared.over.store(over, Ordering::Relaxed);
                shared.done.store(done.to_bits(), Ordering::Relaxed);
                ctx.request_repaint();
                !shared.cancelled.load(Ordering::Relaxed)
            });
            ctx.request_repaint();
            outcomes
        });
        Self {
            names,
            folder,
            progress,
            thread: Some(thread),
        }
    }
}

impl Drop for Job {
    /// Closing the window stops the work, leaving time to remove its file.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.progress.cancelled.store(true, Ordering::Relaxed);
            // Nobody is left to tell about the result.
            let _ = thread.join();
        }
    }
}

/// What is asked before starting.
struct Form {
    graph: Graph,
    /// The files of the project that can be replaced.
    replaceable: Vec<String>,
    replaced: usize,
    files: Vec<PathBuf>,
    folder: Option<PathBuf>,
}

/// What was done.
struct Summary {
    written: usize,
    /// Of the files that were asked for.
    total: usize,
    folder: PathBuf,
    /// About single files.
    lines: Vec<String>,
}

enum Window {
    Form(Box<Form>),
    Running(Job),
    Summary(Summary),
}

#[derive(Default)]
pub struct BatchWindow {
    window: Option<Window>,
    /// Remembered from one time to the next.
    settings: Option<Settings>,
    folder: Option<PathBuf>,
}

impl BatchWindow {
    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// Asks which files to pass through `graph`, without its disabled nodes.
    /// Returns false if none of its files can be replaced.
    pub fn open(&mut self, graph: Graph) -> bool {
        let replaceable = replaceable(&graph);
        if replaceable.is_empty() {
            return false;
        }
        self.window = Some(Window::Form(Box::new(Form {
            graph,
            replaceable,
            replaced: 0,
            files: Vec::new(),
            folder: self.folder.clone().filter(|folder| folder.is_dir()),
        })));
        true
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let Some(window) = self.window.take() else {
            return;
        };
        let settings = self.settings.get_or_insert(Settings::new(Format::Flac));
        let id = egui::Id::unique("batch");
        self.window = match window {
            Window::Form(mut form) => {
                let response =
                    egui::Modal::new(id).show(ctx, |ui| form_fields(ui, &mut form, settings));
                match response.inner {
                    Some(true) => {
                        self.folder.clone_from(&form.folder);
                        ctx.request_repaint();
                        let form = *form;
                        let mut replaceable = form.replaceable;
                        form.folder.map(|folder| {
                            let batch = Batch {
                                replaced: replaceable.swap_remove(form.replaced),
                                graph: form.graph,
                                files: form.files,
                                folder,
                                settings: *settings,
                            };
                            Window::Running(Job::start(batch, ctx.clone()))
                        })
                    }
                    Some(false) => None,
                    None if response.should_close() => None,
                    None => Some(Window::Form(form)),
                }
            }
            Window::Running(mut job) => {
                if let Some(thread) = job.thread.take_if(|thread| thread.is_finished()) {
                    ctx.request_repaint();
                    let total = job.names.len();
                    // Its files are complete or removed, even after a panic.
                    let outcomes = thread.join().unwrap_or_default();
                    Some(Window::Summary(summary(outcomes, total, &job.folder)))
                } else {
                    running(ctx, id, &job);
                    Some(Window::Running(job))
                }
            }
            Window::Summary(summary) => {
                let response = egui::Modal::new(id).show(ctx, |ui| {
                    let (n, total) = (summary.written, summary.total);
                    ui.label(t!("batch.done", n = n, total = total));
                    ui.strong(summary.folder.display().to_string());
                    if !summary.lines.is_empty() {
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(240.0)
                            .show(ui, |ui| {
                                for line in &summary.lines {
                                    ui.label(line);
                                }
                            });
                    }
                    ui.button("OK").clicked()
                });
                let closed = response.inner || response.should_close();
                (!closed).then_some(Window::Summary(summary))
            }
        };
    }
}

/// The name of a file, as shown.
fn name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The name of a file of the project, which a node may not have.
fn project_file(path: &str) -> String {
    if path.is_empty() {
        t!("batch.empty_node").into_owned()
    } else {
        name(Path::new(path))
    }
}

/// Returns true to start, false to cancel.
fn form_fields(ui: &mut Ui, form: &mut Form, settings: &mut Settings) -> Option<bool> {
    ui.heading(t!("batch.title"));
    ui.label(t!("batch.explain"));
    egui::Grid::new("batch_files")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(t!("batch.files"));
            ui.horizontal(|ui| {
                let key = egui::Id::unique("choose batch files");
                if ui.button(t!("node.browse")).clicked() {
                    choose::ask(ui.ctx(), key, || {
                        let files = rfd::FileDialog::new()
                            .add_filter(t!("dialog.media_files"), MEDIA_EXTENSIONS)
                            .add_filter(t!("dialog.all_files"), &["*"])
                            .pick_files();
                        files.unwrap_or_default()
                    });
                }
                if let Some(files) = choose::answer(ui.ctx(), key).filter(|f| !f.is_empty()) {
                    form.files = files;
                }
                if !form.files.is_empty() {
                    let names: Vec<_> = form.files.iter().map(|file| name(file)).collect();
                    ui.label(t!("batch.count", n = names.len()))
                        .on_hover_text(names.join("\n"));
                }
            });
            ui.end_row();

            ui.label(t!("batch.replaced"));
            if let [only] = &form.replaceable[..] {
                ui.label(project_file(only)).on_hover_text(only);
            } else {
                egui::ComboBox::from_id_salt("replaced")
                    .selected_text(project_file(&form.replaceable[form.replaced]))
                    .show_ui(ui, |ui| {
                        for (index, path) in form.replaceable.iter().enumerate() {
                            ui.selectable_value(&mut form.replaced, index, project_file(path))
                                .on_hover_text(path);
                        }
                    });
            }
            ui.end_row();

            ui.label(t!("batch.folder"));
            ui.horizontal(|ui| {
                let key = egui::Id::unique("choose batch folder");
                if ui.button(t!("node.browse")).clicked() {
                    choose::ask_one(ui.ctx(), key, || rfd::FileDialog::new().pick_folder());
                }
                if let Some(folder) = choose::answer_one(ui.ctx(), key) {
                    form.folder = Some(folder);
                }
                if let Some(folder) = &form.folder {
                    ui.label(name(folder))
                        .on_hover_text(folder.display().to_string());
                }
            });
            ui.end_row();
        });
    ui.separator();
    settings_grid(ui, settings);
    buttons(ui, !form.files.is_empty() && form.folder.is_some())
}

fn running(ctx: &egui::Context, id: egui::Id, job: &Job) {
    let progress = &job.progress;
    let cancelled = progress.cancelled.load(Ordering::Relaxed);
    let over = progress.over.load(Ordering::Relaxed);
    let done = f32::from_bits(progress.done.load(Ordering::Relaxed));
    let total = job.names.len();
    egui::Modal::new(id).show(ctx, |ui| {
        ui.label(t!("batch.running", n = over + 1, total = total));
        ui.strong(job.names.get(over).map_or("", String::as_str));
        let whole = (over as f32 + done) / total as f32;
        ui.add(egui::ProgressBar::new(whole).show_percentage());
        // A file being read or computed is finished first.
        if ui
            .add_enabled(!cancelled, egui::Button::new(t!("dialog.cancel")))
            .clicked()
        {
            progress.cancelled.store(true, Ordering::Relaxed);
        }
    });
}

fn summary(outcomes: Vec<Outcome>, total: usize, folder: &Path) -> Summary {
    let mut lines = Vec::new();
    let mut written = 0;
    let mut failures = Vec::new();
    for Outcome {
        file,
        result,
        damaged,
    } in outcomes
    {
        match result {
            Ok((_, report)) => {
                written += 1;
                for Damaged { path, damage } in damaged {
                    let mut text = damage_text(damage);
                    // That of another file of the project.
                    if Path::new(&path) != file {
                        text = format!("{path}: {text}");
                    }
                    lines.push(format!("⚠ {}: {text}", name(&file)));
                }
                if report.clipped > 0 {
                    let text = t!("batch.clipped", n = report.clipped);
                    lines.push(format!("{}: {text}", name(&file)));
                }
                if let Some(excess) = report.overshoot() {
                    lines.push(format!("{}: {}", name(&file), overshoot_text(excess)));
                }
            }
            // The fault may be that of another file of the project.
            Err(error) if !error.place.is(&file) => {
                failures.push(format!("{}: {error}", name(&file)));
                lines.push(format!("⚠ {}: {}", name(&file), error.translated()));
            }
            Err(error) => {
                failures.push(error.to_string());
                lines.push(format!("⚠ {}: {}", name(&file), error.error.translated()));
            }
        }
    }
    if !failures.is_empty() {
        crash::note("Files could not be processed", &failures.join("\n"));
    }
    Summary {
        written,
        total,
        folder: folder.to_owned(),
        lines,
    }
}

#[cfg(test)]
mod tests {
    use ns_core::{Connection, Node, NodeKind, Port};

    use super::*;

    fn frame(window: &mut BatchWindow, ctx: &egui::Context) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| window.show(ui.ctx()));
        output.textures_delta.clear();
    }

    #[test]
    fn works_in_the_background_then_tells_what_was_done() {
        let folder = std::env::temp_dir().join(format!("nodesound-{}-batch", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let bad = folder.join("bad.wav");
        std::fs::write(&bad, "not a sound").unwrap();
        let node = |id, kind| Node {
            id,
            kind,
            pos: [0.0; 2],
            disabled: false,
        };
        let file = NodeKind::File {
            path: "a.wav".into(),
        };
        let mut graph = Graph {
            nodes: vec![node(0, file), node(1, NodeKind::Output)],
            ..Graph::default()
        };
        let mut window = BatchWindow::default();
        // Not wired to the output.
        assert!(!window.open(graph.clone()) && !window.is_open());
        graph.connections.push(Connection {
            from: Port { node: 0, port: 0 },
            to: Port { node: 1, port: 0 },
        });
        assert!(window.open(graph.clone()));
        let ctx = egui::Context::default();
        frame(&mut window, &ctx);
        assert!(matches!(&window.window, Some(Window::Form(_))));

        let batch = Batch {
            graph,
            replaced: "a.wav".into(),
            files: vec![bad, folder.join("absent.wav")],
            folder: folder.clone(),
            settings: Settings::new(Format::Flac),
        };
        window.window = Some(Window::Running(Job::start(batch, ctx.clone())));
        let start = std::time::Instant::now();
        while matches!(&window.window, Some(Window::Running(_))) {
            assert!(start.elapsed().as_secs() < 60, "never over");
            frame(&mut window, &ctx);
            thread::sleep(std::time::Duration::from_millis(5));
        }
        frame(&mut window, &ctx);
        let Some(Window::Summary(summary)) = &window.window else {
            panic!("no summary");
        };
        assert_eq!((summary.written, summary.total), (0, 2));
        assert!(summary.lines[0].contains("bad.wav"), "{:?}", summary.lines);
        assert!(summary.lines[1].contains("absent.wav"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
