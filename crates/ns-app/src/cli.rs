//! The command line: open the editor, or render a project without it.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use ns_core::{DEFAULT_SAMPLE_RATE, Plan};
use ns_media::{Format, Quality, Report, Settings, VideoFormat, VideoJob, VideoSettings};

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
    /// Sample rate in Hz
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
    /// Picture quality of mp4 and webm; the sound options above do not apply
    #[arg(long, value_enum, default_value_t = PictureQuality::High)]
    quality: PictureQuality,
    /// Copy the pictures without encoding them again: the video then starts on
    /// the key picture before the chosen start
    #[arg(long)]
    copy: bool,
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
    Ok(())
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
    let graph = load_project(&arguments.project)?;
    let clips = ns_media::load_video_sources(&graph, DEFAULT_SAMPLE_RATE)?;
    let mut job = VideoJob::new(&graph, &clips, DEFAULT_SAMPLE_RATE)?;
    if arguments.copy {
        let key = job.key_picture()?;
        if (key - job.start()).abs() > 1e-3 {
            eprintln!("note: the video starts at {key:.3} s, on a key picture");
        }
    }
    Ok(ns_media::export_video(
        &mut job,
        settings,
        &arguments.output,
        &mut |_| true,
    )?)
}

fn render_audio(arguments: &Render) -> Result<Report, Box<dyn std::error::Error>> {
    let settings = Settings {
        sample_rate: arguments.rate,
        bits: arguments.bits,
        bitrate: arguments.bitrate,
        mono: arguments.mono,
        ..Settings::new(Format::from_path(&arguments.output)?)
    };
    let graph = load_project(&arguments.project)?;
    let clips = ns_media::load_sources(&graph, DEFAULT_SAMPLE_RATE)?;
    let mut plan = Plan::audio(&graph, &clips, DEFAULT_SAMPLE_RATE)?;
    let report = ns_media::export(
        &mut plan,
        DEFAULT_SAMPLE_RATE,
        settings,
        &graph.info,
        &arguments.output,
        &mut |_| true,
    )?;
    if !graph.info.chapters.is_empty() && !settings.format.keeps_chapters() {
        eprintln!(
            "warning: {} files do not keep chapters",
            settings.format.extension()
        );
    }
    Ok(report)
}

/// What the project plays, without its disabled nodes.
fn load_project(path: &Path) -> Result<ns_core::Graph, String> {
    ns_core::load(path)
        .map(|graph| graph.active())
        .map_err(|error| format!("{}: {error}", path.display()))
}
