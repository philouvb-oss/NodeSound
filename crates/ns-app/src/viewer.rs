//! How nodes look and react in the editor.

use std::path::Path;

use eframe::egui::{
    self, CornerRadius, Frame, Key, KeyboardShortcut, Margin, Modifiers, Pos2, Rect, Stroke, Style,
    Ui, emath::TSTransform,
};
use egui_snarl::{
    InPin, InPinId, NodeId, OutPin, Snarl,
    ui::{AnyPins, PinInfo, SelectionStyle, SnarlPin, SnarlStyle, SnarlViewer},
};
use ns_core::{
    DEFAULT_SAMPLE_RATE, DenoiseMode, FilterMode, LoopLength, MAX_INPUTS, Measure, NodeKind,
    NoiseColor, PortKind, Waveshape, analysis, creates_cycle,
    denoise::Print,
    effects::{MAX_DECAY, MAX_DELAY, MAX_FEEDBACK},
    graph::{MAX_CROSSFADE, MAX_LOOP, MAX_LOOPS, MAX_OFFSET, MAX_TIME},
    synth::{MAX_DURATION, MAX_OCTAVES},
};
use ns_media::{Clip, Damage, MediaError, VideoInfo};
use rust_i18n::t;

use crate::{
    choose,
    clipboard::Edit,
    convert::EditorNode,
    errors::Translate,
    files,
    format::duration,
    help,
    library::{Library, State},
    playback::Playback,
    splitter::{self, Pin, Pulled, Wire, is_splitter},
    stretch::{Rendering, Stretches},
    theme::Colors,
    videos::{Clock, Videos},
    views::{Views, is_view, show_disabled},
};

const DISABLED_OPACITY: f32 = 0.4;
/// Around the selected nodes, in points.
const SELECTION_WIDTH: f32 = 3.0;
/// What a menu needs around the list of nodes.
const MENU_MARGIN: f32 = 130.0;

/// Every node that can be added, with its initial settings, in menu order.
pub fn default_kinds() -> Vec<NodeKind> {
    vec![
        NodeKind::File {
            path: String::new(),
        },
        NodeKind::Video {
            path: String::new(),
            start: 0.0,
            end: None,
        },
        NodeKind::Oscillator {
            wave: Waveshape::Sine,
            frequency: 440.0,
            level: -12.0,
            duration: 5.0,
            pitch: 1.0,
            depth: 1.0,
        },
        NodeKind::Noise {
            color: NoiseColor::White,
            level: -18.0,
            duration: 5.0,
        },
        NodeKind::Lfo {
            wave: Waveshape::Sine,
            rate: 2.0,
        },
        NodeKind::Envelope {
            attack: 0.05,
            decay: 0.2,
            sustain: 0.7,
            hold: 1.0,
            release: 0.5,
        },
        NodeKind::Gain {
            db: 0.0,
            depth: 1.0,
        },
        NodeKind::Fade {
            fade_in: 1.0,
            fade_out: 1.0,
        },
        NodeKind::Trim {
            head: 0.0,
            tail: 0.0,
        },
        NodeKind::Offset {
            before: 1.0,
            after: 0.0,
        },
        NodeKind::Loop {
            length: LoopLength::Times,
            times: 2,
            seconds: 30.0,
            crossfade: 0.01,
        },
        NodeKind::Pan {
            pan: 0.0,
            depth: 1.0,
        },
        NodeKind::Invert {
            left: true,
            right: true,
        },
        NodeKind::Mixer { inputs: 2 },
        NodeKind::Concat {
            inputs: 2,
            crossfade: 0.0,
        },
        NodeKind::Splitter,
        NodeKind::Filter {
            mode: FilterMode::LowPass,
            frequency: 1_000.0,
            q: 0.707,
            octaves: 2.0,
        },
        NodeKind::Equalizer {
            low: 0.0,
            mid: 0.0,
            mid_frequency: 1_000.0,
            high: 0.0,
        },
        NodeKind::Denoise {
            mode: DenoiseMode::Voice,
            strength: 0.9,
            reduction: 15.0,
            sensitivity: 3.0,
            from: 0.0,
            to: 0.0,
        },
        NodeKind::Gate {
            threshold: -45.0,
            reduction: 20.0,
            attack: 2.0,
            hold: 200.0,
            release: 150.0,
        },
        NodeKind::Duck {
            threshold: -35.0,
            reduction: 12.0,
            attack: 100.0,
            hold: 500.0,
            release: 800.0,
        },
        NodeKind::DeEsser {
            frequency: 6_000.0,
            threshold: -30.0,
            reduction: 8.0,
        },
        NodeKind::Compressor {
            threshold: -18.0,
            ratio: 4.0,
            attack: 10.0,
            release: 150.0,
            makeup: 0.0,
        },
        NodeKind::Limiter {
            ceiling: -1.0,
            release: 100.0,
            true_peak: true,
        },
        NodeKind::Normalize {
            measure: Measure::Peak,
            peak: -1.0,
            lufs: -16.0,
            ceiling: Some(-1.0),
        },
        NodeKind::Delay {
            time: 0.3,
            feedback: 0.4,
            mix: 0.35,
        },
        NodeKind::Reverb {
            decay: 1.5,
            damping: 0.5,
            mix: 0.25,
        },
        NodeKind::Pitch {
            semitones: 0.0,
            cents: 0.0,
            formants: false,
        },
        NodeKind::Speed { speed: 1.0 },
        NodeKind::Tempo { tempo: 1.0 },
        NodeKind::Reverse,
        NodeKind::Meter,
        NodeKind::Loudness,
        NodeKind::Waveform,
        NodeKind::Spectrum,
        NodeKind::Spectrogram,
        NodeKind::Output,
        NodeKind::VideoOutput,
    ]
}

/// Names, explanations and LUFS of the usual levels.
const LEVEL_PRESETS: [(&str, &str, f32); 3] = [
    ("normalize.podcast", "normalize.podcast_hint", -16.0),
    ("normalize.web", "normalize.web_hint", -14.0),
    ("normalize.tv", "normalize.tv_hint", -23.0),
];
/// The true peak that goes with them.
const PRESET_CEILING: f32 = -1.0;

/// The "add a node" entries, shared by the menu bar and the right-click menu.
pub fn add_node_menu(ui: &mut Ui) -> Option<NodeKind> {
    let mut chosen = None;
    // The list may be higher than a small window.
    let height = (ui.ctx().content_rect().height() - MENU_MARGIN).max(100.0);
    egui::ScrollArea::vertical()
        .max_height(height)
        .show(ui, |ui| {
            for kind in default_kinds() {
                // The first node of each group.
                if matches!(
                    kind,
                    NodeKind::Lfo { .. }
                        | NodeKind::Gain { .. }
                        | NodeKind::Filter { .. }
                        | NodeKind::Meter
                        | NodeKind::Output
                ) {
                    ui.separator();
                }
                if ui.button(name(&kind)).clicked() {
                    chosen = Some(kind);
                    ui.close();
                }
            }
        });
    chosen
}

pub fn name(kind: &NodeKind) -> String {
    match kind {
        NodeKind::File { .. } => t!("node.file"),
        NodeKind::Video { .. } => t!("node.video"),
        NodeKind::Oscillator { .. } => t!("node.oscillator"),
        NodeKind::Noise { .. } => t!("node.noise"),
        NodeKind::Lfo { .. } => t!("node.lfo"),
        NodeKind::Envelope { .. } => t!("node.envelope"),
        NodeKind::Gain { .. } => t!("node.gain"),
        NodeKind::Fade { .. } => t!("node.fade"),
        NodeKind::Trim { .. } => t!("node.trim"),
        NodeKind::Offset { .. } => t!("node.offset"),
        NodeKind::Loop { .. } => t!("node.loop"),
        NodeKind::Pan { .. } => t!("node.pan"),
        NodeKind::Invert { .. } => t!("node.invert"),
        NodeKind::Mixer { .. } => t!("node.mixer"),
        NodeKind::Concat { .. } => t!("node.concat"),
        NodeKind::Splitter => t!("node.splitter"),
        NodeKind::Filter { .. } => t!("node.filter"),
        NodeKind::Equalizer { .. } => t!("node.equalizer"),
        NodeKind::Gate { .. } => t!("node.gate"),
        NodeKind::Duck { .. } => t!("node.duck"),
        NodeKind::DeEsser { .. } => t!("node.de_esser"),
        NodeKind::Compressor { .. } => t!("node.compressor"),
        NodeKind::Limiter { .. } => t!("node.limiter"),
        NodeKind::Normalize { .. } => t!("node.normalize"),
        NodeKind::Denoise { .. } => t!("node.denoise"),
        NodeKind::Delay { .. } => t!("node.delay"),
        NodeKind::Reverb { .. } => t!("node.reverb"),
        NodeKind::Pitch { .. } => t!("node.pitch"),
        NodeKind::Speed { .. } => t!("node.speed"),
        NodeKind::Tempo { .. } => t!("node.tempo"),
        NodeKind::Reverse => t!("node.reverse"),
        NodeKind::Meter => t!("node.meter"),
        NodeKind::Loudness => t!("node.loudness"),
        NodeKind::Waveform => t!("node.waveform"),
        NodeKind::Spectrum => t!("node.spectrum"),
        NodeKind::Spectrogram => t!("node.spectrogram"),
        NodeKind::Output => t!("node.output"),
        NodeKind::VideoOutput => t!("node.video_output"),
    }
    .into_owned()
}

/// The name of the chosen file and the button to choose another one.
fn choose_file(
    ui: &mut Ui,
    id: u32,
    path: &mut String,
    filter: &'static str,
    extensions: &'static [&str],
) -> bool {
    ui.horizontal(|ui| {
        if path.is_empty() {
            ui.label(t!("node.no_file"));
        } else {
            let name = Path::new(path)
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
            ui.label(name).on_hover_text(path.as_str());
        }
        let key = egui::Id::unique(("choose file", id));
        if ui.button(t!("node.browse")).clicked() {
            choose::ask_one(ui.ctx(), key, move || {
                rfd::FileDialog::new()
                    .add_filter(t!(filter), extensions)
                    .add_filter(t!("dialog.all_files"), &["*"])
                    .pick_file()
            });
        }
        if let Some(chosen) = choose::answer_one(ui.ctx(), key)
            && let Some(chosen) = files::text(ui.ctx(), &chosen)
        {
            *path = chosen;
            return true;
        }
        false
    })
    .inner
}

fn loading(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(t!("file.loading"));
    });
}

/// Tells why a file cannot be used. Returns whether to read it again.
fn unreadable(ui: &mut Ui, error: &MediaError) -> bool {
    let text = match error {
        _ if error.is_missing() => t!("file.missing"),
        MediaError::Memory => t!("error.memory"),
        MediaError::TooLong => t!("file.too_long"),
        MediaError::Internal => t!("error.internal"),
        _ if error.is_interrupted() => t!("file.interrupted"),
        _ => t!("file.unreadable"),
    };
    ui.colored_label(ui.visuals().error_fg_color, text)
        .on_hover_text(error.translated());
    // The others would fail again; a missing file is looked for by itself.
    let may_work =
        matches!(error, MediaError::Memory | MediaError::Internal) || error.is_interrupted();
    may_work && ui.button(t!("error.retry")).clicked()
}

/// Warns if some of a file could not be read.
fn damaged(ui: &mut Ui, clip: &Clip) {
    if let Some(damage) = clip.damage {
        let text = format!("⚠ {}", damage_text(damage));
        ui.colored_label(ui.visuals().warn_fg_color, text)
            .on_hover_text(t!("file.damaged_help"));
    }
}

pub fn damage_text(damage: Damage) -> String {
    match damage.seconds {
        Some(seconds) => t!("file.damaged_for", n = duration(seconds)),
        None => t!("file.damaged"),
    }
    .into_owned()
}

/// Fades what follows in `ui` if its node is disabled.
fn dim(ui: &mut Ui, disabled: bool) {
    if disabled {
        ui.multiply_opacity(DISABLED_OPACITY);
    }
}

/// The new duration of a node rendered ahead, once known.
fn rendered_length(ui: &mut Ui, stretches: &mut Stretches, id: u32) {
    if let Some(seconds) = stretches.seconds(id) {
        ui.weak(t!("stretch.duration", n = duration(seconds)));
    }
    rendering_state(ui, stretches, id);
}

/// Whether the result of a node rendered ahead is still on its way, or a way to
/// try again.
fn rendering_state(ui: &mut Ui, stretches: &mut Stretches, id: u32) {
    let failure = match stretches.state(id) {
        Rendering::Ready => return,
        Rendering::Pending => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t!("view.computing"));
            });
            return;
        }
        Rendering::Failed => t!("stretch.failed"),
        Rendering::NoMemory => t!("error.memory"),
    };
    ui.colored_label(ui.visuals().error_fg_color, failure);
    if ui.button(t!("error.retry")).clicked() {
        stretches.retry(id);
        ui.ctx().request_repaint();
    }
}

fn file_body(ui: &mut Ui, id: u32, path: &mut String, library: &mut Library) {
    ui.vertical(|ui| {
        // The node grows to fit its text.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if choose_file(ui, id, path, "dialog.media_files", MEDIA_EXTENSIONS) {
            // Choosing a file again reloads it.
            library.forget(path);
        }
        if path.is_empty() {
            return;
        }
        match library.get(path, false, ui.ctx()) {
            State::Loading => loading(ui),
            State::Ready(clip) => {
                ui.weak(describe(clip));
                damaged(ui, clip);
            }
            State::Failed(error) => {
                if unreadable(ui, error) {
                    library.forget(path);
                    ui.ctx().request_repaint();
                }
            }
        }
    });
}

fn video_body(
    ui: &mut Ui,
    id: u32,
    (path, start, end): (&mut String, &mut f64, &mut Option<f64>),
    clock: Option<Clock>,
    library: &mut Library,
    videos: &mut Videos,
    cut: &mut bool,
) -> Option<f64> {
    ui.vertical(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if choose_file(ui, id, path, "dialog.video_files", VIDEO_EXTENSIONS) {
            // Another video is played whole.
            (*start, *end) = (0.0, None);
            library.forget(path);
            videos.forget(id);
        }
        if path.is_empty() {
            return None;
        }
        match library.get(path, true, ui.ctx()) {
            State::Loading => loading(ui),
            State::Ready(clip) => {
                if let Some(info) = &clip.video {
                    ui.weak(describe_video(info));
                    damaged(ui, clip);
                    *cut = ui.button(t!("video.cut")).clicked();
                    return videos.show(ui, id, path, info, (start, end), clock);
                }
            }
            State::Failed(error) => {
                if unreadable(ui, error) {
                    library.forget(path);
                    ui.ctx().request_repaint();
                }
            }
        }
        None
    })
    .inner
}

/// `1280×720 · 25 fps · 1:05.2`, and whether it is silent.
fn describe_video(info: &VideoInfo) -> String {
    let mut text = format!("{}×{}", info.width, info.height);
    if info.frame_rate > 0.0 {
        let rate = (info.frame_rate * 100.0).round() / 100.0;
        text += &format!(" · {}", t!("video.frame_rate", n = rate));
    }
    text += &format!(" · {}", duration(info.duration));
    if !info.has_audio {
        text += &format!(" · {}", t!("video.silent"));
    }
    text
}

/// Duration, then what the file contains: `1:05.2 · 44.1 kHz · stereo · flac`.
fn describe(clip: &Clip) -> String {
    let channels = match clip.source.channels {
        1 => t!("file.mono").into_owned(),
        2 => t!("file.stereo").into_owned(),
        n => t!("file.channels", n = n).into_owned(),
    };
    format!(
        "{} · {} kHz · {channels} · {}",
        duration(clip.audio.seconds()),
        f64::from(clip.source.sample_rate) / 1000.0,
        clip.source.codec
    )
}

/// Labelled durations, in seconds.
fn times(ui: &mut Ui, most: f64, fields: [(&str, &mut f64); 2]) {
    ui.vertical(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for (label, value) in fields {
            ui.horizontal(|ui| {
                ui.label(t!(label));
                ui.add(
                    egui::DragValue::new(value)
                        .range(0.0..=most)
                        .speed(0.05)
                        .max_decimals(3)
                        .suffix(" s"),
                );
            });
        }
    });
}

/// Where a node finds only the noise: the part chosen in the transport bar, or
/// times typed.
fn print_form(ui: &mut Ui, playback: &Playback, id: u32, from: &mut f64, to: &mut f64) {
    // The time of the node may not be that of what is heard.
    let offset = playback.heard(id).filter(|_| playback.timed(id));
    let part = playback.region().zip(offset).map(|((start, end), offset)| {
        let rate = f64::from(DEFAULT_SAMPLE_RATE);
        let time = |frame: u64| ((frame as i64 + offset).max(0) as f64 / rate * 1e3).round() / 1e3;
        (time(start), time(end))
    });
    let part = part.filter(|(start, end)| start < end);
    let take = ui.add_enabled(part.is_some(), egui::Button::new(t!("denoise.take")));
    let take = take
        .on_hover_text(t!("denoise.take_hint"))
        .on_disabled_hover_text(t!("denoise.take_hint"));
    if let Some(part) = part
        && take.clicked()
    {
        (*from, *to) = part;
    }
    times(ui, MAX_TIME, [("denoise.from", from), ("denoise.to", to)]);
}

/// Labelled settings, one per line.
fn settings(ui: &mut Ui, id: u32, rows: impl FnOnce(&mut Ui)) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    egui::Grid::new(("settings", id))
        .num_columns(2)
        .show(ui, rows);
}

fn row(ui: &mut Ui, label: &str, widget: impl egui::Widget) {
    ui.label(t!(label));
    ui.add(widget);
    ui.end_row();
}

fn gain_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, -24.0..=24.0).suffix(" dB")
}

fn hertz_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, 20.0..=20_000.0)
        .logarithmic(true)
        .max_decimals(0)
        .suffix(" Hz")
}

fn milliseconds_slider(value: &mut f32, longest: f32) -> egui::Slider<'_> {
    egui::Slider::new(value, 0.1..=longest)
        .logarithmic(true)
        .max_decimals(1)
        .suffix(" ms")
}

/// A fraction shown as a percentage.
fn percent_slider(value: &mut f32, highest: f32) -> egui::Slider<'_> {
    egui::Slider::new(value, 0.0..=highest)
        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
        .custom_parser(|text| {
            let number: f64 = text.trim().trim_end_matches('%').trim().parse().ok()?;
            Some(number / 100.0)
        })
}

/// A factor shown as a percentage, with as much room for slower as for faster.
fn speed_slider(value: &mut f32, slowest: f32, fastest: f32) -> egui::Slider<'_> {
    egui::Slider::new(value, slowest..=fastest)
        .logarithmic(true)
        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
        .custom_parser(|text| {
            let number: f64 = text.trim().trim_end_matches('%').trim().parse().ok()?;
            Some(number / 100.0)
        })
}

fn filter_body(ui: &mut Ui, mode: &mut FilterMode, frequency: &mut f32, q: &mut f32) {
    ui.vertical(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.horizontal(|ui| {
            for (value, label) in [
                (FilterMode::LowPass, "filter.low_pass"),
                (FilterMode::HighPass, "filter.high_pass"),
                (FilterMode::BandPass, "filter.band_pass"),
                (FilterMode::Notch, "filter.notch"),
            ] {
                ui.selectable_value(mode, value, t!(label));
            }
        });
        ui.horizontal(|ui| {
            ui.label(t!("filter.frequency"));
            ui.add(hertz_slider(frequency));
        });
        ui.horizontal(|ui| {
            ui.label(t!("filter.q"));
            ui.add(egui::Slider::new(q, 0.1..=20.0).logarithmic(true));
        });
    });
}

/// Buttons to add or remove inputs.
fn input_count(ui: &mut Ui, inputs: &mut usize) {
    ui.horizontal(|ui| {
        let fewer = ui.add_enabled(*inputs > 2, egui::Button::new("−"));
        if fewer.on_hover_text(t!("node.remove_input")).clicked() {
            *inputs -= 1;
        }
        let more = ui.add_enabled(*inputs < MAX_INPUTS, egui::Button::new("+"));
        if more.on_hover_text(t!("node.add_input")).clicked() {
            *inputs += 1;
        }
    });
}

/// How long two sounds that follow each other are heard together.
fn crossfade_form(ui: &mut Ui, crossfade: &mut f64, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(t!("node.crossfade"));
        let value = egui::DragValue::new(crossfade)
            .range(0.0..=MAX_CROSSFADE)
            .speed(0.01)
            .max_decimals(3)
            .suffix(" s");
        ui.add(value).on_hover_text(t!(hint));
    });
}

/// How a pan position is written: centre, or how far to one side.
fn balance(pan: f64) -> String {
    let percent = (pan.abs() * 100.0).round();
    if percent == 0.0 {
        t!("pan.center").into_owned()
    } else if pan < 0.0 {
        t!("pan.left", n = percent).into_owned()
    } else {
        t!("pan.right", n = percent).into_owned()
    }
}

/// Sound pins are green circles, control pins orange squares.
fn pin(kind: PortKind, colors: Colors) -> Pin {
    Pin::Usual(match kind {
        PortKind::Audio => PinInfo::circle().with_fill(colors.audio_pin),
        PortKind::Control => PinInfo::square().with_fill(colors.control_pin),
        PortKind::Video => PinInfo::triangle().with_fill(colors.video_pin),
    })
}

/// What a control input acts on.
fn control_label(kind: &NodeKind, port: usize) -> &'static str {
    match kind {
        NodeKind::Gain { .. } => "pin.volume",
        NodeKind::Pan { .. } => "pin.pan",
        NodeKind::Filter { .. } => "pin.frequency",
        _ if port == 0 => "pin.pitch",
        _ => "pin.volume",
    }
}

fn wave_buttons(ui: &mut Ui, wave: &mut Waveshape) {
    ui.horizontal(|ui| {
        for (value, label) in [
            (Waveshape::Sine, "wave.sine"),
            (Waveshape::Square, "wave.square"),
            (Waveshape::Saw, "wave.saw"),
            (Waveshape::Triangle, "wave.triangle"),
        ] {
            ui.selectable_value(wave, value, t!(label));
        }
    });
}

fn level_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, -60.0..=0.0).suffix(" dB")
}

fn duration_value(value: &mut f64) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0.0..=MAX_DURATION)
        .speed(0.1)
        .max_decimals(3)
        .suffix(" s")
}

fn seconds_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, 0.0..=60.0)
        .logarithmic(true)
        .max_decimals(3)
        .suffix(" s")
}

fn octave_slider(value: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(value, -MAX_OCTAVES..=MAX_OCTAVES).max_decimals(2)
}

/// Offered first in the file dialog; FFmpeg reads many more.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "wav", "flac", "mp3", "ogg", "oga", "opus", "m4a", "m4b", "aac", "aiff", "aif", "wma", "wv",
    "ape", "ac3", "mka", "mp2", "caf", "amr", "au", "w64", "mp4", "mkv", "webm", "mov", "avi",
];

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "mpg", "mpeg", "ts", "wmv", "flv", "ogv",
];

pub const CUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::X);
pub const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
pub const PASTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::V);
pub const DUPLICATE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
pub const REMOVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Delete);

/// How the editor looks at this zoom. The selected nodes get a thick frame, as
/// wide on screen in a view from afar.
pub fn editor_style(style: &Style, zoom: f32) -> SnarlStyle {
    let accent = style.visuals.hyperlink_color;
    let width = SELECTION_WIDTH / zoom.clamp(0.1, 1.0);
    let fill = accent.gamma_multiply(0.2);
    SnarlStyle {
        select_style: Some(SelectionStyle {
            // The frame does not touch the node.
            margin: Margin::same((width * 1.7) as i8),
            rounding: CornerRadius::same(8),
            fill,
            stroke: Stroke::new(width, accent),
        }),
        select_stoke: Some(Stroke::new(width / 2.0, accent)),
        select_fill: Some(fill),
        ..SnarlStyle::new()
    }
}

/// What can be done with nodes. Returns what was chosen.
pub fn edit_menu(ui: &mut Ui, enabled: bool) -> Option<Edit> {
    let mut chosen = None;
    for (edit, text, shortcut) in [
        (Edit::Cut, t!("menu.cut"), &CUT),
        (Edit::Copy, t!("menu.copy"), &COPY),
        (Edit::Duplicate, t!("menu.duplicate"), &DUPLICATE),
        (Edit::Remove, t!("menu.remove"), &REMOVE),
    ] {
        let shortcut = ui.ctx().format_shortcut(shortcut);
        let button = egui::Button::new(text).shortcut_text(shortcut);
        if ui.add_enabled(enabled, button).clicked() {
            chosen = Some(edit);
            ui.close();
        }
    }
    chosen
}

pub struct Viewer<'a> {
    pub library: &'a mut Library,
    pub views: &'a mut Views,
    pub videos: &'a mut Videos,
    pub playback: &'a Playback,
    pub stretches: &'a mut Stretches,
    pub colors: Colors,
    /// Position chosen by clicking in a view.
    pub seek: Option<u64>,
    /// From the graph to the screen.
    pub to_global: TSTransform,
    /// Where the nodes were drawn, in the graph, those on top last.
    pub node_rects: Vec<(NodeId, Rect)>,
    /// The video to cut in the large window.
    pub cut: Option<NodeId>,
    /// Help page asked for by a node.
    pub help: Option<&'static str>,
    /// The user asked to tidy up the nodes.
    pub tidy: bool,
    /// What to do with a node, asked in its menu.
    pub edit: Option<(Edit, NodeId)>,
    /// Where to paste, asked in the menu of the editor.
    pub paste: Option<Pos2>,
    /// Where the view goes, if it has to move.
    pub look_at: Option<TSTransform>,
    /// The wire under the pointer, if it carries sound, and whether it was
    /// double-clicked.
    pub wire: Option<(Wire, bool)>,
    /// Where the pointer is, in the graph.
    pub pointer: Option<Pos2>,
}

impl SnarlViewer<EditorNode> for Viewer<'_> {
    fn title(&mut self, node: &EditorNode) -> String {
        name(&node.kind)
    }

    fn current_transform(&mut self, to_global: &mut TSTransform, _: &mut Snarl<EditorNode>) {
        if let Some(view) = self.look_at.take() {
            *to_global = view;
        }
        self.to_global = *to_global;
    }

    fn node_frame(
        &mut self,
        default: Frame,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        snarl: &Snarl<EditorNode>,
    ) -> Frame {
        if is_splitter(snarl, node) {
            splitter::FRAME
        } else {
            default
        }
    }

    fn header_frame(
        &mut self,
        default: Frame,
        node: NodeId,
        inputs: &[InPin],
        outputs: &[OutPin],
        snarl: &Snarl<EditorNode>,
    ) -> Frame {
        self.node_frame(default, node, inputs, outputs, snarl)
    }

    fn has_node_style(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        snarl: &Snarl<EditorNode>,
    ) -> bool {
        is_splitter(snarl, node)
    }

    fn apply_node_style(
        &mut self,
        style: &mut Style,
        _: NodeId,
        _: &[InPin],
        _: &[OutPin],
        _: &Snarl<EditorNode>,
    ) {
        splitter::apply_style(style);
    }

    fn has_on_hover_popup(&mut self, node: &EditorNode) -> bool {
        node.kind == NodeKind::Splitter
    }

    fn show_on_hover_popup(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) {
        ui.label(name(&snarl[node].kind));
    }

    fn final_node_rect(
        &mut self,
        node: NodeId,
        rect: Rect,
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) {
        // The same for every node.
        if self.node_rects.is_empty() {
            self.wire = splitter::wire_under_pointer(ui, snarl);
            splitter::forget_pulled(ui.ctx());
            let pointer = ui.input(|input| input.pointer.latest_pos());
            self.pointer = pointer.map(|position| self.to_global.inverse() * position);
        }
        if is_splitter(snarl, node) {
            splitter::ring(ui, rect);
        }
        self.node_rects.push((node, rect));
    }

    fn show_header(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) {
        if is_splitter(snarl, node) {
            splitter::header(ui);
            return;
        }
        let EditorNode { kind, disabled } = &mut snarl[node];
        ui.horizontal(|ui| {
            ui.scope(|ui| {
                dim(ui, *disabled);
                ui.label(name(kind));
            });
            if ui
                .small_button("?")
                .on_hover_text(t!("help.node"))
                .clicked()
            {
                self.help = Some(help::page(kind));
            }
            ui.checkbox(disabled, t!("node.disabled"))
                .on_hover_text(t!("node.disabled_hint"));
        });
    }

    fn inputs(&mut self, node: &EditorNode) -> usize {
        node.kind.inputs()
    }

    fn show_input(
        &mut self,
        pin_id: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) -> impl SnarlPin + 'static {
        if is_splitter(snarl, pin_id.id.node) {
            splitter::watch_pin(ui, Pulled::FromInput);
            let pulled = splitter::pulled(ui.ctx());
            return Pin::half(
                snarl,
                pin_id.id.node,
                Pulled::FromInput,
                pulled,
                self.colors,
            );
        }
        let EditorNode {
            kind: node,
            disabled,
        } = &snarl[pin_id.id.node];
        dim(ui, *disabled);
        let port = pin_id.id.input;
        let kind = node.input_kind(port);
        match kind {
            PortKind::Control => ui.label(t!(control_label(node, port))),
            PortKind::Video => ui.label(t!("pin.video")),
            PortKind::Audio if *node == NodeKind::VideoOutput => ui.label(t!("pin.audio")),
            PortKind::Audio if matches!(node, NodeKind::Concat { .. } | NodeKind::Mixer { .. }) => {
                ui.label(t!("pin.input_n", n = port + 1))
            }
            PortKind::Audio if matches!(node, NodeKind::Duck { .. }) => ui.label(if port == 0 {
                t!("pin.music")
            } else {
                t!("pin.voice")
            }),
            PortKind::Audio => ui.label(t!("pin.input")),
        };
        splitter::watch_pin(ui, Pulled::FromInput);
        pin(kind, self.colors)
    }

    fn outputs(&mut self, node: &EditorNode) -> usize {
        node.kind.outputs()
    }

    fn show_output(
        &mut self,
        pin_id: &OutPin,
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) -> impl SnarlPin + 'static {
        if is_splitter(snarl, pin_id.id.node) {
            splitter::watch_pin(ui, Pulled::FromOutput);
            let pulled = splitter::pulled(ui.ctx());
            return Pin::half(
                snarl,
                pin_id.id.node,
                Pulled::FromOutput,
                pulled,
                self.colors,
            );
        }
        let EditorNode {
            kind: node,
            disabled,
        } = &snarl[pin_id.id.node];
        dim(ui, *disabled);
        let kind = node.output_kind(pin_id.id.output);
        ui.label(match (node, kind) {
            (NodeKind::Video { .. }, PortKind::Video) => t!("pin.video"),
            (NodeKind::Video { .. }, _) => t!("pin.audio"),
            _ => t!("pin.output"),
        });
        splitter::watch_pin(ui, Pulled::FromOutput);
        pin(kind, self.colors)
    }

    fn has_body(&mut self, node: &EditorNode) -> bool {
        !matches!(
            node.kind,
            NodeKind::Output | NodeKind::VideoOutput | NodeKind::Splitter
        )
    }

    fn show_body(
        &mut self,
        node: NodeId,
        inputs: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) {
        // Settings of a control only show when something is wired to it.
        let wired = |port: usize| inputs.get(port).is_some_and(|i| !i.remotes.is_empty());
        let before = snarl[node].kind.inputs();
        let id = u32::try_from(node.0).expect("node id fits in u32");
        let disabled = snarl[node].disabled;
        dim(ui, disabled);
        match &mut snarl[node].kind {
            NodeKind::File { path } => file_body(ui, id, path, self.library),
            NodeKind::Video { path, start, end } => {
                let rate = f64::from(DEFAULT_SAMPLE_RATE);
                let offset = self.playback.heard(id);
                let clock = offset.map(|offset| Clock {
                    time: (self.playback.position() as i64 + offset) as f64 / rate,
                });
                let part = (path, start, end);
                let mut cut = false;
                let chosen = video_body(ui, id, part, clock, self.library, self.videos, &mut cut);
                if cut {
                    self.cut = Some(node);
                }
                if let (Some(time), Some(offset)) = (chosen, offset) {
                    let position = (time * rate).round() as i64 - offset;
                    self.seek = Some(u64::try_from(position).unwrap_or(0));
                }
            }
            NodeKind::Oscillator {
                wave,
                frequency,
                level,
                duration,
                pitch,
                depth,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    wave_buttons(ui, wave);
                    egui::Grid::new(("settings", id)).show(ui, |ui| {
                        row(ui, "filter.frequency", hertz_slider(frequency));
                        row(ui, "synth.level", level_slider(level));
                        row(ui, "synth.duration", duration_value(duration));
                        if wired(0) {
                            row(ui, "synth.pitch", octave_slider(pitch));
                        }
                        if wired(1) {
                            row(ui, "control.depth", percent_slider(depth, 1.0));
                        }
                    });
                });
            }
            NodeKind::Noise {
                color,
                level,
                duration,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.horizontal(|ui| {
                        ui.selectable_value(color, NoiseColor::White, t!("noise.white"));
                        ui.selectable_value(color, NoiseColor::Pink, t!("noise.pink"));
                    });
                    egui::Grid::new(("settings", id)).show(ui, |ui| {
                        row(ui, "synth.level", level_slider(level));
                        row(ui, "synth.duration", duration_value(duration));
                    });
                });
            }
            NodeKind::Lfo { wave, rate } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    wave_buttons(ui, wave);
                    ui.horizontal(|ui| {
                        ui.label(t!("lfo.rate"));
                        ui.add(
                            egui::Slider::new(rate, 0.01..=100.0)
                                .logarithmic(true)
                                .max_decimals(2)
                                .suffix(" Hz"),
                        );
                    });
                });
            }
            NodeKind::Envelope {
                attack,
                decay,
                sustain,
                hold,
                release,
            } => settings(ui, id, |ui| {
                row(ui, "compressor.attack", seconds_slider(attack));
                row(ui, "envelope.decay", seconds_slider(decay));
                row(ui, "envelope.sustain", percent_slider(sustain, 1.0));
                row(ui, "envelope.hold", seconds_slider(hold));
                row(ui, "compressor.release", seconds_slider(release));
            }),
            NodeKind::Gain { db, depth } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.add(egui::Slider::new(db, -60.0..=24.0).suffix(" dB"));
                    if wired(1) {
                        ui.horizontal(|ui| {
                            ui.label(t!("control.depth"));
                            ui.add(percent_slider(depth, 1.0));
                        });
                    }
                });
            }
            NodeKind::Fade { fade_in, fade_out } => {
                times(ui, MAX_TIME, [("fade.in", fade_in), ("fade.out", fade_out)]);
            }
            NodeKind::Trim { head, tail } => {
                times(ui, MAX_TIME, [("trim.head", head), ("trim.tail", tail)]);
            }
            NodeKind::Offset { before, after } => {
                times(
                    ui,
                    MAX_OFFSET,
                    [("offset.before", before), ("offset.after", after)],
                );
            }
            NodeKind::Pan { pan, depth } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.add(egui::Slider::new(pan, -1.0..=1.0).custom_formatter(|v, _| balance(v)));
                    if wired(1) {
                        ui.horizontal(|ui| {
                            ui.label(t!("control.depth"));
                            ui.add(percent_slider(depth, 1.0));
                        });
                    }
                });
            }
            NodeKind::Invert { left, right } => {
                ui.horizontal(|ui| {
                    ui.checkbox(left, t!("invert.left"));
                    ui.checkbox(right, t!("invert.right"));
                });
            }
            NodeKind::Mixer { inputs } => input_count(ui, inputs),
            NodeKind::Concat { inputs, crossfade } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    input_count(ui, inputs);
                    crossfade_form(ui, crossfade, "concat.crossfade_hint");
                });
            }
            NodeKind::Filter {
                mode,
                frequency,
                q,
                octaves,
            } => {
                ui.vertical(|ui| {
                    filter_body(ui, mode, frequency, q);
                    if wired(1) {
                        ui.horizontal(|ui| {
                            ui.label(t!("filter.octaves"));
                            ui.add(octave_slider(octaves));
                        });
                    }
                });
            }
            NodeKind::Equalizer {
                low,
                mid,
                mid_frequency,
                high,
            } => settings(ui, id, |ui| {
                row(ui, "eq.low", gain_slider(low));
                row(ui, "eq.mid", gain_slider(mid));
                row(ui, "eq.mid_frequency", hertz_slider(mid_frequency));
                row(ui, "eq.high", gain_slider(high));
            }),
            NodeKind::Denoise {
                mode,
                strength,
                reduction,
                sensitivity,
                from,
                to,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.horizontal(|ui| {
                        let modes = [
                            (DenoiseMode::Voice, "denoise.voice"),
                            (DenoiseMode::Print, "denoise.print"),
                        ];
                        for (choice, label) in modes {
                            ui.selectable_value(mode, choice, t!(label))
                                .on_hover_text(t!(format!("{label}_hint")));
                        }
                    });
                    match mode {
                        DenoiseMode::Voice => {
                            ui.horizontal(|ui| {
                                ui.label(t!("denoise.strength"));
                                ui.add(percent_slider(strength, 1.0));
                            });
                        }
                        DenoiseMode::Print => {
                            settings(ui, id, |ui| {
                                let decibels = |value, most| {
                                    egui::Slider::new(value, 0.0..=most)
                                        .max_decimals(1)
                                        .suffix(" dB")
                                };
                                row(ui, "gate.reduction", decibels(reduction, 40.0));
                                row(ui, "denoise.sensitivity", decibels(sensitivity, 12.0));
                            });
                            print_form(ui, self.playback, id, from, to);
                            let print = Print {
                                from: *from,
                                to: *to,
                                reduction: *reduction,
                                sensitivity: *sensitivity,
                            };
                            // As long as what comes in.
                            let length = self.stretches.seconds(id);
                            if length.is_some_and(|s| !print.fits(s, DEFAULT_SAMPLE_RATE)) {
                                ui.label(t!("denoise.no_print"));
                            }
                        }
                    }
                    if !disabled {
                        rendering_state(ui, self.stretches, id);
                    }
                });
            }
            NodeKind::Normalize {
                measure,
                peak,
                lufs,
                ceiling,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.horizontal(|ui| {
                        for (label, hint, level) in LEVEL_PRESETS {
                            let chosen = *measure == Measure::Loudness
                                && *lufs == level
                                && *ceiling == Some(PRESET_CEILING);
                            let button = ui.selectable_label(chosen, t!(label));
                            if button.on_hover_text(t!(hint)).clicked() {
                                *measure = Measure::Loudness;
                                *lufs = level;
                                *ceiling = Some(PRESET_CEILING);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.selectable_value(measure, Measure::Peak, t!("normalize.peak"));
                        ui.selectable_value(measure, Measure::Loudness, t!("normalize.loudness"));
                    });
                    let slider = match measure {
                        Measure::Peak => egui::Slider::new(peak, -24.0..=0.0).suffix(" dB"),
                        Measure::Loudness => egui::Slider::new(lufs, -40.0..=-5.0).suffix(" LUFS"),
                    };
                    ui.add(slider.max_decimals(1));
                    if *measure == Measure::Loudness {
                        ui.horizontal(|ui| {
                            let mut held = ceiling.is_some();
                            let hold = ui.checkbox(&mut held, t!("normalize.hold"));
                            if hold.on_hover_text(t!("normalize.hold_hint")).changed() {
                                *ceiling = held.then_some(PRESET_CEILING);
                            }
                            if let Some(ceiling) = ceiling {
                                let value = egui::DragValue::new(ceiling)
                                    .range(-24.0..=0.0)
                                    .speed(0.1)
                                    .max_decimals(1)
                                    .suffix(" dBTP");
                                ui.add(value);
                            }
                        });
                    }
                    if disabled {
                        return;
                    }
                    if let Some(applied) = self.stretches.normalization(id) {
                        let gain = format!("{:+.1}", analysis::decibels(applied.gain));
                        ui.weak(t!("normalize.gain", n = gain));
                        if applied.reduction > 0.0 {
                            let held = format!("{:.1}", applied.reduction);
                            ui.weak(t!("normalize.held", n = held));
                        }
                        if applied.limited {
                            let hint = if ceiling.is_some() {
                                t!("normalize.crushed_hint")
                            } else {
                                t!("normalize.limited_hint")
                            };
                            ui.colored_label(ui.visuals().warn_fg_color, t!("normalize.limited"))
                                .on_hover_text(hint);
                        }
                    }
                    rendering_state(ui, self.stretches, id);
                });
            }
            NodeKind::Limiter {
                ceiling,
                release,
                true_peak,
            } => settings(ui, id, |ui| {
                let slider = egui::Slider::new(ceiling, -24.0..=0.0)
                    .max_decimals(1)
                    .suffix(" dB");
                row(ui, "limiter.ceiling", slider);
                let slider = egui::Slider::new(release, 1.0..=1_000.0)
                    .logarithmic(true)
                    .max_decimals(1)
                    .suffix(" ms");
                row(ui, "compressor.release", slider);
                ui.label(t!("loudness.true_peak"));
                ui.checkbox(true_peak, "")
                    .on_hover_text(t!("limiter.true_peak_hint"));
                ui.end_row();
            }),
            NodeKind::Gate {
                threshold,
                reduction,
                attack,
                hold,
                release,
            }
            | NodeKind::Duck {
                threshold,
                reduction,
                attack,
                hold,
                release,
            } => settings(ui, id, |ui| {
                let slider = egui::Slider::new(threshold, -80.0..=0.0).suffix(" dB");
                row(ui, "compressor.threshold", slider);
                let slider = egui::Slider::new(reduction, 0.0..=80.0).suffix(" dB");
                row(ui, "gate.reduction", slider);
                row(ui, "compressor.attack", milliseconds_slider(attack, 200.0));
                let slider = egui::Slider::new(hold, 10.0..=2_000.0)
                    .logarithmic(true)
                    .max_decimals(1)
                    .suffix(" ms");
                row(ui, "gate.hold", slider);
                row(
                    ui,
                    "compressor.release",
                    milliseconds_slider(release, 2_000.0),
                );
            }),
            NodeKind::DeEsser {
                frequency,
                threshold,
                reduction,
            } => settings(ui, id, |ui| {
                let slider = egui::Slider::new(frequency, 2_000.0..=12_000.0)
                    .logarithmic(true)
                    .max_decimals(0)
                    .suffix(" Hz");
                row(ui, "filter.frequency", slider);
                let slider = egui::Slider::new(threshold, -80.0..=0.0).suffix(" dB");
                row(ui, "compressor.threshold", slider);
                let slider = egui::Slider::new(reduction, 0.0..=24.0).suffix(" dB");
                row(ui, "gate.reduction", slider);
            }),
            NodeKind::Compressor {
                threshold,
                ratio,
                attack,
                release,
                makeup,
            } => settings(ui, id, |ui| {
                let decibels = egui::Slider::new(threshold, -60.0..=0.0).suffix(" dB");
                row(ui, "compressor.threshold", decibels);
                let slider = egui::Slider::new(ratio, 1.0..=20.0).suffix(" : 1");
                row(ui, "compressor.ratio", slider);
                row(ui, "compressor.attack", milliseconds_slider(attack, 200.0));
                row(
                    ui,
                    "compressor.release",
                    milliseconds_slider(release, 2_000.0),
                );
                let slider = egui::Slider::new(makeup, 0.0..=36.0).suffix(" dB");
                row(ui, "compressor.makeup", slider);
            }),
            NodeKind::Pitch {
                semitones,
                cents,
                formants,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    egui::Grid::new(("settings", id)).show(ui, |ui| {
                        let slider = egui::Slider::new(semitones, -24.0..=24.0).integer();
                        row(ui, "pitch.semitones", slider);
                        let slider = egui::Slider::new(cents, -100.0..=100.0).integer();
                        row(ui, "pitch.cents", slider);
                    });
                    ui.checkbox(formants, t!("pitch.formants"));
                    if !disabled {
                        rendering_state(ui, self.stretches, id);
                    }
                });
            }
            NodeKind::Speed { speed } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.add(speed_slider(speed, 0.25, 4.0));
                    let semitones = 12.0 * speed.log2();
                    ui.weak(t!("speed.semitones", n = format!("{semitones:+.1}")));
                    if !disabled {
                        rendered_length(ui, self.stretches, id);
                    }
                });
            }
            NodeKind::Loop {
                length,
                times,
                seconds,
                crossfade,
            } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.horizontal(|ui| {
                        ui.selectable_value(length, LoopLength::Times, t!("loop.times"));
                        ui.selectable_value(length, LoopLength::Seconds, t!("loop.seconds"));
                    });
                    match length {
                        LoopLength::Times => {
                            let value = egui::DragValue::new(times).range(1..=MAX_LOOPS);
                            ui.add(value.speed(0.1).prefix("× "));
                        }
                        LoopLength::Seconds => {
                            let value = egui::DragValue::new(seconds).range(0.0..=MAX_LOOP);
                            ui.add(value.speed(0.1).max_decimals(3).suffix(" s"));
                        }
                    }
                    crossfade_form(ui, crossfade, "loop.crossfade_hint");
                    if disabled {
                        return;
                    }
                    // What was computed is what is repeated.
                    if let Some(once) = self.stretches.seconds(id) {
                        let whole = match length {
                            _ if once == 0.0 => 0.0,
                            LoopLength::Times => {
                                let shared = crossfade.min(once / 2.0);
                                (once - shared) * f64::from(*times) + shared
                            }
                            LoopLength::Seconds => *seconds,
                        };
                        ui.weak(t!("stretch.duration", n = duration(whole)));
                    }
                    rendering_state(ui, self.stretches, id);
                });
            }
            NodeKind::Reverse => {
                if !disabled {
                    rendering_state(ui, self.stretches, id);
                }
            }
            NodeKind::Tempo { tempo } => {
                ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.add(speed_slider(tempo, 0.5, 2.0));
                    if !disabled {
                        rendered_length(ui, self.stretches, id);
                    }
                });
            }
            NodeKind::Delay {
                time,
                feedback,
                mix,
            } => settings(ui, id, |ui| {
                let slider = egui::Slider::new(time, 0.001..=MAX_DELAY)
                    .logarithmic(true)
                    .suffix(" s");
                row(ui, "delay.time", slider);
                row(ui, "delay.feedback", percent_slider(feedback, MAX_FEEDBACK));
                row(ui, "effect.mix", percent_slider(mix, 1.0));
            }),
            NodeKind::Reverb {
                decay,
                damping,
                mix,
            } => settings(ui, id, |ui| {
                let slider = egui::Slider::new(decay, 0.1..=MAX_DECAY)
                    .logarithmic(true)
                    .suffix(" s");
                row(ui, "reverb.decay", slider);
                row(ui, "reverb.damping", percent_slider(damping, 1.0));
                row(ui, "effect.mix", percent_slider(mix, 1.0));
            }),
            // Nothing is computed for it.
            kind if disabled && is_view(kind) => show_disabled(ui, kind, self.colors),
            kind @ (NodeKind::Meter
            | NodeKind::Loudness
            | NodeKind::Waveform
            | NodeKind::Spectrum
            | NodeKind::Spectrogram) => {
                let offset = self.playback.offset(id);
                // No position where the time is not that of what is heard.
                let timed = self.playback.timed(id);
                let time = if timed {
                    self.playback.position() as i64 + offset
                } else {
                    -1
                };
                if let Some(chosen) = self.views.show(ui, id, kind, time, self.colors)
                    && timed
                {
                    self.seek = Some(u64::try_from(chosen - offset).unwrap_or(0));
                }
            }
            NodeKind::Output | NodeKind::VideoOutput | NodeKind::Splitter => {}
        }
        // Unplug the wires of removed inputs.
        for input in snarl[node].kind.inputs()..before {
            snarl.drop_inputs(InPinId { node, input });
        }
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<EditorNode>) {
        let carried = snarl[from.id.node].kind.output_kind(from.id.output);
        if carried != snarl[to.id.node].kind.input_kind(to.id.input) {
            return;
        }
        let wires = snarl.wires().map(|(from, to)| (from.node, to.node));
        if creates_cycle(wires, from.id.node, to.id.node) {
            return;
        }
        // One wire per input: the new one replaces the old one.
        snarl.drop_inputs(to.id);
        snarl.connect(from.id, to.id);
    }

    /// Not a menu: a wire that carries sound ends with a splitter.
    fn has_dropped_wire_menu(&mut self, pins: AnyPins, snarl: &mut Snarl<EditorNode>) -> bool {
        if let Some(pointer) = self.pointer {
            splitter::end_wire(snarl, &pins, pointer);
        }
        false
    }

    fn has_graph_menu(&mut self, _: Pos2, _: &mut Snarl<EditorNode>) -> bool {
        true
    }

    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut Ui, snarl: &mut Snarl<EditorNode>) {
        let paste = egui::Button::new(t!("menu.paste"));
        if ui
            .add(paste.shortcut_text(ui.ctx().format_shortcut(&PASTE)))
            .clicked()
        {
            self.paste = Some(pos);
            ui.close();
        }
        let tidy = egui::Button::new(t!("menu.tidy")).shortcut_text("r");
        if ui
            .add_enabled(snarl.nodes().next().is_some(), tidy)
            .clicked()
        {
            self.tidy = true;
            ui.close();
        }
        ui.separator();
        ui.label(t!("menu.add"));
        ui.separator();
        if let Some(kind) = add_node_menu(ui) {
            snarl.insert_node(pos, kind.into());
        }
    }

    fn has_node_menu(&mut self, _: &EditorNode) -> bool {
        true
    }

    fn show_node_menu(
        &mut self,
        node: NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<EditorNode>,
    ) {
        if ui.button(t!("help.node")).clicked() {
            self.help = Some(help::page(&snarl[node].kind));
            ui.close();
        }
        // Without a splitter, the sound would pass all the same: nothing to
        // disable.
        if !is_splitter(snarl, node) {
            let disabled = &mut snarl[node].disabled;
            let toggle = if *disabled {
                t!("menu.enable_node")
            } else {
                t!("menu.disable_node")
            };
            if ui.button(toggle).clicked() {
                *disabled = !*disabled;
                ui.close();
            }
        }
        ui.separator();
        if let Some(edit) = edit_menu(ui, true) {
            self.edit = Some((edit, node));
        }
    }
}
