//! The main window: menus, project file and node editor.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use eframe::egui::{
    self, Id, Key, KeyboardShortcut, Modifiers, PointerButton, Pos2, Rect, ViewportCommand,
    emath::TSTransform, pos2,
};
use egui_snarl::{NodeId, Snarl, ui::SnarlWidget};
use ns_core::{
    Connection, DEFAULT_SAMPLE_RATE, Graph, Info, NodeKind, Opened, Plan, PortKind, ProjectError,
    Stamp, from_text, to_text,
};
use ns_media::{Damaged, VideoJob};
use rust_i18n::t;

use crate::{
    batch::BatchWindow,
    choose,
    clipboard::{self, Edit},
    collect::{self, Collect, Collected},
    convert::{EditorNode, from_graph, restore, to_graph},
    crash::{self, ErrorLog},
    cutter::Cutter,
    errors::Translate,
    export::Export,
    files,
    help::{self, Help},
    history::History,
    info::{self, InfoWindow},
    job::{Job, Progress, grace, waiting},
    library::{Library, State},
    playback::{Clips, Playback},
    quick_add::{Outcome, QuickAdd},
    recent::Recent,
    record::{Record, Taken},
    recovery::Recovery,
    relink::{Moves, Relink},
    splitter::{self, Wire},
    stretch::{Rendering, Stretches},
    templates::{self, Start, Template},
    theme::Theme,
    tidy::{self, tidy},
    timeline::Wheel,
    videos::Videos,
    viewer::{
        DUPLICATE, MEDIA_EXTENSIONS, PASTE, REMOVE, VIDEO_EXTENSIONS, Viewer, add_node_menu,
        edit_menu, editor_style,
    },
    views::Views,
};

const LANGUAGE_KEY: &str = "language";
const THEME_KEY: &str = "theme";
/// How many frames it takes to know the sizes of the nodes of a template.
const PLACING: u8 = 3;
/// The languages of the interface, with their own names.
const LANGUAGES: [(&str, &str); 3] = [("fr", "Français"), ("en", "English"), ("nl", "Nederlands")];
/// How far the pins of a node may stand out.
const PIN_MARGIN: f32 = 12.0;
/// Files listed in a message.
const MAX_NAMES: usize = 10;
/// How many passes the clipboard may take to come.
const PASTE_WAIT: u64 = 10;
/// The least zoom of the editor.
const MIN_ZOOM: f32 = 0.2;

const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const EXPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
const EXPORT_VIDEO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::E);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
const REDO_TOO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);

/// What the user asked to do with the current project.
#[derive(Clone)]
enum Action {
    New,
    Template(Template),
    Open,
    OpenRecent(PathBuf),
    Quit,
}

/// The keys of what the user chooses in windows of the desktop.
const CHOOSE_OPEN: &str = "choose project";
const CHOOSE_SAVE: &str = "choose project file";
const CHOOSE_COLLECT: &str = "choose collect folder";
const CHOOSE_MEDIA: &str = "choose media";

/// A project being read or written, which only shows if the disk is slow.
enum Disk {
    Open(PathBuf, Job<Read>),
    /// With what is written.
    Save(PathBuf, Box<Graph>, Job<Result<Stamp, Refused>>),
}

/// What the file held before it was read, and what was read.
type Read = (Option<Stamp>, Result<Opened, ProjectError>);

/// Why a project was not written.
enum Refused {
    /// The user is to be asked first.
    Conflict(Conflict),
    Error(ProjectError),
}

/// Why the user is asked before the file of the project is replaced.
#[derive(Clone)]
enum Conflict {
    /// Others changed it.
    Changed,
    /// It has settings that only this newer version of NodeSound knows.
    Newer(String),
}

/// Where the nodes were drawn, to find what is under the pointer.
struct Nodes {
    to_global: TSTransform,
    /// Those on top last.
    rects: Vec<(NodeId, Rect)>,
}

impl Nodes {
    /// The node drawn at `position` in the graph, the one on top if several.
    fn at(&self, position: Pos2) -> Option<NodeId> {
        let mut nodes = self.rects.iter().rev();
        nodes
            .find(|(_, rect)| rect.contains(position))
            .map(|(id, _)| *id)
    }
}

#[derive(Default)]
pub struct App {
    snarl: Snarl<EditorNode>,
    /// About the result, stored with the graph.
    info: Info,
    info_window: InfoWindow,
    history: History,
    library: Library,
    playback: Playback,
    export: Export,
    batch: BatchWindow,
    views: Views,
    /// The wheel being turned is for a view.
    wheeling: bool,
    videos: Videos,
    cutter: Cutter,
    path: Option<PathBuf>,
    /// What the file of the project held when last read or written here, to
    /// notice changes made by others.
    stamp: Option<Stamp>,
    /// The newer version of NodeSound that made that file, if it has settings
    /// unknown to this one.
    newer: Option<String>,
    /// The user is asked before that file is replaced.
    conflict: Option<Conflict>,
    /// The graph as last saved or loaded, to detect unsaved changes.
    saved: Graph,
    /// An action waiting for the user to accept losing unsaved changes.
    pending: Option<Action>,
    error: Option<String>,
    quitting: bool,
    disk: Option<Disk>,
    /// The project is to be collected once its files are found.
    collecting: bool,
    nodes_added: usize,
    quick_add: Option<QuickAdd>,
    /// "a" was typed and is still held: where the list opens, on screen and in
    /// the graph.
    quick_add_typed: Option<(Pos2, Pos2)>,
    help: Help,
    stretches: Stretches,
    theme: Theme,
    recent: Recent,
    recovery: Recovery,
    errors: ErrorLog,
    relink: Relink,
    collect: Collect,
    record: Record,
    /// The nodes selected when last drawn.
    selected: Vec<NodeId>,
    /// Selected nodes to copy, remove... once drawn, asked by the menu.
    edit: Option<Edit>,
    /// The clipboard has been asked for, at which pass: where its nodes go, or
    /// None for the middle of the view.
    paste: Option<(u64, Option<Pos2>)>,
    /// The paste key is down, and gave something or was typed alone.
    paste_known: bool,
    /// Files to add once the editor is drawn, in the middle of the view.
    new_files: Vec<PathBuf>,
    /// A take to add, with where it starts in the sound of the project, in
    /// seconds.
    new_take: Option<(PathBuf, f64)>,
    /// Changes with the project: the editor remembers the selected nodes by
    /// their numbers, which are those of other nodes in another project.
    editor: u32,
    /// The nodes are to be tidied up once drawn.
    tidy: bool,
    /// Frames left to place the nodes of a template, which is no change.
    placing: u8,
    /// Where the view of the editor goes in the next frame.
    look_at: Option<TSTransform>,
    /// What was drawn last.
    view: Option<Nodes>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, project: Option<PathBuf>) -> Self {
        let language = cc
            .storage
            .and_then(|storage| storage.get_string(LANGUAGE_KEY))
            .or_else(system_locale)
            .unwrap_or_default();
        rust_i18n::set_locale(interface_language(&language));
        let theme = cc
            .storage
            .and_then(|storage| storage.get_string(THEME_KEY))
            .map_or_else(Theme::default, |code| Theme::from_code(&code));
        theme.apply(&cc.egui_ctx);
        let mut app = Self {
            theme,
            recent: cc.storage.map(Recent::load).unwrap_or_default(),
            record: cc.storage.map(Record::load).unwrap_or_default(),
            recovery: Recovery::new(
                eframe::storage_dir(crate::APP_ID).map(|folder| folder.join("recovery")),
            ),
            errors: ErrorLog::new(crash::folder()),
            ..Self::default()
        };
        if let Some(path) = project {
            app.open(path, &cc.egui_ctx);
        }
        app
    }

    /// The project as it is stored.
    fn graph(&self) -> Graph {
        Graph {
            info: self.info.clone(),
            ..to_graph(&self.snarl)
        }
    }

    /// Edits the project as it was stored.
    fn set_graph(&mut self, graph: &Graph) {
        self.snarl = restore(graph);
        self.info.clone_from(&graph.info);
    }

    fn modified(&self) -> bool {
        self.graph() != self.saved
    }

    /// Runs `action`, after confirmation if changes would be lost.
    fn request(&mut self, action: Action, ctx: &egui::Context) {
        if self.modified() || self.disk.is_some() {
            self.pending = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    fn perform(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::New => {
                self.replace(Snarl::new(), Info::default());
                self.path = None;
                self.stamp = None;
                self.saved = Graph::default();
            }
            Action::Template(template) => {
                self.replace(from_graph(&template.graph()), Info::default());
                self.path = None;
                self.stamp = None;
                self.saved = self.graph();
                self.placing = PLACING;
            }
            Action::Open => {
                choose::ask_one(ctx, Id::unique(CHOOSE_OPEN), || dialog().pick_file());
            }
            Action::OpenRecent(path) => self.open(path, ctx),
            Action::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    /// Edits another graph, without what belonged to the last one.
    fn replace(&mut self, snarl: Snarl<EditorNode>, info: Info) {
        self.quick_add = None;
        self.quick_add_typed = None;
        self.editor = self.editor.wrapping_add(1);
        self.placing = 0;
        self.selected.clear();
        self.snarl = snarl;
        self.info = info;
        self.newer = None;
        self.relink = Relink::default();
        self.collecting = false;
        self.history.reset(self.graph());
        self.library.clear();
        self.views.clear();
        self.videos.clear();
        self.cutter.reset();
        self.stretches.clear();
        self.playback.stop();
        self.playback.clear_region();
    }

    /// Goes on with work left by a crash, unsaved, in its project if it has one.
    /// `stamp` is what is known of its file: it may have changed since.
    fn recover(
        &mut self,
        graph: &Graph,
        path: Option<PathBuf>,
        stamp: Option<Stamp>,
        ctx: &egui::Context,
    ) {
        self.replace(restore(graph), graph.info.clone());
        let opened = path.as_deref().and_then(|path| ns_core::open(path).ok());
        self.saved = match opened {
            Some(Opened { graph, newer }) => {
                self.newer = newer;
                Graph {
                    info: graph.info.clone(),
                    ..to_graph(&from_graph(&graph))
                }
            }
            None => Graph::default(),
        };
        self.path = path;
        self.stamp = stamp;
        self.relink.check(graph, ctx);
    }

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        let file = path.clone();
        let job = Job::start(ctx, move |_| {
            // First: a change made meanwhile is noticed.
            let stamp = ns_core::stamp(&file).ok();
            Some((stamp, ns_core::open(&file)))
        });
        self.disk = Some(Disk::Open(path, job));
        self.poll_disk(grace(), ctx);
    }

    /// Goes on once a project is read or written, after `wait` at most. Returns
    /// whether it was, without error.
    fn poll_disk(&mut self, wait: Duration, ctx: &egui::Context) -> bool {
        // The thread ends without a result if it panics.
        let broken = || ProjectError::Io(std::io::ErrorKind::Other.into());
        match self.disk.take() {
            None => false,
            Some(Disk::Open(path, job)) => match job.wait(wait) {
                Progress::Working => {
                    self.disk = Some(Disk::Open(path, job));
                    false
                }
                Progress::Done((stamp, read)) => self.opened(path, stamp, read, ctx),
                Progress::Stopped | Progress::Failed => self.opened(path, None, Err(broken()), ctx),
            },
            Some(Disk::Save(path, graph, job)) => match job.wait(wait) {
                Progress::Working => {
                    self.disk = Some(Disk::Save(path, graph, job));
                    false
                }
                Progress::Done(result) => self.written(path, *graph, result),
                Progress::Stopped | Progress::Failed => {
                    self.written(path, *graph, Err(Refused::Error(broken())))
                }
            },
        }
    }

    fn opened(
        &mut self,
        path: PathBuf,
        stamp: Option<Stamp>,
        read: Result<Opened, ProjectError>,
        ctx: &egui::Context,
    ) -> bool {
        match read {
            Ok(Opened { graph, newer }) => {
                self.replace(from_graph(&graph), graph.info);
                // The editor may number nodes differently from the file.
                self.saved = self.graph();
                self.relink.check(&self.saved, ctx);
                self.recent.add(&path);
                if let Some(version) = &newer {
                    let text = t!("newer.opened", path = path.display(), version = version);
                    self.error = Some(text.into_owned());
                }
                self.newer = newer;
                self.path = Some(path);
                self.stamp = stamp;
                true
            }
            Err(error) => {
                self.report("error.open", &path, &error);
                false
            }
        }
    }

    /// Asks where the missing files are.
    fn find_missing(&mut self, ctx: &egui::Context) {
        // A disk may have been plugged in.
        self.library.retry_missing(ctx);
        self.relink.ask(&self.graph(), ctx);
    }

    /// Collects the project if every file is there. If not, asks where they are.
    fn ask_collect(&mut self, ctx: &egui::Context) {
        self.library.retry_missing(ctx);
        self.relink.need(&self.graph(), ctx);
        self.collecting = true;
    }

    /// Copies the project and its files into a new folder in `parent`.
    fn collect_in(&mut self, parent: PathBuf, ctx: &egui::Context) {
        let name = self.path.as_deref().and_then(Path::file_stem).map_or_else(
            || t!("project.untitled").into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.collect.start(self.graph(), name, parent, ctx);
    }

    /// Goes on with the collected project. Undoing does not go back to the
    /// original files.
    fn use_collected(&mut self, collected: Collected) {
        let moves = &collected.moves;
        self.history.record(self.graph());
        self.history
            .change_all(|graph| collect::relocate(graph, moves));
        self.relocate(moves);
        self.saved = self.graph();
        self.recent.add(&collected.project);
        self.stamp = Some(collected.stamp);
        self.newer = None;
        self.path = Some(collected.project);
    }

    /// Changes the paths of the files that moved.
    fn relocate(&mut self, moves: &Moves) {
        let nodes = self.snarl.nodes_mut().filter_map(|n| n.kind.path_mut());
        for path in nodes.chain([&mut self.info.cover]) {
            if let Some(moved) = moves.get(path) {
                path.clone_from(moved);
            }
        }
    }

    /// Uses the files where they are now. One step to undo.
    fn move_files(&mut self, moves: &Moves) {
        self.history.record(self.graph());
        self.relocate(moves);
        self.history.record(self.graph());
    }

    /// Adds what changed to the history, once the change is over: a whole
    /// drag or typed value is one step.
    fn record(&mut self, ctx: &egui::Context) {
        if !ctx.input(|input| input.pointer.any_down()) && !ctx.text_edit_focused() {
            // Not earlier: the chapter being moved would leave the pointer.
            self.info.sort();
            self.history.record(self.graph());
        }
    }

    fn undo(&mut self) {
        self.history.record(self.graph());
        if let Some(graph) = self.history.undo().cloned() {
            self.set_graph(&graph);
        }
    }

    fn redo(&mut self) {
        self.history.record(self.graph());
        if let Some(graph) = self.history.redo().cloned() {
            self.set_graph(&graph);
        }
    }

    /// Returns whether the project was written already: the disk may be slow, and
    /// the user may have to choose a file or to be asked first.
    fn save(&mut self, choose_path: bool, ctx: &egui::Context) -> bool {
        match &self.path {
            Some(path) if !choose_path => {
                self.write(path.clone(), Some((self.stamp, self.newer.clone())), ctx)
            }
            _ => {
                choose::ask_one(ctx, Id::unique(CHOOSE_SAVE), || dialog().save_file());
                false
            }
        }
    }

    /// The same into this file, whatever it holds.
    fn save_to(&mut self, path: PathBuf, ctx: &egui::Context) -> bool {
        self.write(path, None, ctx)
    }

    /// Writes the project in the background, unless it would lose something:
    /// `known` gives what the file is to hold, and the newer version that made
    /// it.
    fn write(
        &mut self,
        path: PathBuf,
        known: Option<(Option<Stamp>, Option<String>)>,
        ctx: &egui::Context,
    ) -> bool {
        let graph = self.graph();
        let (file, content) = (path.clone(), graph.clone());
        let job = Job::start(ctx, move |_| {
            if let Some((stamp, newer)) = known {
                let conflict = if changed_elsewhere(&file, stamp) {
                    Some(Conflict::Changed)
                } else {
                    newer.map(Conflict::Newer)
                };
                if let Some(conflict) = conflict {
                    return Some(Err(Refused::Conflict(conflict)));
                }
            }
            Some(ns_core::save(&file, &content).map_err(Refused::Error))
        });
        self.disk = Some(Disk::Save(path, Box::new(graph), job));
        self.poll_disk(grace(), ctx)
    }

    /// Returns whether the project was written; reports the error if not.
    fn written(&mut self, path: PathBuf, graph: Graph, result: Result<Stamp, Refused>) -> bool {
        match result {
            Ok(stamp) => {
                self.stamp = Some(stamp);
                self.newer = None;
                self.conflict = None;
                self.saved = graph;
                self.recent.add(&path);
                self.path = Some(path);
                true
            }
            Err(Refused::Conflict(conflict)) => {
                self.conflict = Some(conflict);
                false
            }
            Err(Refused::Error(error)) => {
                self.report("error.save", &path, &error);
                false
            }
        }
    }

    fn report(&mut self, key: &str, path: &Path, error: &ns_core::ProjectError) {
        let error = error.translated();
        self.error = Some(format!("{}\n{}\n{error}", t!(key), path.display()));
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal_open() {
            return;
        }
        if ctx.input_mut(|input| input.consume_shortcut(&HELP)) {
            self.help.open(help::GENERAL);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&NEW)) {
            self.request(Action::New, ctx);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&OPEN)) {
            self.request(Action::Open, ctx);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save(false, ctx);
        }
        // First: the audio export shortcut also matches with Shift held.
        if ctx.input_mut(|input| input.consume_shortcut(&EXPORT_VIDEO)) {
            self.start_video_export(ctx);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&EXPORT)) {
            self.start_export(ctx);
        }
        // A text field being edited has its own undo. Nothing is undone in
        // the middle of a drag.
        if !ctx.text_edit_focused() && !ctx.input(|input| input.pointer.any_down()) {
            // Redo first: the undo shortcut also matches with Shift held.
            if ctx.input_mut(|input| {
                input.consume_shortcut(&REDO) || input.consume_shortcut(&REDO_TOO)
            }) {
                self.redo();
            }
            if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
                self.undo();
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t!("menu.file"), |ui| {
                let item = |ui: &mut egui::Ui, key: &str, shortcut: &KeyboardShortcut| {
                    let text = ui.ctx().format_shortcut(shortcut);
                    ui.add(egui::Button::new(t!(key)).shortcut_text(text))
                        .clicked()
                };
                if item(ui, "menu.new", &NEW) {
                    self.request(Action::New, &ctx);
                }
                if let Some(template) = templates::menu(ui) {
                    self.request(Action::Template(template), &ctx);
                }
                if item(ui, "menu.open", &OPEN) {
                    self.request(Action::Open, &ctx);
                }
                if let Some(path) = self.recent.menu(ui) {
                    self.request(Action::OpenRecent(path), &ctx);
                }
                if item(ui, "menu.save", &SAVE) {
                    self.save(false, &ctx);
                }
                if ui.button(t!("menu.save_as")).clicked() {
                    self.save(true, &ctx);
                }
                if ui.button(t!("menu.find_missing")).clicked() {
                    self.find_missing(&ctx);
                }
                if ui
                    .button(t!("menu.collect"))
                    .on_hover_text(t!("menu.collect_hint"))
                    .clicked()
                {
                    self.ask_collect(&ctx);
                }
                if ui.button(t!("menu.info")).clicked() {
                    self.info_window.open();
                }
                if ui.button(t!("menu.add_files")).clicked() {
                    choose::ask(&ctx, Id::unique(CHOOSE_MEDIA), || {
                        let sounds_and_videos = [MEDIA_EXTENSIONS, VIDEO_EXTENSIONS].concat();
                        let chosen = rfd::FileDialog::new()
                            .add_filter(t!("dialog.media_files"), &sounds_and_videos)
                            .add_filter(t!("dialog.all_files"), &["*"])
                            .pick_files();
                        chosen.unwrap_or_default()
                    });
                }
                ui.separator();
                if item(ui, "menu.export", &EXPORT) {
                    self.start_export(&ctx);
                }
                if item(ui, "menu.export_video", &EXPORT_VIDEO) {
                    self.start_video_export(&ctx);
                }
                if ui
                    .button(t!("menu.batch"))
                    .on_hover_text(t!("menu.batch_hint"))
                    .clicked()
                    && !self.batch.open(self.graph().active())
                {
                    self.export.refuse(t!("batch.no_file").into_owned());
                }
                ui.separator();
                if ui.button(t!("menu.quit")).clicked() {
                    self.request(Action::Quit, &ctx);
                }
            });
            ui.menu_button(t!("menu.edit"), |ui| {
                let item = |ui: &mut egui::Ui, key: &str, enabled, shortcut| {
                    let text = ui.ctx().format_shortcut(shortcut);
                    let button = egui::Button::new(t!(key)).shortcut_text(text);
                    ui.add_enabled(enabled, button).clicked()
                };
                if item(ui, "menu.undo", self.history.can_undo(), &UNDO) {
                    self.undo();
                }
                if item(ui, "menu.redo", self.history.can_redo(), &REDO) {
                    self.redo();
                }
                ui.separator();
                if let Some(edit) = edit_menu(ui, !self.selected.is_empty()) {
                    self.edit = Some(edit);
                }
                if item(ui, "menu.paste", true, &PASTE) {
                    self.ask_paste(&ctx, None);
                }
                ui.separator();
                let button = egui::Button::new(t!("menu.tidy")).shortcut_text("r");
                let enabled = self.snarl.nodes().next().is_some();
                if ui.add_enabled(enabled, button).clicked() {
                    self.tidy = true;
                }
            });
            ui.menu_button(t!("menu.add"), |ui| {
                if let Some(kind) = add_node_menu(ui) {
                    // Cascade, so new nodes do not hide each other.
                    let offset = (self.nodes_added % 8) as f32 * 30.0;
                    self.nodes_added += 1;
                    self.snarl
                        .insert_node(pos2(80.0 + offset, 80.0 + offset), kind.into());
                }
            });
            ui.menu_button(t!("menu.language"), |ui| {
                for (locale, label) in LANGUAGES {
                    if ui.radio(&*rust_i18n::locale() == locale, label).clicked() {
                        rust_i18n::set_locale(locale);
                        ui.close();
                    }
                }
            });
            ui.menu_button(t!("menu.theme"), |ui| {
                for theme in Theme::ALL {
                    if ui.radio(self.theme == theme, theme.label()).clicked() {
                        self.theme = theme;
                        theme.apply(&ctx);
                        ui.close();
                    }
                }
            });
            ui.menu_button(t!("menu.help"), |ui| {
                if ui.button(t!("help.first")).clicked() {
                    self.help.open(help::FIRST);
                }
                let text = ui.ctx().format_shortcut(&HELP);
                let button = egui::Button::new(t!("help.general")).shortcut_text(text);
                if ui.add(button).clicked() {
                    self.help.open(help::GENERAL);
                }
                if ui.button(t!("menu.errors")).clicked() {
                    self.errors.open();
                }
            });
        });
    }

    /// Adds what was recorded, in the middle of the view.
    fn use_take(&mut self, taken: Taken) {
        self.playback.end_take();
        match (taken.path, taken.at) {
            (Some(path), Some(at)) => self.new_take = Some((path, at)),
            (path, _) => self.new_files.extend(path),
        }
        if taken.message.is_some() {
            self.error = taken.message;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.playback.take_record() && !self.modal_open() {
            self.playback.pause();
            self.record.open();
        }
        let colors = self.theme.colors(ctx);
        if let Some(taken) = self
            .record
            .show(ctx, self.path.as_deref(), colors, &mut self.playback)
        {
            self.use_take(taken);
            ctx.request_repaint();
        }
        if let Some((graph, path, stamp)) = self.recovery.show(ctx) {
            self.recover(&graph, path, stamp, ctx);
        }
        // The work first.
        if !self.recovery.is_open() {
            self.errors.show(ctx);
        }
        match self.collect.show(ctx) {
            Some(Ok(collected)) => self.use_collected(collected),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        if let Some(moves) = self.relink.show(ctx) {
            self.move_files(&moves);
            ctx.request_repaint();
        }
        self.ask_about_conflict(ctx);
        self.show_disk(ctx);
        let busy = self.conflict.is_some()
            || self.disk.is_some()
            || self.record.is_ending()
            // These are about to change the project.
            || !self.new_files.is_empty()
            || self.new_take.is_some();
        if !busy
            && !self.modified()
            && let Some(action) = self.pending.take()
        {
            // Saved meanwhile.
            self.perform(action, ctx);
        }
        if let Some(action) = self.pending.clone().filter(|_| !busy) {
            let response = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.label(t!("dialog.unsaved"));
                ui.horizontal(|ui| {
                    // Goes on once written, else still asks.
                    if ui.button(t!("dialog.save")).clicked() {
                        self.save(false, ctx);
                    }
                    if ui.button(t!("dialog.discard")).clicked() {
                        self.pending = None;
                        self.perform(action, ctx);
                    }
                    if ui.button(t!("dialog.cancel")).clicked() {
                        self.pending = None;
                    }
                });
            });
            if response.should_close() {
                self.pending = None;
            }
        }
        if let Some(error) = &self.error {
            let response = egui::Modal::new(egui::Id::unique("error")).show(ctx, |ui| {
                ui.label(error);
                ui.button("OK").clicked()
            });
            if response.inner || response.should_close() {
                self.error = None;
            }
        }
    }

    /// Asks before replacing a project of which something would be lost. Then goes on with
    /// what saving was for, such as quitting.
    fn ask_about_conflict(&mut self, ctx: &egui::Context) {
        let (Some(path), Some(conflict)) = (self.path.clone(), self.conflict.clone()) else {
            return;
        };
        let text = match conflict {
            Conflict::Changed => t!("conflict.changed", path = path.display()),
            Conflict::Newer(version) => {
                t!("conflict.newer", path = path.display(), version = version)
            }
        };
        let response = egui::Modal::new(egui::Id::unique("conflict")).show(ctx, |ui| {
            ui.label(text);
            ui.horizontal(|ui| {
                if ui.button(t!("conflict.save_as")).clicked() {
                    // Still asks if no file is chosen.
                    self.save(true, ctx);
                }
                if ui.button(t!("conflict.replace")).clicked() {
                    self.conflict = None;
                    self.save_to(path.clone(), ctx);
                }
                if ui.button(t!("dialog.cancel")).clicked() {
                    self.conflict = None;
                }
            });
        });
        if response.should_close() {
            self.conflict = None;
        }
    }

    /// Tells that a project is still being read or written.
    fn show_disk(&mut self, ctx: &egui::Context) {
        self.poll_disk(Duration::ZERO, ctx);
        let text = match &self.disk {
            Some(Disk::Open(..)) => t!("disk.opening"),
            Some(Disk::Save(..)) => t!("disk.saving"),
            None => return,
        };
        egui::Modal::new(egui::Id::unique("disk")).show(ctx, |ui| waiting(ui, &text));
    }

    /// Goes on with what the user chose in a window of the desktop.
    fn use_choices(&mut self, ctx: &egui::Context) {
        let one = |key: &str| choose::answer_one(ctx, Id::unique(key));
        if let Some(path) = one(CHOOSE_OPEN) {
            self.open(path, ctx);
        }
        match one(CHOOSE_SAVE).map(files::project_file) {
            Some(Ok(path)) => {
                self.save_to(path, ctx);
            }
            Some(Err(message)) => self.error = Some(message),
            None => {}
        }
        if let Some(folder) = one(CHOOSE_COLLECT) {
            self.collect_in(folder, ctx);
        }
        if let Some(files) = choose::answer(ctx, Id::unique(CHOOSE_MEDIA)) {
            self.new_files.extend(files);
        }
        if self.relink.take_complete() && std::mem::take(&mut self.collecting) {
            choose::ask_one(ctx, Id::unique(CHOOSE_COLLECT), || {
                rfd::FileDialog::new().pick_folder()
            });
        }
    }

    /// Opens the list of nodes when "a" is typed over an empty part of the
    /// editor, which covers `area`.
    fn open_quick_add(&mut self, ctx: &egui::Context, area: Rect, viewer_nodes: &Nodes) {
        if let Some((pointer, position)) = self.quick_add_typed {
            // The list only opens once the key is up. Its text field turns the
            // input method on, which would take the release of a key still
            // held: the system would then repeat it forever.
            take_typed(ctx, "a");
            if self.modal_open() {
                self.quick_add_typed = None;
            } else if !ctx.input(|input| input.key_down(Key::A)) {
                self.quick_add_typed = None;
                self.quick_add = Some(QuickAdd::new(pointer, position));
            }
            return;
        }
        let Some(pointer) = self.typing_over(ctx, area) else {
            return;
        };
        let position = viewer_nodes.to_global.inverse() * pointer;
        // The character, not the key: "A" does nothing.
        if viewer_nodes.at(position).is_none() && take_typed(ctx, "a") {
            self.quick_add_typed = Some((pointer, position));
            // Opens at once if the key is already up.
            self.open_quick_add(ctx, area, viewer_nodes);
        }
    }

    /// Disables or enables the node under the pointer when "m" is typed.
    fn toggle_node(&mut self, ctx: &egui::Context, area: Rect, viewer_nodes: &Nodes) {
        let Some(pointer) = self.typing_over(ctx, area) else {
            return;
        };
        let Some(id) = viewer_nodes.at(viewer_nodes.to_global.inverse() * pointer) else {
            return;
        };
        if take_typed(ctx, "m")
            && !repeats(ctx, Key::M)
            && let Some(node) = self.snarl.get_node_mut(id)
            && node.kind != NodeKind::Splitter
        {
            node.disabled = !node.disabled;
            // This frame shows it as it was.
            ctx.request_repaint();
        }
    }

    /// Adds a splitter under the pointer when "l" is typed, in the `wire` that
    /// is there if any.
    fn add_splitter(
        &mut self,
        ctx: &egui::Context,
        area: Rect,
        viewer_nodes: &Nodes,
        wire: Option<Wire>,
    ) {
        let Some(pointer) = self.typing_over(ctx, area) else {
            return;
        };
        let position = viewer_nodes.to_global.inverse() * pointer;
        if viewer_nodes.at(position).is_some() || !take_typed(ctx, "l") || repeats(ctx, Key::L) {
            return;
        }
        match wire {
            Some(wire) => splitter::insert(&mut self.snarl, wire, position),
            None => {
                splitter::add(&mut self.snarl, position);
            }
        }
        ctx.request_repaint();
    }

    /// Tidies up the nodes, if asked by a menu or by typing "r", and shows
    /// them all.
    fn tidy_nodes(&mut self, ctx: &egui::Context, area: Rect, viewer_nodes: &Nodes) {
        let typed = self.typing_over(ctx, area).is_some() && take_typed(ctx, "r");
        if !(std::mem::take(&mut self.tidy) || typed) || viewer_nodes.rects.is_empty() {
            return;
        }
        let rects: HashMap<u32, Rect> = viewer_nodes
            .rects
            .iter()
            .filter_map(|(id, rect)| Some((u32::try_from(id.0).ok()?, *rect)))
            .collect();
        // Neighbours are lined up by their tops: a dot goes lower.
        let drop = |id: u32| {
            let dot = splitter::is_splitter(&self.snarl, NodeId(id as usize));
            egui::vec2(0.0, if dot { splitter::DROP } else { 0.0 })
        };
        let sizes = rects
            .iter()
            .map(|(&id, rect)| (id, rect.size() + drop(id)))
            .collect();
        let mut graph = self.graph();
        for node in &mut graph.nodes {
            if let Some(rect) = rects.get(&node.id) {
                node.pos = rect.min.into();
            }
        }
        if self.placing > 0 {
            // The wire of the pictures goes over the whole chain: with it, the
            // chain could not be folded, and would be too small to read.
            let sound = |wire: &Connection| {
                let mut nodes = graph.nodes.iter();
                nodes.any(|node| {
                    node.id == wire.to.node && node.kind.input_kind(wire.to.port) != PortKind::Video
                })
            };
            let wires = graph.connections.iter().filter(|wire| sound(wire));
            graph.connections = wires.copied().collect();
        }
        let mut places = tidy(&graph, &sizes, area.size());
        for (&id, corner) in &mut places {
            *corner += drop(id);
        }
        // The position of a node is inside its frame.
        for (&id, &corner) in &places {
            if let Some(node) = self.snarl.get_node_info_mut(NodeId(id as usize)) {
                let inside = rects
                    .get(&id)
                    .map_or(egui::Vec2::ZERO, |rect| node.pos - rect.min);
                node.pos = (corner + inside).round();
            }
        }
        let bounds = tidy::bounds(rects.iter().filter_map(|(id, rect)| {
            let corner = *places.get(id)?;
            Some(Rect::from_min_size(corner, rect.size()))
        }));
        let zoom = tidy::zoom(bounds.size(), area.size()).max(MIN_ZOOM);
        self.look_at = Some(TSTransform::new(
            area.center().to_vec2() - bounds.center().to_vec2() * zoom,
            zoom,
        ));
        ctx.request_repaint();
    }

    /// Adds a node per file, from `position` in the graph. A project alone is
    /// opened instead.
    fn add_files(&mut self, ctx: &egui::Context, mut paths: Vec<PathBuf>, position: Pos2) {
        if let [path] = &paths[..]
            && path.is_file()
            && path
                .extension()
                .is_some_and(|found| found == files::PROJECT_EXTENSION)
        {
            self.request(Action::OpenRecent(paths.remove(0)), ctx);
            return;
        }
        let refused = files::add(&mut self.snarl, paths, position.round());
        let (others, unnamed): (Vec<_>, Vec<_>) =
            refused.iter().partition(|path| path.to_str().is_some());
        let mut messages = Vec::new();
        for (key, refused) in [("error.add_files", others), ("error.name", unnamed)] {
            if refused.is_empty() {
                continue;
            }
            let mut lines = vec![t!(key).into_owned()];
            let shown = refused.iter().take(MAX_NAMES);
            lines.extend(shown.map(|path| path.display().to_string()));
            if refused.len() > MAX_NAMES {
                lines.push("…".to_owned());
            }
            messages.push(lines.join("\n"));
        }
        if !messages.is_empty() {
            self.error = Some(messages.join("\n\n"));
        }
        ctx.request_repaint();
    }

    /// Adds the files chosen in the menu, or dropped on the window.
    fn receive_files(&mut self, ctx: &egui::Context, area: Rect, viewer_nodes: &Nodes) {
        let to_graph = viewer_nodes.to_global.inverse();
        let chosen = std::mem::take(&mut self.new_files);
        if !chosen.is_empty() {
            self.add_files(ctx, chosen, to_graph * area.center());
        }
        if let Some((path, at)) = self.new_take.take() {
            // The name of its folder may not be text.
            if files::text(ctx, &path).is_some() {
                files::add_take(&mut self.snarl, &path, at, to_graph * area.center());
            }
            ctx.request_repaint();
        }
        let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        let dropped: Vec<_> = dropped.iter().map(|file| file.path().to_owned()).collect();
        if !dropped.is_empty() && !self.modal_open() {
            let pointer = ctx.input(|input| input.pointer.latest_pos());
            let place = pointer.filter(|&pointer| area.contains(pointer));
            self.add_files(ctx, dropped, to_graph * place.unwrap_or(area.center()));
        }
    }

    /// Whether the paste key was used without giving any event, as when the
    /// clipboard has files: only its release tells.
    fn pasted_nothing(&mut self, ctx: &egui::Context) -> bool {
        ctx.input(|input| {
            let mut nothing = false;
            for event in &input.events {
                match event {
                    egui::Event::Paste(_) | egui::Event::PasteImage(_) => self.paste_known = true,
                    egui::Event::Key {
                        key: Key::V,
                        pressed,
                        ..
                    } => {
                        nothing |= !pressed && !self.paste_known;
                        self.paste_known = *pressed;
                    }
                    _ => {}
                }
            }
            nothing
        })
    }

    /// Asks for what is in the clipboard. It comes in a later frame, except
    /// files.
    fn ask_paste(&mut self, ctx: &egui::Context, position: Option<Pos2>) {
        let copied = files::copied();
        if !copied.is_empty() {
            match position {
                Some(position) => self.add_files(ctx, copied, position),
                None => self.new_files = copied,
            }
            return;
        }
        self.paste = Some((ctx.cumulative_pass_nr(), position));
        ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
        ctx.request_repaint();
    }

    /// Copies, pastes or removes nodes, if asked by the keyboard or a menu:
    /// those selected, or else the one under the pointer. `menu` is what was
    /// asked for one node.
    fn edit_nodes(
        &mut self,
        ctx: &egui::Context,
        area: Rect,
        viewer_nodes: &Nodes,
        menu: Option<(Edit, NodeId)>,
    ) {
        let from_menu = self.edit.take();
        let pasted_nothing = self.pasted_nothing(ctx);
        if let Some((edit, node)) = menu {
            // The selection only counts if the menu is that of one of its nodes.
            let nodes = if self.selected.contains(&node) {
                self.selected.clone()
            } else {
                vec![node]
            };
            self.apply(ctx, edit, &nodes);
            return;
        }
        if let Some(edit) = from_menu {
            self.apply(ctx, edit, &self.selected.clone());
            return;
        }
        // Nothing comes if the clipboard is empty.
        let now = ctx.cumulative_pass_nr();
        self.paste.take_if(|(asked, _)| now > *asked + PASTE_WAIT);
        if self.paste.is_none() && (!self.typing(ctx) || covered(ctx)) {
            return;
        }
        let pointer = self
            .typing_over(ctx, area)
            .map(|pointer| viewer_nodes.to_global.inverse() * pointer);
        let middle = viewer_nodes.to_global.inverse() * area.center();
        if pasted_nothing {
            let copied = files::copied();
            if !copied.is_empty() {
                self.add_files(ctx, copied, pointer.unwrap_or(middle));
            }
            return;
        }
        if let Some(text) = take_pasted(ctx) {
            let asked = self.paste.take().map(|(_, position)| position);
            let position = asked.unwrap_or(pointer).unwrap_or(middle);
            if let Some(graph) = from_text(&text) {
                clipboard::insert(&mut self.snarl, &graph, position.round());
                ctx.request_repaint();
                return;
            }
            // Some file managers also give the files as text.
            let mut paths = files::copied();
            if paths.is_empty() {
                paths = files::named(&text);
            }
            if !paths.is_empty() {
                self.add_files(ctx, paths, position);
            }
            return;
        }
        if self.paste.is_some() {
            return;
        }
        let nodes = if self.selected.is_empty() {
            let under = pointer.and_then(|pointer| viewer_nodes.at(pointer));
            under.into_iter().collect()
        } else {
            self.selected.clone()
        };
        if nodes.is_empty() {
            return;
        }
        let held = repeats(ctx, Key::D);
        let edit = ctx.input_mut(|input| {
            if take_event(input, &egui::Event::Copy) {
                Some(Edit::Copy)
            } else if take_event(input, &egui::Event::Cut) {
                Some(Edit::Cut)
            } else if input.consume_shortcut(&DUPLICATE) && !held {
                Some(Edit::Duplicate)
            } else if input.consume_shortcut(&REMOVE) {
                Some(Edit::Remove)
            } else {
                None
            }
        });
        if let Some(edit) = edit {
            self.apply(ctx, edit, &nodes);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, edit: Edit, nodes: &[NodeId]) {
        if matches!(edit, Edit::Copy | Edit::Cut) {
            match to_text(&clipboard::extract(&self.snarl, nodes)) {
                Ok(text) => ctx.copy_text(text),
                Err(error) => {
                    crash::note("Nodes could not be copied", &error);
                    self.error = Some(t!("error.internal").into_owned());
                    return;
                }
            }
        }
        match edit {
            Edit::Copy => {}
            Edit::Duplicate => clipboard::duplicate(&mut self.snarl, nodes),
            Edit::Cut | Edit::Remove => {
                clipboard::remove(&mut self.snarl, nodes);
                self.selected.clear();
            }
        }
        ctx.request_repaint();
    }

    /// Gives the wheel to the view under the mouse while Shift is held. Returns
    /// whether it did.
    fn wheel_for_views(&mut self, ctx: &egui::Context) -> bool {
        let (wheel, shift) = ctx.input(|input| {
            let wheel = Wheel {
                zoom: input.zoom_delta(),
                scroll: input.smooth_scroll_delta(),
            };
            (wheel, input.modifiers.shift)
        });
        let turned = wheel.zoom != 1.0 || wheel.scroll != egui::Vec2::ZERO;
        // A turn goes on for a while, maybe after the key is released.
        self.wheeling = self.views.take_hovered() && turned && (shift || self.wheeling);
        self.views.set_wheel(self.wheeling.then_some(wheel));
        self.wheeling
    }

    /// Chooses the part to repeat when "i" or "o" is typed, and repeats it or
    /// not with "b". Adds a chapter with "c".
    fn sound_keys(&mut self, ctx: &egui::Context) {
        if !self.typing(ctx) {
            return;
        }
        if take_typed(ctx, "i") {
            self.playback.start_region();
        }
        if take_typed(ctx, "o") {
            self.playback.end_region();
        }
        if take_typed(ctx, "b") && !repeats(ctx, Key::B) {
            self.playback.toggle_loop();
        }
        if take_typed(ctx, "c") && !repeats(ctx, Key::C) {
            info::add_chapter(&mut self.info, &self.playback);
        }
    }

    /// Whether a key typed now is meant for the editor.
    fn typing(&self, ctx: &egui::Context) -> bool {
        !(self.quick_add.is_some()
            || self.quick_add_typed.is_some()
            || self.modal_open()
            || ctx.text_edit_focused()
            || egui::Popup::is_any_open(ctx)
            || ctx.input(|input| input.pointer.any_down()))
    }

    /// Where the pointer is over the editor, which covers `area`, if a letter
    /// typed now is meant for what is there.
    fn typing_over(&self, ctx: &egui::Context, area: Rect) -> Option<Pos2> {
        let pointer = ctx.input(|input| input.pointer.hover_pos())?;
        (self.typing(ctx) && !covered(ctx) && area.contains(pointer)).then_some(pointer)
    }

    fn show_quick_add(&mut self, ctx: &egui::Context) {
        if self.modal_open() {
            self.quick_add = None;
        }
        let Some(list) = &mut self.quick_add else {
            return;
        };
        match list.show(ctx) {
            Outcome::Stay => {}
            Outcome::Close => self.quick_add = None,
            Outcome::Add(kind, position) => {
                self.snarl.insert_node(position, kind.into());
                self.quick_add = None;
            }
        }
    }

    /// Shows the window that cuts a video, while its node is there.
    fn cut_video(&mut self, ctx: &egui::Context) {
        if let Err(error) = self.cutter.poll(&mut self.info, ctx) {
            self.error = Some(error);
        }
        let Some(node) = self.cutter.node() else {
            return;
        };
        let kind = self.snarl.get_node_mut(node).map(|node| &mut node.kind);
        let Some(NodeKind::Video { path, start, end }) = kind else {
            self.cutter.close();
            return;
        };
        let state = self.library.get(path, true, ctx);
        let colors = self.theme.colors(ctx);
        let part = (path.as_str(), start, end);
        if let Err(error) =
            self.cutter
                .show(ctx, part, state, &mut self.info, &mut self.playback, colors)
        {
            self.error = Some(error);
        }
    }

    /// Frees the audio and the pictures of removed nodes.
    fn release_unused_files(&mut self) {
        let used = self
            .snarl
            .nodes()
            .filter_map(|node| source(&node.kind))
            .collect();
        self.library.retain(&used);
        let videos = self
            .snarl
            .node_ids()
            .filter(|(_, node)| matches!(node.kind, NodeKind::Video { .. }))
            .filter_map(|(id, _)| u32::try_from(id.0).ok())
            .collect();
        self.videos.retain(&videos);
    }

    fn modal_open(&self) -> bool {
        self.pending.is_some()
            || self.conflict.is_some()
            || self.error.is_some()
            || self.export.is_open()
            || self.batch.is_open()
            || self.recovery.is_open()
            || self.relink.is_open()
            || self.collect.is_open()
            || self.record.is_open()
            || self.disk.is_some()
    }

    /// Reads again the files that other programs changed: an export is not to
    /// use what they were.
    fn read_changed_files(&mut self) {
        for path in self.library.check_now() {
            self.videos.forget_file(&path);
        }
    }

    /// Exports what is heard, once all its files are loaded.
    fn start_export(&mut self, ctx: &egui::Context) {
        self.read_changed_files();
        let graph = self.graph().active();
        let clips = self.clips(&graph, ctx);
        let plan = match Plan::audio(&graph, &clips, DEFAULT_SAMPLE_RATE) {
            Ok(plan) => plan,
            Err(error) => {
                self.export
                    .refuse(format!("{}\n{}", t!("error.graph"), error.translated()));
                return;
            }
        };
        if let Some(message) = self.not_ready(&graph, &plan, &clips) {
            self.export.refuse(message);
        } else if plan.frames() == 0 {
            self.export.refuse(t!("export.nothing").into_owned());
        } else {
            // With what is upstream of the nodes rendered ahead.
            let from_video = plan
                .sources()
                .flat_map(|id| graph.upstream(id).nodes)
                .any(|node| matches!(node.kind, NodeKind::Video { .. }));
            let damaged = self.damaged(&graph, plan.sources(), ctx);
            self.export
                .open(plan, graph.info, from_video, self.graph(), damaged);
        }
    }

    /// Exports what the video output gives, once its files are loaded.
    fn start_video_export(&mut self, ctx: &egui::Context) {
        self.read_changed_files();
        let graph = self.graph().active();
        let clips = self.clips(&graph, ctx);
        if graph.video_output().is_none() {
            let message = t!("export.no_video").into_owned();
            self.export.refuse(message);
            return;
        }
        if let Ok(plan) = Plan::new(&graph, &clips, DEFAULT_SAMPLE_RATE)
            && let Some(message) = self.not_ready(&graph, &plan, &clips)
        {
            self.export.refuse(message);
            return;
        }
        match VideoJob::new(&graph, &clips, DEFAULT_SAMPLE_RATE) {
            Ok(job) if job.is_empty() => {
                self.export.refuse(t!("export.no_video").into_owned());
            }
            Ok(job) => {
                let output = graph.video_output().map(|(output, _)| output);
                let damaged = self.damaged(&graph, output, ctx);
                self.export.open_video(job, self.graph(), damaged);
            }
            Err(error) => {
                self.export
                    .refuse(format!("{}\n{}", t!("error.graph"), error.translated()));
            }
        }
    }

    /// Why what `plan` plays cannot be written yet, if it cannot.
    fn not_ready(&self, graph: &Graph, plan: &Plan, clips: &Clips) -> Option<String> {
        if missing_file(graph, plan, clips) {
            return Some(t!("export.not_loaded").into_owned());
        }
        let states: Vec<_> = plan
            .sources()
            .filter(|&id| {
                graph
                    .nodes
                    .iter()
                    .any(|n| n.id == id && n.kind.renders_ahead())
            })
            .map(|id| self.stretches.state(id))
            .collect();
        if states.contains(&Rendering::NoMemory) {
            Some(t!("error.memory").into_owned())
        } else if states.contains(&Rendering::Failed) {
            Some(t!("stretch.failed").into_owned())
        } else if states.contains(&Rendering::Pending) {
            Some(t!("export.computing").into_owned())
        } else {
            None
        }
    }

    /// The decoded audio of the file and video nodes and the result of those
    /// rendered ahead, loading and computing what is not yet.
    fn clips(&mut self, graph: &Graph, ctx: &egui::Context) -> Clips {
        let mut clips = Clips::new();
        for node in &graph.nodes {
            if let Some((path, video)) = source(&node.kind)
                && let State::Ready(clip) = self.library.get(path, video, ctx)
            {
                clips.insert(node.id, clip.audio.clone());
            }
        }
        self.stretches.update(graph, &mut clips, ctx);
        clips
    }

    /// The files upstream of `nodes` of which some could not be read, each once.
    fn damaged(
        &mut self,
        graph: &Graph,
        nodes: impl IntoIterator<Item = u32>,
        ctx: &egui::Context,
    ) -> Vec<Damaged> {
        let mut damaged: Vec<Damaged> = Vec::new();
        for node in nodes.into_iter().flat_map(|id| graph.upstream(id).nodes) {
            if let Some((path, video)) = source(&node.kind)
                && let State::Ready(clip) = self.library.get(path, video, ctx)
                && let Some(damage) = clip.damage
                && damaged.iter().all(|known| known.path != path)
            {
                let path = path.to_owned();
                damaged.push(Damaged { path, damage });
            }
        }
        damaged
    }

    /// Loads the files of the graph and passes it on to the audio output.
    fn update_sound(&mut self, ctx: &egui::Context) {
        let whole = self.graph();
        self.stretches.retain(&whole);
        let graph = whole.active();
        let clips = self.clips(&graph, ctx);
        self.views.update(&graph, &clips, ctx);
        if let Some(error) = self.playback.update(&graph, clips) {
            self.error = Some(error);
        }
    }

    fn title(&self) -> String {
        let name = self.path.as_deref().and_then(Path::file_name).map_or_else(
            || t!("project.untitled").into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mark = if self.modified() { "*" } else { "" };
        format!("{mark}{name} - NodeSound")
    }
}

/// Whether the pointer is over a window or a menu, which are above the
/// background.
fn covered(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.pointer.hover_pos())
        .and_then(|pointer| ctx.layer_id_at(pointer))
        .is_some_and(|layer| layer.order != egui::Order::Background)
}

/// What a click without any modifier does to the selection.
#[derive(Clone, Copy)]
enum Choice {
    /// Only this node is selected.
    Click,
    /// The same, for a node that starts to move.
    Drag(NodeId),
    /// Nothing is selected any more.
    Nothing,
}

impl Choice {
    /// The editor only selects with modifiers: those that do the same.
    fn modifiers(self) -> Modifiers {
        match self {
            Self::Click | Self::Drag(_) => Modifiers::SHIFT | Modifiers::COMMAND,
            Self::Nothing => Modifiers::COMMAND,
        }
    }
}

/// What is clicked or dragged in this frame without modifiers, in the editor
/// called `editor`: a node by its frame, or the background. A click on a
/// setting or a pin is only for them.
fn plain_choice(
    ctx: &egui::Context,
    editor: egui::Id,
    area: Rect,
    view: Option<&Nodes>,
    selected: &[NodeId],
) -> Option<Choice> {
    let view = view?;
    let (modifiers, pointer) = ctx.input(|input| (input.modifiers, input.pointer.interact_pos()));
    let pointer = pointer.filter(|&pointer| area.contains(pointer))?;
    let primary = ctx.input(|input| {
        input.pointer.primary_down() || input.pointer.button_released(PointerButton::Primary)
    });
    if modifiers.any() || !primary || covered(ctx) {
        return None;
    }
    let (clicked, dragged) = ctx.interaction_snapshot(|now| (now.clicked, now.drag_started));
    // The name that the editor gives to the frame of a node.
    let node = |id: egui::Id| {
        let mut nodes = view.rects.iter().map(|(node, _)| *node);
        nodes.find(|node| editor.with(("snarl-node", *node)).with("frame") == id)
    };
    if let Some(node) = dragged.and_then(node) {
        // Selected nodes move together.
        return (!selected.contains(&node)).then_some(Choice::Drag(node));
    }
    if clicked.and_then(node).is_some() {
        return Some(Choice::Click);
    }
    let place = view.to_global.inverse() * pointer;
    let near = |rect: &Rect| rect.expand(PIN_MARGIN).contains(place);
    let free = !view.rects.iter().any(|(_, rect)| near(rect));
    (clicked.is_some() && free).then_some(Choice::Nothing)
}

/// Removes an event of this frame, so that nothing else receives it. Returns
/// whether there was one.
fn take_event(input: &mut egui::InputState, wanted: &egui::Event) -> bool {
    let before = input.events.len();
    input.events.retain(|event| event != wanted);
    input.events.len() < before
}

/// Removes the text pasted during this frame.
fn take_pasted(ctx: &egui::Context) -> Option<String> {
    ctx.input_mut(|input| {
        let mut events = input.events.iter();
        let index = events.position(|event| matches!(event, egui::Event::Paste(_)))?;
        match input.events.remove(index) {
            egui::Event::Paste(text) => Some(text),
            _ => None,
        }
    })
}

/// Removes the `letter` typed during this frame, so that nothing else, such as
/// the search field, receives it. Returns whether there was one.
fn take_typed(ctx: &egui::Context, letter: &str) -> bool {
    ctx.input_mut(|input| {
        let before = input.events.len();
        input
            .events
            .retain(|event| !matches!(event, egui::Event::Text(text) if text == letter));
        input.events.len() < before
    })
}

/// Whether `key` is held: what it does happens once, however long.
fn repeats(ctx: &egui::Context, key: Key) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: held, repeat: true, .. } if *held == key)
        })
    })
}

/// Whether a file that `plan` plays is not decoded yet, directly or through a
/// node rendered ahead.
fn missing_file(graph: &Graph, plan: &Plan, clips: &Clips) -> bool {
    plan.sources()
        .flat_map(|id| graph.upstream(id).nodes)
        .any(|node| source(&node.kind).is_some() && !clips.contains_key(&node.id))
}

/// The file a node reads, and whether it reads it as a video.
fn source(kind: &NodeKind) -> Option<(&str, bool)> {
    let (path, video) = match kind {
        NodeKind::File { path } => (path, false),
        NodeKind::Video { path, .. } => (path, true),
        _ => return None,
    };
    (!path.is_empty()).then_some((path.as_str(), video))
}

/// The interface language for a locale such as `nl_BE.UTF-8`: English if it
/// is not translated.
fn interface_language(locale: &str) -> &'static str {
    LANGUAGES
        .iter()
        .map(|&(code, _)| code)
        .find(|code| locale.starts_with(code))
        .unwrap_or("en")
}

/// The locale for messages, following the POSIX precedence.
fn system_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
}

/// Whether others changed the file of a project since it was read or written
/// here, holding `known`. If it is gone, nothing can be lost.
fn changed_elsewhere(path: &Path, known: Option<Stamp>) -> bool {
    match ns_core::stamp(path) {
        Ok(stamp) => known != Some(stamp),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("NodeSound", &[files::PROJECT_EXTENSION])
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        choose::block(ctx, input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(LANGUAGE_KEY, rust_i18n::locale().to_string());
        storage.set_string(THEME_KEY, self.theme.code().to_owned());
        self.recent.save(storage);
        self.record.save(storage);
    }

    fn on_exit(&mut self) {
        // Closed without asking, as when the desktop goes away: the copy stays.
        if self.quitting || !self.modified() {
            self.recovery.clear();
        }
    }
}

impl App {
    /// One frame of the window.
    fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let closing = ctx.input(|input| input.viewport().close_requested()) && !self.quitting;
        let taken = if closing {
            self.record.interrupt()
        } else {
            None
        };
        // The node of the take is to be added, then maybe saved.
        let recorded = taken.is_some();
        if let Some(taken) = taken {
            self.use_take(taken);
        }
        // Something is still being written.
        let busy = self.record.is_ending() || self.disk.is_some();
        if closing && (recorded || busy || self.modified()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Action::Quit);
        }
        // Back from another program, which may have changed the files.
        if ctx.input(|input| input.events.contains(&egui::Event::WindowFocused(true))) {
            self.library.check(&ctx);
        }
        for path in self.library.poll() {
            self.videos.forget_file(&path);
        }
        self.use_choices(&ctx);
        self.shortcuts(&ctx);
        if !self.modal_open()
            && let Err(error) = self.playback.shortcuts(&ctx)
        {
            self.error = Some(error);
        }
        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("transport").show(ui, |ui| {
            if let Err(error) = self.playback.transport_bar(ui, &self.info.chapters) {
                self.error = Some(error);
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.snarl.nodes().next().is_none() {
                ui.weak(t!("editor.empty"));
            }
            if self.wheel_for_views(&ctx)
                && let Some(view) = &self.view
            {
                // The editor would move too.
                self.look_at.get_or_insert(view.to_global);
            }
            let mut viewer = Viewer {
                library: &mut self.library,
                views: &mut self.views,
                videos: &mut self.videos,
                playback: &self.playback,
                stretches: &mut self.stretches,
                colors: self.theme.colors(&ctx),
                seek: None,
                to_global: TSTransform::IDENTITY,
                node_rects: Vec::new(),
                cut: None,
                help: None,
                tidy: false,
                edit: None,
                paste: None,
                look_at: self.look_at.take(),
                wire: None,
                pointer: None,
            };
            let area = ui.available_rect_before_wrap();
            // Else a text in a node would take the clicks meant for the node.
            ui.style_mut().interaction.selectable_labels = false;
            let zoom = self
                .view
                .as_ref()
                .map_or(1.0, |view| view.to_global.scaling);
            let id = egui::Id::unique(("editor", self.editor));
            let widget = SnarlWidget::new()
                .id(id)
                .style(editor_style(ui.style(), zoom));
            let choice = plain_choice(&ctx, id, area, self.view.as_ref(), &self.selected);
            if let Some(choice) = choice {
                ctx.input_mut(|input| input.modifiers = choice.modifiers());
            }
            widget.show(&mut self.snarl, &mut viewer, ui);
            if let Some(choice) = choice {
                ctx.input_mut(|input| input.modifiers = Modifiers::NONE);
                // With modifiers, the editor does not move the node.
                if let Choice::Drag(node) = choice
                    && let Some(node) = self.snarl.get_node_info_mut(node)
                {
                    node.pos += ctx.input(|input| input.pointer.delta()) / zoom;
                }
                // The frame of the selection was drawn before the click.
                ctx.request_repaint();
            }
            self.selected = widget.get_selected_nodes(ui);
            self.selected
                .retain(|&node| self.snarl.get_node(node).is_some());
            let nodes = Nodes {
                to_global: viewer.to_global,
                rects: viewer.node_rects,
            };
            let (wire, pointer) = (viewer.wire, viewer.pointer);
            let (edit, paste) = (viewer.edit, viewer.paste);
            self.tidy |= viewer.tidy;
            if let Some(page) = viewer.help {
                self.help.open(page);
            }
            if let Some(node) = viewer.cut {
                self.cutter.open(node);
            }
            if let Some(position) = viewer.seek {
                self.playback.seek(position);
            }
            if paste.is_some() {
                self.ask_paste(&ctx, paste);
            }
            self.edit_nodes(&ctx, area, &nodes, edit);
            self.receive_files(&ctx, area, &nodes);
            self.sound_keys(&ctx);
            self.open_quick_add(&ctx, area, &nodes);
            self.toggle_node(&ctx, area, &nodes);
            if let (Some((wire, true)), Some(position)) = (wire, pointer) {
                splitter::insert(&mut self.snarl, wire, position);
                ctx.request_repaint();
            }
            self.add_splitter(&ctx, area, &nodes, wire.map(|(wire, _)| wire));
            if self.placing > 0 && !nodes.rects.is_empty() {
                self.tidy = true;
                self.tidy_nodes(&ctx, area, &nodes);
                self.placing -= 1;
                self.saved = self.graph();
                self.history.reset(self.saved.clone());
                ctx.request_repaint();
            }
            self.tidy_nodes(&ctx, area, &nodes);
            self.view = Some(nodes);
            if self.snarl.nodes().next().is_none()
                && self.quick_add.is_none()
                && let Some(choice) = templates::list(ui, area)
            {
                match choice {
                    Start::Template(template) => self.request(Action::Template(template), &ctx),
                    Start::Guide => self.help.open(help::FIRST),
                }
            }
        });
        self.help.show(&ctx);
        self.info_window
            .show(&ctx, &mut self.info, &mut self.playback);
        self.cut_video(&ctx);
        self.show_quick_add(&ctx);
        self.record(&ctx);
        if let Some(refused) = files::take_refused(&ctx) {
            self.error = Some(refused);
        }
        let graph = self.graph();
        if let Some(error) = self.recovery.update(
            &graph,
            &self.saved,
            (self.path.as_deref(), self.stamp),
            &ctx,
        ) {
            self.error = Some(error);
        }
        self.release_unused_files();
        self.update_sound(&ctx);
        self.dialogs(&ctx);
        self.export.show(&ctx, self.path.as_deref());
        self.batch.show(&ctx);
        choose::show(&ctx);
        ctx.send_viewport_cmd(ViewportCommand::Title(self.title()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::default_kinds;

    /// One frame in which `key` is pressed, or nothing happens.
    fn frame(app: &mut App, ctx: &egui::Context, key: Option<(Key, Modifiers)>) {
        let mut input = egui::RawInput::default();
        if let Some((key, modifiers)) = key {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
        let mut output = ctx.run_ui(input, |ui| {
            app.shortcuts(ui.ctx());
            app.record(ui.ctx());
        });
        // Nothing is painted.
        output.textures_delta.clear();
    }

    #[test]
    fn picks_the_language_of_the_locale() {
        for (locale, language) in [
            ("fr_FR.UTF-8", "fr"),
            ("nl_BE.UTF-8", "nl"),
            ("nl", "nl"),
            ("de_DE.UTF-8", "en"),
            ("", "en"),
        ] {
            assert_eq!(interface_language(locale), language, "{locale}");
        }
    }

    #[test]
    fn shortcuts_undo_and_redo() {
        let ctx = egui::Context::default();
        let mut app = App::default();
        for nodes in 1..=2 {
            app.snarl
                .insert_node(pos2(0.0, 0.0), NodeKind::Meter.into());
            frame(&mut app, &ctx, None);
            assert_eq!(app.snarl.nodes().count(), nodes);
        }
        let shifted = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        for (key, modifiers, nodes) in [
            (Key::Z, Modifiers::COMMAND, 1),
            (Key::Z, Modifiers::COMMAND, 0),
            (Key::Z, shifted, 1),
            (Key::Y, Modifiers::COMMAND, 2),
            (Key::Z, Modifiers::COMMAND, 1),
        ] {
            frame(&mut app, &ctx, Some((key, modifiers)));
            assert_eq!(app.snarl.nodes().count(), nodes, "{key:?}");
        }
        assert!(app.modified());
        frame(&mut app, &ctx, Some((Key::Z, Modifiers::COMMAND)));
        // Back to the saved state.
        assert!(!app.modified());
    }

    /// One frame of the whole window, with these events.
    fn window(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear();
    }

    fn press(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn release(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn text(text: &str) -> egui::Event {
        egui::Event::Text(text.to_owned())
    }

    /// A window that has been drawn, with the pointer at `pointer`.
    fn pointing_at(app: &mut App, pointer: egui::Pos2) -> egui::Context {
        let ctx = egui::Context::default();
        window(app, &ctx, vec![]);
        window(app, &ctx, vec![egui::Event::PointerMoved(pointer)]);
        window(app, &ctx, vec![]);
        ctx
    }

    fn kinds(app: &App) -> Vec<&NodeKind> {
        app.snarl.nodes().map(|node| &node.kind).collect()
    }

    #[test]
    fn typing_a_over_an_empty_part_adds_a_node_there() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        window(&mut app, &ctx, vec![press(Key::A), text("a")]);
        // Not while the key is held, however long it repeats.
        window(&mut app, &ctx, vec![press(Key::A), text("a")]);
        assert!(app.quick_add.is_none());
        window(&mut app, &ctx, vec![release(Key::A)]);
        assert!(app.quick_add.is_some());
        // The "a" that opened the list is not part of the search.
        window(&mut app, &ctx, vec![text("mix")]);
        window(&mut app, &ctx, vec![press(Key::Enter)]);
        assert!(app.quick_add.is_none());
        assert_eq!(kinds(&app), [&NodeKind::Mixer { inputs: 2 }]);
        let (_, position, _) = app.snarl.nodes_pos_ids().next().expect("a node");
        window(&mut app, &ctx, vec![]);
        // The view does not move, so the node is under the pointer.
        window(&mut app, &ctx, vec![text("a")]);
        assert!(
            app.quick_add.is_none(),
            "opened over the node at {position}"
        );
    }

    #[test]
    fn arrows_choose_and_escape_closes() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        window(&mut app, &ctx, vec![text("a")]);
        window(&mut app, &ctx, vec![press(Key::ArrowDown)]);
        window(&mut app, &ctx, vec![press(Key::Enter)]);
        assert!(matches!(kinds(&app)[..], [NodeKind::Video { .. }]));

        let ctx = pointing_at(&mut app, pos2(1000.0, 600.0));
        window(&mut app, &ctx, vec![text("a")]);
        assert!(app.quick_add.is_some());
        window(&mut app, &ctx, vec![press(Key::Escape)]);
        assert!(app.quick_add.is_none());
        assert_eq!(app.snarl.nodes().count(), 1);
    }

    #[test]
    fn only_a_lowercase_a_over_the_editor_opens_the_list() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        window(&mut app, &ctx, vec![text("A")]);
        assert!(app.quick_add.is_none());
        // Over the menu bar.
        let ctx = pointing_at(&mut app, pos2(600.0, 5.0));
        window(&mut app, &ctx, vec![text("a")]);
        assert!(app.quick_add.is_none());
    }

    #[test]
    fn typing_m_over_a_node_disables_and_enables_it() {
        let over = pos2(600.0, 400.0);
        let mut app = App::default();
        let ctx = pointing_at(&mut app, over);
        // Over an empty part.
        window(&mut app, &ctx, vec![text("m")]);
        window(&mut app, &ctx, vec![text("a")]);
        window(&mut app, &ctx, vec![text("mix")]);
        window(&mut app, &ctx, vec![press(Key::Enter)]);
        window(&mut app, &ctx, vec![]);
        let disabled = |app: &App| app.snarl.nodes().next().expect("a node").disabled;
        assert!(!disabled(&app));
        window(&mut app, &ctx, vec![text("M")]);
        assert!(!disabled(&app));
        window(&mut app, &ctx, vec![press(Key::M), text("m")]);
        assert!(disabled(&app));
        // Held.
        window(&mut app, &ctx, vec![press(Key::M), text("m")]);
        window(&mut app, &ctx, vec![press(Key::M), text("m")]);
        assert!(disabled(&app));
        window(&mut app, &ctx, vec![release(Key::M)]);
        window(&mut app, &ctx, vec![press(Key::M), text("m")]);
        assert!(!disabled(&app));
        window(&mut app, &ctx, vec![release(Key::M)]);
        app.undo();
        assert!(disabled(&app));
        app.redo();
        assert!(!disabled(&app));
        // Under the search list.
        app.quick_add = Some(QuickAdd::new(pos2(100.0, 100.0), pos2(0.0, 0.0)));
        window(&mut app, &ctx, vec![text("m")]);
        assert!(!disabled(&app));
    }

    #[test]
    fn a_template_opens_tidied_as_a_new_project() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(20.0, 700.0));
        // Offered in the empty editor.
        for template in Template::ALL {
            app.perform(Action::New, &ctx);
            window(&mut app, &ctx, vec![]);
            assert!(find(&mut app, &ctx, "Start from a template").is_some());
            if template == Template::Podcast {
                click_on(&mut app, &ctx, "Podcast with one voice");
            } else {
                app.request(Action::Template(template), &ctx);
            }
            for _ in 0..6 {
                window(&mut app, &ctx, vec![]);
            }
            assert_eq!(app.snarl.nodes().count(), template.graph().nodes.len());
            assert!(!app.modified() && app.path.is_none() && app.pending.is_none());
            assert!(!app.history.can_undo());
            // None hides another.
            let view = app.view.as_ref().unwrap();
            for (index, (_, a)) in view.rects.iter().enumerate() {
                for (_, b) in &view.rects[..index] {
                    assert!(!a.intersects(*b), "{template:?}: {a:?} {b:?}");
                }
            }
            assert!(find(&mut app, &ctx, "Start from a template").is_none());
        }
        // Work is not lost for it.
        app.snarl
            .insert_node(pos2(0.0, 0.0), NodeKind::Output.into());
        app.request(Action::Template(Template::Clean), &ctx);
        assert!(app.pending.is_some());
    }

    #[test]
    fn the_cover_is_found_again_and_removed() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        app.info.cover = "/gone/cover.png".into();
        app.record(&ctx);
        app.info_window.open();
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        assert!(find(&mut app, &ctx, "cover.png").is_some());
        // Asked for with the other missing files.
        app.ask_collect(&ctx);
        assert!(app.relink.is_open());
        app.move_files(&Moves::from([(
            "/gone/cover.png".to_owned(),
            "/here/cover.png".to_owned(),
        )]));
        assert_eq!(app.info.cover, "/here/cover.png");
        app.undo();
        assert_eq!(app.info.cover, "/gone/cover.png");
        app.relink = Relink::default();
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, "Remove the image");
        assert!(app.info.cover.is_empty());
    }

    #[test]
    fn the_window_that_cuts_goes_with_its_video() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        let video = || NodeKind::Video {
            path: "/nonexistent.mp4".into(),
            start: 0.0,
            end: None,
        };
        let node = app.snarl.insert_node(pos2(0.0, 0.0), video().into());
        app.cutter.open(node);
        window(&mut app, &ctx, vec![]);
        assert_eq!(app.cutter.node(), Some(node));
        app.snarl.remove_node(node);
        window(&mut app, &ctx, vec![]);
        assert_eq!(app.cutter.node(), None);
        // The nodes of another project have the same numbers.
        let node = app.snarl.insert_node(pos2(0.0, 0.0), video().into());
        app.cutter.open(node);
        app.perform(Action::New, &ctx);
        assert_eq!(app.cutter.node(), None);
    }

    #[test]
    fn typing_c_adds_a_chapter_where_the_sound_is() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        // No sound, no chapter.
        window(&mut app, &ctx, vec![press(Key::C), text("c")]);
        window(&mut app, &ctx, vec![release(Key::C)]);
        assert!(app.info.chapters.is_empty());
        let noise = default_kinds()
            .into_iter()
            .find(|kind| matches!(kind, NodeKind::Noise { .. }))
            .expect("a noise");
        let ids = [noise, NodeKind::Output]
            .map(|kind| app.snarl.insert_node(pos2(0.0, 0.0), kind.into()));
        let from = egui_snarl::OutPinId {
            node: ids[0],
            output: 0,
        };
        let to = egui_snarl::InPinId {
            node: ids[1],
            input: 0,
        };
        app.snarl.connect(from, to);
        window(&mut app, &ctx, vec![]);
        let half = app.playback.length() / 2.0;
        assert!(half > 0.0);
        for time in [half, 0.0] {
            app.playback.seek_seconds(time);
            window(&mut app, &ctx, vec![press(Key::C), text("c")]);
            window(&mut app, &ctx, vec![release(Key::C)]);
        }
        let times = |app: &App| -> Vec<f64> { app.info.chapters.iter().map(|c| c.time).collect() };
        assert_eq!(times(&app), [0.0, half]);
        assert!(app.modified());
        // One step to undo each.
        app.undo();
        assert_eq!(times(&app), [half]);
        app.redo();
        assert_eq!(times(&app), [0.0, half]);

        // The window shows them, and removes them.
        app.info_window.open();
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, "🗑");
        assert_eq!(times(&app), [half]);

        // They are in the project, and not in the next one.
        let folder =
            std::env::temp_dir().join(format!("nodesound-chapters-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let project = folder.join("a.nsound");
        assert!(app.save_to(project.clone(), &ctx));
        assert!(!app.modified());
        app.perform(Action::New, &ctx);
        assert!(app.info.is_empty() && !app.modified());
        app.open(project.clone(), &ctx);
        assert_eq!(times(&app), [half]);
        assert!(!app.modified());
        // Nor are they lost by a crash.
        let copy = app.graph();
        app.perform(Action::New, &ctx);
        app.recover(&copy, Some(project), None, &ctx);
        assert_eq!(times(&app), [half]);
        assert!(!app.modified());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn m_reaches_the_node_on_top() {
        let nodes = Nodes {
            to_global: TSTransform::IDENTITY,
            rects: [0.0, 50.0]
                .into_iter()
                .enumerate()
                .map(|(id, x)| {
                    let rect = Rect::from_min_max(pos2(x, 0.0), pos2(x + 100.0, 100.0));
                    (NodeId(id), rect)
                })
                .collect(),
        };
        assert_eq!(nodes.at(pos2(20.0, 50.0)), Some(NodeId(0)));
        assert_eq!(nodes.at(pos2(70.0, 50.0)), Some(NodeId(1)));
        assert_eq!(nodes.at(pos2(200.0, 50.0)), None);
    }

    #[test]
    fn nothing_is_exported_while_a_node_computes() {
        let ctx = egui::Context::default();
        let mut app = App::default();
        let tone = default_kinds()
            .into_iter()
            .find(|kind| matches!(kind, NodeKind::Oscillator { .. }))
            .expect("an oscillator");
        let pitch = NodeKind::Pitch {
            semitones: 3.0,
            cents: 0.0,
            formants: true,
        };
        let ids = [tone, pitch, NodeKind::Output]
            .map(|kind| app.snarl.insert_node(pos2(0.0, 0.0), kind.into()));
        for pair in ids.windows(2) {
            let from = egui_snarl::OutPinId {
                node: pair[0],
                output: 0,
            };
            let to = egui_snarl::InPinId {
                node: pair[1],
                input: 0,
            };
            app.snarl.connect(from, to);
        }
        let graph = to_graph(&app.snarl);
        let refusal = |app: &mut App| {
            let clips = app.clips(&graph, &ctx);
            let plan = Plan::audio(&graph, &clips, DEFAULT_SAMPLE_RATE).expect("a valid graph");
            app.not_ready(&graph, &plan, &clips)
        };
        assert_eq!(refusal(&mut app), Some(t!("export.computing").into_owned()));
        let start = std::time::Instant::now();
        while refusal(&mut app).is_some() {
            assert!(start.elapsed().as_secs() < 60, "never computed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn typing_r_tidies_up_and_shows_every_node() {
        let mut app = App::default();
        for kind in default_kinds() {
            app.snarl.insert_node(pos2(50.0, 50.0), kind.into());
        }
        let ids: Vec<_> = app.snarl.node_ids().map(|(id, _)| id).collect();
        let output = |node| egui_snarl::OutPinId { node, output: 0 };
        let input = |node| egui_snarl::InPinId { node, input: 0 };
        let find = |app: &App, wanted: &NodeKind| {
            let mut nodes = app.snarl.node_ids();
            nodes
                .find(|(_, node)| node.kind == *wanted)
                .expect("a node")
                .0
        };
        let (reverse, last) = (
            find(&app, &NodeKind::Reverse),
            find(&app, &NodeKind::Output),
        );
        app.snarl.connect(output(ids[0]), input(reverse));
        app.snarl.connect(output(reverse), input(last));
        let ctx = pointing_at(&mut app, pos2(1000.0, 650.0));
        let before = to_graph(&app.snarl);
        window(&mut app, &ctx, vec![text("R")]);
        assert!(to_graph(&app.snarl) == before);

        window(&mut app, &ctx, vec![text("r")]);
        // The view follows in the next frame.
        assert!(app.look_at.is_some());
        window(&mut app, &ctx, vec![]);
        let after = to_graph(&app.snarl);
        assert!(after != before);
        // Everything is in the window: every node answers to the pointer.
        let shown = app.view.take().expect("a view");
        let editor = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0));
        assert_eq!(shown.rects.len(), ids.len());
        for (index, (id, rect)) in shown.rects.iter().enumerate() {
            assert!(editor.contains_rect(shown.to_global * *rect), "{id:?}");
            for (other, below) in &shown.rects[..index] {
                assert!(!rect.intersects(*below), "{id:?} on {other:?}");
            }
        }
        window(&mut app, &ctx, vec![text("r")]);
        window(&mut app, &ctx, vec![]);
        assert!(to_graph(&app.snarl) == after, "tidied twice");

        app.undo();
        assert!(to_graph(&app.snarl) == before);
        app.redo();
        assert!(to_graph(&app.snarl) == after);
        // Not while searching a node.
        app.undo();
        app.quick_add = Some(QuickAdd::new(pos2(100.0, 100.0), pos2(0.0, 0.0)));
        window(&mut app, &ctx, vec![text("r")]);
        assert!(to_graph(&app.snarl) == before);
    }

    fn button(position: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: position,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click(app: &mut App, ctx: &egui::Context, position: Pos2, with: egui::PointerButton) {
        window(app, ctx, vec![egui::Event::PointerMoved(position)]);
        window(app, ctx, vec![]);
        for pressed in [true, false] {
            window(app, ctx, vec![button(position, with, pressed)]);
        }
    }

    fn drag(app: &mut App, ctx: &egui::Context, from: Pos2, to: Pos2) {
        let primary = egui::PointerButton::Primary;
        window(app, ctx, vec![egui::Event::PointerMoved(from)]);
        window(app, ctx, vec![]);
        window(app, ctx, vec![button(from, primary, true)]);
        for step in 1..=4 {
            let position = from + (to - from) * (step as f32 / 4.0);
            window(app, ctx, vec![egui::Event::PointerMoved(position)]);
        }
        window(app, ctx, vec![]);
        window(app, ctx, vec![button(to, primary, false)]);
        window(app, ctx, vec![]);
    }

    /// Where a node is on screen.
    fn on_screen(app: &App, node: NodeId) -> Rect {
        let view = app.view.as_ref().expect("a view");
        let (_, rect) = view
            .rects
            .iter()
            .find(|(id, _)| *id == node)
            .expect("drawn");
        view.to_global * *rect
    }

    /// The wires, as pairs of nodes.
    fn wires(app: &App) -> Vec<(usize, usize)> {
        let graph = to_graph(&app.snarl);
        let wires = graph.connections.iter();
        wires
            .map(|wire| (wire.from.node as usize, wire.to.node as usize))
            .collect()
    }

    /// From the centre of a splitter to a part that is not its pins.
    const RING: egui::Vec2 = egui::vec2(0.0, -10.0);
    const HALF: egui::Vec2 = egui::vec2(4.0, 0.0);

    /// Two splitters, wired or not, in a window that shows them unscaled.
    fn two_splitters(wired: bool) -> (App, egui::Context, [Pos2; 2]) {
        let mut app = App::default();
        let nodes = [100.0, 400.0].map(|x| splitter::add(&mut app.snarl, pos2(x, 100.0)));
        if wired {
            app.snarl.connect(
                egui_snarl::OutPinId {
                    node: nodes[0],
                    output: 0,
                },
                egui_snarl::InPinId {
                    node: nodes[1],
                    input: 0,
                },
            );
        }
        let ctx = pointing_at(&mut app, pos2(5.0, 5.0));
        app.look_at = Some(TSTransform::IDENTITY);
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        for node in nodes {
            let size = on_screen(&app, node).size();
            assert!(
                (size - egui::Vec2::splat(splitter::SIZE)).abs().max_elem() <= 1.0,
                "{size}"
            );
        }
        let centers = nodes.map(|node| on_screen(&app, node).center());
        (app, ctx, centers)
    }

    #[test]
    fn the_wheel_zooms_a_waveform_and_a_click_goes_to_the_right_time() {
        let mut app = App::default();
        let kinds = [
            NodeKind::Oscillator {
                wave: ns_core::Waveshape::Sine,
                frequency: 440.0,
                level: -12.0,
                duration: 8.0,
                pitch: 1.0,
                depth: 1.0,
            },
            NodeKind::Waveform,
            NodeKind::Output,
        ];
        let mut x = -300.0;
        let nodes = kinds.map(|kind| {
            x += 400.0;
            app.snarl.insert_node(pos2(x, 100.0), kind.into())
        });
        for pair in nodes.windows(2) {
            let from = egui_snarl::OutPinId {
                node: pair[0],
                output: 0,
            };
            let to = egui_snarl::InPinId {
                node: pair[1],
                input: 0,
            };
            app.snarl.connect(from, to);
        }
        let ctx = pointing_at(&mut app, pos2(5.0, 5.0));
        app.look_at = Some(TSTransform::IDENTITY);
        let start = std::time::Instant::now();
        // The scale is drawn with the sound: here from 0 to 8 seconds.
        let mark = loop {
            window(&mut app, &ctx, vec![]);
            if let Some(mark) = find(&mut app, &ctx, "0:04") {
                break mark;
            }
            assert!(start.elapsed().as_secs() < 20, "never drawn");
            std::thread::yield_now();
        };
        let at = mark - egui::vec2(0.0, 50.0);
        let click_at = |app: &mut App, position| {
            click(app, &ctx, position, egui::PointerButton::Primary);
            // Not a double click with the next one.
            for _ in 0..60 {
                window(app, &ctx, vec![]);
            }
            app.playback.position() as f64 / 48_000.0
        };
        let before = click_at(&mut app, at);
        assert!((4.0..4.8).contains(&before), "{before}");

        let turn = |app: &mut App, modifiers, lines| {
            let view = app.view.as_ref().unwrap().to_global;
            let wheel = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, lines),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers,
            };
            let held = egui::Event::ModifiersChanged(modifiers);
            window(app, &ctx, vec![held, wheel]);
            for _ in 0..60 {
                window(app, &ctx, vec![]);
            }
            let released = egui::Event::ModifiersChanged(Modifiers::NONE);
            window(app, &ctx, vec![released]);
            app.view.as_ref().unwrap().to_global != view
        };
        let both = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT;
        assert!(!turn(&mut app, both, 4.0), "the editor does not move");
        // The time under the mouse stays, and the scale is finer.
        let zoomed = click_at(&mut app, at);
        assert!((zoomed - before).abs() < 0.05, "{zoomed} for {before}");
        let near = click_at(&mut app, at + egui::vec2(32.0, 0.0));
        assert!((0.1..0.3).contains(&(near - zoomed)), "{near} {zoomed}");
        // Down goes further in time.
        assert!(!turn(&mut app, Modifiers::SHIFT, -2.0));
        let later = click_at(&mut app, at);
        assert!((0.3..0.6).contains(&(later - zoomed)), "{later} {zoomed}");
        // The buttons do the same around the playback position.
        let shown = app.playback.position();
        click_on(&mut app, &ctx, "+");
        click_on(&mut app, &ctx, "−");
        assert_eq!(app.playback.position(), shown, "a button does not seek");
        assert!((click_at(&mut app, at) - later).abs() < 0.05);
        click_on(&mut app, &ctx, "+");
        let near = click_at(&mut app, at + egui::vec2(32.0, 0.0));
        assert!((0.05..0.15).contains(&(near - later)), "{near} {later}");
        // Without Shift, the wheel is for the editor.
        assert!(turn(&mut app, Modifiers::NONE, 1.0));
        assert!(turn(&mut app, Modifiers::NONE, -1.0));
        // A double click shows everything again.
        for _ in 0..2 {
            click(&mut app, &ctx, at, egui::PointerButton::Primary);
        }
        for _ in 0..60 {
            window(&mut app, &ctx, vec![]);
        }
        let all = click_at(&mut app, at);
        assert!((all - before).abs() < 0.05, "{all} for {before}");
    }

    #[test]
    fn a_take_becomes_a_node_that_can_be_undone() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(5.0, 5.0));
        let path = std::env::temp_dir().join(format!("nodesound-take-{}.wav", std::process::id()));
        std::fs::write(&path, "").unwrap();
        let kind = NodeKind::File {
            path: path.to_str().unwrap().to_owned(),
        };
        // Recorded over the project: at its place, in one step to undo.
        app.use_take(Taken {
            path: Some(path.clone()),
            at: Some(2.5),
            message: None,
        });
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        let graph = to_graph(&app.snarl);
        let offset = NodeKind::Offset {
            before: 2.5,
            after: 0.0,
        };
        assert!(graph.nodes.iter().map(|n| &n.kind).eq([&kind, &offset]));
        assert_eq!(graph.connections.len(), 1);
        app.undo();
        assert_eq!(app.snarl.nodes().count(), 0);

        app.use_take(Taken {
            path: Some(path.clone()),
            at: None,
            message: None,
        });
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        assert!(app.snarl.nodes().map(|node| &node.kind).eq([&kind]));
        app.undo();
        assert_eq!(app.snarl.nodes().count(), 0);
        assert!(path.exists(), "undoing keeps the file");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_chosen_part_becomes_the_print_of_a_noise() {
        let mut app = App::default();
        let kinds = [
            NodeKind::Noise {
                color: ns_core::NoiseColor::White,
                level: -18.0,
                duration: 5.0,
            },
            NodeKind::Denoise {
                mode: ns_core::DenoiseMode::Print,
                strength: 1.0,
                reduction: 15.0,
                sensitivity: 3.0,
                from: 0.0,
                to: 0.0,
            },
            // What is heard is a second ahead of the noise reduction.
            NodeKind::Trim {
                head: 1.0,
                tail: 0.0,
            },
            NodeKind::Output,
        ];
        let ids: Vec<_> = (0u8..)
            .zip(kinds)
            .map(|(at, kind)| {
                let place = pos2(20.0 + 290.0 * f32::from(at), 100.0);
                app.snarl.insert_node(place, kind.into())
            })
            .collect();
        for pair in ids.windows(2) {
            let from = egui_snarl::OutPinId {
                node: pair[0],
                output: 0,
            };
            let to = egui_snarl::InPinId {
                node: pair[1],
                input: 0,
            };
            app.snarl.connect(from, to);
        }
        let ctx = pointing_at(&mut app, pos2(5.0, 5.0));
        app.look_at = Some(TSTransform::IDENTITY);
        let start = std::time::Instant::now();
        while find(&mut app, &ctx, &t!("denoise.no_print")).is_none() {
            assert!(start.elapsed().as_secs() < 20, "never computed");
            std::thread::yield_now();
        }
        // Nothing chosen yet.
        let print = |app: &App| match app.snarl[ids[1]].kind {
            NodeKind::Denoise { from, to, .. } => (from, to),
            _ => panic!("another node"),
        };
        click_on(&mut app, &ctx, &t!("denoise.take"));
        assert_eq!(print(&app), (0.0, 0.0));
        app.playback.seek(24_000);
        app.playback.start_region();
        app.playback.seek(48_000);
        app.playback.end_region();
        for _ in 0..60 {
            window(&mut app, &ctx, vec![]);
        }
        click_on(&mut app, &ctx, &t!("denoise.take"));
        assert_eq!(print(&app), (1.5, 2.0));
        while find(&mut app, &ctx, &t!("denoise.no_print")).is_some() {
            assert!(start.elapsed().as_secs() < 40, "never computed");
            std::thread::yield_now();
        }
    }

    #[test]
    fn double_clicking_a_wire_puts_a_splitter_in_it() {
        let (mut app, ctx, [a, b]) = two_splitters(true);
        let middle = a + (b - a) / 2.0;
        let primary = egui::PointerButton::Primary;
        click(&mut app, &ctx, middle, primary);
        assert_eq!(wires(&app), [(0, 1)]);
        for pressed in [true, false] {
            window(&mut app, &ctx, vec![button(middle, primary, pressed)]);
        }
        window(&mut app, &ctx, vec![]);
        assert_eq!(wires(&app), [(0, 2), (2, 1)]);
        let added = on_screen(&app, NodeId(2));
        assert!((added.center() - middle).length() <= 2.0, "{added}");
        app.undo();
        assert_eq!(wires(&app), [(0, 1)]);
        assert_eq!(app.snarl.nodes().count(), 2);
    }

    #[test]
    fn typing_l_adds_a_splitter() {
        let (mut app, ctx, [a, b]) = two_splitters(true);
        let type_l = |app: &mut App, position| {
            window(app, &ctx, vec![egui::Event::PointerMoved(position)]);
            window(app, &ctx, vec![]);
            window(app, &ctx, vec![press(Key::L), text("l")]);
            window(app, &ctx, vec![press(Key::L), text("l")]);
            window(app, &ctx, vec![release(Key::L)]);
        };
        // Over a node.
        type_l(&mut app, a);
        assert_eq!(app.snarl.nodes().count(), 2);
        // In the wire.
        type_l(&mut app, a + (b - a) / 2.0);
        assert_eq!(wires(&app), [(0, 2), (2, 1)]);
        // Over nothing.
        type_l(&mut app, pos2(600.0, 600.0));
        assert_eq!(wires(&app), [(0, 2), (2, 1)]);
        assert_eq!(app.snarl.nodes().count(), 4);
        app.undo();
        app.undo();
        assert_eq!(wires(&app), [(0, 1)]);
    }

    #[test]
    fn a_wire_dropped_on_nothing_ends_with_a_splitter() {
        let (mut app, ctx, [a, b]) = two_splitters(false);
        drag(&mut app, &ctx, a + HALF, pos2(700.0, 500.0));
        assert_eq!(wires(&app), [(0, 2)]);
        let added = on_screen(&app, NodeId(2)).center();
        assert!((added - pos2(700.0, 500.0)).length() <= 2.0, "{added}");
        // From an input.
        drag(&mut app, &ctx, b - HALF, pos2(300.0, 600.0));
        assert_eq!(wires(&app), [(0, 2), (3, 1)]);
    }

    #[test]
    fn a_wire_can_be_dropped_anywhere_on_a_splitter() {
        for aim in [egui::vec2(-10.0, 0.0), -HALF, HALF, egui::vec2(0.0, 10.0)] {
            let (mut app, ctx, [a, b]) = two_splitters(false);
            drag(&mut app, &ctx, a + HALF, b + aim);
            assert_eq!(wires(&app), [(0, 1)], "{aim}");
            let (mut app, ctx, [a, b]) = two_splitters(false);
            drag(&mut app, &ctx, b - HALF, a + aim);
            assert_eq!(wires(&app), [(0, 1)], "{aim}");
            // Not on itself, nor in a loop.
            drag(&mut app, &ctx, b + HALF, a + aim);
            drag(&mut app, &ctx, a + HALF, a - HALF);
            assert_eq!(wires(&app), [(0, 1)], "{aim}");
        }
    }

    #[test]
    fn a_wire_from_another_node_can_be_dropped_anywhere_on_a_splitter() {
        let (mut app, ctx, [a, _]) = two_splitters(false);
        let noise = default_kinds()
            .into_iter()
            .find(|kind| matches!(kind, NodeKind::Noise { .. }))
            .expect("noise");
        let noise = app.snarl.insert_node(pos2(100.0, 300.0), noise.into());
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        let rect = on_screen(&app, noise);
        // Its pin is somewhere along its right side.
        for step in 0..(rect.height() / 4.0) as usize {
            let pin = rect.right_top() + egui::vec2(-12.0, 4.0 * step as f32);
            drag(&mut app, &ctx, pin, a + HALF);
            if !wires(&app).is_empty() {
                break;
            }
            app.snarl.get_node_info_mut(noise).expect("noise").pos = pos2(100.0, 300.0);
            window(&mut app, &ctx, vec![]);
        }
        assert_eq!(wires(&app), [(noise.0, 0)]);
    }

    #[test]
    fn tidying_puts_a_splitter_level_with_the_pins() {
        // The pin is 11 points high.
        for off in [-4.0, 4.0] {
            let (mut app, ctx, _) = two_splitters(true);
            let reverse = app
                .snarl
                .insert_node(pos2(800.0, 500.0), NodeKind::Reverse.into());
            let (from, to) = (
                egui_snarl::OutPinId {
                    node: NodeId(1),
                    output: 0,
                },
                egui_snarl::InPinId {
                    node: reverse,
                    input: 0,
                },
            );
            app.snarl.connect(from, to);
            window(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos2(600.0, 700.0))],
            );
            window(&mut app, &ctx, vec![text("r")]);
            window(&mut app, &ctx, vec![]);
            app.look_at = Some(TSTransform::from_translation(egui::vec2(100.0, 200.0)));
            window(&mut app, &ctx, vec![]);
            window(&mut app, &ctx, vec![]);
            let dot = on_screen(&app, NodeId(1)).center();
            let node = on_screen(&app, reverse);
            assert!(dot.x < node.left(), "{dot} {node}");
            // A wire is pulled from the pin of the node at the height of the dot.
            let pin = pos2(node.left() + 12.0, dot.y + off);
            drag(&mut app, &ctx, pin, pos2(600.0, 700.0));
            assert_eq!(wires(&app), [(0, 1), (3, 2)]);
        }
    }

    #[test]
    fn the_ring_moves_a_splitter_and_m_leaves_it_alone() {
        let (mut app, ctx, [a, _]) = two_splitters(true);
        drag(&mut app, &ctx, a + RING, a + RING + egui::vec2(50.0, 80.0));
        let moved = on_screen(&app, NodeId(0)).center();
        assert!(
            (moved - a - egui::vec2(50.0, 80.0)).length() <= 2.0,
            "{moved}"
        );
        assert_eq!(wires(&app), [(0, 1)]);
        window(&mut app, &ctx, vec![press(Key::M), text("m")]);
        assert!(app.snarl.nodes().all(|node| !node.disabled));
    }

    /// Where a text is drawn, by its centre.
    fn find(app: &mut App, ctx: &egui::Context, text: &str) -> Option<Pos2> {
        fn inside(shape: &egui::Shape, text: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.visual_bounding_rect().center())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| inside(shape, text)),
                _ => None,
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear();
        let mut shapes = output.shapes.iter();
        shapes.find_map(|clipped| inside(&clipped.shape, text))
    }

    /// Clicks on a text, which must be there.
    fn click_on(app: &mut App, ctx: &egui::Context, text: &str) {
        let position = find(app, ctx, text).unwrap_or_else(|| panic!("no {text}"));
        click(app, ctx, position, egui::PointerButton::Primary);
        window(app, ctx, vec![]);
    }

    /// One frame, and the text it copied.
    fn copied(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Option<String> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear();
        let commands = output.platform_output.commands.into_iter();
        commands
            .filter_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .next_back()
    }

    fn with(modifiers: Modifiers, mut event: egui::Event) -> egui::Event {
        if let egui::Event::Key { modifiers: m, .. }
        | egui::Event::PointerButton { modifiers: m, .. } = &mut event
        {
            *m = modifiers;
        }
        event
    }

    /// Selects a node with Shift held.
    fn select(app: &mut App, ctx: &egui::Context, position: Pos2) {
        let shift = Modifiers::SHIFT;
        let primary = egui::PointerButton::Primary;
        window(app, ctx, vec![egui::Event::ModifiersChanged(shift)]);
        window(app, ctx, vec![egui::Event::PointerMoved(position)]);
        window(app, ctx, vec![]);
        for pressed in [true, false] {
            let event = with(shift, button(position, primary, pressed));
            window(app, ctx, vec![event]);
        }
        window(
            app,
            ctx,
            vec![egui::Event::ModifiersChanged(Modifiers::NONE)],
        );
    }

    fn duplicate_key() -> egui::Event {
        with(Modifiers::COMMAND, press(Key::D))
    }

    /// A new folder with these files, empty.
    fn media(name: &str, files: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let folder = projects(name, &[]);
        let files = files.iter().map(|file| {
            let path = folder.join(file);
            std::fs::write(&path, "").unwrap();
            path
        });
        let files = files.collect();
        (folder, files)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_not_text_is_told() {
        use std::os::unix::ffi::OsStringExt;
        let (folder, paths) = media("not-text", &["a.wav", "notes.txt"]);
        let odd = folder.join(std::ffi::OsString::from_vec(b"voix d\xe9but.wav".to_vec()));
        std::fs::write(&odd, "").unwrap();
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(300.0, 200.0));
        // Added, with others.
        app.new_files = [paths.clone(), vec![odd.clone()]].concat();
        window(&mut app, &ctx, vec![]);
        assert_eq!(kinds(&app).len(), 1);
        let told = app.error.take().expect("a message");
        let (others, unnamed) = told.split_once("\n\n").expect("two reasons");
        assert!(others.contains("notes.txt") && others.contains(&*t!("error.add_files")));
        assert!(unnamed.contains("but.wav") && unnamed.contains(&*t!("error.name")));

        // Recorded there.
        app.new_take = Some((odd.clone(), 0.0));
        window(&mut app, &ctx, vec![]);
        assert!(app.error.take().unwrap().contains("but.wav"));
        assert_eq!(kinds(&app).len(), 1);

        // Chosen in a node, which keeps its file.
        let (node, _) = app.snarl.node_ids().next().unwrap();
        let key = Id::unique(("choose file", node.0 as u32));
        choose::ask_one(&ctx, key, move || Some(odd));
        let start = std::time::Instant::now();
        while app.error.is_none() {
            assert!(start.elapsed().as_secs() < 60, "never told");
            window(&mut app, &ctx, vec![]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.error.take().unwrap().contains(&*t!("error.name")));
        let path = paths[0].to_str().unwrap();
        assert!(matches!(kinds(&app)[0], NodeKind::File { path: kept } if kept == path));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn copied_files_become_nodes_under_the_pointer() {
        let names = ["voix d\u{e9}but.WAV", "film.mp4", "notes.txt"];
        let (folder, paths) = media("paste", &names);
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(300.0, 200.0));
        let place = app.view.as_ref().unwrap().to_global.inverse() * pos2(300.0, 200.0);
        // Typing a "v" is not pasting.
        files::COPIED.set(paths.clone());
        window(&mut app, &ctx, vec![press(Key::V), text("v")]);
        window(&mut app, &ctx, vec![release(Key::V)]);
        assert!(kinds(&app).is_empty());
        // No other event than this one for files.
        window(&mut app, &ctx, vec![release(Key::V)]);
        let graph = to_graph(&app.snarl);
        assert_eq!(graph.nodes.len(), 2);
        assert!(
            matches!(&graph.nodes[0].kind, NodeKind::File { path } if *path == paths[0].to_str().unwrap())
        );
        assert!(
            matches!(&graph.nodes[1].kind, NodeKind::Video { path, .. } if *path == paths[1].to_str().unwrap())
        );
        assert_eq!(graph.nodes[0].pos, [place.x.round(), place.y.round()]);
        assert!(app.error.take().expect("a message").contains("notes.txt"));
        window(&mut app, &ctx, vec![]);
        app.undo();
        assert!(kinds(&app).is_empty());
        // From the menu.
        click_on(&mut app, &ctx, &t!("menu.edit"));
        click_on(&mut app, &ctx, &t!("menu.paste"));
        window(&mut app, &ctx, vec![]);
        assert_eq!(kinds(&app).len(), 2);
        app.error = None;
        window(&mut app, &ctx, vec![]);
        // As text, after a paste that gives an event: only once.
        files::COPIED.set(vec![]);
        let named = paths[0].to_str().unwrap().to_owned();
        window(&mut app, &ctx, vec![egui::Event::Paste(named)]);
        window(&mut app, &ctx, vec![release(Key::V)]);
        assert_eq!(kinds(&app).len(), 3);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err(String::new())
        }
    }

    #[test]
    fn dropped_files_are_added_and_a_project_opens() {
        let (folder, paths) = media("drop", &["a.flac"]);
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(300.0, 200.0));
        let drop = |app: &mut App, path: PathBuf| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0))),
                dropped_files: vec![std::sync::Arc::new(Dropped(path))],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.show(ui));
            output.textures_delta.clear();
        };
        drop(&mut app, paths[0].clone());
        assert!(matches!(kinds(&app)[..], [NodeKind::File { .. }]));
        let project = folder.join("p.nsound");
        ns_core::save(&project, &Graph::default()).unwrap();
        // Asks first what to do with the work.
        drop(&mut app, project.clone());
        assert!(app.pending.is_some());
        app.pending = None;
        app.replace(Snarl::new(), Info::default());
        drop(&mut app, project.clone());
        assert_eq!(app.path, Some(project));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Two nodes with settings, in a window that shows them unscaled.
    fn two_gains() -> (App, egui::Context, [NodeId; 2]) {
        let mut app = App::default();
        let gain = default_kinds()
            .into_iter()
            .find(|kind| matches!(kind, NodeKind::Gain { .. }))
            .expect("a gain");
        let nodes =
            [100.0, 600.0].map(|x| app.snarl.insert_node(pos2(x, 100.0), gain.clone().into()));
        let ctx = pointing_at(&mut app, pos2(5.0, 5.0));
        app.look_at = Some(TSTransform::IDENTITY);
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        (app, ctx, nodes)
    }

    #[test]
    fn a_click_anywhere_on_a_node_selects_it_alone() {
        let (mut app, ctx, [first, second]) = two_gains();
        let primary = egui::PointerButton::Primary;
        // On its name.
        let name = find(&mut app, &ctx, &t!("node.gain")).expect("a name");
        let node = if on_screen(&app, first).contains(name) {
            first
        } else {
            second
        };
        click(&mut app, &ctx, name, primary);
        assert_eq!(app.selected, [node]);
        for node in [first, second] {
            let corner = on_screen(&app, node).left_bottom() + egui::vec2(20.0, -4.0);
            click(&mut app, &ctx, corner, primary);
            assert_eq!(app.selected, [node]);
        }
        // Shift adds one, also by its name.
        let other = if node == first { second } else { first };
        let corner = on_screen(&app, other).left_bottom() + egui::vec2(20.0, -4.0);
        click(&mut app, &ctx, corner, primary);
        select(&mut app, &ctx, name);
        assert_eq!(app.selected.len(), 2);
        // The modifiers are back to what they are.
        assert!(!ctx.input(|input| input.modifiers.any()));
        click(&mut app, &ctx, pos2(500.0, 600.0), primary);
        assert!(app.selected.is_empty());
    }

    #[test]
    fn a_dragged_node_is_selected_and_follows_the_pointer() {
        let (mut app, ctx, [first, second]) = two_gains();
        let places = |app: &App| [first, second].map(|node| on_screen(app, node).min);
        let before = places(&app);
        let way = egui::vec2(60.0, 200.0);
        let grab = |app: &App, node| on_screen(app, node).left_bottom() + egui::vec2(20.0, -4.0);
        let from = grab(&app, first);
        drag(&mut app, &ctx, from, from + way);
        assert_eq!(app.selected, [first]);
        let after = places(&app);
        assert!((after[0] - before[0] - way).length() < 2.0, "{after:?}");
        assert_eq!(after[1], before[1]);
        // Both, once selected, keep together and selected.
        let position = grab(&app, second);
        select(&mut app, &ctx, position);
        drag(&mut app, &ctx, position, position + way);
        assert_eq!(app.selected.len(), 2);
        let last = places(&app);
        for index in 0..2 {
            assert!(
                (last[index] - after[index] - way).length() < 2.0,
                "{last:?}"
            );
        }
    }

    #[test]
    fn selected_nodes_have_a_thick_frame() {
        fn frames(shape: &egui::Shape, color: egui::Color32) -> usize {
            match shape {
                egui::Shape::Rect(rect) => {
                    usize::from(rect.stroke.color == color && rect.stroke.width >= 2.9)
                }
                egui::Shape::Vec(shapes) => shapes.iter().map(|s| frames(s, color)).sum(),
                _ => 0,
            }
        }
        let (mut app, ctx, centers) = two_splitters(true);
        let drawn = |app: &mut App| -> usize {
            let color = ctx.global_style().visuals.hyperlink_color;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.show(ui));
            output.textures_delta.clear();
            let shapes = output.shapes.iter();
            shapes.map(|clipped| frames(&clipped.shape, color)).sum()
        };
        assert_eq!(drawn(&mut app), 0);
        for (index, center) in centers.into_iter().enumerate() {
            select(&mut app, &ctx, center + RING);
            assert_eq!(drawn(&mut app), index + 1);
        }
        // Also from afar.
        app.look_at = Some(TSTransform::from_scaling(MIN_ZOOM));
        drawn(&mut app);
        drawn(&mut app);
        assert_eq!(drawn(&mut app), 2);
    }

    #[test]
    fn selected_nodes_are_copied_to_another_window() {
        let (mut app, ctx, centers) = two_splitters(true);
        for center in centers {
            select(&mut app, &ctx, center + RING);
        }
        assert_eq!(app.selected.len(), 2);
        // Wherever the pointer is.
        window(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(pos2(600.0, 500.0))],
        );
        let text = copied(&mut app, &ctx, vec![egui::Event::Copy]).expect("a copy");
        let mut other = App::default();
        let ctx = pointing_at(&mut other, pos2(600.0, 400.0));
        window(&mut other, &ctx, vec![egui::Event::Paste(text.clone())]);
        assert_eq!(wires(&other), [(0, 1)]);
        window(&mut other, &ctx, vec![]);
        // One step.
        other.undo();
        assert!(kinds(&other).is_empty());
        // Not over what waits for an answer.
        other.error = Some(String::new());
        window(&mut other, &ctx, vec![egui::Event::Paste(text)]);
        other.error = None;
        window(&mut other, &ctx, vec![egui::Event::Paste("hello".into())]);
        assert!(kinds(&other).is_empty());
    }

    #[test]
    fn without_a_selection_the_node_under_the_pointer_is_edited() {
        let (mut app, ctx, [first, second]) = two_splitters(true);
        window(&mut app, &ctx, vec![duplicate_key()]);
        window(&mut app, &ctx, vec![release(Key::D)]);
        assert_eq!(kinds(&app).len(), 2);
        window(&mut app, &ctx, vec![egui::Event::PointerMoved(first)]);
        window(&mut app, &ctx, vec![duplicate_key()]);
        window(&mut app, &ctx, vec![release(Key::D)]);
        assert_eq!(kinds(&app).len(), 3);
        assert_eq!(wires(&app), [(0, 1)]);
        window(&mut app, &ctx, vec![egui::Event::PointerMoved(second)]);
        window(&mut app, &ctx, vec![press(Key::Delete)]);
        assert_eq!(kinds(&app).len(), 2);
        assert!(wires(&app).is_empty());
        window(&mut app, &ctx, vec![]);
        app.undo();
        assert_eq!(wires(&app), [(0, 1)]);
    }

    #[test]
    fn cutting_removes_what_it_copies() {
        let (mut app, ctx, [first, _]) = two_splitters(true);
        window(&mut app, &ctx, vec![egui::Event::PointerMoved(first)]);
        let text = copied(&mut app, &ctx, vec![egui::Event::Cut]).expect("a copy");
        assert_eq!(kinds(&app).len(), 1);
        window(&mut app, &ctx, vec![egui::Event::Paste(text)]);
        assert_eq!(kinds(&app).len(), 2);
    }

    #[test]
    fn another_project_starts_without_a_selection() {
        let folder = projects("selection", &["a.nsound"]);
        let (mut app, ctx, [first, _]) = two_splitters(false);
        select(&mut app, &ctx, first + RING);
        assert_eq!(app.selected, [NodeId(0)]);
        // Its node has the number of the selected one.
        app.open(folder.join("a.nsound"), &ctx);
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        assert!(app.selected.is_empty());
        window(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(pos2(5.0, 300.0))],
        );
        window(&mut app, &ctx, vec![press(Key::Delete)]);
        assert_eq!(kinds(&app).len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keys_in_a_text_field_leave_the_nodes_alone() {
        let (mut app, ctx, [first, _]) = two_splitters(false);
        select(&mut app, &ctx, first + RING);
        window(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(pos2(600.0, 500.0))],
        );
        window(&mut app, &ctx, vec![text("a")]);
        assert!(app.quick_add.is_some());
        window(&mut app, &ctx, vec![text("mix")]);
        window(&mut app, &ctx, vec![press(Key::Delete)]);
        window(&mut app, &ctx, vec![egui::Event::Cut]);
        assert_eq!(kinds(&app).len(), 2);
    }

    #[test]
    fn menus_edit_and_paste_nodes() {
        let (mut app, ctx, [first, _]) = two_splitters(false);
        click(&mut app, &ctx, first + RING, egui::PointerButton::Secondary);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("menu.duplicate"));
        assert_eq!(kinds(&app).len(), 3);
        let first = on_screen(&app, NodeId(0)).center();
        window(&mut app, &ctx, vec![egui::Event::PointerMoved(first)]);
        let copy = copied(&mut app, &ctx, vec![egui::Event::Copy]).expect("a copy");
        let place = pos2(700.0, 200.0);
        click(&mut app, &ctx, place, egui::PointerButton::Secondary);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("menu.paste"));
        window(&mut app, &ctx, vec![egui::Event::Paste(copy)]);
        window(&mut app, &ctx, vec![]);
        let pasted = on_screen(&app, NodeId(3)).min;
        assert!((pasted - place).length() < 40.0, "{pasted}");
    }

    /// A new folder with projects of one node.
    fn projects(name: &str, files: &[&str]) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut snarl = Snarl::new();
        snarl.insert_node(pos2(500.0, 300.0), NodeKind::Reverse.into());
        for file in files {
            ns_core::save(&folder.join(file), &to_graph(&snarl)).unwrap();
        }
        folder
    }

    #[test]
    fn projects_opened_and_saved_are_recent() {
        let folder = projects("recent", &["a.nsound"]);
        let (a, b) = (folder.join("a.nsound"), folder.join("b.nsound"));
        let ctx = egui::Context::default();
        let mut app = App::default();
        app.open(folder.join("missing.nsound"), &ctx);
        assert!(app.error.is_some());
        app.save_to(folder.join("no-folder/c.nsound"), &ctx);
        assert!(app.recent.paths().is_empty());
        app.open(a.clone(), &ctx);
        assert_eq!(app.recent.paths(), [a.as_path()]);
        app.save_to(b.clone(), &ctx);
        assert_eq!(app.recent.paths(), [b, a]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_project_changed_by_others_is_not_replaced_without_asking() {
        let folder = projects("conflict", &["a.nsound"]);
        let (a, copies) = (folder.join("a.nsound"), folder.join("copies"));
        let ctx = egui::Context::default();
        let theirs = || {
            let graph = Graph {
                info: Info {
                    title: "theirs".into(),
                    ..Info::default()
                },
                ..Graph::default()
            };
            ns_core::save(&a, &graph).unwrap();
        };
        let is_theirs = || ns_core::load(&a).unwrap().info.title == "theirs";
        let change = |app: &mut App| {
            app.snarl
                .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        };
        let mut app = App::default();
        app.open(a.clone(), &ctx);
        // Our own changes ask nothing, nor does a date alone.
        change(&mut app);
        assert!(app.save(false, &ctx));
        let file = std::fs::File::options().write(true).open(&a).unwrap();
        file.set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        change(&mut app);
        assert!(app.save(false, &ctx));

        theirs();
        change(&mut app);
        assert!(!app.save(false, &ctx));
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("dialog.cancel"));
        assert!(!app.modal_open() && app.modified() && is_theirs());

        // The same when leaving the project: it goes on once saved.
        app.request(Action::New, &ctx);
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("dialog.save"));
        assert!(app.conflict.is_some() && app.pending.is_some() && is_theirs());
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("conflict.replace"));
        assert!(!app.modal_open() && app.path.is_none());
        assert_eq!(ns_core::load(&a).unwrap().nodes.len(), 4);

        // Changed after a crash, before the work is recovered.
        app.open(a.clone(), &ctx);
        app.recovery = Recovery::new(Some(copies.clone()));
        change(&mut app);
        window(&mut app, &ctx, vec![]);
        drop(app);
        theirs();
        let mut app = App {
            recovery: Recovery::new(Some(copies.clone())),
            ..App::default()
        };
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("recovery.recover"));
        assert!(!app.save(false, &ctx));
        assert!(app.conflict.is_some() && is_theirs());
        app.conflict = None;

        // Gone: there is nothing to lose.
        std::fs::remove_file(&a).unwrap();
        assert!(app.save(false, &ctx) && app.save(false, &ctx));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_a_newer_version_made_is_not_lost_without_asking() {
        let folder = projects("newer", &["a.nsound"]);
        let a = folder.join("a.nsound");
        let ctx = egui::Context::default();
        let text = std::fs::read_to_string(&a).unwrap();
        let program = concat!("\"program\": \"", env!("CARGO_PKG_VERSION"), "\"");
        assert!(text.contains(program) && text.contains("\"reverse\""));
        let newer = text.replace(program, "\"program\": \"99.0.0\", \"mood\": \"calm\"");

        // A node that this version does not have.
        std::fs::write(&a, newer.replace("\"reverse\"", "\"future\"")).unwrap();
        let mut app = App::default();
        app.open(a.clone(), &ctx);
        assert!(app.path.is_none());
        let error = app.error.take().unwrap();
        assert!(
            error.contains("99.0.0") && !error.contains("variant"),
            "{error}"
        );

        // Only a setting.
        std::fs::write(&a, &newer).unwrap();
        app.open(a.clone(), &ctx);
        assert!(app.error.take().unwrap().contains("99.0.0"));
        assert!(!app.modified());
        assert!(!app.save(false, &ctx));
        assert!(matches!(app.conflict, Some(Conflict::Newer(_))));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), newer);
        window(&mut app, &ctx, vec![]);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("conflict.replace"));
        assert!(!app.modal_open());
        // Asked once: nothing more is to be lost.
        assert!(app.save(false, &ctx));
        // Nor does it follow another project.
        std::fs::write(&a, &newer).unwrap();
        app.open(a.clone(), &ctx);
        app.perform(Action::New, &ctx);
        assert!(app.newer.is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_sound_changed_by_another_program_is_heard() {
        use crate::library::tests::write_sound;
        let folder = projects("changed", &[]);
        let file = folder.join("a.wav");
        write_sound(&file, 1000, 100);
        let ctx = egui::Context::default();
        let mut app = App::default();
        let path = file.to_str().unwrap().to_owned();
        app.snarl
            .insert_node(pos2(500.0, 300.0), NodeKind::File { path }.into());
        // The length of what is heard, once it is `wanted`.
        let wait = |app: &mut App, wanted: usize| {
            let start = std::time::Instant::now();
            loop {
                window(app, &ctx, vec![]);
                let graph = app.graph();
                let clips = app.clips(&graph, &ctx);
                if clips.values().any(|clip| clip.frames() == wanted) {
                    return;
                }
                assert!(start.elapsed().as_secs() < 20, "not read");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        wait(&mut app, 1000);
        write_sound(&file, 2000, 100);
        window(&mut app, &ctx, vec![egui::Event::WindowFocused(true)]);
        wait(&mut app, 2000);
        // An export looks by itself.
        write_sound(&file, 3000, 100);
        app.start_export(&ctx);
        assert!(
            !app.clips(&app.graph(), &ctx)
                .values()
                .any(|c| c.frames() == 2000)
        );
        wait(&mut app, 3000);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_recent_project_opens_from_the_menu() {
        let folder = projects("menu", &["a.nsound", "b.nsound"]);
        let (a, b) = (folder.join("a.nsound"), folder.join("b.nsound"));
        let ctx = egui::Context::default();
        let mut app = App::default();
        app.open(a.clone(), &ctx);
        app.open(b.clone(), &ctx);
        let (file, recent) = (t!("menu.file"), t!("menu.recent"));
        let show = |app: &mut App| {
            window(app, &ctx, vec![]);
            click_on(app, &ctx, &file);
            click_on(app, &ctx, &recent);
        };

        show(&mut app);
        click_on(&mut app, &ctx, "a.nsound");
        assert_eq!(app.path.as_ref(), Some(&a));
        assert_eq!(app.recent.paths(), [a.as_path(), b.as_path()]);
        assert!(find(&mut app, &ctx, "b.nsound").is_none(), "still open");

        // Unsaved changes are not lost without asking.
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        show(&mut app);
        click_on(&mut app, &ctx, "b.nsound");
        assert_eq!(app.path.as_ref(), Some(&a));
        click_on(&mut app, &ctx, &t!("dialog.discard"));
        assert_eq!(app.path.as_ref(), Some(&b));
        assert!(!app.modified());

        // A missing file stays in the list, but cannot be chosen until it is back.
        let away = folder.join("away");
        std::fs::rename(&a, &away).unwrap();
        show(&mut app);
        click_on(&mut app, &ctx, "a.nsound");
        assert_eq!(app.path.as_ref(), Some(&b));
        assert!(app.error.is_none());
        assert_eq!(app.recent.paths().len(), 2);
        click(
            &mut app,
            &ctx,
            pos2(900.0, 600.0),
            egui::PointerButton::Primary,
        );
        window(&mut app, &ctx, vec![]);
        assert!(find(&mut app, &ctx, "a.nsound").is_none(), "still open");
        std::fs::rename(&away, &a).unwrap();
        show(&mut app);
        click_on(&mut app, &ctx, "a.nsound");
        assert_eq!(app.path.as_ref(), Some(&a));

        show(&mut app);
        click_on(&mut app, &ctx, &t!("menu.clear_recent"));
        assert!(app.recent.paths().is_empty());
        assert!(a.is_file() && b.is_file());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn unsaved_changes_can_be_saved_before_going_on() {
        let folder = projects("unsaved", &["a.nsound", "b.nsound"]);
        let (a, b) = (folder.join("a.nsound"), folder.join("b.nsound"));
        let mut app = App::default();
        let ctx = egui::Context::default();
        app.open(a.clone(), &ctx);
        window(&mut app, &ctx, vec![]);
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        let changed = to_graph(&app.snarl);

        // It cannot be written: nothing is lost, and the question stays.
        app.path = Some(folder.join("no-folder/a.nsound"));
        app.request(Action::OpenRecent(b.clone()), &ctx);
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("dialog.save"));
        assert!(app.error.is_some() && app.pending.is_some());
        assert!(to_graph(&app.snarl) == changed);
        click_on(&mut app, &ctx, "OK");
        assert!(app.error.is_none() && app.pending.is_some());

        app.path = Some(a.clone());
        click_on(&mut app, &ctx, &t!("dialog.save"));
        assert!(app.pending.is_none());
        assert_eq!(app.path.as_ref(), Some(&b));
        assert!(!app.modified());
        assert_eq!(ns_core::load(&a).unwrap(), changed);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_unreadable_copy_is_told_at_the_start() {
        let copies = crate::recovery::tests::folder("app-unreadable");
        std::fs::create_dir_all(&copies).unwrap();
        std::fs::write(copies.join("1.nsound"), "{").unwrap();
        let start = || App {
            recovery: Recovery::new(Some(copies.clone())),
            ..App::default()
        };
        let mut app = start();
        let ctx = egui::Context::default();
        window(&mut app, &ctx, vec![]);
        assert!(find(&mut app, &ctx, &t!("recovery.unreadable")).is_some());
        assert!(find(&mut app, &ctx, &t!("errors.folder")).is_some());
        assert!(find(&mut app, &ctx, &t!("recovery.found")).is_none());
        click_on(&mut app, &ctx, "OK");
        assert!(!app.modal_open() && copies.join("1.unreadable").exists());
        assert!(!start().modal_open());
        std::fs::remove_dir_all(copies).unwrap();
    }

    #[test]
    fn work_left_by_a_crash_is_recovered() {
        let folder = projects("crash", &["a.nsound"]);
        let a = folder.join("a.nsound");
        let copies = crate::recovery::tests::folder("app");
        let start = || App {
            recovery: Recovery::new(Some(copies.clone())),
            ..App::default()
        };
        let left = || std::fs::read_dir(&copies).unwrap().count();
        let ctx = egui::Context::default();
        let mut app = start();
        app.open(a.clone(), &ctx);
        window(&mut app, &ctx, vec![]);
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        window(&mut app, &ctx, vec![]);
        let changed = to_graph(&app.snarl);
        drop(app);

        // Later: it is offered again.
        let mut app = start();
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("recovery.later"));
        assert!(!app.modal_open());
        assert_eq!(app.snarl.nodes().count(), 0);
        drop(app);

        let mut app = start();
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("recovery.recover"));
        assert!(!app.modal_open());
        assert!(to_graph(&app.snarl) == changed && app.modified());
        assert_eq!(app.path.as_ref(), Some(&a));
        // Another crash loses nothing.
        assert_eq!(left(), 2);
        drop(app);

        let mut app = start();
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("recovery.recover"));
        assert!(app.save(false, &ctx));
        window(&mut app, &ctx, vec![]);
        assert_eq!(left(), 0);
        assert_eq!(ns_core::load(&a).unwrap(), changed);

        // Closed in the middle of changes: kept, unless given up.
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        app.recovery = Recovery::new(Some(copies.clone()));
        window(&mut app, &ctx, vec![]);
        eframe::App::on_exit(&mut app);
        assert_eq!(left(), 2);
        app.quitting = true;
        eframe::App::on_exit(&mut app);
        assert_eq!(left(), 0);

        let mut app = start();
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        window(&mut app, &ctx, vec![]);
        drop(app);
        let mut app = start();
        window(&mut app, &ctx, vec![]);
        click_on(&mut app, &ctx, &t!("recovery.delete"));
        assert!(!app.modal_open());
        assert_eq!(left(), 0);
        for folder in [folder, copies] {
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn missing_files_are_found_in_a_folder() {
        let folder = projects("missing", &[]);
        std::fs::create_dir_all(folder.join("sounds/deep")).unwrap();
        std::fs::write(folder.join("sounds/deep/a.wav"), "").unwrap();
        std::fs::write(folder.join("sounds/b.mp4"), "").unwrap();
        let file = |path: &str| NodeKind::File { path: path.into() };
        let video = |path: &str| NodeKind::Video {
            path: path.into(),
            start: 1.5,
            end: Some(3.0),
        };
        let mut snarl = Snarl::new();
        let kinds = [
            file("/gone/a.wav"),
            file("/gone/a.wav"),
            video("/gone/b.mp4"),
            file("/gone/c.wav"),
        ];
        for kind in kinds.clone() {
            snarl.insert_node(pos2(0.0, 0.0), kind.into());
        }
        let project = folder.join("p.nsound");
        ns_core::save(&project, &to_graph(&snarl)).unwrap();

        let ctx = egui::Context::default();
        let mut app = App::default();
        app.open(project, &ctx);
        window(&mut app, &ctx, vec![]);
        let before = to_graph(&app.snarl);
        assert!(find(&mut app, &ctx, &t!("relink.missing")).is_some());
        let search = |app: &mut App| {
            app.relink.start(folder.join("sounds"), &ctx);
            let start = std::time::Instant::now();
            while find(app, &ctx, &t!("relink.search")).is_none() && app.relink.is_open() {
                assert!(start.elapsed().as_secs() < 10, "never found");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        search(&mut app);
        let (a, b) = (
            folder.join("sounds/deep/a.wav"),
            folder.join("sounds/b.mp4"),
        );
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let found = [file(a), file(a), video(b), kinds[3].clone()];
        assert!(app.snarl.nodes().map(|node| &node.kind).eq(&found));
        // One is left.
        assert!(find(&mut app, &ctx, &t!("relink.still_missing")).is_some());
        assert!(find(&mut app, &ctx, "c.wav").is_some());
        assert!(find(&mut app, &ctx, "b.mp4").is_some(), "in its node");
        click_on(&mut app, &ctx, &t!("relink.close"));
        assert!(!app.modal_open() && app.modified());
        app.undo();
        assert!(to_graph(&app.snarl) == before);
        app.redo();

        // From the menu, once the last one is back.
        std::fs::write(folder.join("sounds/c.wav"), "").unwrap();
        click_on(&mut app, &ctx, &t!("menu.file"));
        click_on(&mut app, &ctx, &t!("menu.find_missing"));
        search(&mut app);
        assert!(!app.modal_open());
        click_on(&mut app, &ctx, &t!("menu.file"));
        click_on(&mut app, &ctx, &t!("menu.find_missing"));
        assert!(find(&mut app, &ctx, &t!("relink.none")).is_some());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_collected_project_becomes_the_open_one() {
        let folder = projects("collect", &[]);
        let sound = folder.join("a.wav");
        let out = folder.join("out");
        std::fs::create_dir(&out).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::default();
        window(&mut app, &ctx, vec![]);
        let path = sound.to_str().unwrap().to_owned();
        app.snarl
            .insert_node(pos2(500.0, 300.0), NodeKind::File { path }.into());
        window(&mut app, &ctx, vec![]);
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        window(&mut app, &ctx, vec![]);

        // Not without its file: asks where it is.
        click_on(&mut app, &ctx, &t!("menu.file"));
        click_on(&mut app, &ctx, &t!("menu.collect"));
        assert!(app.relink.is_open() && !app.collect.is_open());
        click_on(&mut app, &ctx, &t!("relink.close"));
        std::fs::write(&sound, "").unwrap();
        app.relink.need(&app.graph(), &ctx);
        assert!(app.relink.take_complete());

        app.path = Some(folder.join("show.nsound"));
        app.collect_in(out.clone(), &ctx);
        let start = std::time::Instant::now();
        while find(&mut app, &ctx, &t!("collect.done")).is_none() {
            assert!(start.elapsed().as_secs() < 10, "never collected");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        click_on(&mut app, &ctx, "OK");
        assert!(!app.modal_open() && !app.modified());
        let project = out.join("show/show.nsound");
        assert_eq!(app.path.as_ref(), Some(&project));
        assert_eq!(app.recent.paths(), [project.as_path()]);
        assert_eq!(ns_core::load(&project).unwrap(), to_graph(&app.snarl));
        // The changes can still be undone, with the copies.
        app.undo();
        let copy = out.join("show/media/a.wav");
        assert_eq!(
            kinds(&app),
            [&NodeKind::File {
                path: copy.to_str().unwrap().to_owned()
            }]
        );

        // A folder that cannot be written to.
        app.collect_in(folder.join("nowhere"), &ctx);
        let start = std::time::Instant::now();
        while app.error.is_none() {
            assert!(start.elapsed().as_secs() < 10, "never failed");
            window(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.path.as_ref(), Some(&project));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_theme_draws_every_node() {
        let ctx = egui::Context::default();
        let mut app = App::default();
        for (index, kind) in default_kinds().into_iter().enumerate() {
            let position = pos2(200.0 * (index % 6) as f32, 150.0 * (index / 6) as f32);
            app.snarl.insert_node(position, kind.into());
        }
        for theme in Theme::ALL {
            app.theme = theme;
            theme.apply(&ctx);
            window(&mut app, &ctx, vec![]);
            window(&mut app, &ctx, vec![]);
        }
    }

    #[test]
    fn f1_opens_the_general_help() {
        let mut app = App::default();
        let ctx = pointing_at(&mut app, pos2(600.0, 400.0));
        assert_eq!(app.help.shown(), None);
        window(&mut app, &ctx, vec![press(Key::F1)]);
        assert_eq!(app.help.shown(), Some(help::GENERAL));
        window(&mut app, &ctx, vec![]);
        // The window covers the editor: nothing is added under it.
        window(&mut app, &ctx, vec![text("a")]);
        assert!(app.quick_add.is_none());
    }

    #[test]
    fn a_slow_disk_does_not_block_the_window() {
        let folder = projects("slow", &["a.nsound"]);
        let a = folder.join("a.nsound");
        let ctx = egui::Context::default();
        // Nothing is waited for, as if the disk never answered in time.
        crate::job::tests::GRACE.set(Duration::ZERO);
        let end = |app: &mut App| {
            let start = std::time::Instant::now();
            while app.disk.is_some() {
                assert!(start.elapsed().as_secs() < 20, "never ended");
                window(app, &ctx, vec![]);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let mut app = App::default();
        app.open(a.clone(), &ctx);
        end(&mut app);
        assert_eq!(app.path.as_ref(), Some(&a));

        // Quitting waits for the project being written, then goes on.
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        app.save(false, &ctx);
        if app.disk.is_some() {
            assert!(app.modal_open());
            app.request(Action::New, &ctx);
            assert!(app.pending.is_some() && app.path.is_some());
        } else {
            app.request(Action::New, &ctx);
        }
        end(&mut app);
        window(&mut app, &ctx, vec![]);
        assert!(!app.modal_open() && app.path.is_none());
        assert_eq!(ns_core::load(&a).unwrap().nodes.len(), 2);

        // A failure is told, and nothing is lost.
        app.snarl
            .insert_node(pos2(500.0, 500.0), NodeKind::Reverse.into());
        app.save_to(folder.join("no-folder/c.nsound"), &ctx);
        app.request(Action::New, &ctx);
        end(&mut app);
        assert!(app.error.is_some() && app.pending.is_some() && app.modified());

        // The files are looked for, and the user may give up.
        let mut app = App::default();
        let path = folder.join("gone.wav").to_str().unwrap().to_owned();
        app.snarl
            .insert_node(pos2(500.0, 300.0), NodeKind::File { path }.into());
        app.find_missing(&ctx);
        assert!(app.modal_open());
        let start = std::time::Instant::now();
        while find(&mut app, &ctx, &t!("relink.missing")).is_none() {
            assert!(start.elapsed().as_secs() < 20, "never told");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
