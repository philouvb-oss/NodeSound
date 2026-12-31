//! Audio decoding and encoding through FFmpeg.

mod batch;
mod cover;
mod denoise;
mod export;
mod memory;
mod source;
mod stretch;
mod timeline;
mod video;
mod video_export;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

pub use batch::{Batch, Outcome, replaceable, run_batch};
pub use cover::{Cover, CoverFault, Square, cover_from_video, cover_preview};
pub use export::{Format, Report, Settings, export};
/// What FFmpeg itself refuses.
pub use ffmpeg_next::Error as FfmpegError;
pub use memory::whole;
pub use source::Damage;
pub use stretch::{Rendered, prepare, render_ahead};
pub use video::{Picture, Reader, VideoInfo};
pub use video_export::{Quality, VideoFormat, VideoJob, VideoSettings, export_video};

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout, Dictionary, codec, format,
    format::sample::{Sample, Type},
    frame, media,
    software::resampling,
};
use ns_core::{AudioBuffer, Graph, NodeKind, Plan, Stop};
use source::Source;
use timeline::{Step, Timeline};

/// The longest sound held in memory: 4 GiB, or three hours in stereo at 48 kHz.
pub const MAX_SAMPLES: usize = 1 << 30;

const PLANAR_F32: Sample = Sample::F32(Type::Planar);

/// A decoded file.
#[derive(Debug)]
pub struct Clip {
    /// Shared with the playback engine.
    pub audio: Arc<AudioBuffer>,
    pub source: SourceInfo,
    /// Set when loaded as a video.
    pub video: Option<VideoInfo>,
    /// Set if some of the file could not be read.
    pub damage: Option<Damage>,
}

/// What the file contained, before conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("{0}")]
    Ffmpeg(#[from] ffmpeg::Error),
    #[error("the path is not valid UTF-8")]
    Path,
    #[error("no audio track")]
    NoAudio,
    #[error("no video track")]
    NoVideo,
    #[error("nothing is wired to the picture input of a video output")]
    NoVideoOutput,
    #[error("the file to write is used by the project")]
    SameFile,
    #[error("the video carries no timestamps and cannot be copied")]
    NoTimestamps,
    #[error("no audio could be decoded")]
    Empty,
    #[error("too long to be held in memory")]
    TooLong,
    #[error("AIFF files hold 4 GB at most: choose WAV or FLAC")]
    Huge,
    #[error("not enough memory left for this sound")]
    Memory,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Graph(#[from] ns_core::GraphError),
    #[error("{0} is not a supported export format")]
    UnknownFormat(String),
    #[error("these settings are not available for this format")]
    Settings,
    #[error("nothing to export: connect an audio file to an output node")]
    Silent,
    #[error("the cover image {path} cannot be used: {error}")]
    Cover { path: String, error: CoverFault },
    #[error("the file could not be read to its end: {0}")]
    Interrupted(std::io::Error),
    #[error("cancelled")]
    Cancelled,
    /// The details are in the error log.
    #[error("the work stopped because of an internal error")]
    Internal,
}

impl MediaError {
    /// Whether the file is not there, rather than unreadable.
    pub fn is_missing(&self) -> bool {
        match self {
            Self::Ffmpeg(ffmpeg::Error::Other { errno }) => *errno == ffmpeg::error::ENOENT,
            Self::Io(error) => error.kind() == std::io::ErrorKind::NotFound,
            _ => false,
        }
    }

    /// Whether the disk stopped answering while the file was read.
    pub fn is_interrupted(&self) -> bool {
        matches!(self, Self::Interrupted(_))
    }
}

/// Where a project fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The path of a file.
    File(String),
    /// A node computed ahead.
    Node(u32),
}

impl Place {
    pub fn is(&self, file: &Path) -> bool {
        // Not all paths are text: they are compared as they were written.
        matches!(self, Self::File(path) if *path == file.display().to_string())
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::File(path) => f.write_str(path),
            Self::Node(id) => write!(f, "node {id}"),
        }
    }
}

/// A file of the project that could not be loaded, or a node that could not be
/// computed.
#[derive(Debug, thiserror::Error)]
#[error("{place}: {error}")]
pub struct SourceError {
    pub place: Place,
    pub error: MediaError,
}

/// A file of the project of which some could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct Damaged {
    pub path: String,
    pub damage: Damage,
}

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}: damaged or incomplete, ", self.path)?;
        match self.damage.seconds {
            Some(seconds) => write!(f, "about {seconds:.1} s are missing"),
            None => write!(f, "some of it may be missing"),
        }
    }
}

/// The decoded files of a graph.
#[derive(Debug, Default)]
pub struct Sources {
    /// By node id.
    pub clips: HashMap<u32, Arc<AudioBuffer>>,
    /// Each once.
    pub damaged: Vec<Damaged>,
}

/// Which of a graph's two sounds is wanted.
type Compile =
    fn(&Graph, &HashMap<u32, Arc<AudioBuffer>>, u32) -> Result<Plan, ns_core::GraphError>;

/// Decodes the files needed to export the audio of a graph.
pub fn load_sources(graph: &Graph, sample_rate: u32) -> Result<Sources, SourceError> {
    load_heard(graph, sample_rate, Plan::audio, HashMap::new())
}

/// Decodes the files needed to export the video of a graph.
pub fn load_video_sources(graph: &Graph, sample_rate: u32) -> Result<Sources, SourceError> {
    load_heard(graph, sample_rate, Plan::new, HashMap::new())
}

/// `clips` are those already known.
fn load_heard(
    graph: &Graph,
    sample_rate: u32,
    compile: Compile,
    mut clips: HashMap<u32, Arc<AudioBuffer>>,
) -> Result<Sources, SourceError> {
    let mut damaged: Vec<Damaged> = Vec::new();
    // With what is upstream of the sources rendered ahead.
    let heard: HashSet<u32> = match compile(graph, &HashMap::new(), sample_rate) {
        Ok(plan) => plan
            .sources()
            .flat_map(|id| graph.upstream(id).nodes)
            .map(|node| node.id)
            .collect(),
        // An invalid graph has nothing to load; building the plan reports it.
        Err(_) => HashSet::new(),
    };
    let mut loaded: HashMap<(&str, bool), Arc<AudioBuffer>> = HashMap::new();
    for node in &graph.nodes {
        let (path, video) = match &node.kind {
            NodeKind::File { path } => (path, false),
            NodeKind::Video { path, .. } => (path, true),
            _ => continue,
        };
        if path.is_empty() || !heard.contains(&node.id) || clips.contains_key(&node.id) {
            continue;
        }
        let audio = match loaded.get(&(path.as_str(), video)) {
            Some(audio) => audio.clone(),
            None => {
                let file = Path::new(path);
                let clip = if video {
                    load_video(file, sample_rate)
                } else {
                    load(file, sample_rate)
                };
                let clip = clip.map_err(|error| SourceError {
                    place: Place::File(path.clone()),
                    error,
                })?;
                if let Some(damage) = clip.damage
                    && damaged.iter().all(|known| known.path != *path)
                {
                    let path = path.clone();
                    damaged.push(Damaged { path, damage });
                }
                loaded.insert((path, video), clip.audio.clone());
                clip.audio
            }
        };
        clips.insert(node.id, audio);
    }
    for node in graph.rendered_ahead() {
        if heard.contains(&node) && !clips.contains_key(&node) {
            let rendered = render_ahead(graph, node, &clips, sample_rate, &Stop::default())
                .map_err(|error| SourceError {
                    place: Place::Node(node),
                    error,
                })?;
            clips.insert(node, Arc::new(rendered.audio));
        }
    }
    Ok(Sources { clips, damaged })
}

/// The version of libavutil, which tells that of FFmpeg.
pub fn ffmpeg_version() -> String {
    let version = ffmpeg::util::version();
    let (major, minor) = (version >> 16, version >> 8 & 0xff);
    format!("{major}.{minor}.{}", version & 0xff)
}

/// Whether `path` is a file that `graph` reads, whatever way leads to it:
/// writing there would lose it.
pub fn uses(graph: &Graph, path: &Path) -> bool {
    path.canonicalize().is_ok_and(|path| {
        graph.paths().any(|used| {
            Path::new(used)
                .canonicalize()
                .is_ok_and(|used| used == path)
        })
    })
}

/// Opens a local file.
fn open(path: &Path) -> Result<format::context::Input, MediaError> {
    ffmpeg::init()?;
    ffmpeg::log::set_level(ffmpeg::log::Level::Quiet);

    // `file:` keeps names containing ':' from being read as URLs, and the
    // whitelist keeps playlists from reaching the network.
    let url = format!("file:{}", path.to_str().ok_or(MediaError::Path)?);
    let mut options = Dictionary::new();
    options.set("protocol_whitelist", "file");
    Ok(format::input_with_dictionary(&url, options)?)
}

/// The sound of a video, as long as its pictures, and what it contains.
pub fn load_video(path: &Path, sample_rate: u32) -> Result<Clip, MediaError> {
    load_video_until(path, sample_rate, &Stop::default())
}

/// The same, given up with [`MediaError::Cancelled`] once `stop` is asked.
pub fn load_video_until(path: &Path, sample_rate: u32, stop: &Stop) -> Result<Clip, MediaError> {
    video::load(path, sample_rate, stop)
}

/// Decodes the main audio track of any file FFmpeg can read, including videos.
///
/// The result is mono for a mono source and stereo otherwise, at `sample_rate`.
pub fn load(path: &Path, sample_rate: u32) -> Result<Clip, MediaError> {
    load_until(path, sample_rate, &Stop::default())
}

/// The same, given up with [`MediaError::Cancelled`] once `stop` is asked.
pub fn load_until(path: &Path, sample_rate: u32, stop: &Stop) -> Result<Clip, MediaError> {
    let mut file = Source::open(path)?.until(stop);
    let (audio, source, damage) = decode_audio(&mut file, sample_rate)?;
    if audio.frames() == 0 {
        return Err(MediaError::Empty);
    }
    Ok(Clip {
        audio: Arc::new(audio),
        source,
        video: None,
        damage,
    })
}

fn decode_audio(
    file: &mut Source,
    sample_rate: u32,
) -> Result<(AudioBuffer, SourceInfo, Option<Damage>), MediaError> {
    let input = &file.input;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or(MediaError::NoAudio)?;
    let index = stream.index();
    let mut decoder = codec::context::Context::from_parameters(stream.parameters())?
        .decoder()
        .audio()?;

    // Not from the channel layout: before FFmpeg 7 it may be left empty.
    let channels = decoder.channels().max(1);
    let source = SourceInfo {
        codec: decoder.id().name().to_owned(),
        sample_rate: decoder.rate(),
        channels,
    };
    let time_base = f64::from(stream.time_base());
    let known = |ticks: i64| ticks != ffmpeg::ffi::AV_NOPTS_VALUE;
    let start = Some(stream.start_time()).filter(|&ticks| known(ticks));
    let length = Some(stream.duration()).filter(|&ticks| known(ticks) && ticks > 0);
    let length = length.map(|ticks| ticks as f64 * time_base);
    // Some containers only know the length of the whole file.
    let whole = Some(input.duration()).filter(|&ticks| known(ticks) && ticks > 0);
    let length = length.or(whole.map(|ticks| ticks as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE)));
    let mut placer = Placer {
        time_base,
        timeline: Timeline::new(start.map(|ticks| ticks as f64 * time_base), length),
        held: None,
        silence: 0.0,
        converter: Converter::new(channels.min(2), sample_rate),
    };
    let mut decoded = frame::Audio::empty();
    let mut faults = Faults::default();

    while let Some(packet) = file.next()? {
        if packet.stream() != index {
            continue;
        }
        // A damaged packet is skipped, the rest of the file is still usable.
        faults.see(decoder.send_packet(&packet))?;
        while faults.see(decoder.receive_frame(&mut decoded))? {
            faults.decoded(false);
            placer.push(&mut decoded)?;
        }
    }
    decoder.send_eof()?;
    while faults.see(decoder.receive_frame(&mut decoded))? {
        faults.decoded(false);
        placer.push(&mut decoded)?;
    }

    let silence = placer.silence;
    let audio = placer.finish()?;
    // Nothing at all came out.
    let lost = faults.inside || (!faults.started && faults.last.is_some());
    let short = file.short();
    let missing = silence + short.unwrap_or(0.0);
    let damage = (short.is_some() || silence > PAUSE || lost).then_some(Damage {
        seconds: (missing >= 0.1).then_some(missing),
    });
    Ok((audio, source, damage))
}

/// Missing sound, in seconds, up to which nothing is said: recorders lose a
/// little.
const PAUSE: f64 = 0.5;

/// The errors of a decoder. Those before the first frame or after the last one
/// tell nothing: a file may be a part of another, or end with something else.
#[derive(Default)]
struct Faults {
    started: bool,
    /// Since the last frame.
    last: Option<ffmpeg::Error>,
    /// Some frames were lost between others.
    inside: bool,
}

impl Faults {
    /// Returns whether it went well. Fails if going on is of no use.
    fn see(&mut self, result: Result<(), ffmpeg::Error>) -> Result<bool, MediaError> {
        use ffmpeg::{Error, error};
        match result {
            Ok(()) => return Ok(true),
            // Nothing more for now.
            Err(Error::Eof) => {}
            Err(Error::Other { errno }) if errno == error::EAGAIN => {}
            Err(Error::Other { errno }) if errno == error::ENOMEM => {
                return Err(MediaError::Memory);
            }
            Err(error) => self.last = Some(error),
        }
        Ok(false)
    }

    /// A frame came out, maybe with some of it made up.
    fn decoded(&mut self, corrupt: bool) {
        self.inside |= self.started && (corrupt || self.last.is_some());
        self.started |= !corrupt;
        self.last = None;
    }

    /// The decoder starts again somewhere else.
    fn restart(&mut self) {
        self.started = false;
        self.last = None;
    }
}

/// Puts decoded frames at their times.
struct Placer {
    /// Seconds per tick of the times of the frames.
    time_base: f64,
    timeline: Timeline,
    /// Until the next frame tells whether its time is right.
    held: Option<frame::Audio>,
    /// Seconds of silence put where sound is missing.
    silence: f64,
    converter: Converter,
}

impl Placer {
    /// Takes the frame, or what it holds.
    fn push(&mut self, frame: &mut frame::Audio) -> Result<(), MediaError> {
        let time = frame.timestamp().map(|ticks| ticks as f64 * self.time_base);
        let seconds = frame.samples() as f64 / f64::from(frame.rate().max(1));
        loop {
            match self.timeline.next(time, seconds, self.converter.seconds()) {
                Step::Append => return self.converter.push(frame),
                Step::Hold => {
                    self.held = Some(std::mem::replace(frame, frame::Audio::empty()));
                    return Ok(());
                }
                Step::Release(shift) => {
                    self.converter.shift(shift)?;
                    self.silence += shift.max(0.0);
                    if let Some(mut held) = self.held.take() {
                        self.converter.push(&mut held)?;
                    }
                }
            }
        }
    }

    fn finish(mut self) -> Result<AudioBuffer, MediaError> {
        if let Some(mut held) = self.held.take() {
            self.converter.push(&mut held)?;
        }
        self.converter.finish()
    }
}

/// The format of the frames a resampler was built for.
type InputFormat = (Sample, u16, u32);

/// Converts decoded frames to planar `f32` and accumulates them.
struct Converter {
    layout: ChannelLayout,
    audio: AudioBuffer,
    resampler: Option<(InputFormat, resampling::Context)>,
    /// Frames to leave out of what comes next: they are there already.
    skip: usize,
}

impl Converter {
    fn new(channels: u16, sample_rate: u32) -> Self {
        let (layout, channels) = if channels == 1 {
            (ChannelLayout::MONO, 1)
        } else {
            (ChannelLayout::STEREO, 2)
        };
        Self {
            layout,
            audio: AudioBuffer {
                sample_rate,
                channels: vec![Vec::new(); channels],
            },
            resampler: None,
            skip: 0,
        }
    }

    /// The length of the sound so far.
    fn seconds(&self) -> f64 {
        let pending = self.resampler.as_ref().and_then(|(_, r)| r.delay());
        let pending = pending.map_or(0, |delay| delay.output.max(0));
        let frames = self.audio.frames() as f64 + pending as f64 - self.skip as f64;
        frames / f64::from(self.audio.sample_rate)
    }

    /// Makes what comes next start later, after silence, or earlier: its start
    /// is then left out.
    fn shift(&mut self, seconds: f64) -> Result<(), MediaError> {
        if seconds == 0.0 {
            return Ok(());
        }
        let end = (self.seconds() + seconds) * f64::from(self.audio.sample_rate);
        let end = end.round().max(0.0) as usize;
        self.drain()?;
        self.resampler = None;
        let there = self.audio.frames();
        self.skip = there.saturating_sub(end);
        let silence = end.saturating_sub(there);
        let channels = self.audio.channels.len();
        if (there + silence).saturating_mul(channels) > MAX_SAMPLES {
            return Err(MediaError::TooLong);
        }
        memory::room(silence * channels)?;
        for channel in &mut self.audio.channels {
            channel.resize(there + silence, 0.0);
        }
        Ok(())
    }

    fn push(&mut self, input: &mut frame::Audio) -> Result<(), MediaError> {
        // Some formats (plain WAV for one) do not say which channel is which.
        let layout = input.channel_layout();
        if layout.is_empty() || layout.channels() != i32::from(input.channels()) {
            input.set_channel_layout(ChannelLayout::default(input.channels().into()));
        }
        let format = (input.format(), input.channels(), input.rate());
        if self.resampler.as_ref().is_none_or(|(f, _)| *f != format) {
            self.drain()?;
            let resampler = resampling::Context::get(
                input.format(),
                input.channel_layout(),
                input.rate(),
                PLANAR_F32,
                self.layout,
                self.audio.sample_rate,
            )?;
            self.resampler = Some((format, resampler));
        }
        let Some((_, resampler)) = &mut self.resampler else {
            unreachable!("set just above");
        };
        let ratio = f64::from(self.audio.sample_rate) / f64::from(input.rate().max(1));
        let pending = resampler.delay().map_or(0, |delay| delay.output.max(0));
        let capacity = (input.samples() as f64 * ratio).ceil() as usize + pending as usize + 32;
        let mut output = frame::Audio::new(PLANAR_F32, capacity, self.layout);
        resampler.run(input, &mut output)?;
        self.append(&output)
    }

    /// Gets the samples the resampler is still holding.
    fn drain(&mut self) -> Result<(), MediaError> {
        while let Some((_, resampler)) = &mut self.resampler {
            let mut output = frame::Audio::new(PLANAR_F32, 4096, self.layout);
            resampler.flush(&mut output)?;
            if output.samples() == 0 {
                break;
            }
            self.append(&output)?;
        }
        Ok(())
    }

    fn append(&mut self, output: &frame::Audio) -> Result<(), MediaError> {
        let channels = self.audio.channels.len();
        let skipped = self.skip.min(output.samples());
        self.skip -= skipped;
        let held = self.audio.frames() * channels;
        let total = held + (output.samples() - skipped) * channels;
        if total > MAX_SAMPLES {
            return Err(MediaError::TooLong);
        }
        memory::room_to_grow(held, total)?;
        for (index, channel) in self.audio.channels.iter_mut().enumerate() {
            let samples = &output.plane::<f32>(index)[skipped..output.samples()];
            // A damaged file can hold what is not a number: an echo would never
            // forget it.
            channel.extend(samples.iter().map(|&s| if s.is_finite() { s } else { 0.0 }));
        }
        Ok(())
    }

    fn finish(mut self) -> Result<AudioBuffer, MediaError> {
        self.drain()?;
        Ok(self.audio)
    }
}
