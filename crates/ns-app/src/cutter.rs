//! The large window that chooses which part of a video to keep, and takes the
//! cover from its pictures.

use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    thread,
};

use eframe::egui::{self, Id, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use egui_snarl::NodeId;
use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Info, analysis::Peaks};
use ns_media::{Clip, VideoInfo};
use rust_i18n::t;

use crate::{
    cover::{Frame, Take, name_after},
    format::duration,
    info::Shown,
    library::State,
    playback::Playback,
    theme::Colors,
    timeline::{self, SCALE_HEIGHT, Span},
    videos::{Clock, Entry, selection},
    views::{both_sides, waveform},
};

const RATE: f64 = DEFAULT_SAMPLE_RATE as f64;
/// Most pixels of the pictures.
const PICTURE: [u32; 2] = [1280, 720];
/// Least height of the picture, in points.
const LOWEST: f32 = 120.0;
/// Height of the waveform with its scale.
const WAVEFORM: f32 = 110.0;
/// Side of the cover, in points.
const COVER: f32 = 48.0;
const COLUMNS: usize = 1000;
/// The least that is shown of the sound, in frames.
const SHORTEST: f64 = RATE / 2.0;
/// Turn of the wheel that zooms by about 2.7, in points.
const TURN: f32 = 200.0;

/// What is known of the video being cut.
struct Source {
    path: String,
    /// Tells whether the file was read again.
    audio: Arc<AudioBuffer>,
    pictures: Entry,
    frame: Frame,
    computing: Receiver<Peaks>,
    peaks: Option<Peaks>,
    /// The part of the sound that is shown.
    span: Span,
    /// Where playback was, in frames of the video.
    last: Option<f64>,
}

impl Source {
    fn new(path: &str, audio: &Arc<AudioBuffer>, info: &VideoInfo, ctx: &egui::Context) -> Self {
        let (send, computing) = channel();
        let (sound, repaint) = (audio.clone(), ctx.clone());
        thread::spawn(move || {
            // The window may be closed already.
            if send.send(Peaks::new(&sound)).is_ok() {
                repaint.request_repaint();
            }
        });
        Self {
            path: path.to_owned(),
            audio: audio.clone(),
            pictures: Entry::new(path, PICTURE, ctx.clone()),
            frame: Frame::new(info.width, info.height),
            computing,
            peaks: None,
            span: Span::whole(audio.frames()),
            last: None,
        }
    }

    /// Zooms and moves the part shown with the wheel and the buttons.
    fn look(&mut self, ui: &Ui, view: &Response, now: Option<f64>, colors: Colors) {
        let frames = self.audio.frames();
        if let (Some(last), Some(now)) = (self.last, now) {
            self.span = self.span.following(last, now, frames);
        }
        self.last = now;
        let width = view.rect.x_range();
        if let Some(pointer) = view.hover_pos() {
            let (scroll, pinch) =
                ui.input(|input| (input.smooth_scroll_delta(), input.zoom_delta()));
            let factor = f64::from((scroll.y / TURN).exp() * pinch);
            let fraction = self.span.fraction(width, pointer.x);
            self.span = self
                .span
                .zoomed(factor, fraction, SHORTEST, frames)
                .scrolled(f64::from(-scroll.x / width.span()), frames);
        }
        if let Some(factor) = timeline::buttons(ui, view, self.span, SHORTEST, frames, colors) {
            self.span = self.span.zoomed(factor, 0.5, SHORTEST, frames);
        }
        if view.double_clicked() {
            self.span = Span::whole(frames);
        }
    }

    /// The sound of the video, where the part to keep is chosen. Returns where
    /// to move playback, in seconds from the start of this part.
    fn sound(
        &mut self,
        ui: &mut Ui,
        (start, end): (&mut f64, &mut Option<f64>),
        length: f64,
        shown: f64,
        playing: bool,
        colors: Colors,
    ) -> Option<f64> {
        let size = vec2(ui.available_width(), WAVEFORM);
        let (area, view) = ui.allocate_exact_size(size, Sense::click_and_drag());
        self.look(ui, &view, playing.then_some(shown * RATE), colors);
        let (span, width) = (self.span, area.x_range());
        let x = |time: f64| span.x(width, time * RATE);
        let time = |x: f32| span.frame(width, x) / RATE;
        let seek = self
            .pictures
            .drag(&view, x, time, (&mut *start, &mut *end), length);

        if let Ok(peaks) = self.computing.try_recv() {
            self.peaks = Some(peaks);
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 2.0, colors.background);
        let lanes = area.with_max_y(area.bottom() - SCALE_HEIGHT);
        if let Some(peaks) = &self.peaks {
            let columns = peaks.columns(span.start, span.length, COLUMNS);
            waveform(&painter, lanes, &both_sides(columns), colors);
        } else {
            painter.text(
                lanes.center(),
                egui::Align2::CENTER_CENTER,
                t!("view.computing"),
                egui::FontId::default(),
                colors.text,
            );
        }
        let (from, stop) = selection(*start, *end, length);
        // What is left out is still seen, faded.
        let veil = colors.background.gamma_multiply(0.75);
        for (left, right) in [
            (area.left(), x(from).max(area.left())),
            (x(stop).min(area.right()), area.right()),
        ] {
            if right > left {
                let out = Rect::from_x_y_ranges(left..=right, lanes.y_range());
                painter.rect_filled(out, 0.0, veil);
            }
        }
        let cursor = Stroke::new(1.0, colors.playhead);
        painter.vline(x(shown), lanes.y_range(), cursor);
        for time in [from, stop] {
            let middle = pos2(x(time), lanes.center().y);
            let handle = Rect::from_center_size(middle, vec2(5.0, lanes.height()));
            painter.rect_filled(handle, 1.0, ui.visuals().strong_text_color());
        }
        let bottom = area.with_min_y(lanes.bottom());
        timeline::scale(&painter, bottom, span, self.audio.frames(), colors);
        seek
    }
}

/// The cover of the project, as it is now.
fn cover(ui: &mut Ui, path: &str, shown: &mut Option<Shown>) {
    if shown.as_ref().is_none_or(|shown| shown.path != path) {
        *shown = Some(Shown::read(path, ui.ctx()));
    }
    match shown.as_mut().and_then(Shown::image) {
        None => {
            ui.spinner();
        }
        Some(Ok((texture, ..))) => {
            ui.add(egui::Image::new(texture).max_size([COVER; 2].into()));
        }
        Some(Err(_)) => {
            ui.colored_label(ui.visuals().warn_fg_color, "⚠")
                .on_hover_text(t!("info.cover_unreadable"));
        }
    }
    let name = Path::new(path).file_name().unwrap_or_default();
    ui.add(egui::Label::new(name.to_string_lossy()).truncate())
        .on_hover_text(path);
}

pub struct Cutter {
    node: Option<NodeId>,
    /// The window must come in front of the others.
    raise: bool,
    source: Option<Source>,
    /// Goes on when the window is closed.
    take: Take,
    /// The cover as last read.
    cover: Option<Shown>,
    /// Height of what is under the picture, when last drawn.
    below: f32,
}

impl Default for Cutter {
    fn default() -> Self {
        Self {
            node: None,
            raise: false,
            source: None,
            take: Take::default(),
            cover: None,
            // About right: else the window would first open too high.
            below: WAVEFORM + 130.0,
        }
    }
}

impl Cutter {
    pub fn open(&mut self, node: NodeId) {
        if self.node != Some(node) {
            self.close();
        }
        self.node = Some(node);
        self.raise = true;
        // The file may have changed.
        self.cover = None;
    }

    pub fn close(&mut self) {
        self.node = None;
        self.source = None;
    }

    /// Forgets the project, with the cover being taken for it.
    pub fn reset(&mut self) {
        self.close();
        self.take = Take::default();
    }

    /// Puts the cover that was taken in the project. Fails if there is none.
    pub fn poll(&mut self, about: &mut Info, ctx: &egui::Context) -> Result<(), String> {
        self.take.poll(about, ctx)
    }

    /// The node being cut, if the window is open.
    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    /// Shows the window for a video, of which `state` tells what was read.
    /// Fails if playing does.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        (path, start, end): (&str, &mut f64, &mut Option<f64>),
        state: &State,
        about: &mut Info,
        playback: &mut Playback,
        colors: Colors,
    ) -> Result<(), String> {
        let mut open = true;
        let mut result = Ok(());
        let window = egui::Window::new(t!("video.cut_title"))
            .id(Id::unique("cutter"))
            .open(&mut open)
            .default_size([860.0, 670.0])
            .default_pos([160.0, 40.0])
            .show(ctx, |ui| match state {
                State::Ready(Clip {
                    audio,
                    video: Some(info),
                    ..
                }) => {
                    let video = (audio, info);
                    result = self.cut(ui, (path, start, end), video, about, playback, colors);
                }
                State::Loading => {
                    ui.spinner();
                }
                _ => {
                    ui.colored_label(ui.visuals().error_fg_color, t!("file.unreadable"));
                }
            });
        if std::mem::take(&mut self.raise)
            && let Some(window) = window
        {
            ctx.move_to_top(window.response.layer_id);
        }
        if !open {
            self.close();
        }
        result
    }

    fn cut(
        &mut self,
        ui: &mut Ui,
        (path, start, end): (&str, &mut f64, &mut Option<f64>),
        (audio, info): (&Arc<AudioBuffer>, &VideoInfo),
        about: &mut Info,
        playback: &mut Playback,
        colors: Colors,
    ) -> Result<(), String> {
        let known = |s: &Source| s.path == path && Arc::ptr_eq(&s.audio, audio);
        if !self.source.as_ref().is_some_and(known) {
            self.source = Some(Source::new(path, audio, info, ui.ctx()));
            name_after(about, path);
        }
        let (Some(source), Some(node)) = (&mut self.source, self.node) else {
            return Ok(());
        };
        let length = info.duration;
        let offset = u32::try_from(node.0).ok().and_then(|id| playback.heard(id));
        let clock = offset.map(|offset| Clock {
            time: (playback.position() as i64 + offset) as f64 / RATE,
        });
        let part = selection(*start, *end, length);
        let shown = source.pictures.follow(ui.ctx(), info, part, clock);

        let room = ui.available_size();
        let height = (room.y - self.below).max(LOWEST);
        let (screen, _) = ui.allocate_exact_size(vec2(room.x, height), Sense::hover());
        if let Some(picture) = source.pictures.paint(ui, screen) {
            source.frame.show(ui, picture);
        }

        let playing = playback.playing() && offset.is_some();
        let times = (&mut *start, &mut *end);
        let seek = source.sound(ui, times, length, shown, playing, colors);
        if let (Some(time), Some(offset)) = (seek, offset) {
            let position = (time * RATE).round() as i64 - offset;
            playback.seek(u64::try_from(position).unwrap_or(0));
        }
        let mut result = Ok(());
        ui.horizontal(|ui| {
            let icon = if playing { "⏸" } else { "▶" };
            let button = ui.add_enabled(offset.is_some(), egui::Button::new(icon));
            if button
                .on_disabled_hover_text(t!("video.not_heard"))
                .clicked()
            {
                result = playback.toggle();
            }
            source.pictures.fields(ui, (&mut *start, &mut *end), length);
            let (from, stop) = selection(*start, *end, length);
            ui.weak(t!("video.selected", n = duration(stop - from)));
        });
        ui.horizontal(|ui| {
            for (label, text) in [
                ("info.artist", &mut about.artist),
                ("info.name", &mut about.title),
            ] {
                let label = ui.label(t!(label));
                ui.add(egui::TextEdit::singleline(text).desired_width(250.0))
                    .labelled_by(label.id);
            }
        });
        let square = source.frame.square;
        ui.horizontal(|ui| {
            // The same height with or without a cover.
            ui.set_min_height(COVER);
            let button = egui::Button::new(t!("cover.use"));
            if ui.add_enabled(!self.take.running(), button).clicked() {
                let time = source.pictures.picture_time();
                self.take.start(path, time, square, ui.ctx());
            }
            let side = square.side.round();
            ui.weak(format!("{side} × {side}"));
            if self.take.running() {
                ui.spinner();
            } else if !about.cover.is_empty() {
                cover(ui, &about.cover, &mut self.cover);
            }
        });
        ui.add(egui::Label::new(egui::RichText::new(t!("video.cut_hint")).weak()).truncate());
        self.below = ui.min_rect().bottom() - screen.bottom();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 760.0));

    fn clip(seconds: usize) -> State {
        State::Ready(Clip {
            audio: Arc::new(AudioBuffer {
                sample_rate: DEFAULT_SAMPLE_RATE,
                channels: vec![vec![0.5; seconds * DEFAULT_SAMPLE_RATE as usize]],
            }),
            source: ns_media::SourceInfo {
                codec: String::new(),
                sample_rate: DEFAULT_SAMPLE_RATE,
                channels: 1,
            },
            video: Some(VideoInfo {
                duration: seconds as f64,
                width: 64,
                height: 32,
                frame_rate: 25.0,
                quarter_turns: 0,
                codec: String::new(),
                has_audio: true,
            }),
            damage: None,
        })
    }

    #[test]
    fn the_window_cuts_zooms_and_keeps_its_size() {
        let ctx = egui::Context::default();
        let state = clip(10);
        let mut cutter = Cutter::default();
        cutter.open(NodeId(0));
        let mut playback = Playback::default();
        let mut about = Info::default();
        let (mut start, mut end) = (0.0, None);
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let part = ("/nonexistent.mp4", &mut start, &mut end);
                cutter
                    .show(
                        ui.ctx(),
                        part,
                        &state,
                        &mut about,
                        &mut playback,
                        Colors::DARK,
                    )
                    .unwrap();
            });
            output.textures_delta.clear();
            let area = ctx.memory(|memory| memory.area_rect(Id::unique("cutter")));
            let span = cutter.source.as_ref().unwrap().span;
            (start, end, span, area.unwrap(), cutter.below)
        };
        for _ in 0..5 {
            frame(vec![]);
        }
        let settled = frame(vec![]).3;
        for _ in 0..20 {
            frame(vec![]);
        }
        let (.., area, below) = frame(vec![]);
        assert_eq!(area, settled, "the window grows by itself");
        assert!(SCREEN.contains_rect(area), "{area:?}");
        assert!(area.height() < 730.0, "{area:?}");

        // The waveform is as wide as the window, without its margins.
        let margin = ctx.global_style().spacing.window_margin;
        let left = area.left() + f32::from(margin.left) + 1.0;
        let right = area.right() - f32::from(margin.right) - 1.0;
        let y = area.bottom() - f32::from(margin.bottom) - below + 40.0;
        let at = |time: f32| pos2(left + time / 10.0 * (right - left), y);
        let button = |time, pressed| egui::Event::PointerButton {
            pos: at(time),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut drag = |from: f32, to: f32| {
            frame(vec![egui::Event::PointerMoved(at(from))]);
            frame(vec![button(from, true)]);
            frame(vec![egui::Event::PointerMoved(at(to))]);
            let (start, end, span, ..) = frame(vec![button(to, false)]);
            (start, end, span)
        };
        let near = |value: f64, expected: f64| (value - expected).abs() < 0.05;
        let (start, end, _) = drag(0.0, 2.0);
        assert!(near(start, 2.0) && end.is_none(), "{start} {end:?}");
        let (start, end, span) = drag(10.0, 6.0);
        assert!(
            near(start, 2.0) && end.is_some_and(|end| near(end, 6.0)),
            "{start} {end:?}"
        );
        assert_eq!(span, Span::whole(10 * DEFAULT_SAMPLE_RATE as usize));

        frame(vec![egui::Event::PointerMoved(at(5.0))]);
        frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 150.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..30 {
            frame(vec![]);
        }
        let (same_start, same_end, zoomed, ..) = frame(vec![]);
        assert!(zoomed.length < span.length * 0.8, "{zoomed:?}");
        // What is under the mouse did not move.
        let middle = |span: Span| (span.start + span.length / 2.0) / RATE;
        assert!(near(middle(zoomed), middle(span)), "{zoomed:?}");
        assert_eq!((same_start, same_end), (start, end));
    }
}
