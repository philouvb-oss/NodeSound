//! The visualisation nodes: what comes into them is rendered in the background,
//! then drawn at the playback position.

use std::{collections::HashMap, sync::Arc, time::Duration};

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, Sense, Shape, Stroke, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};
use ns_core::{
    AudioBuffer, DEFAULT_SAMPLE_RATE, Graph, NodeKind, Plan, Stop, analysis,
    engine::MAX_BLOCK,
    loudness::{self, HOPS_PER_SECOND, Loudness},
};
use ns_media::MediaError;
use rust_i18n::t;

use crate::{
    job::{Job, Progress},
    playback::{Clips, Sound},
    theme::Colors,
    timeline::{self, SCALE_HEIGHT, Span, Wheel},
};

/// The loudness is measured without holding the sound: twelve hours.
const MAX_LOUDNESS_FRAMES: u64 = 12 * 3600 * DEFAULT_SAMPLE_RATE as u64;
const WIDTH: f32 = 320.0;
const WAVEFORM_COLUMNS: usize = 640;
const SPECTROGRAM_SIZE: [usize; 2] = [640, 128];
/// The least that is shown of a spectrogram and of a loudness, in frames: there
/// is nothing more to see.
const SHORTEST_SPECTROGRAM: f64 = DEFAULT_SAMPLE_RATE as f64 / 2.0;
const SHORTEST_LOUDNESS: f64 = DEFAULT_SAMPLE_RATE as f64 * 5.0;
/// Rendered before a part, for the echoes and levels it starts with.
const WARM_UP: u64 = 5 * DEFAULT_SAMPLE_RATE as u64;
/// Seconds without a move before a part is computed.
const SETTLE: f64 = 0.15;
/// Samples measured by the meters: 50 ms.
const METER_WINDOW: usize = DEFAULT_SAMPLE_RATE as usize / 20;

/// What a background thread computes for one node.
enum Data {
    Waveform(analysis::Peaks),
    Spectrogram {
        image: ColorImage,
        frames: usize,
    },
    Loudness {
        measured: Loudness,
        frames: usize,
    },
    /// Meters and spectra are measured while drawing.
    Sound {
        audio: AudioBuffer,
        /// Highest sample of the whole sound.
        peak: f32,
    },
    TooLong,
    NoMemory,
    /// By an internal error, or a graph that is too complex.
    Failed,
}

enum Shown {
    Data(Data),
    Spectrogram {
        texture: TextureHandle,
        frames: usize,
    },
}

impl Shown {
    /// The length of the sound and the least that can be shown of it, for the
    /// views over time.
    fn timeline(&self) -> Option<(usize, f64)> {
        match self {
            Self::Data(Data::Waveform(peaks)) => {
                let shortest = (peaks.finest() * 160).max(DEFAULT_SAMPLE_RATE as usize / 20);
                Some((peaks.frames(), shortest as f64))
            }
            Self::Data(Data::Loudness { frames, .. }) => Some((*frames, SHORTEST_LOUDNESS)),
            Self::Spectrogram { frames, .. } => Some((*frames, SHORTEST_SPECTROGRAM)),
            Self::Data(_) => None,
        }
    }
}

/// The part of a spectrogram that is looked at, with all its details.
#[derive(Default)]
struct Detail {
    /// What is looked at, and since when.
    wanted: Option<(Span, f64)>,
    job: Option<(Span, Job<ColorImage>)>,
    shown: Option<(Span, TextureHandle)>,
    /// It could not be computed: not to be tried again and again.
    failed: Option<Span>,
}

/// A view that does not show the whole sound.
#[derive(Clone, Copy)]
struct Zoom {
    span: Span,
    /// Where playback was.
    last: Option<usize>,
}

struct Entry {
    /// What the newest computation is made from.
    source: Arc<(Graph, Clips)>,
    detail: Detail,
    kind: NodeKind,
    /// The input of the newest computation. None if it was stopped.
    sound: Option<Sound>,
    /// That input was still the right one at the last update.
    current: bool,
    job: Option<Job<Data>>,
    shown: Option<Shown>,
}

#[derive(Default)]
pub struct Views {
    entries: HashMap<u32, Entry>,
    /// What the last update was given.
    last: Option<Sound>,
    analyzer: analysis::Analyzer,
    /// The views that show a part of their sound.
    zooms: HashMap<u32, Zoom>,
    /// For the view under the mouse.
    wheel: Option<Wheel>,
    /// The mouse was over a view that can be zoomed when last drawn.
    hovered: bool,
}

pub fn is_view(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Meter
            | NodeKind::Loudness
            | NodeKind::Waveform
            | NodeKind::Spectrum
            | NodeKind::Spectrogram
    )
}

/// Measures the loudness of a plan as it is rendered. Nothing if asked to stop.
fn measure(plan: &mut Plan, stop: &Stop) -> Option<Data> {
    let frames = plan.frames();
    if frames > MAX_LOUDNESS_FRAMES {
        return Some(Data::TooLong);
    }
    let mut meter = loudness::Meter::new(DEFAULT_SAMPLE_RATE);
    let (mut left, mut right) = (vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]);
    let mut position = 0;
    while position < frames {
        if stop.asked() {
            return None;
        }
        let length = (frames - position).min(MAX_BLOCK as u64) as usize;
        plan.render(position, &mut left[..length], &mut right[..length]);
        meter.push(&left[..length], &right[..length]);
        position += length as u64;
    }
    Some(Data::Loudness {
        measured: meter.finish(),
        frames: frames as usize,
    })
}

/// The spectrogram of a part of `audio`.
fn picture(audio: &AudioBuffer, span: Span) -> ColorImage {
    let [columns, rows] = SPECTROGRAM_SIZE;
    let levels = analysis::spectrogram(audio, span.start, span.length, columns, rows);
    // Images start at the top, frequencies at the bottom.
    let pixels = (0..rows)
        .rev()
        .flat_map(|row| {
            let levels = &levels;
            (0..columns).map(move |column| heat(levels[column * rows + row]))
        })
        .collect();
    ColorImage::new(SPECTROGRAM_SIZE, pixels)
}

/// The spectrogram of a part of what comes out of `node`.
fn compute_part(
    graph: &Graph,
    clips: &Clips,
    node: u32,
    span: Span,
    stop: &Stop,
) -> Option<ColorImage> {
    let mut plan = Plan::probe(graph, clips, DEFAULT_SAMPLE_RATE, node).ok()?;
    let from = (span.start as u64).saturating_sub(WARM_UP);
    let to = (span.start + span.length) as u64 + analysis::WINDOW as u64;
    let audio = plan.render_part(DEFAULT_SAMPLE_RATE, from, to.min(plan.frames()), stop);
    if stop.asked() {
        return None;
    }
    let start = span.start - from as f64;
    Some(picture(&audio, Span { start, ..span }))
}

/// Nothing only if asked to stop.
fn compute(graph: &Graph, clips: &Clips, node: u32, kind: &NodeKind, stop: &Stop) -> Option<Data> {
    let Ok(mut plan) = Plan::probe(graph, clips, DEFAULT_SAMPLE_RATE, node) else {
        return Some(Data::Failed);
    };
    if *kind == NodeKind::Loudness {
        return measure(&mut plan, stop);
    }
    let audio = match ns_media::whole(&mut plan, DEFAULT_SAMPLE_RATE, stop) {
        Ok(audio) => audio,
        Err(MediaError::Cancelled) => return None,
        Err(MediaError::Memory) => return Some(Data::NoMemory),
        Err(_) => return Some(Data::TooLong),
    };
    let frames = audio.frames();
    Some(match kind {
        NodeKind::Waveform => Data::Waveform(analysis::Peaks::new(&audio)),
        NodeKind::Spectrogram => {
            let image = picture(&audio, Span::whole(frames));
            Data::Spectrogram { image, frames }
        }
        _ => {
            let peak = audio
                .channels
                .iter()
                .flatten()
                .fold(0.0f32, |peak, s| peak.max(s.abs()));
            Data::Sound { audio, peak }
        }
    })
}

impl Views {
    /// Recomputes the views whose input changed, one computation per node at a
    /// time.
    pub fn update(&mut self, graph: &Graph, clips: &Clips, ctx: &egui::Context) {
        self.entries
            .retain(|id, _| graph.nodes.iter().any(|n| n.id == *id && is_view(&n.kind)));
        self.zooms.retain(|id, _| self.entries.contains_key(id));
        // Finding what each view depends on takes long in large graphs: not in
        // each frame.
        let same = self.last.as_ref().is_some_and(|l| l.matches(graph, clips));
        if !same {
            self.last = Some(Sound::new(graph, clips.clone()));
        }
        for node in graph.nodes.iter().filter(|n| is_view(&n.kind)) {
            if let Some(entry) = self.entries.get_mut(&node.id) {
                poll(entry, node.id, ctx);
                if same && entry.current && entry.sound.is_some() {
                    entry.look_closer(node.id, ctx);
                    continue;
                }
            }
            let upstream = graph.upstream(node.id);
            let used: Clips = clips
                .iter()
                .filter(|(id, _)| upstream.nodes.iter().any(|n| n.id == **id))
                .map(|(&id, clip)| (id, clip.clone()))
                .collect();
            let previous = self.entries.get(&node.id);
            let stale = previous.is_none_or(|entry| {
                let sound = entry.sound.as_ref();
                entry.kind != node.kind || sound.is_none_or(|s| !s.matches(&upstream, &used))
            });
            let job = previous.and_then(|entry| entry.job.as_ref());
            if stale && let Some(job) = job {
                job.outdated(ctx);
            }
            if !stale || job.is_some() {
                if let Some(entry) = self.entries.get_mut(&node.id) {
                    entry.current = !stale;
                    entry.look_closer(node.id, ctx);
                }
                continue;
            }
            let (shown, detail) = match self.entries.remove(&node.id) {
                Some(entry) => (entry.shown, entry.detail),
                None => (None, Detail::default()),
            };
            let sound = Sound::new(&upstream, used.clone());
            let source = Arc::new((upstream, used));
            let (from, id, kind) = (source.clone(), node.id, node.kind.clone());
            let job = Job::start(ctx, move |stop| compute(&from.0, &from.1, id, &kind, stop));
            self.entries.insert(
                node.id,
                Entry {
                    source,
                    // The part is that of the picture still shown.
                    detail: Detail {
                        job: None,
                        ..detail
                    },
                    kind: node.kind.clone(),
                    sound: Some(sound),
                    current: true,
                    job: Some(job),
                    shown,
                },
            );
        }
    }

    /// Has the view of node `id` computed again, though nothing changed.
    fn retry(&mut self, id: u32) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.sound = None;
            entry.shown = None;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.zooms.clear();
    }

    /// Whether the mouse was over a view that can be zoomed, and forgets it.
    pub fn take_hovered(&mut self) -> bool {
        std::mem::take(&mut self.hovered)
    }

    /// Gives the mouse wheel to the view under the mouse.
    pub fn set_wheel(&mut self, wheel: Option<Wheel>) {
        self.wheel = wheel;
    }

    /// Moves what view `id` shows after the mouse and playback.
    fn look(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        id: u32,
        (frames, shortest): (usize, f64),
        now: Option<usize>,
        colors: Colors,
    ) -> Span {
        let whole = Span::whole(frames);
        let zoom = self.zooms.get(&id).copied();
        let mut span = zoom.map_or(whole, |zoom| zoom.span.within(frames));
        let mut moved = false;
        if let (Some(last), Some(now)) = (zoom.and_then(|zoom| zoom.last), now) {
            let following = span.following(last as f64, now as f64, frames);
            moved = following != span;
            span = following;
        }
        if response.contains_pointer() {
            self.hovered = true;
            if let Some(wheel) = self.wheel.take()
                && let Some(pointer) = response.hover_pos()
            {
                let width = response.rect.x_range();
                let fraction = span.fraction(width, pointer.x);
                // Twice as fast as the editor: a sound may be very long.
                let factor = f64::from(wheel.zoom).powi(2);
                // The wheel is in points of the screen.
                let scale = ui
                    .ctx()
                    .layer_transform_to_global(ui.layer_id())
                    .map_or(1.0, |transform| transform.scaling);
                let scroll = wheel.scroll.x / (scale * width.span());
                span = span
                    .zoomed(factor, fraction, shortest, frames)
                    .scrolled(f64::from(-scroll), frames);
                moved = true;
            }
        }
        if let Some(factor) = timeline::buttons(ui, response, span, shortest, frames, colors) {
            // Around the playback position if it is shown, else the middle.
            let position = now.map(|now| (now as f64 - span.start) / span.length);
            let fraction = position.filter(|f| (0.0..=1.0).contains(f)).unwrap_or(0.5);
            span = span.zoomed(factor, fraction, shortest, frames);
            moved = true;
        }
        if response.double_clicked() {
            span = whole;
            moved = true;
        }
        if moved && span.length >= whole.length {
            self.zooms.remove(&id);
        } else if moved {
            self.zooms.insert(id, Zoom { span, last: now });
        } else if let Some(zoom) = self.zooms.get_mut(&id) {
            // Its place is kept as it was, should the sound be shorter for now.
            zoom.last = now;
        }
        if let Some(entry) = self.entries.get_mut(&id) {
            let time = ui.input(|input| input.time);
            entry.detail.want((span != whole).then_some(span), time);
        }
        span
    }

    /// Draws the view of node `id`, `time` being the playback position in the
    /// time of that node. Returns the time clicked on, to move there.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: u32,
        kind: &NodeKind,
        time: i64,
        colors: Colors,
    ) -> Option<i64> {
        let colors = view_colors(kind, colors);
        let (response, painter) = background(ui, kind, colors);
        let now = usize::try_from(time).ok();
        let shown = self.entries.get(&id).and_then(|e| e.shown.as_ref());
        // An empty sound has no time to look at.
        let timeline = shown
            .and_then(Shown::timeline)
            .filter(|(frames, _)| *frames > 0);
        let now = match timeline {
            Some((frames, _)) => now.filter(|&t| t <= frames),
            None => now,
        };
        let looked = timeline.map(|timeline| {
            let span = self.look(ui, &response, id, timeline, now, colors);
            (timeline.0, span)
        });
        // Where the sound is shown over the width, in most views.
        let mut rect = response.rect;
        if looked.is_some() {
            rect.max.y -= SCALE_HEIGHT;
        }
        let message = |text| message(&painter, rect, text, colors);
        let entry = self.entries.get(&id);
        let Some(shown) = entry.and_then(|e| e.shown.as_ref()) else {
            message(t!("view.computing"));
            return None;
        };
        let failure = match shown {
            Shown::Data(Data::NoMemory) => Some(t!("error.memory")),
            Shown::Data(Data::Failed) => Some(t!("view.failed")),
            _ => None,
        };
        if let Some(failure) = failure {
            // The text over the button, in the lowest of the views too.
            let [mut above, mut below] = [rect; 2];
            below.min.y = rect.center().y + 4.0;
            below.max.y = below.min.y + 20.0;
            above.max.y = below.min.y - 2.0;
            self::message(&painter, above, failure, colors);
            // Apart, not to move what follows.
            let mut place = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(below)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            if place.small_button(t!("error.retry")).clicked() {
                self.retry(id);
                ui.ctx().request_repaint();
            }
            return None;
        }
        match (shown, looked) {
            (Shown::Data(Data::TooLong), _) => message(t!("view.too_long")),
            (Shown::Data(Data::Waveform(peaks)), Some((_, span))) => {
                let peaks = peaks.columns(span.start, span.length, WAVEFORM_COLUMNS);
                let peaks = both_sides(peaks);
                waveform(&painter, rect, &peaks, colors);
            }
            (Shown::Data(Data::Loudness { measured, .. }), Some((_, span))) => {
                rect = loudness_view(&painter, rect, measured, now, span, colors);
            }
            (Shown::Spectrogram { texture, frames }, Some((_, span))) => {
                spectrogram(&painter, rect, span, Span::whole(*frames), texture);
                // Over it, what is known in detail.
                if let Some((part, texture)) = entry.and_then(|e| e.detail.shown.as_ref()) {
                    spectrogram(&painter, rect, span, *part, texture);
                }
            }
            (Shown::Data(Data::Sound { audio, peak }), _) => {
                if matches!(kind, NodeKind::Meter) {
                    // Silent before the start and after the end.
                    let end = now.filter(|&t| t <= audio.frames()).unwrap_or(0);
                    meters(
                        &painter,
                        rect,
                        &both_sides(analysis::levels(audio, end, METER_WINDOW)),
                        *peak,
                        colors,
                    );
                } else {
                    let levels = now
                        .filter(|&t| t < audio.frames())
                        .map(|t| self.analyzer.spectrum(audio, t));
                    spectrum(&painter, rect, levels.as_deref().unwrap_or(&[]), colors);
                }
            }
            // Turned into a texture when received; and told above.
            (Shown::Data(Data::Spectrogram { .. } | Data::NoMemory | Data::Failed), _) => {}
            // Without sound so far: its file may just have been loaded.
            (_, None) => message(if entry.is_some_and(|e| e.job.is_some()) {
                t!("view.computing")
            } else {
                t!("view.no_sound")
            }),
        }
        let (frames, span) = looked?;
        let bottom = Rect::from_x_y_ranges(rect.x_range(), rect.bottom()..=response.rect.bottom());
        timeline::scale(&painter, bottom, span, frames, colors);
        if let Some(now) = now.filter(|&t| span.contains(t as f64)) {
            let x = span.x(rect.x_range(), now as f64);
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.playhead),
            );
        }
        let pointer = response.interact_pointer_pos()?;
        let chosen = (response.clicked() || response.dragged()) && !response.double_clicked();
        chosen.then(|| span.frame(rect.x_range(), pointer.x) as i64)
    }
}

impl Detail {
    /// Asks for a part, or for none when the whole sound is shown.
    fn want(&mut self, span: Option<Span>, time: f64) {
        match span {
            None => *self = Self::default(),
            Some(span) if self.wanted.is_none_or(|(wanted, _)| wanted != span) => {
                self.wanted = Some((span, time));
            }
            Some(_) => {}
        }
    }
}

impl Entry {
    /// Computes the part of a spectrogram that is looked at, once it no longer
    /// moves. The whole one, stretched, is shown meanwhile.
    fn look_closer(&mut self, id: u32, ctx: &egui::Context) {
        let detail = &mut self.detail;
        if let Some((span, job)) = &detail.job {
            match job.poll() {
                Progress::Done(image) => {
                    let name = format!("spectrogram part {id}");
                    let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
                    detail.shown = Some((*span, texture));
                    detail.failed = None;
                    detail.job = None;
                }
                Progress::Stopped => detail.job = None,
                Progress::Failed => {
                    detail.failed = Some(*span);
                    detail.job = None;
                }
                Progress::Working => {
                    if detail.wanted.is_none_or(|(wanted, _)| wanted != *span) {
                        job.outdated(ctx);
                    }
                    return;
                }
            }
        }
        let known = detail.shown.as_ref().map(|(span, _)| *span);
        let Some((span, since)) = detail
            .wanted
            .filter(|(span, _)| ![known, detail.failed].contains(&Some(*span)))
        else {
            return;
        };
        if self.job.is_some() || self.kind != NodeKind::Spectrogram {
            return;
        }
        let left = since + SETTLE - ctx.input(|input| input.time);
        if left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
        let source = self.source.clone();
        let job = Job::start(ctx, move |stop| {
            compute_part(&source.0, &source.1, id, span, stop)
        });
        detail.job = Some((span, job));
    }
}

/// Draws what `texture` knows, the sound over `known`, of `span`.
fn spectrogram(
    painter: &egui::Painter,
    rect: Rect,
    span: Span,
    known: Span,
    texture: &TextureHandle,
) {
    let from = span.start.max(known.start);
    let to = (span.start + span.length).min(known.start + known.length);
    if from >= to {
        return;
    }
    let x = |frame| span.x(rect.x_range(), frame);
    let u = |frame: f64| ((frame - known.start) / known.length) as f32;
    painter.image(
        texture.id(),
        Rect::from_x_y_ranges(x(from)..=x(to), rect.y_range()),
        Rect::from_min_max(pos2(u(from), 0.0), pos2(u(to), 1.0)),
        Color32::WHITE,
    );
}

/// The empty view of a disabled node.
pub fn show_disabled(ui: &mut Ui, kind: &NodeKind, colors: Colors) {
    let colors = view_colors(kind, colors);
    let (response, painter) = background(ui, kind, colors);
    message(&painter, response.rect, t!("node.disabled"), colors);
}

/// The spectrogram stays dark in every theme: its scale starts near black.
fn view_colors(kind: &NodeKind, colors: Colors) -> Colors {
    match kind {
        NodeKind::Spectrogram => Colors::DARK,
        _ => colors,
    }
}

fn background(ui: &mut Ui, kind: &NodeKind, colors: Colors) -> (egui::Response, egui::Painter) {
    let height = match kind {
        NodeKind::Meter => 52.0,
        NodeKind::Loudness => 170.0 + SCALE_HEIGHT,
        NodeKind::Waveform => 100.0 + SCALE_HEIGHT,
        NodeKind::Spectrogram => 140.0 + SCALE_HEIGHT,
        _ => 140.0,
    };
    let (response, painter) = ui.allocate_painter(vec2(WIDTH, height), Sense::click_and_drag());
    painter.rect_filled(response.rect, 3.0, colors.background);
    (response, painter)
}

fn message(painter: &egui::Painter, rect: Rect, text: std::borrow::Cow<'_, str>, colors: Colors) {
    let mut job = egui::text::LayoutJob::simple(
        text.into_owned(),
        FontId::proportional(11.0),
        colors.text,
        rect.width() - 12.0,
    );
    job.halign = egui::Align::Center;
    let galley = painter.layout_job(job);
    let top = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(rect.center().x, top), galley, colors.text);
}

fn poll(entry: &mut Entry, id: u32, ctx: &egui::Context) {
    let Some(job) = &entry.job else {
        return;
    };
    match job.poll() {
        Progress::Done(Data::Spectrogram { image, frames }) => {
            let texture =
                ctx.load_texture(format!("spectrogram {id}"), image, TextureOptions::LINEAR);
            entry.shown = Some(Shown::Spectrogram { texture, frames });
            // It was that of another sound.
            entry.detail.shown = None;
            entry.job = None;
        }
        Progress::Done(data) => {
            entry.shown = Some(Shown::Data(data));
            entry.job = None;
        }
        Progress::Stopped => {
            // To be computed, even if the sound is back to what it was.
            entry.sound = None;
            entry.job = None;
        }
        Progress::Failed => {
            entry.shown = Some(Shown::Data(Data::Failed));
            entry.job = None;
        }
        Progress::Working => {}
    }
}

/// From silence (dark) through blue and green to loud (yellow).
fn heat(decibels: f32) -> Color32 {
    const STOPS: [[u8; 3]; 5] = [
        [16, 18, 22],
        [35, 45, 110],
        [30, 120, 130],
        [80, 200, 110],
        [250, 230, 80],
    ];
    let position = ((decibels + 90.0) / 90.0).clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
    let index = (position as usize).min(STOPS.len() - 2);
    let mix = position - index as f32;
    let channel = |c: usize| {
        let (a, b) = (f32::from(STOPS[index][c]), f32::from(STOPS[index + 1][c]));
        (a + (b - a) * mix) as u8
    };
    Color32::from_rgb(channel(0), channel(1), channel(2))
}

/// A sound with both sides alike is computed with only one.
pub fn both_sides<T: Clone>(mut sides: Vec<T>) -> Vec<T> {
    if let [only] = &sides[..] {
        sides.push(only.clone());
    }
    sides
}

/// One lane per channel, with what exceeds full scale in red.
pub fn waveform(painter: &egui::Painter, rect: Rect, channels: &[Vec<(f32, f32)>], colors: Colors) {
    let lane = rect.height() / channels.len().max(1) as f32;
    for (index, peaks) in channels.iter().enumerate() {
        let middle = rect.top() + lane * (index as f32 + 0.5);
        painter.line_segment(
            [pos2(rect.left(), middle), pos2(rect.right(), middle)],
            Stroke::new(1.0, colors.grid),
        );
        let step = rect.width() / peaks.len().max(1) as f32;
        for (column, &(low, high)) in peaks.iter().enumerate() {
            let x = rect.left() + step * (column as f32 + 0.5);
            let y = |sample: f32| middle - sample.clamp(-1.0, 1.0) * lane * 0.48;
            let color = if low < -1.0 || high > 1.0 {
                colors.too_loud
            } else {
                colors.signal
            };
            painter.line_segment(
                [pos2(x, y(high)), pos2(x, y(low) + 0.5)],
                Stroke::new(step.max(1.0), color),
            );
        }
    }
}

/// A bar per channel: RMS filled, peak as a line, from -60 to 0 dB.
fn meters(
    painter: &egui::Painter,
    rect: Rect,
    levels: &[(f32, f32)],
    overall: f32,
    colors: Colors,
) {
    let text = |at: Pos2, anchor, text: String, color| {
        painter.text(at, anchor, text, FontId::monospace(10.0), color);
    };
    let bars = rect.width() - 8.0;
    let x = |level: f32| {
        rect.left() + 4.0 + bars * ((analysis::decibels(level) + 60.0) / 60.0).clamp(0.0, 1.0)
    };
    for (index, &(peak, rms)) in levels.iter().enumerate() {
        let top = rect.top() + 6.0 + 14.0 * index as f32;
        let color = if peak > 1.0 {
            colors.too_loud
        } else {
            colors.signal
        };
        let bar = Rect::from_min_max(pos2(rect.left() + 4.0, top), pos2(x(rms), top + 10.0));
        painter.rect_filled(bar, 1.0, color);
        painter.line_segment(
            [pos2(x(peak), top), pos2(x(peak), top + 10.0)],
            Stroke::new(2.0, color),
        );
    }
    let color = if overall > 1.0 {
        colors.too_loud
    } else {
        colors.text
    };
    let maximum = if overall > 0.0 {
        format!("max {:+.1} dB", analysis::decibels(overall))
    } else {
        "max −∞".to_owned()
    };
    text(
        rect.right_bottom() - vec2(4.0, 2.0),
        Align2::RIGHT_BOTTOM,
        maximum,
        color,
    );
    text(
        rect.left_bottom() + vec2(4.0, -2.0),
        Align2::LEFT_BOTTOM,
        "-60 dB".to_owned(),
        colors.weak_text,
    );
}

/// What was measured, then the short-term loudness over time, from -50 to
/// 0 LUFS, with the integrated one as a line. Returns where the time is shown.
fn loudness_view(
    painter: &egui::Painter,
    rect: Rect,
    measured: &Loudness,
    now: Option<usize>,
    span: Span,
    colors: Colors,
) -> Rect {
    let number = |level: Option<f32>| {
        level
            .filter(|&level| level > -70.0)
            .map_or_else(|| "−∞".to_owned(), |level| format!("{level:.1}"))
    };
    let known = |level: Option<f32>| level.map_or_else(|| "–".to_owned(), |l| format!("{l:.1}"));
    // The last tenth of a second that is over.
    let hop = DEFAULT_SAMPLE_RATE as usize / HOPS_PER_SECOND;
    let current = |levels: &[f32]| {
        let last = now.and_then(|now| (now / hop).checked_sub(1));
        number(last.and_then(|last| levels.get(last.min(levels.len().max(1) - 1)).copied()))
    };
    let peak = analysis::decibels(measured.true_peak);
    let rows = [
        (
            t!("loudness.integrated"),
            format!("{} LUFS", number(measured.integrated)),
            colors.text,
        ),
        (
            t!("loudness.range"),
            format!("{} LU", known(measured.range)),
            colors.text,
        ),
        (
            t!("loudness.true_peak"),
            format!("{} dBTP", number(Some(peak))),
            if peak > 0.0 {
                colors.too_loud
            } else {
                colors.text
            },
        ),
        (
            t!("loudness.short_term"),
            format!(
                "{}   max {} LUFS",
                current(&measured.short_term),
                known(measured.highest_short_term())
            ),
            colors.text,
        ),
        (
            t!("loudness.momentary"),
            format!(
                "{}   max {} LUFS",
                current(&measured.momentary),
                known(measured.highest_momentary())
            ),
            colors.text,
        ),
    ];
    let mut top = rect.top() + 4.0;
    for (label, value, color) in rows {
        let left = pos2(rect.left() + 6.0, top);
        painter.text(
            left,
            Align2::LEFT_TOP,
            label,
            FontId::proportional(11.0),
            colors.weak_text,
        );
        painter.text(
            pos2(rect.right() - 6.0, top),
            Align2::RIGHT_TOP,
            value,
            FontId::monospace(11.0),
            color,
        );
        top += 15.0;
    }

    let area = Rect::from_min_max(pos2(rect.left(), top + 4.0), rect.max);
    let y = |level: f32| area.bottom() - area.height() * ((level + 50.0) / 50.0).clamp(0.0, 1.0);
    for level in [-40.0, -30.0, -20.0, -10.0] {
        painter.line_segment(
            [pos2(area.left(), y(level)), pos2(area.right(), y(level))],
            Stroke::new(1.0, colors.grid),
        );
        painter.text(
            pos2(area.left() + 2.0, y(level)),
            Align2::LEFT_BOTTOM,
            format!("{level:.0}"),
            FontId::monospace(9.0),
            colors.weak_text,
        );
    }
    // What is shown, and one more on each side for the line to go on.
    let levels = &measured.short_term;
    let first = ((span.start / hop as f64) as usize).saturating_sub(2);
    let last = ((span.start + span.length) / hop as f64).ceil() as usize + 1;
    let last = last.min(levels.len());
    let shown = &levels[first.min(last)..last];
    let columns = (area.width() as usize).min(shown.len());
    // The loudest of each column, so that nothing is missed.
    let points: Vec<Pos2> = (0..columns)
        .map(|column| {
            let end = (column + 1) * shown.len() / columns;
            let part = &shown[column * shown.len() / columns..end];
            let level = part.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            pos2(
                span.x(area.x_range(), ((first + end) * hop) as f64),
                y(level),
            )
        })
        .collect();
    let painter = &painter.with_clip_rect(painter.clip_rect().intersect(area));
    painter.add(Shape::line(points, Stroke::new(1.5, colors.signal)));
    if let Some(level) = measured.integrated {
        painter.line_segment(
            [pos2(area.left(), y(level)), pos2(area.right(), y(level))],
            Stroke::new(1.0, colors.text),
        );
    }
    area
}

/// Level over a logarithmic frequency axis, from -90 to 0 dB.
fn spectrum(painter: &egui::Painter, rect: Rect, levels: &[f32], colors: Colors) {
    let decade = (analysis::HIGHEST_HERTZ / analysis::LOWEST_HERTZ).ln();
    for (hertz, label) in [(100.0, "100"), (1_000.0, "1k"), (10_000.0, "10k")] {
        let fraction: f32 = f32::ln(hertz / analysis::LOWEST_HERTZ) / decade;
        let x = rect.left() + rect.width() * fraction;
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, colors.grid),
        );
        painter.text(
            pos2(x + 2.0, rect.bottom() - 2.0),
            Align2::LEFT_BOTTOM,
            label,
            FontId::monospace(9.0),
            colors.text,
        );
    }
    if levels.is_empty() {
        return;
    }
    let columns = rect.width() as usize;
    let points = (0..columns)
        .map(|column| {
            let low = analysis::frequency_at(column as f32 / columns as f32);
            let high = analysis::frequency_at((column + 1) as f32 / columns as f32);
            let level = analysis::band(levels, DEFAULT_SAMPLE_RATE, low, high);
            let height = ((level + 90.0) / 90.0).clamp(0.0, 1.0) * rect.height();
            pos2(rect.left() + column as f32, rect.bottom() - height)
        })
        .collect();
    painter.add(Shape::line(points, Stroke::new(1.0, colors.signal)));
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use ns_core::{Connection, Node, Port};

    use super::*;

    /// A file into a node of the given kind.
    fn graph(kind: NodeKind) -> (Graph, Clips) {
        let node = |id, kind| Node {
            id,
            kind,
            pos: [0.0; 2],
            disabled: false,
        };
        let file = NodeKind::File {
            path: String::new(),
        };
        let graph = Graph {
            nodes: vec![node(0, file), node(1, kind)],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        let clip = Arc::new(AudioBuffer {
            sample_rate: DEFAULT_SAMPLE_RATE,
            channels: vec![vec![0.5; 9600]],
        });
        (graph, Clips::from([(0, clip)]))
    }

    fn wait(views: &mut Views, graph: &Graph, clips: &Clips, ctx: &egui::Context) {
        let start = Instant::now();
        loop {
            views.update(graph, clips, ctx);
            if views.entries[&1].job.is_none() {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "never computed");
            thread::yield_now();
        }
    }

    #[test]
    fn computes_every_view_and_follows_changes() {
        let ctx = egui::Context::default();
        let mut views = Views::default();
        for kind in [
            NodeKind::Meter,
            NodeKind::Loudness,
            NodeKind::Waveform,
            NodeKind::Spectrogram,
        ] {
            let (graph, clips) = graph(kind);
            wait(&mut views, &graph, &clips, &ctx);
            assert!(views.entries[&1].shown.is_some());
        }
        // Without its file, the sound of the node is empty.
        let (graph, _) = graph(NodeKind::Waveform);
        wait(&mut views, &graph, &Clips::new(), &ctx);
        assert!(matches!(
            views.entries[&1].shown,
            Some(Shown::Data(Data::Waveform(ref peaks))) if peaks.frames() == 0
        ));
        views.update(&Graph::default(), &Clips::new(), &ctx);
        assert!(views.entries.is_empty());
    }

    #[test]
    fn a_sound_changed_while_computing_is_not_forgotten() {
        let ctx = egui::Context::default();
        let mut views = Views::default();
        let (graph, first) = graph(NodeKind::Waveform);
        let clip = |frames| {
            Clips::from([(
                0,
                Arc::new(AudioBuffer {
                    sample_rate: DEFAULT_SAMPLE_RATE,
                    channels: vec![vec![0.5; frames]],
                }),
            )])
        };
        let frames = |views: &Views| match &views.entries[&1].shown {
            Some(Shown::Data(Data::Waveform(peaks))) => peaks.frames(),
            _ => 0,
        };
        wait(&mut views, &graph, &first, &ctx);
        assert_eq!(frames(&views), 9_600);
        // The first one is still computed when the second one comes.
        views.update(&graph, &clip(4_800_000), &ctx);
        let last = clip(2_400);
        views.update(&graph, &last, &ctx);
        wait(&mut views, &graph, &last, &ctx);
        assert_eq!(frames(&views), 2_400);
        // Nothing is computed again when nothing changes.
        views.update(&graph, &last, &ctx);
        assert!(views.entries[&1].job.is_none());
    }

    /// Clicks under the message, as in the window.
    fn click_retry(views: &mut Views, ctx: &egui::Context) {
        let mut at = Pos2::ZERO;
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let top = ui.cursor().min;
                views.show(ui, 1, &NodeKind::Waveform, 0, Colors::DARK);
                // The view keeps its size.
                let height = ui.min_rect().height();
                assert!((height - 100.0 - SCALE_HEIGHT).abs() < 1.0, "{height}");
                at = top + vec2(WIDTH / 2.0, (100.0 + SCALE_HEIGHT) / 2.0 + 12.0);
            });
            output.textures_delta.clear();
            at
        };
        let at = frame(vec![]);
        frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(views.entries[&1].shown.is_none(), "not clicked");
    }

    #[test]
    fn a_failure_is_told_and_can_be_tried_again() {
        let ctx = egui::Context::default();
        let (mut graph, clips) = graph(NodeKind::Waveform);
        let mut views = Views::default();
        wait(&mut views, &graph, &clips, &ctx);
        // The thread stopped without a result.
        let entry = views.entries.get_mut(&1).unwrap();
        entry.job = Some(Job::start(&ctx, |_| None));
        wait(&mut views, &graph, &clips, &ctx);
        let failed = |views: &Views| {
            let shown = &views.entries[&1].shown;
            matches!(shown, Some(Shown::Data(Data::Failed)))
        };
        assert!(failed(&views));
        // Not by itself, then on demand.
        wait(&mut views, &graph, &clips, &ctx);
        assert!(failed(&views));
        click_retry(&mut views, &ctx);
        wait(&mut views, &graph, &clips, &ctx);
        assert!(views.entries[&1].shown.is_some() && !failed(&views));
        // Something that cannot be prepared fails too.
        graph.connections.push(graph.connections[0]);
        let stop = Stop::default();
        let data = compute(&graph, &clips, 1, &NodeKind::Waveform, &stop);
        assert!(matches!(data, Some(Data::Failed)));
    }

    #[test]
    fn a_part_of_a_spectrogram_is_computed_again() {
        let ctx = egui::Context::default();
        let mut views = Views::default();
        let (graph, clips) = graph(NodeKind::Spectrogram);
        wait(&mut views, &graph, &clips, &ctx);
        let span = Span {
            start: 2400.0,
            length: 4800.0,
        };
        let known = |views: &Views| views.entries[&1].detail.shown.as_ref().map(|(s, _)| *s);
        let look = |views: &mut Views, span| {
            // Looked at for long enough.
            let entry = views.entries.get_mut(&1).unwrap();
            entry.detail.want(span, -1.0);
        };
        look(&mut views, Some(span));
        let start = Instant::now();
        while known(&views) != Some(span) {
            views.update(&graph, &clips, &ctx);
            assert!(start.elapsed() < Duration::from_secs(10), "never computed");
            thread::yield_now();
        }
        look(&mut views, None);
        assert_eq!(known(&views), None);
        // The part of a sound is that of the whole one.
        let part = compute_part(&graph, &clips, 1, span, &Stop::default()).unwrap();
        let whole = picture(&clips[&0], span);
        assert_eq!(part.pixels, whole.pixels);
    }
}
