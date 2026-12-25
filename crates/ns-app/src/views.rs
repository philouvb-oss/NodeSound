//! The visualisation nodes: what comes into them is rendered in the background,
//! then drawn at the playback position.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
};

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, Sense, Shape, Stroke, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};
use ns_core::{
    AudioBuffer, DEFAULT_SAMPLE_RATE, Graph, NodeKind, Plan, analysis,
    engine::MAX_BLOCK,
    loudness::{self, HOPS_PER_SECOND, Loudness},
};
use rust_i18n::t;

use crate::{
    playback::{Clips, Sound},
    theme::Colors,
};

/// An hour: longer sounds are not shown.
const MAX_FRAMES: u64 = 3600 * DEFAULT_SAMPLE_RATE as u64;
/// The loudness is measured without holding the sound: twelve hours.
const MAX_LOUDNESS_FRAMES: u64 = 12 * MAX_FRAMES;
const WIDTH: f32 = 320.0;
const WAVEFORM_COLUMNS: usize = 640;
const SPECTROGRAM_SIZE: [usize; 2] = [640, 128];
/// Samples measured by the meters: 50 ms.
const METER_WINDOW: usize = DEFAULT_SAMPLE_RATE as usize / 20;

/// What a background thread computes for one node.
enum Data {
    Waveform {
        peaks: Vec<Vec<(f32, f32)>>,
        frames: usize,
    },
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
}

enum Shown {
    Data(Data),
    Spectrogram {
        texture: TextureHandle,
        frames: usize,
    },
}

struct Entry {
    kind: NodeKind,
    /// The input of the newest computation.
    sound: Sound,
    job: Option<Receiver<Data>>,
    shown: Option<Shown>,
}

#[derive(Default)]
pub struct Views {
    entries: HashMap<u32, Entry>,
    analyzer: analysis::Analyzer,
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

/// Measures the loudness of a plan as it is rendered.
fn measure(plan: &mut Plan) -> Data {
    let frames = plan.frames();
    if frames > MAX_LOUDNESS_FRAMES {
        return Data::TooLong;
    }
    let mut meter = loudness::Meter::new(DEFAULT_SAMPLE_RATE);
    let (mut left, mut right) = (vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]);
    let mut position = 0;
    while position < frames {
        let length = (frames - position).min(MAX_BLOCK as u64) as usize;
        plan.render(position, &mut left[..length], &mut right[..length]);
        meter.push(&left[..length], &right[..length]);
        position += length as u64;
    }
    Data::Loudness {
        measured: meter.finish(),
        frames: frames as usize,
    }
}

fn compute(graph: &Graph, clips: &Clips, node: u32, kind: &NodeKind) -> Option<Data> {
    let mut plan = Plan::probe(graph, clips, DEFAULT_SAMPLE_RATE, node).ok()?;
    if *kind == NodeKind::Loudness {
        return Some(measure(&mut plan));
    }
    let Some(audio) = plan.render_all(DEFAULT_SAMPLE_RATE, MAX_FRAMES) else {
        return Some(Data::TooLong);
    };
    let frames = audio.frames();
    Some(match kind {
        NodeKind::Waveform => Data::Waveform {
            peaks: analysis::peaks(&audio, WAVEFORM_COLUMNS),
            frames,
        },
        NodeKind::Spectrogram => {
            let [columns, rows] = SPECTROGRAM_SIZE;
            let levels = analysis::spectrogram(&audio, columns, rows);
            // Images start at the top, frequencies at the bottom.
            let pixels = (0..rows)
                .rev()
                .flat_map(|row| {
                    let levels = &levels;
                    (0..columns).map(move |column| heat(levels[column * rows + row]))
                })
                .collect();
            Data::Spectrogram {
                image: ColorImage::new(SPECTROGRAM_SIZE, pixels),
                frames,
            }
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
        for node in graph.nodes.iter().filter(|n| is_view(&n.kind)) {
            if let Some(entry) = self.entries.get_mut(&node.id) {
                poll(entry, node.id, ctx);
            }
            let upstream = graph.upstream(node.id);
            let used: Clips = clips
                .iter()
                .filter(|(id, _)| upstream.nodes.iter().any(|n| n.id == **id))
                .map(|(&id, clip)| (id, clip.clone()))
                .collect();
            let previous = self.entries.get(&node.id);
            let stale = previous.is_none_or(|entry| {
                entry.job.is_none()
                    && (entry.kind != node.kind || !entry.sound.matches(&upstream, &used))
            });
            if !stale {
                continue;
            }
            let (sender, job) = channel();
            let shown = self.entries.remove(&node.id).and_then(|entry| entry.shown);
            self.entries.insert(
                node.id,
                Entry {
                    kind: node.kind.clone(),
                    sound: Sound::new(&upstream, used.clone()),
                    job: Some(job),
                    shown,
                },
            );
            let (id, kind, ctx) = (node.id, node.kind.clone(), ctx.clone());
            thread::spawn(move || {
                if let Some(data) = compute(&upstream, &used, id, &kind) {
                    // Failing to send only means the node is gone.
                    let _ = sender.send(data);
                }
                ctx.request_repaint();
            });
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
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
        // Where the whole sound is shown over the width, in most views.
        let mut rect = response.rect;
        let message = |text| message(&painter, rect, text, colors);
        let entry = self.entries.get(&id);
        let Some(shown) = entry.and_then(|e| e.shown.as_ref()) else {
            message(t!("view.computing"));
            return None;
        };
        // Without sound so far: its file may just have been loaded.
        let empty = || {
            if entry.is_some_and(|e| e.job.is_some()) {
                t!("view.computing")
            } else {
                t!("view.no_sound")
            }
        };
        let now = usize::try_from(time).ok();
        // Frames of the views that show the whole sound over their width.
        let mut timeline = None;
        match shown {
            Shown::Data(Data::TooLong) => message(t!("view.too_long")),
            Shown::Data(Data::Waveform { peaks, frames }) => {
                if *frames == 0 {
                    message(empty());
                } else {
                    waveform(&painter, rect, peaks, colors);
                    timeline = Some(*frames);
                }
            }
            Shown::Data(Data::Loudness { measured, frames }) => {
                if *frames == 0 {
                    message(empty());
                } else {
                    let now = now.filter(|&t| t <= *frames);
                    rect = loudness_view(&painter, rect, measured, now, colors);
                    timeline = Some(*frames);
                }
            }
            Shown::Spectrogram { texture, frames } => {
                if *frames == 0 {
                    message(empty());
                } else {
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    painter.image(texture.id(), rect, whole, Color32::WHITE);
                    timeline = Some(*frames);
                }
            }
            Shown::Data(Data::Sound { audio, peak }) => {
                if matches!(kind, NodeKind::Meter) {
                    // Silent before the start and after the end.
                    let end = now.filter(|&t| t <= audio.frames()).unwrap_or(0);
                    meters(
                        &painter,
                        rect,
                        &analysis::levels(audio, end, METER_WINDOW),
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
            // Turned into a texture when received.
            Shown::Data(Data::Spectrogram { .. }) => {}
        }
        let frames = timeline?;
        if let Some(now) = now.filter(|&t| t <= frames) {
            let x = rect.left() + rect.width() * now as f32 / frames as f32;
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0, colors.playhead),
            );
        }
        let pointer = response.interact_pointer_pos()?;
        (response.clicked() || response.dragged()).then(|| {
            let fraction = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            (f64::from(fraction) * frames as f64) as i64
        })
    }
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
        NodeKind::Loudness => 170.0,
        NodeKind::Waveform => 100.0,
        _ => 140.0,
    };
    let (response, painter) = ui.allocate_painter(vec2(WIDTH, height), Sense::click_and_drag());
    painter.rect_filled(response.rect, 3.0, colors.background);
    (response, painter)
}

fn message(painter: &egui::Painter, rect: Rect, text: std::borrow::Cow<'_, str>, colors: Colors) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(11.0),
        colors.text,
    );
}

fn poll(entry: &mut Entry, id: u32, ctx: &egui::Context) {
    let Some(job) = &entry.job else {
        return;
    };
    match job.try_recv() {
        Ok(Data::Spectrogram { image, frames }) => {
            let texture =
                ctx.load_texture(format!("spectrogram {id}"), image, TextureOptions::LINEAR);
            entry.shown = Some(Shown::Spectrogram { texture, frames });
            entry.job = None;
        }
        Ok(data) => {
            entry.shown = Some(Shown::Data(data));
            entry.job = None;
        }
        Err(TryRecvError::Disconnected) => entry.job = None,
        Err(TryRecvError::Empty) => {}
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

/// One lane per channel, with what exceeds full scale in red.
fn waveform(painter: &egui::Painter, rect: Rect, channels: &[Vec<(f32, f32)>], colors: Colors) {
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
    let levels = &measured.short_term;
    let columns = (area.width() as usize).min(levels.len());
    // The loudest of each column, so that nothing is missed.
    let points: Vec<Pos2> = (0..columns)
        .map(|column| {
            let end = (column + 1) * levels.len() / columns;
            let part = &levels[column * levels.len() / columns..end];
            let level = part.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let x = area.left() + area.width() * end as f32 / levels.len() as f32;
            pos2(x, y(level))
        })
        .collect();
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
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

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
            Some(Shown::Data(Data::Waveform { frames: 0, .. }))
        ));
        views.update(&Graph::default(), &Clips::new(), &ctx);
        assert!(views.entries.is_empty());
    }
}
