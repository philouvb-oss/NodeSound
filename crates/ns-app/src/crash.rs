//! The error log: what went wrong is written in a folder of this computer, to
//! be read or handed over later. Nothing is sent.

use std::{
    backtrace::Backtrace,
    env,
    fmt::Display,
    fs, io, panic,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{Mutex, OnceLock, PoisonError},
    thread::{self, ThreadId},
};

use eframe::egui;
use rust_i18n::t;

/// How many reports are kept.
const KEPT: usize = 10;
const EXTENSION: &str = ".txt";
/// Ends the name of a report that the user was not told about yet: the program
/// stopped.
const NEW: &str = "-new.txt";
const ISSUES: &str = "https://github.com/philouvb-oss/NodeSound/issues";

/// What names the user in paths.
struct Private {
    home: String,
    user: String,
}

impl Private {
    fn new(home: Option<PathBuf>) -> Self {
        let home = home.unwrap_or_default();
        let user = home.file_name().unwrap_or_default().to_string_lossy();
        Self {
            user: user.into_owned(),
            home: home.to_string_lossy().trim_end_matches('/').to_owned(),
        }
    }

    fn hide(&self, text: &str) -> String {
        let mut text = text.to_owned();
        if !self.home.is_empty() {
            text = text.replace(&self.home, "~");
        }
        if !self.user.is_empty() {
            // Disks are under the name of the user too.
            text = text.replace(&format!("/{}/", self.user), "/user/");
        }
        text
    }
}

struct Log {
    folder: PathBuf,
    /// The thread whose end is that of the program.
    main: ThreadId,
    /// There is a window, and one next time to tell what happened.
    window: bool,
    /// The version and the system.
    about: String,
    private: Private,
    /// The last failure written, not to repeat it.
    last: Mutex<String>,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Where the reports are.
pub fn folder() -> Option<PathBuf> {
    eframe::storage_dir(crate::APP_ID).map(|folder| folder.join("errors"))
}

/// Writes a report whenever a thread panics from now on. Called by the main
/// one.
pub fn install(window: bool) {
    let Some(folder) = folder() else {
        return;
    };
    let log = Log {
        folder,
        main: thread::current().id(),
        window,
        about: about(),
        private: Private::new(env::home_dir()),
        last: Mutex::default(),
    };
    if LOG.set(log).is_err() {
        return;
    }
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        usual(info);
        // Nothing here may panic: the program would stop at once.
        let Some(log) = LOG.get() else {
            return;
        };
        let current = thread::current();
        let main = current.id() == log.main;
        let what = if main {
            "NodeSound stopped"
        } else {
            "Work in the background stopped"
        };
        let message = info.payload_as_str().unwrap_or("no message");
        let place = info.location().map(ToString::to_string);
        let trace = Backtrace::force_capture();
        let details = format!("{message}\nat {}\n\n{trace}", place.unwrap_or_default());
        log.write(what, &details, main && log.window);
    }));
}

/// Writes that something failed, which the user was told about.
pub fn note(what: &str, error: &dyn Display) {
    if let Some(log) = LOG.get() {
        let error = error.to_string();
        let mut last = log.last.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != error {
            log.write(what, &error, false);
            *last = error;
        }
    }
}

impl Log {
    fn write(&self, what: &str, details: &str, new: bool) {
        let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S %:z");
        let text = format!("{what}\n{now}\n{}\n\n{details}\n", self.about);
        // There is nobody to tell that this failed too.
        let _ = store(&self.folder, &self.private.hide(&text), new);
    }
}

/// The version of the program and what it runs on.
fn about() -> String {
    let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
    let release = read("/etc/os-release");
    let system = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .unwrap_or("Linux")
        .trim_matches('"');
    let kernel = read("/proc/sys/kernel/osrelease");
    let variable = |name| env::var(name).unwrap_or_else(|_| "?".into());
    format!(
        "NodeSound {}, libavutil {}\n{system}, Linux {} {}\n{}, {}",
        env!("CARGO_PKG_VERSION"),
        ns_media::ffmpeg_version(),
        kernel.trim(),
        env::consts::ARCH,
        variable("XDG_CURRENT_DESKTOP"),
        variable("XDG_SESSION_TYPE"),
    )
}

/// The reports of a folder, the newest first. Their names start with the time.
fn list(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("error-") && name.ends_with(EXTENSION))
        })
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    files
}

/// Writes a report and removes the oldest ones.
fn store(folder: &Path, text: &str, new: bool) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let end = if new { NEW } else { EXTENSION };
    let name = format!("error-{:020}-{}{end}", time.as_nanos(), process::id());
    fs::write(folder.join(name), text)?;
    for old in list(folder).into_iter().skip(KEPT) {
        fs::remove_file(old)?;
    }
    Ok(())
}

/// The window that shows the reports. It has none by default.
#[derive(Default)]
pub struct ErrorLog {
    folder: Option<PathBuf>,
    open: bool,
    /// The window must come in front of the others.
    raise: bool,
    /// The program stopped the last time, and this window tells it.
    stopped: bool,
    /// The newest first.
    reports: Vec<String>,
    chosen: usize,
    copied: bool,
}

impl ErrorLog {
    /// Opens by itself if the program stopped since the last time.
    pub fn new(folder: Option<PathBuf>) -> Self {
        let mut log = Self {
            folder,
            ..Self::default()
        };
        let files = log.folder.as_deref().map(list).unwrap_or_default();
        for file in files {
            let told = file
                .to_str()
                .and_then(|name| name.strip_suffix(NEW))
                .map(|start| format!("{start}{EXTENSION}"));
            if let Some(told) = told
                && fs::rename(&file, told).is_ok()
            {
                log.stopped = true;
            }
        }
        if log.stopped {
            log.read();
        }
        log
    }

    pub fn open(&mut self) {
        self.stopped = false;
        self.read();
    }

    fn read(&mut self) {
        self.open = true;
        self.raise = true;
        self.chosen = 0;
        self.copied = false;
        let files = self.folder.as_deref().map(list).unwrap_or_default();
        self.reports = files
            .iter()
            .filter_map(|file| fs::read_to_string(file).ok())
            .collect();
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let mut open = self.open;
        let window = egui::Window::new(t!("errors.title"))
            .id(egui::Id::unique("errors"))
            .open(&mut open)
            .default_size([640.0, 460.0])
            .default_pos([280.0, 80.0])
            .show(ctx, |ui| self.contents(ui));
        self.open = open;
        if std::mem::take(&mut self.raise)
            && let Some(window) = window
        {
            ctx.move_to_top(window.response.layer_id);
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui) {
        if self.stopped {
            ui.strong(t!("errors.stopped"));
        }
        let Some(report) = self.reports.get(self.chosen) else {
            ui.label(t!("errors.none"));
            return;
        };
        ui.label(t!("errors.private"));
        ui.hyperlink(ISSUES);
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("⚠ {}", t!("errors.names")),
        );
        ui.horizontal(|ui| {
            let copy = if self.copied {
                t!("errors.copied")
            } else {
                t!("errors.copy")
            };
            if ui.button(copy).clicked() {
                ui.ctx().copy_text(report.clone());
                self.copied = true;
            }
            if let Some(folder) = &self.folder
                && ui.button(t!("errors.folder")).clicked()
            {
                show_folder(folder.clone());
            }
        });
        let before = self.chosen;
        if self.reports.len() > 1 {
            egui::ComboBox::from_id_salt("reports")
                .width(ui.available_width())
                .selected_text(label(report))
                .show_ui(ui, |ui| {
                    for (index, report) in self.reports.iter().enumerate() {
                        ui.selectable_value(&mut self.chosen, index, label(report));
                    }
                });
        }
        self.copied &= self.chosen == before;
        let mut text = self.reports[self.chosen].as_str();
        egui::ScrollArea::vertical().show(ui, |ui| {
            // It can be selected, and not changed.
            let field = egui::TextEdit::multiline(&mut text)
                .code_editor()
                .desired_width(f32::INFINITY);
            ui.add(field);
        });
    }
}

/// The date of a report and what happened: its first two lines.
fn label(report: &str) -> String {
    let mut lines = report.lines();
    let what = lines.next().unwrap_or_default();
    format!("{}: {what}", lines.next().unwrap_or_default())
}

/// Shows a folder in the file manager.
pub fn show_folder(folder: PathBuf) {
    // Waited for, but not by the interface.
    thread::spawn(move || {
        let _ = Command::new("xdg-open").arg(folder).status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("nodesound-{}-errors-{name}", process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn reports_do_not_name_the_user() {
        let private = Private::new(Some("/home/ann/".into()));
        assert_eq!(
            private.hide("/home/ann/a.wav, /media/ann/Disk/b.wav: planned"),
            "~/a.wav, /media/user/Disk/b.wav: planned"
        );
        for home in [None, Some("/".into())] {
            assert_eq!(Private::new(home).hide("/a/b"), "/a/b");
        }
    }

    #[test]
    fn a_stop_is_told_once_and_old_reports_go() {
        let folder = temporary("told");
        assert!(!ErrorLog::new(Some(folder.clone())).open);
        for number in 0..12 {
            store(&folder, &format!("failure {number}\ntoday"), number == 11).unwrap();
        }
        fs::write(folder.join("other.txt"), "").unwrap();
        let log = ErrorLog::new(Some(folder.clone()));
        assert!(log.open && log.stopped);
        assert_eq!(log.reports.len(), KEPT);
        assert_eq!(label(&log.reports[0]), "today: failure 11");
        assert_eq!(label(&log.reports[9]), "today: failure 2");
        let mut log = ErrorLog::new(Some(folder.clone()));
        assert!(!log.open);
        log.open();
        assert!(log.open && !log.stopped);
        assert_eq!(log.reports.len(), KEPT);
        assert!(folder.join("other.txt").exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
