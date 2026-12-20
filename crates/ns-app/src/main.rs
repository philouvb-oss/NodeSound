mod app;
mod convert;
mod format;
mod library;
mod playback;
mod viewer;

rust_i18n::i18n!("locales", fallback = "en");

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id("nodesound")
            .with_inner_size([1200.0, 760.0]),
        ..Default::default()
    };
    let project = std::env::args_os().nth(1).map(Into::into);
    eframe::run_native(
        "NodeSound",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, project)))),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_text_has_both_languages() {
        let locales = include_str!("../locales/app.yml");
        let mut entries = 0;
        for block in locales.split("\n\n").skip(1) {
            assert!(block.contains("\n  en: "), "missing English: {block}");
            assert!(block.contains("\n  fr: "), "missing French: {block}");
            entries += 1;
        }
        assert!(entries > 0);
    }
}
