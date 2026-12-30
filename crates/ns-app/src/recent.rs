//! The projects opened or saved last, to open them again from the menu.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use eframe::{Storage, egui};
use rust_i18n::t;

use crate::job::{Job, Progress, grace};

const KEY: &str = "recent";
/// The most projects kept.
const MOST: usize = 10;

enum Present {
    /// A slow disk did not answer yet.
    Asked(Job<Vec<bool>>),
    Known(Vec<bool>),
}

impl Present {
    fn ask(paths: &[PathBuf], ctx: &egui::Context) -> Self {
        let paths = paths.to_vec();
        let job = Job::start(ctx, move |_| {
            Some(paths.iter().map(|path| path.is_file()).collect())
        });
        Self::Asked(job).look(grace())
    }

    fn look(self, wait: Duration) -> Self {
        match self {
            Self::Asked(job) => match job.wait(wait) {
                Progress::Done(present) => Self::Known(present),
                _ => Self::Asked(job),
            },
            known => known,
        }
    }
}

#[derive(Default)]
pub struct Recent {
    /// The last one first.
    paths: Vec<PathBuf>,
    /// Which files exist, as seen when the menu was opened, and the last frame
    /// that showed it: a slow disk is not to be asked in every frame.
    present: Option<(u64, Present)>,
}

impl Recent {
    pub fn load(storage: &dyn Storage) -> Self {
        let mut paths: Vec<PathBuf> = eframe::get_value(storage, KEY).unwrap_or_default();
        paths.truncate(MOST);
        Self {
            paths,
            present: None,
        }
    }

    pub fn save(&self, storage: &mut dyn Storage) {
        // The settings are text: they cannot hold other paths.
        let paths: Vec<&str> = self.paths.iter().filter_map(|path| path.to_str()).collect();
        eframe::set_value(storage, KEY, &paths);
    }

    /// Puts a project first.
    pub fn add(&mut self, path: &Path) {
        // The program may be started from another folder next time.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.paths.retain(|known| *known != path);
        self.paths.insert(0, path);
        self.paths.truncate(MOST);
        self.present = None;
    }

    /// The name of a project, with its folder if another has the same name.
    fn label(&self, path: &Path) -> String {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let same = |other: &&PathBuf| other.file_name() == path.file_name();
        match path.parent() {
            Some(folder) if self.paths.iter().filter(same).count() > 1 => {
                format!("{} ({})", name.display(), folder.display())
            }
            _ => name.display().to_string(),
        }
    }

    /// The submenu; gives the project that was chosen.
    pub fn menu(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut chosen = None;
        let mut clear = false;
        let frame = ui.ctx().cumulative_frame_nr();
        // Older than the last frame: the menu was closed since.
        let present = self.present.take().filter(|(last, _)| last + 1 >= frame);
        let menu = ui.add_enabled_ui(!self.paths.is_empty(), |ui| {
            ui.menu_button(t!("menu.recent"), |ui| {
                let present = match present {
                    Some((_, present)) => present.look(Duration::ZERO),
                    None => Present::ask(&self.paths, ui.ctx()),
                };
                for (index, path) in self.paths.iter().enumerate() {
                    // Until the disk answers, none can be chosen.
                    let present = matches!(&present, Present::Known(known) if known[index]);
                    let full = path.display().to_string();
                    let button = ui
                        .add_enabled(present, egui::Button::new(self.label(path)))
                        .on_hover_text(&full)
                        .on_disabled_hover_text(&full);
                    if button.clicked() {
                        chosen = Some(path.clone());
                    }
                }
                ui.separator();
                clear = ui.button(t!("menu.clear_recent")).clicked();
                (frame, present)
            })
        });
        // Nothing when the menu is closed.
        self.present = menu.inner.inner;
        if clear {
            *self = Self::default();
        }
        chosen
    }

    #[cfg(test)]
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    struct Settings(HashMap<String, String>);

    impl Storage for Settings {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }

        fn flush(&mut self) {}
    }

    fn recent(paths: &[&str]) -> Recent {
        let mut recent = Recent::default();
        for path in paths {
            recent.add(Path::new(path));
        }
        recent
    }

    #[test]
    fn the_last_project_comes_first_and_only_once() {
        let recent = recent(&["/a", "/b", "/a"]);
        assert_eq!(recent.paths(), [Path::new("/a"), Path::new("/b")]);
    }

    #[test]
    fn the_oldest_are_forgotten() {
        let mut recent = Recent::default();
        for number in 0..12 {
            recent.add(Path::new(&format!("/{number}")));
        }
        assert_eq!(recent.paths().len(), MOST);
        assert_eq!(recent.paths()[0], Path::new("/11"));
        assert_eq!(recent.paths()[MOST - 1], Path::new("/2"));
    }

    #[test]
    fn a_relative_path_is_completed() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(recent(&["a.nsound"]).paths(), [here.join("a.nsound")]);
    }

    #[test]
    fn the_settings_give_the_list_back() {
        let mut settings = Settings::default();
        assert!(Recent::load(&settings).paths().is_empty());
        let recent = recent(&["/b", "/é \"a\".nsound"]);
        recent.save(&mut settings);
        assert_eq!(Recent::load(&settings).paths(), recent.paths());
        settings.set_string(KEY, "not a list".to_owned());
        assert!(Recent::load(&settings).paths().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_text_does_not_lose_the_others() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let mut settings = Settings::default();
        let mut recent = recent(&["/a"]);
        recent.add(Path::new(OsStr::from_bytes(b"/\xff")));
        recent.save(&mut settings);
        assert_eq!(Recent::load(&settings).paths(), [Path::new("/a")]);
    }

    #[test]
    fn projects_of_the_same_name_show_their_folder() {
        let recent = recent(&["/x/a.nsound", "/y/a.nsound", "/y/b.nsound"]);
        let labels: Vec<_> = recent.paths().iter().map(|p| recent.label(p)).collect();
        assert_eq!(labels, ["b.nsound", "a.nsound (/y)", "a.nsound (/x)"]);
    }
}
