//! The main window: menus, project file and node editor.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, ViewportCommand, pos2};
use egui_snarl::{Snarl, ui::SnarlWidget};
use ns_core::{Graph, NodeKind};
use rust_i18n::t;

use crate::{
    convert::{from_graph, to_graph},
    library::{Library, State},
    playback::Playback,
    viewer::{Viewer, add_node_menu},
};

const LANGUAGE_KEY: &str = "language";
const EXTENSION: &str = "nsound";

const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);

/// What the user asked to do with the current project.
#[derive(Clone, Copy)]
enum Action {
    New,
    Open,
    Quit,
}

pub struct App {
    snarl: Snarl<NodeKind>,
    library: Library,
    playback: Playback,
    path: Option<PathBuf>,
    /// The graph as last saved or loaded, to detect unsaved changes.
    saved: Graph,
    /// An action waiting for the user to accept losing unsaved changes.
    pending: Option<Action>,
    error: Option<String>,
    quitting: bool,
    nodes_added: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, project: Option<PathBuf>) -> Self {
        let language = cc
            .storage
            .and_then(|storage| storage.get_string(LANGUAGE_KEY))
            .or_else(system_locale)
            .unwrap_or_default();
        rust_i18n::set_locale(if language.starts_with("fr") {
            "fr"
        } else {
            "en"
        });
        let mut app = Self {
            snarl: Snarl::new(),
            library: Library::default(),
            playback: Playback::default(),
            path: None,
            saved: Graph::default(),
            pending: None,
            error: None,
            quitting: false,
            nodes_added: 0,
        };
        if let Some(path) = project {
            app.open(path);
        }
        app
    }

    fn modified(&self) -> bool {
        to_graph(&self.snarl) != self.saved
    }

    /// Runs `action`, after confirmation if changes would be lost.
    fn request(&mut self, action: Action, ctx: &egui::Context) {
        if self.modified() {
            self.pending = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    fn perform(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::New => {
                self.snarl = Snarl::new();
                self.library.clear();
                self.playback.stop();
                self.path = None;
                self.saved = Graph::default();
            }
            Action::Open => {
                if let Some(path) = dialog().pick_file() {
                    self.open(path);
                }
            }
            Action::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn open(&mut self, path: PathBuf) {
        match ns_core::load(&path) {
            Ok(graph) => {
                self.snarl = from_graph(&graph);
                self.library.clear();
                self.playback.stop();
                // The editor may number nodes differently from the file.
                self.saved = to_graph(&self.snarl);
                self.path = Some(path);
            }
            Err(error) => self.report("error.open", &path, &error),
        }
    }

    fn save(&mut self, choose_path: bool) {
        let path = match &self.path {
            Some(path) if !choose_path => path.clone(),
            _ => match dialog().save_file() {
                Some(path) if path.extension().is_some() => path,
                Some(path) => path.with_extension(EXTENSION),
                None => return,
            },
        };
        let graph = to_graph(&self.snarl);
        match ns_core::save(&path, &graph) {
            Ok(()) => {
                self.saved = graph;
                self.path = Some(path);
            }
            Err(error) => self.report("error.save", &path, &error),
        }
    }

    fn report(&mut self, key: &str, path: &Path, error: &ns_core::ProjectError) {
        self.error = Some(format!("{}\n{}\n{error}", t!(key), path.display()));
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.pending.is_some() || self.error.is_some() {
            return;
        }
        if ctx.input_mut(|input| input.consume_shortcut(&NEW)) {
            self.request(Action::New, ctx);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&OPEN)) {
            self.request(Action::Open, ctx);
        }
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save(false);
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
                if item(ui, "menu.open", &OPEN) {
                    self.request(Action::Open, &ctx);
                }
                if item(ui, "menu.save", &SAVE) {
                    self.save(false);
                }
                if ui.button(t!("menu.save_as")).clicked() {
                    self.save(true);
                }
                ui.separator();
                if ui.button(t!("menu.quit")).clicked() {
                    self.request(Action::Quit, &ctx);
                }
            });
            ui.menu_button(t!("menu.add"), |ui| {
                if let Some(kind) = add_node_menu(ui) {
                    // Cascade, so new nodes do not hide each other.
                    let offset = (self.nodes_added % 8) as f32 * 30.0;
                    self.nodes_added += 1;
                    self.snarl
                        .insert_node(pos2(80.0 + offset, 80.0 + offset), kind);
                }
            });
            ui.menu_button(t!("menu.language"), |ui| {
                for (locale, label) in [("fr", "Français"), ("en", "English")] {
                    if ui.radio(&*rust_i18n::locale() == locale, label).clicked() {
                        rust_i18n::set_locale(locale);
                        ui.close();
                    }
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.pending {
            let response = egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
                ui.label(t!("dialog.unsaved"));
                ui.horizontal(|ui| {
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

    /// Frees the audio of removed nodes.
    fn release_unused_files(&mut self) {
        let used = self
            .snarl
            .nodes()
            .filter_map(|kind| match kind {
                NodeKind::File { path } => Some(path.as_str()),
                _ => None,
            })
            .collect();
        self.library.retain(&used);
    }

    /// Loads the files of the graph and passes it on to the audio output.
    fn update_sound(&mut self, ctx: &egui::Context) {
        let graph = to_graph(&self.snarl);
        let mut clips = std::collections::HashMap::new();
        for node in &graph.nodes {
            if let NodeKind::File { path } = &node.kind
                && !path.is_empty()
                && let State::Ready(clip) = self.library.get(path, ctx)
            {
                clips.insert(node.id, clip.audio.clone());
            }
        }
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

/// The locale for messages, following the POSIX precedence.
fn system_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
}

fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("NodeSound", &[EXTENSION])
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested())
            && !self.quitting
            && self.modified()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Action::Quit);
        }
        self.library.poll();
        self.shortcuts(&ctx);
        if self.pending.is_none()
            && self.error.is_none()
            && let Err(error) = self.playback.shortcuts(&ctx)
        {
            self.error = Some(error);
        }
        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("transport").show(ui, |ui| {
            if let Err(error) = self.playback.transport_bar(ui) {
                self.error = Some(error);
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.snarl.nodes().next().is_none() {
                ui.weak(t!("editor.empty"));
            }
            SnarlWidget::new().id_salt("editor").show(
                &mut self.snarl,
                &mut Viewer {
                    library: &mut self.library,
                },
                ui,
            );
        });
        self.release_unused_files();
        self.update_sound(&ctx);
        self.dialogs(&ctx);
        ctx.send_viewport_cmd(ViewportCommand::Title(self.title()));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(LANGUAGE_KEY, rust_i18n::locale().to_string());
    }
}
