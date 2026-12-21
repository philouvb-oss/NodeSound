//! The command line: open the editor, or render a project without it.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use ns_core::{DEFAULT_SAMPLE_RATE, Plan};
use ns_media::{Format, Settings};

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
    /// Write the sound of a project to a file
    Render(Render),
}

#[derive(clap::Args)]
pub struct Render {
    /// Project to render
    project: PathBuf,
    /// File to write; its extension chooses the format:
    /// wav, flac, mp3, ogg, opus, m4a or aiff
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
}

pub fn render(arguments: &Render) -> Result<(), Box<dyn std::error::Error>> {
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
        &arguments.output,
        &mut |_| true,
    )?;
    if report.clipped > 0 {
        eprintln!(
            "warning: {} samples exceeded full scale and were clipped; lower the gain",
            report.clipped
        );
    }
    Ok(())
}

fn load_project(path: &Path) -> Result<ns_core::Graph, String> {
    ns_core::load(path).map_err(|error| format!("{}: {error}", path.display()))
}
