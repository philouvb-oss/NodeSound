//! The command line: open the editor, or render a project without it.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use ns_core::{DEFAULT_SAMPLE_RATE, Graph, Plan};
use ns_media::{
    Damaged, Format, MediaError, Quality, Report, Settings, VideoFormat, VideoJob, VideoSettings,
};

#[derive(Parser)]
#[command(
    name = "nodesound",
    version,
    about,
    args_conflicts_with_subcommands = true
)]
pub struct Arguments {
    /// Project to open in the editor
    pub project: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Write the sound or the video of a project to a file
    Render(Render),
    /// Pass several sounds through a project, one after the other
    Batch(Batch),
}

#[derive(clap::Args)]
pub struct Render {
    /// Project to render
    project: PathBuf,
    /// File to write; its extension chooses the format:
    /// wav, flac, mp3, ogg, opus, m4a or aiff for the sound,
    /// mp4, webm, mkv or mov for the video
    #[arg(short, long)]
    output: PathBuf,
    #[command(flatten)]
    encoding: Encoding,
    /// Picture quality of mp4 and webm; the sound options above do not apply
    #[arg(long, value_enum, default_value_t = PictureQuality::High)]
    quality: PictureQuality,
    /// Copy the pictures without encoding them again: the video then starts on
    /// the key picture before the chosen start
    #[arg(long)]
    copy: bool,
}

/// Tells that a high sample rate only makes a larger file.
fn warn_of_rate(settings: Settings) {
    if settings.sample_rate > DEFAULT_SAMPLE_RATE {
        eprintln!(
            "note: the sound is mixed at {DEFAULT_SAMPLE_RATE} Hz: a higher rate makes a larger file, not a better one"
        );
    }
}

/// How the sound is written.
#[derive(clap::Args)]
struct Encoding {
    /// Sample rate in Hz; the sound is mixed at 48000, higher ones add nothing
    #[arg(long, default_value_t = DEFAULT_SAMPLE_RATE)]
    rate: u32,
    /// Bits per sample of wav, flac and aiff
    #[arg(long, default_value_t = 24)]
    bits: u32,
    /// Bit rate of mp3, ogg, opus and m4a, in kbit/s
    #[arg(long, default_value_t = 192)]
    bitrate: u32,
    /// Write one channel instead of two
    #[arg(long)]
    mono: bool,
}

impl Encoding {
    fn settings(&self, format: Format) -> Settings {
        Settings {
            sample_rate: self.rate,
            bits: self.bits,
            bitrate: self.bitrate,
            mono: self.mono,
            ..Settings::new(format)
        }
    }
}

#[derive(clap::Args)]
pub struct Batch {
    /// Project to pass the files through
    project: PathBuf,
    /// Sounds, each taking the place of a file of the project
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Folder for the results, named after the files; nothing is overwritten
    #[arg(short, long)]
    output: PathBuf,
    /// wav, flac, mp3, ogg, opus, m4a or aiff
    #[arg(short, long, default_value = "flac", value_parser = format)]
    format: Format,
    /// Name of the file to replace, if the project has several
    #[arg(long)]
    replace: Option<String>,
    #[command(flatten)]
    encoding: Encoding,
}

fn format(name: &str) -> Result<Format, String> {
    Format::from_extension(name).map_err(|error| error.to_string())
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum PictureQuality {
    High,
    Medium,
    Low,
}

pub fn render(arguments: &Render) -> Result<(), Box<dyn std::error::Error>> {
    let report = match VideoFormat::from_path(&arguments.output) {
        Some(format) => render_video(arguments, format)?,
        None if arguments.copy => return Err("--copy only applies to videos".into()),
        None => render_audio(arguments)?,
    };
    if report.clipped > 0 {
        eprintln!(
            "warning: {} samples exceeded full scale and were clipped; lower the gain",
            report.clipped
        );
    }
    if let Some(excess) = report.overshoot() {
        eprintln!("warning: {}", overshoot(excess));
    }
    Ok(())
}

fn overshoot(excess: f32) -> String {
    format!(
        "once decoded, peaks go {excess:.1} dB beyond full scale and may distort; lower the level by {} dB",
        excess.ceil()
    )
}

/// Tells of the files of which some could not be read.
fn warn(damaged: &[Damaged]) {
    for file in damaged {
        eprintln!("warning: {file}");
    }
}

fn render_video(
    arguments: &Render,
    format: VideoFormat,
) -> Result<Report, Box<dyn std::error::Error>> {
    let settings = VideoSettings {
        format,
        copy: arguments.copy,
        quality: match arguments.quality {
            PictureQuality::High => Quality::High,
            PictureQuality::Medium => Quality::Medium,
            PictureQuality::Low => Quality::Low,
        },
    };
    let graph = project_to_render(arguments)?;
    let sources = ns_media::load_video_sources(&graph, DEFAULT_SAMPLE_RATE)?;
    let mut job = VideoJob::new(&graph, &sources.clips, DEFAULT_SAMPLE_RATE)?;
    if arguments.copy {
        let key = job.key_picture()?;
        if (key - job.start()).abs() > 1e-3 {
            eprintln!("note: the video starts at {key:.3} s, on a key picture");
        }
    }
    let report = ns_media::export_video(&mut job, settings, &arguments.output, &mut |_| true)?;
    warn(&sources.damaged);
    if report.pictures_lost {
        eprintln!("warning: some pictures of the video are damaged or missing");
    }
    Ok(report)
}

fn render_audio(arguments: &Render) -> Result<Report, Box<dyn std::error::Error>> {
    let settings = arguments
        .encoding
        .settings(Format::from_path(&arguments.output)?);
    let graph = project_to_render(arguments)?;
    let sources = ns_media::load_sources(&graph, DEFAULT_SAMPLE_RATE)?;
    let mut plan = Plan::audio(&graph, &sources.clips, DEFAULT_SAMPLE_RATE)?;
    let report = ns_media::export(
        &mut plan,
        DEFAULT_SAMPLE_RATE,
        settings,
        &graph.info,
        &arguments.output,
        &mut |_| true,
    )?;
    warn(&sources.damaged);
    warn_of_rate(settings);
    if !graph.info.chapters.is_empty() && !settings.format.keeps_chapters() {
        eprintln!(
            "warning: {} files do not keep chapters",
            settings.format.extension()
        );
    }
    if !graph.info.cover.is_empty() && !settings.format.keeps_cover() {
        eprintln!(
            "warning: {} files do not keep the cover image",
            settings.format.extension()
        );
    }
    Ok(report)
}

pub fn batch(arguments: &Batch) -> Result<(), Box<dyn std::error::Error>> {
    let settings = arguments.encoding.settings(arguments.format);
    settings.check()?;
    warn_of_rate(settings);
    let graph = load_project(&arguments.project)?.active();
    let replaced = replaced(&ns_media::replaceable(&graph), arguments.replace.as_deref())?;
    std::fs::create_dir_all(&arguments.output)
        .map_err(|error| format!("{}: {error}", arguments.output.display()))?;
    let batch = ns_media::Batch {
        graph,
        replaced,
        files: arguments.files.clone(),
        folder: arguments.output.clone(),
        settings,
    };
    let mut failed = 0;
    for outcome in ns_media::run_batch(&batch, DEFAULT_SAMPLE_RATE, &mut |_, _| true) {
        let file = outcome.file.display();
        match outcome.result {
            Ok((written, report)) => {
                println!("{file} -> {}", written.display());
                warn(&outcome.damaged);
                if report.clipped > 0 {
                    eprintln!("warning: {file}: {} samples were clipped", report.clipped);
                }
                if let Some(excess) = report.overshoot() {
                    eprintln!("warning: {file}: {}", overshoot(excess));
                }
            }
            Err(error) => {
                failed += 1;
                if Path::new(&error.path) == outcome.file {
                    eprintln!("error: {error}");
                } else {
                    eprintln!("error: {file}: {error}");
                }
            }
        }
    }
    if failed > 0 {
        let total = arguments.files.len();
        return Err(format!("{failed} of {total} files could not be processed").into());
    }
    Ok(())
}

/// The file of the project to replace, among those that can be.
fn replaced(files: &[String], wanted: Option<&str>) -> Result<String, String> {
    let name = |path: &str| {
        Path::new(path)
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    };
    let list = || files.iter().map(|path| name(path)).collect::<Vec<_>>();
    match (files, wanted) {
        ([], _) => Err("no audio file of the project is heard".to_owned()),
        ([only], None) => Ok(only.clone()),
        (_, None) => Err(format!(
            "choose the file to replace with --replace: {}",
            list().join(", ")
        )),
        (_, Some(wanted)) => {
            // By its name, or its path if two have the same name.
            let mut found = files.iter().filter(|path| *path == wanted);
            let mut named = files.iter().filter(|path| name(path) == wanted);
            match (found.next(), named.next(), named.next()) {
                (Some(path), ..) | (None, Some(path), None) => Ok(path.clone()),
                (None, Some(_), Some(_)) => Err(format!(
                    "several files are named {wanted}: give the whole path"
                )),
                _ => Err(format!(
                    "the project does not play {wanted}; it plays: {}",
                    list().join(", ")
                )),
            }
        }
    }
}

/// What the project plays, without its disabled nodes. Fails if the file to
/// write is one of the project, even of a disabled node.
fn project_to_render(arguments: &Render) -> Result<Graph, Box<dyn std::error::Error>> {
    let graph = load_project(&arguments.project)?;
    if ns_media::uses(&graph, &arguments.output) {
        let output = arguments.output.display();
        return Err(format!("{output}: {}", MediaError::SameFile).into());
    }
    Ok(graph.active())
}

fn load_project(path: &Path) -> Result<Graph, String> {
    let opened = ns_core::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if let Some(version) = opened.newer {
        eprintln!(
            "warning: {}: made by NodeSound {version}, some of its settings are unknown to this version",
            path.display()
        );
    }
    Ok(opened.graph)
}
