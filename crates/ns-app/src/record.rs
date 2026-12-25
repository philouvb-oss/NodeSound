//! The window that records from a microphone.

use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
};

use eframe::egui::{self, Rect, RichText, Sense, Ui, vec2};
use ns_audio::{Microphone, Recorder, Take, microphones};
use ns_core::{DEFAULT_SAMPLE_RATE, analysis::decibels};
use rust_i18n::t;

use crate::{collect::numbered, format::duration, theme::Colors};

/// Levels shown, in dB: from this one to 0.
const LOWEST: f32 = -60.0;
/// How fast the level shown falls, in dB per second.
const FALL: f32 = 40.0;
/// Seconds for which a sound that was too loud is told.
const WARNING: f64 = 2.0;

/// A take that ended.
pub struct Taken {
    /// None if nothing was recorded.
    pub path: Option<PathBuf>,
    /// What went wrong.
    pub message: Option<String>,
}

struct Window {
    microphones: Vec<Microphone>,
    /// Or why it cannot be opened.
    recorder: Result<Recorder, String>,
    /// The file of the running take.
    taking: Option<PathBuf>,
    /// Level shown, in dB.
    level: f32,
    too_loud: Option<f64>,
}

#[derive(Default)]
pub struct Record {
    window: Option<Window>,
    /// Remembered from one take to the next: a microphone, by its id.
    chosen: Option<String>,
    stereo: bool,
}

impl Window {
    fn connect(&mut self, chosen: Option<&str>, stereo: bool) {
        // One microphone at a time: the last one is closed first.
        self.recorder = Err(String::new());
        self.level = LOWEST;
        self.too_loud = None;
        self.recorder = match pick(&self.microphones, chosen) {
            Some(microphone) => {
                Recorder::new(microphone, if stereo { 2 } else { 1 }, DEFAULT_SAMPLE_RATE)
                    .map_err(|error| format!("{}\n{error}", t!("record.no_access")))
            }
            None => Err(t!("record.none").into_owned()),
        };
    }

    /// Follows the level: up at once, down slowly.
    fn measure(&mut self, time: f64, elapsed: f32) {
        let Ok(recorder) = &self.recorder else {
            return;
        };
        let peak = recorder.peak();
        self.level = decibels(peak)
            .max(self.level - FALL * elapsed)
            .clamp(LOWEST, 0.0);
        if peak >= 0.999 {
            self.too_loud = Some(time);
        }
    }

    /// Ends the running take, if any.
    fn stop(&mut self) -> Option<Taken> {
        let path = self.taking.take()?;
        let recorder = self.recorder.as_ref().ok()?;
        let failed = recorder.failed();
        Some(taken(path, recorder.stop(), failed))
    }
}

/// The chosen microphone, else that of the desktop, else any.
fn pick<'a>(microphones: &'a [Microphone], chosen: Option<&str>) -> Option<&'a Microphone> {
    let known = microphones.iter().find(|m| Some(&m.id[..]) == chosen);
    known
        .or_else(|| microphones.iter().find(|m| m.preferred))
        .or_else(|| microphones.first())
}

/// What to tell about a take. A file without sound is removed.
fn taken(path: PathBuf, take: Take, failed: bool) -> Taken {
    let mut lines = Vec::new();
    if let Some(error) = take.error {
        lines.push(format!("{}\n{error}", t!("record.write")));
    } else if failed {
        lines.push(t!("record.unplugged").into_owned());
    } else if take.full {
        lines.push(t!("record.longest").into_owned());
    }
    if take.lost > 0 {
        lines.push(t!("record.lost").into_owned());
    }
    let path = if take.frames > 0 {
        Some(path)
    } else {
        // It was created for this take.
        let _ = fs::remove_file(path);
        None
    };
    Taken {
        path,
        message: (!lines.is_empty()).then(|| lines.join("\n\n")),
    }
}

/// The longest take, in frames: a longer file could not be read.
fn longest(channels: usize) -> u64 {
    (ns_media::MAX_SAMPLES / channels) as u64
}

/// Where the takes of a project go.
fn folder(project: Option<&Path>) -> Option<PathBuf> {
    let near = project
        .and_then(|project| std::path::absolute(project).ok())
        .and_then(|project| Some(project.parent()?.join(&*t!("record.folder"))));
    near.or_else(|| Some(music()?.join("NodeSound")))
}

/// The music folder of the user.
fn music() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    let settings = env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| home.join(".config"), PathBuf::from)
        .join("user-dirs.dirs");
    let known = fs::read_to_string(settings).unwrap_or_default();
    Some(music_in(&known, &home).unwrap_or_else(|| home.join("Music")))
}

/// Reads `XDG_MUSIC_DIR="$HOME/Music"`.
fn music_in(settings: &str, home: &Path) -> Option<PathBuf> {
    let mut lines = settings.lines().map(str::trim);
    let value = lines.find_map(|line| line.strip_prefix("XDG_MUSIC_DIR="))?;
    let value = value.trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

/// A new file in `folder`, which is created if needed.
fn new_file(folder: &Path) -> Result<(PathBuf, File), String> {
    let failed = |error| format!("{}\n{}\n{error}", t!("record.write"), folder.display());
    fs::create_dir_all(folder).map_err(failed)?;
    let mut last = None;
    // No colons: some disks refuse them.
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H-%M-%S");
    let stem = format!("{} {now}", t!("record.take"));
    let made = numbered(&stem, Some("wav"), |name| {
        let path = folder.join(name);
        match File::create_new(&path) {
            Ok(file) => Some(Ok((path, file))),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                last = Some(error);
                None
            }
            Err(error) => Some(Err(error)),
        }
    });
    match made {
        Some(result) => result.map_err(failed),
        None => Err(last.map_or_else(String::new, failed)),
    }
}

impl Record {
    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    pub fn open(&mut self) {
        let (microphones, error) = match microphones() {
            Ok(microphones) => (microphones, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let mut window = Window {
            microphones,
            recorder: Err(String::new()),
            taking: None,
            level: LOWEST,
            too_loud: None,
        };
        window.connect(self.chosen.as_deref(), self.stereo);
        if let (Err(message), Some(error)) = (&mut window.recorder, error) {
            *message = format!("{message}\n{error}");
        }
        self.window = Some(window);
    }

    /// Ends the running take, as when the program is about to close.
    pub fn interrupt(&mut self) -> Option<Taken> {
        let taken = self.window.as_mut()?.stop()?;
        self.window = None;
        Some(taken)
    }

    /// Shows the window. Returns a take once it ended.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        project: Option<&Path>,
        colors: Colors,
    ) -> Option<Taken> {
        let window = self.window.as_mut()?;
        let (time, elapsed) = ctx.input(|input| (input.time, input.stable_dt));
        window.measure(time, elapsed);
        if window.recorder.is_ok() {
            // The level moves all the time.
            ctx.request_repaint();
        }
        let ended = window.recorder.as_ref().is_ok_and(Recorder::ended);
        if ended && window.taking.is_some() {
            return self.interrupt();
        }
        if let Ok(recorder) = &window.recorder
            && recorder.failed()
        {
            window.recorder = Err(t!("record.unplugged").into_owned());
        }

        let folder = folder(project);
        let (mut start, mut stop, mut close, mut reconnect) = (false, false, false, false);
        let response = egui::Modal::new(egui::Id::unique("record")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(t!("record.title"));
            let recording = window.taking.is_some();
            ui.add_enabled_ui(!recording, |ui| {
                reconnect = input_form(ui, &window.microphones, &mut self.chosen, &mut self.stereo);
            });
            ui.add_space(4.0);
            match &window.recorder {
                Ok(recorder) => {
                    level_bar(ui, window.level, colors);
                    let too_loud = window.too_loud.is_some_and(|at| time - at < WARNING);
                    // Always there, so that the window keeps its height.
                    ui.label(if too_loud {
                        RichText::new(t!("record.too_loud")).color(colors.too_loud)
                    } else {
                        RichText::new(t!("record.advice")).weak()
                    });
                    let frames = if recording { recorder.frames() } else { 0 };
                    let seconds = frames as f64 / f64::from(DEFAULT_SAMPLE_RATE);
                    let text = RichText::new(duration(seconds)).monospace().size(26.0);
                    ui.vertical_centered(|ui| {
                        ui.label(if recording {
                            text.color(colors.too_loud)
                        } else {
                            text
                        });
                    });
                    if let Some(folder) = &folder {
                        let place = t!("record.place", folder = folder.display());
                        ui.add(egui::Label::new(RichText::new(place).weak()).truncate());
                    }
                }
                Err(message) => {
                    ui.label(message);
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if recording {
                    stop = ui.button(t!("record.stop")).clicked();
                } else {
                    let ready = window.recorder.is_ok() && folder.is_some();
                    let button = egui::Button::new(t!("record.start"));
                    start = ui.add_enabled(ready, button).clicked();
                    close = ui.button(t!("dialog.cancel")).clicked();
                }
            });
        });
        // A click beside the window must not end a take.
        close |= response.should_close() && window.taking.is_none();

        if reconnect {
            window.connect(self.chosen.as_deref(), self.stereo);
        }
        if stop {
            return self.interrupt();
        }
        if start && let (Ok(recorder), Some(folder)) = (&window.recorder, folder) {
            match new_file(&folder) {
                Ok((path, file)) => {
                    recorder.start(file, longest(if self.stereo { 2 } else { 1 }));
                    window.taking = Some(path);
                }
                Err(message) => {
                    self.window = None;
                    return Some(Taken {
                        path: None,
                        message: Some(message),
                    });
                }
            }
        }
        if close {
            self.window = None;
        }
        None
    }
}

/// Which microphone and how many sides. Returns whether something changed.
fn input_form(
    ui: &mut Ui,
    microphones: &[Microphone],
    chosen: &mut Option<String>,
    stereo: &mut bool,
) -> bool {
    let before = (chosen.clone(), *stereo);
    egui::Grid::new("record_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(t!("record.microphone"));
            let current = pick(microphones, chosen.as_deref());
            let id = current.map(|m| m.id.clone());
            egui::ComboBox::from_id_salt("microphone")
                .width(260.0)
                .truncate()
                .selected_text(current.map_or("–", |m| &m.name))
                .show_ui(ui, |ui| {
                    for microphone in microphones {
                        let selected = id.as_ref() == Some(&microphone.id);
                        if ui.selectable_label(selected, &microphone.name).clicked() {
                            *chosen = Some(microphone.id.clone());
                        }
                    }
                });
            ui.end_row();
            ui.label(t!("export.channels"));
            ui.horizontal(|ui| {
                ui.radio_value(stereo, false, t!("file.mono"));
                ui.radio_value(stereo, true, t!("file.stereo"));
            });
            ui.end_row();
        });
    before != (chosen.clone(), *stereo)
}

/// From silence to the loudest, red near the end.
fn level_bar(ui: &mut Ui, level: f32, colors: Colors) {
    let size = vec2(ui.available_width(), 14.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let x = |level: f32| rect.left() + rect.width() * (1.0 - level / LOWEST);
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, colors.background);
    let bar = Rect::from_x_y_ranges(rect.left()..=x(level), rect.y_range());
    painter.rect_filled(bar, 2.0, colors.signal);
    if level > -3.0 {
        let red = Rect::from_x_y_ranges(x(-3.0)..=x(level), rect.y_range());
        painter.rect_filled(red, 2.0, colors.too_loud);
    }
    // Where a voice should reach.
    for mark in [-12.0, -6.0] {
        painter.vline(x(mark), rect.y_range(), (1.0, colors.text));
    }
}

#[cfg(test)]
mod tests {
    use std::process;

    use super::*;

    #[test]
    fn finds_the_music_folder() {
        let home = Path::new("/home/a");
        let read = |settings| music_in(settings, home);
        assert_eq!(
            read("# A comment\nXDG_MUSIC_DIR=\"$HOME/Musique\"\n"),
            Some("/home/a/Musique".into())
        );
        assert_eq!(
            read("XDG_MUSIC_DIR=\"/data/music\""),
            Some("/data/music".into())
        );
        assert_eq!(read("XDG_VIDEOS_DIR=\"$HOME/Videos\""), None);
    }

    #[test]
    fn takes_go_beside_the_project_and_never_replace_one() {
        let base = env::temp_dir().join(format!("nodesound-record-{}", process::id()));
        let place = folder(Some(&base.join("a.nsound"))).unwrap();
        assert_eq!(place.parent(), Some(base.as_path()));
        let (first, _) = new_file(&place).unwrap();
        fs::write(&first, "kept").unwrap();
        let (second, _) = new_file(&place).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"kept");

        // An empty take leaves no file; a short one does, whatever happened.
        let nothing = taken(second.clone(), Take::default(), false);
        assert!(nothing.path.is_none() && nothing.message.is_none());
        assert!(!second.exists());
        let short = Take {
            frames: 10,
            lost: 3,
            full: false,
            error: None,
        };
        let kept = taken(first.clone(), short, true);
        assert_eq!(kept.path, Some(first));
        assert_eq!(kept.message.unwrap().lines().count(), 3);
        // Not a folder.
        let file = base.join("file");
        fs::write(&file, "").unwrap();
        assert!(new_file(&file).is_err());
        fs::remove_dir_all(base).unwrap();
    }
}
