//! The export window, and the thread writing the file.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
};

use eframe::egui;
use ns_core::{DEFAULT_SAMPLE_RATE, Graph, Info, Plan};
use ns_media::{
    Damaged, Format, MediaError, Quality, Report, Settings, VideoFormat, VideoJob, VideoSettings,
};
use rust_i18n::t;

use crate::{
    choose, crash, files,
    format::duration,
    job::{self, Progress, waiting},
    viewer::damage_text,
};

/// Of the name offered for a file, in characters: systems take 255 bytes.
const LONGEST_NAME: usize = 60;

/// A running export.
struct Job {
    path: PathBuf,
    /// The files used of which some could not be read.
    damaged: Vec<Damaged>,
    /// Fraction done, as the bits of an `f32`.
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    /// Taken once the thread is waited for.
    thread: Option<JoinHandle<Result<Report, MediaError>>>,
}

/// Tells that a compressed sound goes `excess` decibels beyond full scale.
pub fn overshoot_text(excess: f32) -> String {
    let lower = excess.ceil();
    t!(
        "export.overshoot",
        excess = format!("{excess:.1}"),
        lower = lower
    )
    .into_owned()
}

impl Job {
    /// Runs `work`, which reports its progress to the function it is given
    /// and stops when told to.
    fn start(
        path: PathBuf,
        damaged: Vec<Damaged>,
        ctx: egui::Context,
        work: impl FnOnce(&Path, &mut dyn FnMut(f32) -> bool) -> Result<Report, MediaError>
        + Send
        + 'static,
    ) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let thread = {
            let (path, progress, cancel) = (path.clone(), progress.clone(), cancel.clone());
            thread::spawn(move || {
                let result = work(&path, &mut |done| {
                    progress.store(done.to_bits(), Ordering::Relaxed);
                    ctx.request_repaint();
                    !cancel.load(Ordering::Relaxed)
                });
                ctx.request_repaint();
                result
            })
        };
        Self {
            path,
            damaged,
            progress,
            cancel,
            thread: Some(thread),
        }
    }

    fn finished(&self) -> bool {
        self.thread.as_ref().is_some_and(JoinHandle::is_finished)
    }

    /// The message to show, or none after a cancellation.
    fn outcome(&mut self) -> Option<String> {
        let result = self.thread.take()?.join();
        if let Ok(Err(error)) = &result
            && !matches!(error, MediaError::Cancelled)
        {
            crash::note("An export failed", error);
        }
        match result {
            Ok(Ok(report)) => {
                let mut message = format!("{}\n{}", t!("export.done"), self.path.display());
                if report.clipped > 0 {
                    message = format!("{message}\n\n{}", t!("export.clipped", n = report.clipped));
                }
                if let Some(excess) = report.overshoot() {
                    message = format!("{message}\n\n{}", overshoot_text(excess));
                }
                if !self.damaged.is_empty() {
                    message = format!("{message}\n\n{}", t!("export.damaged"));
                    for Damaged { path, damage } in &self.damaged {
                        message = format!("{message}\n{path}: {}", damage_text(*damage));
                    }
                }
                if report.pictures_lost {
                    message = format!("{message}\n\n{}", t!("export.pictures_lost"));
                }
                Some(message)
            }
            Ok(Err(MediaError::Cancelled)) => None,
            Ok(Err(MediaError::Cover { path, error })) => {
                let reason = t!("export.cover", path = path);
                Some(format!("{}\n{reason}\n{error}", t!("export.failed")))
            }
            Ok(Err(MediaError::Huge)) => {
                Some(format!("{}\n{}", t!("export.failed"), t!("export.huge")))
            }
            Ok(Err(error)) if error.disk_full() => Some(format!(
                "{}\n{}",
                t!("export.failed"),
                t!("error.disk_full")
            )),
            Ok(Err(error)) => Some(format!("{}\n{error}", t!("export.failed"))),
            Err(_) => Some(format!("{}\n{}", t!("export.failed"), t!("errors.see"))),
        }
    }
}

impl Drop for Job {
    /// Closing the window stops the export, leaving time to remove its file.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.cancel.store(true, Ordering::Relaxed);
            // Nobody is left to tell about the result.
            let _ = thread.join();
        }
    }
}

enum KeyPicture {
    Searched(job::Job<f64>),
    /// None if it cannot be found.
    Known(Option<f64>),
}

impl KeyPicture {
    fn poll(&mut self) {
        if let Self::Searched(search) = self {
            *self = match search.poll() {
                Progress::Working => return,
                Progress::Done(time) => Self::Known(Some(time)),
                Progress::Stopped | Progress::Failed => Self::Known(None),
            };
        }
    }
}

enum Window {
    /// The sound, what is said of it, and whether it is that of a video.
    Settings(Plan, Info, bool),
    /// The job, and where a copy of the pictures would start, once asked.
    Video(VideoJob, Option<KeyPicture>),
    Running(Job),
    Message(String),
}

#[derive(Default)]
pub struct Export {
    window: Option<Window>,
    /// With its disabled nodes: none of its files can be written over.
    graph: Graph,
    /// The files used of which some could not be read.
    damaged: Vec<Damaged>,
    /// Remembered from one export to the next.
    settings: Option<Settings>,
    /// The same, for the sound of videos.
    soundtrack_settings: Option<Settings>,
    video_settings: Option<VideoSettings>,
}

impl Export {
    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// Opens the settings for the sound as it is now. `from_video` tells whether
    /// that of a video is heard in it. `graph` is the whole project, and
    /// `damaged` the files used of which some could not be read.
    pub fn open(
        &mut self,
        plan: Plan,
        info: Info,
        from_video: bool,
        graph: Graph,
        damaged: Vec<Damaged>,
    ) {
        self.graph = graph;
        self.damaged = damaged;
        self.window = Some(Window::Settings(plan, info, from_video));
    }

    /// The same for the video as it is now.
    pub fn open_video(&mut self, job: VideoJob, graph: Graph, damaged: Vec<Damaged>) {
        self.graph = graph;
        self.damaged = damaged;
        self.window = Some(Window::Video(job, None));
    }

    /// Shows a message instead, when there is nothing to export yet.
    pub fn refuse(&mut self, message: String) {
        self.window = Some(Window::Message(message));
    }

    pub fn show(&mut self, ctx: &egui::Context, project: Option<&Path>) {
        let Some(window) = self.window.take() else {
            return;
        };
        let id = egui::Id::unique("export");
        self.window = match window {
            Window::Settings(plan, info, from_video) => {
                let settings = if from_video {
                    &mut self.soundtrack_settings
                } else {
                    &mut self.settings
                };
                let settings = settings.get_or_insert_with(|| first_settings(from_video));
                let response =
                    egui::Modal::new(id).show(ctx, |ui| settings_form(ui, settings, &info));
                let target = Target::Audio(settings.format);
                if response.inner == Some(true) {
                    ask_file(ctx, target, project, &info);
                }
                match chosen_file(ctx, target, &self.graph) {
                    Some(chosen) => {
                        let settings = *settings;
                        match chosen {
                            Ok(path) => {
                                let mut plan = plan;
                                Some(Window::Running(Job::start(
                                    path,
                                    std::mem::take(&mut self.damaged),
                                    ctx.clone(),
                                    move |path, progress| {
                                        let rate = DEFAULT_SAMPLE_RATE;
                                        ns_media::export(
                                            &mut plan, rate, settings, &info, path, progress,
                                        )
                                    },
                                )))
                            }
                            Err(message) => Some(Window::Message(message)),
                        }
                    }
                    None if response.inner == Some(false) || response.should_close() => None,
                    None => Some(Window::Settings(plan, info, from_video)),
                }
            }
            Window::Video(mut job, mut key) => {
                let settings = self.video_settings.get_or_insert(VideoSettings {
                    format: VideoFormat::Mp4,
                    quality: Quality::default(),
                    copy: false,
                });
                if settings.copy {
                    let search = || {
                        let find = job.find_key_picture();
                        KeyPicture::Searched(job::Job::start(ctx, |stop| find(stop).ok()))
                    };
                    key.get_or_insert_with(search).poll();
                }
                let copy_formats = job.copy_formats();
                // What was chosen for another video may not do for this one.
                keep_format_possible(settings, &copy_formats);
                let cover = job.has_cover();
                let response = egui::Modal::new(id).show(ctx, |ui| {
                    video_form(ui, settings, &copy_formats, key.as_ref(), cover)
                });
                let target = Target::Video(settings.format);
                if response.inner == Some(true) {
                    ask_file(ctx, target, project, &Info::default());
                }
                match chosen_file(ctx, target, &self.graph) {
                    Some(chosen) => {
                        let settings = *settings;
                        match chosen {
                            Ok(path) => Some(Window::Running(Job::start(
                                path,
                                std::mem::take(&mut self.damaged),
                                ctx.clone(),
                                move |path, progress| {
                                    ns_media::export_video(&mut job, settings, path, progress)
                                },
                            ))),
                            Err(message) => Some(Window::Message(message)),
                        }
                    }
                    None if response.inner == Some(false) || response.should_close() => None,
                    None => Some(Window::Video(job, key)),
                }
            }
            Window::Running(mut job) => {
                if job.finished() {
                    ctx.request_repaint();
                    job.outcome().map(Window::Message)
                } else {
                    egui::Modal::new(id).show(ctx, |ui| {
                        ui.label(t!("export.running"));
                        let done = f32::from_bits(job.progress.load(Ordering::Relaxed));
                        ui.add(egui::ProgressBar::new(done).show_percentage());
                        if ui.button(t!("dialog.cancel")).clicked() {
                            job.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                    Some(Window::Running(job))
                }
            }
            Window::Message(message) => {
                let response = egui::Modal::new(id).show(ctx, |ui| {
                    ui.label(&message);
                    ui.button("OK").clicked()
                });
                let closed = response.inner || response.should_close();
                (!closed).then_some(Window::Message(message))
            }
        };
    }
}

/// The settings first offered. The sound of a downloaded video is compressed
/// already: it gains nothing from a lossless file.
pub fn first_settings(from_video: bool) -> Settings {
    if from_video {
        Settings {
            bitrate: 320,
            ..Settings::new(Format::Mp3)
        }
    } else {
        Settings::new(Format::Flac)
    }
}

/// Returns true to export, false to cancel.
fn settings_form(ui: &mut egui::Ui, settings: &mut Settings, info: &Info) -> Option<bool> {
    ui.heading(t!("export.title"));
    settings_grid(ui, settings);
    let extension = settings.format.extension();
    if !info.chapters.is_empty() && !settings.format.keeps_chapters() {
        ui.label(t!("export.no_chapters", format = extension));
    }
    if !info.cover.is_empty() && !settings.format.keeps_cover() {
        ui.label(t!("export.no_cover", format = extension));
    }
    buttons(ui, true)
}

/// How to write the sound.
pub fn settings_grid(ui: &mut egui::Ui, settings: &mut Settings) {
    egui::Grid::new("export_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(t!("export.format"));
            egui::ComboBox::from_id_salt("format")
                .selected_text(settings.format.extension())
                .show_ui(ui, |ui| {
                    for format in Format::ALL {
                        ui.selectable_value(&mut settings.format, format, format.extension());
                    }
                });
            ui.end_row();

            ui.label(t!("export.rate"));
            egui::ComboBox::from_id_salt("rate")
                .selected_text(kilohertz(settings.sample_rate))
                .show_ui(ui, |ui| {
                    for &rate in settings.format.sample_rates() {
                        ui.selectable_value(&mut settings.sample_rate, rate, kilohertz(rate));
                    }
                });
            ui.end_row();

            ui.label(t!("export.channels"));
            ui.horizontal(|ui| {
                ui.radio_value(&mut settings.mono, false, t!("file.stereo"));
                ui.radio_value(&mut settings.mono, true, t!("file.mono"));
            });
            ui.end_row();

            if settings.format.lossy() {
                ui.label(t!("export.bitrate"));
                egui::ComboBox::from_id_salt("bitrate")
                    .selected_text(format!("{} kbit/s", settings.bitrate))
                    .show_ui(ui, |ui| {
                        for &rate in settings.format.bit_rates(settings.mono) {
                            let text = format!("{rate} kbit/s");
                            ui.selectable_value(&mut settings.bitrate, rate, text);
                        }
                    });
            } else {
                ui.label(t!("export.bits"));
                egui::ComboBox::from_id_salt("bits")
                    .selected_text(settings.bits.to_string())
                    .show_ui(ui, |ui| {
                        for &bits in settings.format.bit_depths() {
                            ui.selectable_value(&mut settings.bits, bits, bits.to_string());
                        }
                    });
            }
            ui.end_row();
        });
    if settings.sample_rate > DEFAULT_SAMPLE_RATE {
        ui.weak(t!("export.high_rate"));
    }
    adjust(settings);
}

/// Returns true to export, false to cancel.
fn video_form(
    ui: &mut egui::Ui,
    settings: &mut VideoSettings,
    copy_formats: &[VideoFormat],
    key_picture: Option<&KeyPicture>,
    cover: bool,
) -> Option<bool> {
    ui.heading(t!("export.video_title"));
    egui::Grid::new("video_export_settings")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(t!("export.format"));
            ui.horizontal(|ui| {
                let formats = if settings.copy {
                    copy_formats
                } else {
                    &VideoFormat::ENCODED
                };
                for &format in formats {
                    ui.radio_value(&mut settings.format, format, format.extension());
                }
            });
            ui.end_row();

            if !settings.copy {
                ui.label(t!("export.quality"));
                ui.horizontal(|ui| {
                    for (quality, label) in [
                        (Quality::High, "export.high"),
                        (Quality::Medium, "export.medium"),
                        (Quality::Low, "export.low"),
                    ] {
                        ui.radio_value(&mut settings.quality, quality, t!(label));
                    }
                });
                ui.end_row();
            }
        });
    ui.checkbox(&mut settings.copy, t!("export.copy"));
    if settings.copy {
        match key_picture {
            Some(KeyPicture::Known(Some(time))) => {
                ui.label(t!("export.copy_start", time = duration(*time)));
            }
            Some(KeyPicture::Searched(_)) => waiting(ui, &t!("export.copy_search")),
            Some(KeyPicture::Known(None)) | None => {}
        }
    }
    if cover {
        ui.label(t!("export.no_cover_video"));
    }
    keep_format_possible(settings, copy_formats);
    buttons(ui, true)
}

/// Keeps the container valid for the way pictures are written.
fn keep_format_possible(settings: &mut VideoSettings, copy_formats: &[VideoFormat]) {
    let formats = if settings.copy {
        copy_formats
    } else {
        &VideoFormat::ENCODED
    };
    if !formats.contains(&settings.format) {
        settings.format = formats.first().copied().unwrap_or(VideoFormat::Mp4);
    }
}

/// Returns true to export, if that is `possible`, and false to cancel.
pub fn buttons(ui: &mut egui::Ui, possible: bool) -> Option<bool> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        let start = egui::Button::new(t!("export.start"));
        if ui.add_enabled(possible, start).clicked() {
            chosen = Some(true);
        }
        if ui.button(t!("dialog.cancel")).clicked() {
            chosen = Some(false);
        }
    });
    chosen
}

/// Keeps the settings valid when the format changes.
fn adjust(settings: &mut Settings) {
    let format = settings.format;
    if !format.sample_rates().contains(&settings.sample_rate) {
        settings.sample_rate = 48_000;
    }
    if !format.bit_depths().is_empty() && !format.bit_depths().contains(&settings.bits) {
        settings.bits = 24;
    }
    if format.lossy() && !format.bit_rates(settings.mono).contains(&settings.bitrate) {
        settings.bitrate = 192;
    }
}

fn kilohertz(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

/// The kind of file to write.
#[derive(Clone, Copy)]
enum Target {
    Audio(Format),
    Video(VideoFormat),
}

impl Target {
    fn extension(self) -> &'static str {
        match self {
            Self::Audio(format) => format.extension(),
            Self::Video(format) => format.extension(),
        }
    }

    /// Whether the name of `path` already says it is of this kind.
    fn names(self, path: &Path) -> bool {
        match self {
            Self::Audio(format) => Format::from_path(path).is_ok_and(|found| found == format),
            Self::Video(format) => VideoFormat::from_path(path) == Some(format),
        }
    }
}

/// The name offered for the file, without its extension: that of the project,
/// else `Artist - Title`.
fn stem(project: Option<&Path>, info: &Info) -> String {
    if let Some(name) = project.and_then(Path::file_stem) {
        return name.to_string_lossy().into_owned();
    }
    let known = [&info.artist, &info.title].map(|text| text.trim());
    let known: Vec<_> = known.into_iter().filter(|text| !text.is_empty()).collect();
    // What some systems or players refuse in names.
    let refused = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    let name: String = known
        .join(" - ")
        .chars()
        .map(|c| if refused(c) { '_' } else { c })
        .take(LONGEST_NAME)
        .collect();
    // A leading dot would hide the file.
    let name = name.trim_start_matches('.').trim();
    if name.is_empty() {
        "nodesound".into()
    } else {
        name.into()
    }
}

fn choice() -> egui::Id {
    egui::Id::unique("choose export")
}

/// Asks where to write the file.
fn ask_file(ctx: &egui::Context, target: Target, project: Option<&Path>, info: &Info) {
    let extension = target.extension();
    let stem = stem(project, info);
    let mut dialog = rfd::FileDialog::new()
        .add_filter(extension, &[extension])
        .set_file_name(format!("{stem}.{extension}"));
    if let Some(directory) = project.and_then(Path::parent) {
        dialog = dialog.set_directory(directory);
    }
    choose::ask_one(ctx, choice(), || dialog.save_file());
}

/// The answer, or why this file cannot be written.
fn chosen_file(
    ctx: &egui::Context,
    target: Target,
    graph: &Graph,
) -> Option<Result<PathBuf, String>> {
    let chosen = choose::answer_one(ctx, choice())?;
    let named = target.names(&chosen);
    let path = files::complete(chosen, target.extension(), named);
    Some(path.and_then(|path| {
        if ns_media::uses(graph, &path) {
            Err(t!("export.same_file", path = path.display()).into_owned())
        } else {
            Ok(path)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_a_name_and_settings() {
        let info = |artist: &str, title: &str| Info {
            artist: artist.into(),
            title: title.into(),
            ..Info::default()
        };
        let named = |artist, title| stem(None, &info(artist, title));
        assert_eq!(named("AC/DC", "Who? Me"), "AC_DC - Who_ Me");
        assert_eq!(named("", "Title"), "Title");
        assert_eq!(named(" ", ""), "nodesound");
        assert_eq!(named("", "...hidden"), "hidden");
        assert!(named("", &"é".repeat(500)).len() < 200);
        let project = Path::new("/p/My song.nsound");
        assert_eq!(stem(Some(project), &info("A", "B")), "My song");

        let video = first_settings(true);
        assert_eq!((video.format, video.bitrate), (Format::Mp3, 320));
        assert_eq!(first_settings(false).format, Format::Flac);
        for from_video in [true, false] {
            first_settings(from_video).check().unwrap();
        }
    }

    #[test]
    fn completes_file_names() {
        let complete = |name: &str, target: Target| {
            let named = target.names(Path::new(name));
            files::complete(name.into(), target.extension(), named).unwrap()
        };
        let flac = |name| complete(name, Target::Audio(Format::Flac));
        assert_eq!(flac("song"), PathBuf::from("song.flac"));
        assert_eq!(flac("take.2"), PathBuf::from("take.2.flac"));
        assert_eq!(flac("Song.FLAC"), PathBuf::from("Song.FLAC"));
        let video = complete("clip.mov", Target::Video(VideoFormat::Mp4));
        assert_eq!(video, PathBuf::from("clip.mov.mp4"));
    }

    #[test]
    fn copying_offers_the_formats_of_the_source() {
        let mut settings = VideoSettings {
            format: VideoFormat::Mp4,
            quality: Quality::High,
            copy: true,
        };
        keep_format_possible(&mut settings, &[VideoFormat::Webm, VideoFormat::Mkv]);
        assert_eq!(settings.format, VideoFormat::Webm);
        settings.format = VideoFormat::Mkv;
        settings.copy = false;
        keep_format_possible(&mut settings, &[VideoFormat::Webm, VideoFormat::Mkv]);
        assert_eq!(settings.format, VideoFormat::Mp4);
    }

    #[test]
    fn changing_format_keeps_settings_valid() {
        let mut settings = Settings {
            sample_rate: 96_000,
            bits: 32,
            ..Settings::new(Format::Wav)
        };
        settings.format = Format::Opus;
        adjust(&mut settings);
        assert_eq!(settings.sample_rate, 48_000);
        settings.format = Format::Flac;
        adjust(&mut settings);
        assert_eq!(settings.bits, 24);
    }
}
