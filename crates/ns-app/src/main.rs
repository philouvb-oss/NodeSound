mod app;
mod batch;
mod choose;
mod cli;
mod clipboard;
mod collect;
mod convert;
mod cover;
mod crash;
mod cutter;
mod errors;
mod export;
mod files;
mod format;
mod help;
mod history;
mod info;
mod job;
mod library;
mod playback;
mod quick_add;
mod recent;
mod record;
mod recovery;
mod relink;
mod splitter;
mod stretch;
mod templates;
mod theme;
mod tidy;
mod timeline;
mod videos;
mod viewer;
mod views;

use std::{path::PathBuf, process::ExitCode};

use clap::Parser;

rust_i18n::i18n!("locales", fallback = "en");

/// Also names the folder of the settings.
const APP_ID: &str = "nodesound";

fn main() -> ExitCode {
    let arguments = cli::Arguments::parse();
    crash::install(arguments.command.is_none());
    let result = match arguments.command {
        Some(cli::Command::Render(render)) => cli::render(&render),
        Some(cli::Command::Batch(batch)) => cli::batch(&batch),
        None => edit(arguments.project).map_err(|error| {
            crash::note("NodeSound could not start", &error);
            error.into()
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn edit(project: Option<PathBuf>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_inner_size([1200.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "NodeSound",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, project)))),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_text_has_all_languages() {
        let locales = include_str!("../locales/app.yml");
        let mut entries = 0;
        for block in locales.split("\n\n").skip(1) {
            assert!(block.contains("\n  en: "), "missing English: {block}");
            assert!(block.contains("\n  fr: "), "missing French: {block}");
            assert!(block.contains("\n  nl: "), "missing Dutch: {block}");
            entries += 1;
        }
        assert!(entries > 0);
    }
}
