//! The cover taken from a video: its square frame, its file, and the title and
//! the artist told by the name of the video.

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
};

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use ns_core::Info;
use ns_media::{Square, cover_from_video};
use rust_i18n::t;

use crate::{choose, crash, errors::Translate};

/// How close to a corner the pointer takes hold of it, in points.
const REACH: f32 = 12.0;
/// Shortest side, in pixels of the video.
const SHORTEST: f64 = 64.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Held {
    /// How far the pointer is from the top left, in pixels of the video.
    Inside {
        x: f64,
        y: f64,
    },
    Corner {
        right: bool,
        bottom: bool,
    },
}

/// The frame placed over the pictures of a video.
pub struct Frame {
    pub square: Square,
    /// Size of the pictures, in pixels.
    width: f64,
    height: f64,
    held: Option<Held>,
}

impl Frame {
    /// The largest square, in the middle.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (f64::from(width), f64::from(height));
        let side = width.min(height);
        Self {
            square: Square {
                x: (width - side) / 2.0,
                y: (height - side) / 2.0,
                side,
            },
            width,
            height,
            held: None,
        }
    }

    /// Moves what is held to a point of the picture, keeping the square in it.
    fn pull(&mut self, held: Held, x: f64, y: f64) {
        let Square {
            x: left,
            y: top,
            side,
        } = self.square;
        self.square = match held {
            Held::Inside { x: dx, y: dy } => Square {
                x: (x - dx).clamp(0.0, self.width - side),
                y: (y - dy).clamp(0.0, self.height - side),
                side,
            },
            Held::Corner { right, bottom } => {
                // The opposite corner stays.
                let fixed_x = if right { left } else { left + side };
                let fixed_y = if bottom { top } else { top + side };
                let across = if right { x - fixed_x } else { fixed_x - x };
                let down = if bottom { y - fixed_y } else { fixed_y - y };
                let room_x = if right { self.width - fixed_x } else { fixed_x };
                let room_y = if bottom {
                    self.height - fixed_y
                } else {
                    fixed_y
                };
                let most = room_x.min(room_y);
                let side = across.max(down).clamp(SHORTEST.min(most), most);
                Square {
                    x: if right { fixed_x } else { fixed_x - side },
                    y: if bottom { fixed_y } else { fixed_y - side },
                    side,
                }
            }
        };
    }

    /// Draws the frame over the picture shown in `area`, and moves it with the
    /// pointer.
    pub fn show(&mut self, ui: &Ui, area: Rect) {
        let scale = f64::from(area.width()) / self.width.max(1.0);
        let response = ui.interact(area, ui.scope_id().with("cover"), Sense::click_and_drag());
        let place = |square: Square| {
            let corner = vec2((square.x * scale) as f32, (square.y * scale) as f32);
            Rect::from_min_size(area.min + corner, Vec2::splat((square.side * scale) as f32))
        };
        let pixels = |point: Pos2| {
            let point = point - area.min;
            (f64::from(point.x) / scale, f64::from(point.y) / scale)
        };
        if response.is_pointer_button_down_on() {
            if let Some(pointer) = response.interact_pointer_pos() {
                let (x, y) = pixels(pointer);
                if self.held.is_none() {
                    self.held = self.under(place(self.square), pointer, (x, y));
                }
                if let Some(held) = self.held {
                    self.pull(held, x, y);
                }
            }
        } else {
            self.held = None;
        }
        let rect = place(self.square);
        let hovered = response
            .hover_pos()
            .and_then(|pointer| self.under(rect, pointer, pixels(pointer)));
        match self.held.or(hovered) {
            Some(Held::Inside { .. }) => ui.set_cursor_icon(CursorIcon::Move),
            Some(Held::Corner { right, bottom }) => ui.set_cursor_icon(if right == bottom {
                CursorIcon::ResizeNwSe
            } else {
                CursorIcon::ResizeNeSw
            }),
            None => {}
        }

        let painter = ui.painter_at(area);
        let veil = Color32::from_black_alpha(130);
        for out in [
            area.with_max_y(rect.top()),
            area.with_min_y(rect.bottom()),
            Rect::from_x_y_ranges(area.left()..=rect.left(), rect.y_range()),
            Rect::from_x_y_ranges(rect.right()..=area.right(), rect.y_range()),
        ] {
            if out.is_positive() {
                painter.rect_filled(out, 0.0, veil);
            }
        }
        // Seen over bright and dark pictures.
        for (width, color) in [(3.0, Color32::BLACK), (1.0, Color32::WHITE)] {
            let line = Stroke::new(width, color);
            painter.rect_stroke(rect, 0.0, line, egui::StrokeKind::Inside);
        }
        for corner in corners(rect) {
            let mark = Rect::from_center_size(corner, Vec2::splat(12.0)).intersect(rect);
            painter.rect_filled(mark, 0.0, Color32::WHITE);
            let line = Stroke::new(1.0, Color32::BLACK);
            painter.rect_stroke(mark, 0.0, line, egui::StrokeKind::Inside);
        }
    }

    /// What the pointer would hold of the frame drawn in `rect`.
    fn under(&self, rect: Rect, pointer: Pos2, (x, y): (f64, f64)) -> Option<Held> {
        let nearest = corners(rect)
            .into_iter()
            .enumerate()
            .map(|(index, corner)| (index, corner.distance(pointer)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match nearest {
            Some((index, distance)) if distance <= REACH => Some(Held::Corner {
                right: index % 2 == 1,
                bottom: index >= 2,
            }),
            _ => rect.contains(pointer).then_some(Held::Inside {
                x: x - self.square.x,
                y: y - self.square.y,
            }),
        }
    }
}

/// Top left, top right, bottom left, bottom right.
fn corners(rect: Rect) -> [Pos2; 4] {
    [
        rect.min,
        pos2(rect.right(), rect.top()),
        pos2(rect.left(), rect.bottom()),
        rect.max,
    ]
}

/// What became of an image.
enum Taken {
    Written(PathBuf),
    /// It could not be written beside the video.
    Homeless(Vec<u8>),
    Failed(String),
}

/// Takes covers in the background.
#[derive(Default)]
pub struct Take {
    /// An image that waits for the user to choose where it goes.
    /// With the name offered for it.
    homeless: Option<(String, Vec<u8>)>,
    job: Option<(PathBuf, Receiver<Taken>)>,
}

impl Take {
    pub fn running(&self) -> bool {
        self.job.is_some() || self.homeless.is_some()
    }

    /// Takes the picture at `time` and writes it beside the video.
    pub fn start(&mut self, video: &str, time: f64, square: Square, ctx: &egui::Context) {
        let video = PathBuf::from(video);
        let (send, receive) = channel();
        self.job = Some((video.clone(), receive));
        let (ctx, word) = (ctx.clone(), t!("cover.file").into_owned());
        thread::spawn(move || {
            let taken = match cover_from_video(&video, time, square) {
                Ok(image) => match write_beside(&video, &word, &image) {
                    Ok(path) => Taken::Written(path),
                    Err(_) => Taken::Homeless(image),
                },
                Err(error) => {
                    crash::note("A cover could not be taken", &error);
                    Taken::Failed(error.translated())
                }
            };
            // The project may be closed already.
            let _ = send.send(taken);
            ctx.request_repaint();
        });
    }

    /// Puts the image in the project once it is written. Fails if there is none.
    pub fn poll(&mut self, info: &mut Info, ctx: &egui::Context) -> Result<(), String> {
        let failed = |error: String| format!("{}\n{error}", t!("cover.failed"));
        let mut use_image = |path: &Path| {
            let path = path.to_str();
            info.cover = path
                .ok_or_else(|| failed(ns_media::MediaError::Path.translated()))?
                .to_owned();
            Ok(())
        };
        let key = egui::Id::unique("cover elsewhere");
        if let Some((name, image)) = &self.homeless {
            // Asked first: the answer may come right after.
            let busy = choose::is_open(ctx);
            let Some(chosen) = choose::answer(ctx, key) else {
                if !busy {
                    let name = name.clone();
                    choose::ask_one(ctx, key, || save_elsewhere(name));
                }
                return Ok(());
            };
            let written = chosen.first().map(|path| (path, fs::write(path, image)));
            self.homeless = None;
            return match written {
                Some((path, Ok(()))) => use_image(path),
                Some((_, Err(error))) => Err(failed(error.translated())),
                None => Ok(()),
            };
        }
        let Some((video, receive)) = &self.job else {
            return Ok(());
        };
        let taken = match receive.try_recv() {
            Ok(taken) => taken,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => Taken::Failed(t!("error.internal").into_owned()),
        };
        let name = name(video, &t!("cover.file"), 1);
        self.job = None;
        match taken {
            Taken::Written(path) => use_image(&path),
            Taken::Homeless(image) => {
                self.homeless = Some((name, image));
                // To ask where it goes.
                ctx.request_repaint();
                Ok(())
            }
            Taken::Failed(error) => Err(failed(error)),
        }
    }
}

/// `Video - cover.jpg`, then `Video - cover 2.jpg`...
fn name(video: &Path, word: &str, number: u32) -> String {
    let stem = video.file_stem().unwrap_or_default().to_string_lossy();
    if number < 2 {
        format!("{stem} - {word}.jpg")
    } else {
        format!("{stem} - {word} {number}.jpg")
    }
}

/// Writes the image in a new file: those that are there may be used by other
/// projects, or by an undone change of this one.
fn write_beside(video: &Path, word: &str, image: &[u8]) -> std::io::Result<PathBuf> {
    let mut number = 1;
    loop {
        let path = video.with_file_name(name(video, word, number));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(image) {
                    // Half an image is of no use.
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Asks where to write an image. None if the user gives up.
fn save_elsewhere(name: String) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(t!("cover.elsewhere"))
        .add_filter("JPEG", &["jpg", "jpeg"])
        .set_file_name(name)
        .save_file()
}

/// Fills in the title and the artist from the name of a video, unless one of
/// them is known.
pub fn name_after(info: &mut Info, video: &str) {
    if info.title.is_empty() && info.artist.is_empty() {
        let stem = Path::new(video).file_stem().unwrap_or_default();
        (info.artist, info.title) = artist_and_title(&stem.to_string_lossy());
    }
}

/// Reads `Artist - Title [identifier]`, as downloaded videos are named.
fn artist_and_title(name: &str) -> (String, String) {
    let name = name.trim();
    let whole = name
        .strip_suffix(']')
        .and_then(|name| name.rsplit_once('['))
        .filter(|(before, identifier)| {
            let known = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            identifier.len() == 11 && identifier.chars().all(known) && !before.trim().is_empty()
        })
        .map_or(name, |(before, _)| before.trim());
    // Some write a longer dash.
    let parts = [" - ", " – ", " — "]
        .into_iter()
        .filter_map(|dash| whole.split_once(dash))
        .min_by_key(|(artist, _)| artist.len());
    match parts {
        Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
            (artist.trim().to_owned(), title.trim().to_owned())
        }
        _ => (String::new(), whole.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_names_of_downloaded_videos() {
        for (name, artist, title) in [
            ("Artist - Title [dQw4w9WgXcQ]", "Artist", "Title"),
            ("Artist - Title - Live", "Artist", "Title - Live"),
            ("Artist – A - B", "Artist", "A - B"),
            ("Concert [a_b-c_d-e_f]", "", "Concert"),
            // Not an identifier.
            ("Artist - Title [Official]", "Artist", "Title [Official]"),
            (
                "Artist - Title [Live Paris]",
                "Artist",
                "Title [Live Paris]",
            ),
            ("[dQw4w9WgXcQ]", "", "[dQw4w9WgXcQ]"),
            ("Jean-Luc", "", "Jean-Luc"),
            ("", "", ""),
        ] {
            let expected = (artist.to_owned(), title.to_owned());
            assert_eq!(artist_and_title(name), expected, "{name}");
        }
        let mut info = Info {
            title: "Mine".into(),
            ..Info::default()
        };
        name_after(&mut info, "/v/Artist - Title.mp4");
        assert_eq!((&*info.artist, &*info.title), ("", "Mine"));
        info.title.clear();
        name_after(&mut info, "/v/Artist - Title.mp4");
        assert_eq!((&*info.artist, &*info.title), ("Artist", "Title"));
    }

    #[test]
    fn the_frame_stays_a_square_in_the_picture() {
        let mut frame = Frame::new(1280, 720);
        let square = |x, y, side| Square { x, y, side };
        assert_eq!(frame.square, square(280.0, 0.0, 720.0));
        let corner = |right, bottom| Held::Corner { right, bottom };
        frame.pull(corner(true, true), 600.0, 300.0);
        assert_eq!(frame.square, square(280.0, 0.0, 320.0));
        frame.pull(Held::Inside { x: 10.0, y: 10.0 }, 110.0, 210.0);
        assert_eq!(frame.square, square(100.0, 200.0, 320.0));
        // Never out of the picture.
        frame.pull(Held::Inside { x: 0.0, y: 0.0 }, 9e3, -9e3);
        assert_eq!(frame.square, square(960.0, 0.0, 320.0));
        frame.pull(corner(false, true), -9e3, 9e3);
        assert_eq!(frame.square, square(560.0, 0.0, 720.0));
        // Nor turned inside out.
        frame.pull(corner(false, false), 9e3, 9e3);
        assert_eq!(frame.square, square(1216.0, 656.0, SHORTEST));
        // A tiny video.
        let mut frame = Frame::new(40, 30);
        frame.pull(corner(true, true), 0.0, 0.0);
        assert_eq!(frame.square, square(5.0, 0.0, 30.0));
    }

    #[test]
    fn a_taken_cover_goes_in_the_project() {
        let folder = std::env::temp_dir().join(format!("nodesound-taken-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let video = folder.join("Artist - Title.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc=s=320x240:r=10:d=1"])
            .arg(&video)
            .status()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(made.success());
        let ctx = egui::Context::default();
        let mut take = Take::default();
        let mut info = Info::default();
        let mut wait = |video: &Path, info: &mut Info| {
            let square = Frame::new(320, 240).square;
            take.start(video.to_str().unwrap(), 0.5, square, &ctx);
            for _ in 0..1000 {
                let result = take.poll(info, &ctx);
                if !take.running() {
                    return result;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the cover never came");
        };
        wait(&video, &mut info).unwrap();
        let (_, width, height) = ns_media::cover_preview(&info.cover, 48).unwrap();
        assert_eq!((width, height), (240, 240));
        // The cover stays if another one cannot be taken.
        let kept = info.cover.clone();
        assert!(wait(&folder.join("gone.mp4"), &mut info).is_err());
        assert_eq!(info.cover, kept);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn covers_never_replace_a_file() {
        let folder = std::env::temp_dir().join(format!("nodesound-take-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let video = folder.join("A - B.1.mp4");
        let first = write_beside(&video, "cover", b"one").unwrap();
        let second = write_beside(&video, "cover", b"two").unwrap();
        assert_eq!(first, folder.join("A - B.1 - cover.jpg"));
        assert_eq!(second, folder.join("A - B.1 - cover 2.jpg"));
        assert_eq!(fs::read(&first).unwrap(), b"one");
        assert_eq!(fs::read(&second).unwrap(), b"two");
        assert!(write_beside(&folder.join("gone/a.mp4"), "cover", b"").is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
