//! The pictures and the timeline of video nodes, in the editor and in the
//! window that cuts them.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread,
};

use eframe::egui::{self, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use ns_media::{Picture, Reader, VideoInfo};
use rust_i18n::t;

use crate::format::duration;

const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 180.0;
const SIZE: [u32; 2] = [WIDTH as u32, HEIGHT as u32];
const TIMELINE: f32 = 20.0;
/// How close to a handle the pointer takes hold of it, in points.
const REACH: f32 = 7.0;
/// Shortest part that can be selected, in seconds.
pub const SHORTEST: f64 = 0.04;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    Start,
    End,
    /// Only looks at a picture.
    Cursor,
}

/// How playback and a video node relate.
pub struct Clock {
    /// Seconds played since the selected part began.
    pub time: f64,
}

/// Puts a handle at `time`, keeping the selection inside the video. Returns
/// where the handle ended up.
fn place(handle: Handle, time: f64, start: &mut f64, end: &mut Option<f64>, length: f64) -> f64 {
    let time = time.clamp(0.0, length);
    match handle {
        Handle::Start => {
            let stop = end.unwrap_or(length).min(length);
            *start = time.min((stop - SHORTEST).max(0.0));
            *start
        }
        Handle::End => {
            let stop = time.max(*start + SHORTEST).min(length);
            // The end of the video stays the end if the file changes.
            *end = (stop < length - 1e-3).then_some(stop);
            stop
        }
        Handle::Cursor => time,
    }
}

/// Where the selected part starts and ends in a video of this `length`.
pub fn selection(start: f64, end: Option<f64>, length: f64) -> (f64, f64) {
    let from = start.clamp(0.0, length);
    (from, end.unwrap_or(length).clamp(from, length))
}

fn seconds(value: &mut f64, length: f64) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0.0..=length)
        .speed(0.05)
        .max_decimals(3)
        .suffix(" s")
}

/// The pictures of a video, and which one is looked at.
pub struct Entry {
    path: String,
    /// Times wanted from the decoding thread.
    requests: Sender<f64>,
    pictures: Receiver<Option<Picture>>,
    texture: Option<egui::TextureHandle>,
    failed: bool,
    asked: Option<f64>,
    /// Time of the picture to show.
    cursor: f64,
    held: Option<Handle>,
    /// The playback time last followed.
    followed: Option<f64>,
}

impl Entry {
    /// Its pictures fit in `size`, in pixels.
    pub fn new(path: &str, size: [u32; 2], ctx: egui::Context) -> Self {
        let (requests, wanted) = channel::<f64>();
        let (send, pictures) = channel();
        let file = PathBuf::from(path);
        // Ends when the entry is dropped.
        thread::spawn(move || {
            let mut reader = Reader::open(&file);
            while let Ok(mut time) = wanted.recv() {
                // Only the latest request matters.
                while let Ok(later) = wanted.try_recv() {
                    time = later;
                }
                let picture = reader
                    .as_mut()
                    .ok()
                    .and_then(|r| r.picture(time, size[0], size[1]).ok());
                if send.send(picture).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self {
            path: path.to_owned(),
            requests,
            pictures,
            texture: None,
            failed: false,
            asked: None,
            cursor: 0.0,
            held: None,
            followed: None,
        }
    }

    /// Takes what was decoded and asks for the picture at `time`.
    fn want(&mut self, time: f64, ctx: &egui::Context) {
        loop {
            let picture = match self.pictures.try_recv() {
                Ok(picture) => picture,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // An internal error stopped the thread.
                    self.failed = true;
                    break;
                }
            };
            self.failed = picture.is_none();
            if let Some(picture) = picture {
                let image =
                    egui::ColorImage::from_rgb([picture.width, picture.height], &picture.rgb);
                let options = egui::TextureOptions::LINEAR;
                match &mut self.texture {
                    Some(texture) => texture.set(image, options),
                    None => self.texture = Some(ctx.load_texture("video", image, options)),
                }
            }
        }
        if self.asked != Some(time) {
            self.asked = Some(time);
            // The thread only stops with the entry.
            let _ = self.requests.send(time);
        }
    }

    /// The time of the picture shown, or soon to be.
    pub fn picture_time(&self) -> f64 {
        self.asked.unwrap_or(0.0)
    }

    /// Asks for the picture to show in the selected part: the one played when
    /// playback moves, else the one the cursor was put on. Returns its time.
    pub fn follow(
        &mut self,
        ctx: &egui::Context,
        info: &VideoInfo,
        (from, stop): (f64, f64),
        clock: Option<Clock>,
    ) -> f64 {
        // The last picture selected starts one picture before the end.
        let step = if info.frame_rate > 0.0 {
            1.0 / info.frame_rate
        } else {
            SHORTEST
        };
        // Playback moves the cursor when it moves; while it rests, the cursor
        // stays where it was put.
        let played = clock.map(|c| c.time);
        if played != self.followed && self.held.is_none() {
            self.followed = played;
            if let Some(time) = played {
                self.cursor = from + time;
            }
        }
        let shown = self.cursor.clamp(from, (stop - step).max(from));
        // One request per picture, not per moment.
        let wanted = if info.frame_rate > 0.0 {
            (shown * info.frame_rate + 1e-3).floor() / info.frame_rate
        } else {
            shown
        };
        self.want(wanted, ctx);
        shown
    }

    /// Draws the picture in the middle of `screen`. Returns where it is, once
    /// there is one.
    pub fn paint(&self, ui: &Ui, screen: Rect) -> Option<Rect> {
        let mut place = None;
        ui.painter().rect_filled(screen, 2.0, Color32::BLACK);
        if let Some(texture) = &self.texture {
            let size = texture.size_vec2();
            let size = size * (screen.width() / size.x).min(screen.height() / size.y);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let at = Rect::from_center_size(screen.center(), size);
            ui.painter().image(texture.id(), at, uv, Color32::WHITE);
            place = Some(at);
        }
        if self.failed {
            // Over the picture, so that nothing below moves.
            ui.painter().text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                t!("file.unreadable"),
                egui::FontId::default(),
                ui.visuals().error_fg_color,
            );
        }
        place
    }

    /// Moves the handle that the pointer holds in a timeline, where `x` tells
    /// the place of a time and `time` the time of a place. Returns where to move
    /// playback, in seconds from the start of the selected part.
    pub fn drag(
        &mut self,
        response: &egui::Response,
        x: impl Fn(f64) -> f32,
        time: impl Fn(f32) -> f64,
        (start, end): (&mut f64, &mut Option<f64>),
        length: f64,
    ) -> Option<f64> {
        let (from, stop) = selection(*start, *end, length);
        let mut seek = None;
        if (response.is_pointer_button_down_on() || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let handle = *self.held.get_or_insert_with(|| {
                let (to_start, to_end) = ((pointer.x - x(from)).abs(), (pointer.x - x(stop)).abs());
                if to_start <= REACH && to_start <= to_end {
                    Handle::Start
                } else if to_end <= REACH {
                    Handle::End
                } else {
                    Handle::Cursor
                }
            });
            self.cursor = place(handle, time(pointer.x), start, end, length);
            // Outside of the selected part, there is nothing to play.
            if handle == Handle::Cursor && (from..=stop).contains(&self.cursor) {
                seek = Some(self.cursor - from);
            }
        }
        if !response.is_pointer_button_down_on() {
            self.held = None;
        }
        seek
    }

    /// The two times of the selected part, to type them.
    pub fn fields(&mut self, ui: &mut Ui, (start, end): (&mut f64, &mut Option<f64>), length: f64) {
        let (from, stop) = selection(*start, *end, length);
        for (label, handle, mut time) in [
            ("video.start", Handle::Start, from),
            ("video.end", Handle::End, stop),
        ] {
            ui.label(t!(label));
            if ui.add(seconds(&mut time, length)).changed() {
                self.cursor = place(handle, time, start, end, length);
            }
        }
    }
}

#[derive(Default)]
pub struct Videos {
    entries: HashMap<u32, Entry>,
}

impl Videos {
    /// Forgets the nodes that are gone.
    pub fn retain(&mut self, nodes: &HashSet<u32>) {
        self.entries.retain(|id, _| nodes.contains(id));
    }

    /// Makes node `id` read its file again.
    pub fn forget(&mut self, id: u32) {
        self.entries.remove(&id);
    }

    /// The same for all the nodes that show the file `path`.
    pub fn forget_file(&mut self, path: &str) {
        self.entries.retain(|_, entry| entry.path != path);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The picture, the timeline and the two times of a video node. `clock` is
    /// given if the node is heard: the picture then follows playback. Returns
    /// where to move playback, in seconds from the start of the selected part.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: u32,
        path: &str,
        info: &VideoInfo,
        (start, end): (&mut f64, &mut Option<f64>),
        clock: Option<Clock>,
    ) -> Option<f64> {
        if self.entries.get(&id).is_none_or(|e| e.path != path) {
            self.entries
                .insert(id, Entry::new(path, SIZE, ui.ctx().clone()));
        }
        let entry = self.entries.get_mut(&id)?;
        let length = info.duration;

        // The picture first, though the timeline below may move the cursor:
        // the change shows on the next frame.
        let (screen, _) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::hover());
        let (from, stop) = selection(*start, *end, length);
        let shown = entry.follow(ui.ctx(), info, (from, stop), clock);
        entry.paint(ui, screen);

        let (bar, response) =
            ui.allocate_exact_size(vec2(WIDTH, TIMELINE), Sense::click_and_drag());
        let x = |time: f64| bar.left() + (time / length.max(SHORTEST)) as f32 * bar.width();
        let time = |x: f32| f64::from((x - bar.left()) / bar.width()) * length;
        let seek = entry.drag(&response, x, time, (start, end), length);
        let painter = ui.painter();
        let track = bar.shrink2(vec2(0.0, 6.0));
        painter.rect_filled(track, 2.0, ui.visuals().extreme_bg_color);
        let selected = Rect::from_x_y_ranges(x(from)..=x(stop), track.y_range());
        painter.rect_filled(selected, 2.0, ui.visuals().selection.bg_fill);
        painter.vline(
            x(shown),
            bar.y_range(),
            Stroke::new(1.0, ui.visuals().strong_text_color()),
        );
        for time in [from, stop] {
            let handle =
                Rect::from_center_size(pos2(x(time), bar.center().y), vec2(5.0, bar.height()));
            painter.rect_filled(handle, 1.0, ui.visuals().strong_text_color());
        }

        ui.horizontal(|ui| entry.fields(ui, (start, end), length));
        ui.weak(t!("video.selected", n = duration(stop - from)));
        seek
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_stay_in_order_inside_the_video() {
        let (mut start, mut end) = (0.0, None);
        assert_eq!(place(Handle::Start, 2.0, &mut start, &mut end, 10.0), 2.0);
        assert_eq!(place(Handle::End, 6.0, &mut start, &mut end, 10.0), 6.0);
        assert_eq!((start, end), (2.0, Some(6.0)));
        place(Handle::Start, 8.0, &mut start, &mut end, 10.0);
        assert!((start - (6.0 - SHORTEST)).abs() < 1e-9);
        place(Handle::End, 1.0, &mut start, &mut end, 10.0);
        assert!((end.unwrap() - 6.0).abs() < 1e-9);
        // Dragged to the far right: no fixed end.
        place(Handle::End, 99.0, &mut start, &mut end, 10.0);
        assert_eq!(end, None);
        assert_eq!(place(Handle::Cursor, -3.0, &mut start, &mut end, 10.0), 0.0);
    }

    #[test]
    fn handles_are_dragged_with_the_pointer() {
        let info = VideoInfo {
            duration: 8.0,
            width: 64,
            height: 32,
            frame_rate: 25.0,
            quarter_turns: 0,
            codec: String::new(),
            has_audio: false,
        };
        let ctx = egui::Context::default();
        let mut videos = Videos::default();
        let (mut start, mut end) = (0.0, None);
        let mut origin = egui::Pos2::ZERO;
        let mut spacing = 0.0;
        // One frame: returns the selection and where playback should go.
        let mut frame = |events: Vec<egui::Event>, played: f64| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut seek = None;
            let mut output = ctx.run_ui(input, |ui| {
                origin = ui.cursor().min;
                spacing = ui.spacing().item_spacing.y;
                let clock = Some(Clock { time: played });
                let part = (&mut start, &mut end);
                let chosen = videos.show(ui, 0, "/nonexistent.mp4", &info, part, clock);
                seek = seek.or(chosen);
            });
            output.textures_delta.clear();
            let cursor = videos.entries[&0].cursor;
            (start, end, seek, cursor, origin, spacing)
        };
        let (.., origin, spacing) = frame(vec![], 0.0);
        // The point of the timeline at a time.
        let at = |time: f32| {
            let y = origin.y + HEIGHT + spacing + TIMELINE / 2.0;
            pos2(origin.x + time / 8.0 * WIDTH, y)
        };
        let moved = |time| egui::Event::PointerMoved(at(time));
        let button = |time, pressed| egui::Event::PointerButton {
            pos: at(time),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut drag = |from: f32, to: f32| {
            frame(vec![moved(from)], 0.0);
            let (.., pressed, _, _, _) = frame(vec![button(from, true)], 0.0);
            let (.., moving, _, _, _) = frame(vec![moved(to)], 0.0);
            let (start, end, ..) = frame(vec![button(to, false)], 0.0);
            (start, end, moving.or(pressed))
        };
        let near = |value: f64, expected: f64| (value - expected).abs() < 0.05;

        let (start, end, seek) = drag(0.0, 2.0);
        assert!(near(start, 2.0) && end.is_none(), "{start} {end:?}");
        // Handles do not move playback.
        assert_eq!(seek, None);
        let (start, end, _) = drag(8.0, 6.0);
        assert!(
            near(start, 2.0) && near(end.unwrap(), 6.0),
            "{start} {end:?}"
        );
        // Between the handles, the selection stays and playback moves there.
        let (same_start, same_end, seek) = drag(4.0, 5.0);
        assert_eq!((same_start, same_end), (start, end));
        assert!(near(seek.unwrap(), 3.0), "{seek:?}");
        // The cursor stays there until playback moves, then follows it.
        assert!(near(frame(vec![], 0.0).3, 5.0));
        assert!(near(frame(vec![], 1.5).3, 3.5));
    }
}
