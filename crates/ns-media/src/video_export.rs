//! Writing the selected part of a video with its mixed sound.

use std::{
    collections::{HashMap, HashSet},
    panic,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{RecvTimeoutError, channel},
    },
    thread,
    time::Duration,
};

use ffmpeg_next::{
    self as ffmpeg, Dictionary, Packet, Rational, codec, encoder, format,
    format::{
        Pixel,
        sample::{Sample, Type},
    },
    frame,
    software::scaling,
    util::color,
};
use ns_core::{AudioBuffer, Graph, NodeKind, Plan, Stop, replace};

use crate::{
    MediaError, Report,
    export::{AudioSettings, AudioTrack, Chapters, Mix, describe},
    render_ahead,
    source::Source,
    uses,
    video::{Decoded, Reader, start_of, video_stream},
};

/// Half a millisecond forgives rounded times.
const TOLERANCE: f64 = 5e-4;
/// The part of an export taken by what is computed before pictures are copied.
const AHEAD: f32 = 0.5;
/// Between two looks at a computation.
const OFTEN: Duration = Duration::from_millis(50);

/// The video files that can be written. WebM takes VP9 pictures and Opus
/// sound, the others H.264 and AAC, unless the pictures are copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFormat {
    Mp4,
    Webm,
    Mkv,
    Mov,
}

impl VideoFormat {
    pub const ALL: [Self; 4] = [Self::Mp4, Self::Webm, Self::Mkv, Self::Mov];
    /// Those offered when pictures are encoded.
    pub const ENCODED: [Self; 2] = [Self::Mp4, Self::Webm];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Mkv => "mkv",
            Self::Mov => "mov",
        }
    }

    /// The name FFmpeg gives to the container.
    fn muxer(self) -> &'static str {
        match self {
            Self::Mkv => "matroska",
            other => other.extension(),
        }
    }

    fn audio(self) -> AudioSettings {
        let (encoder, sample, bit_rate) = match self {
            Self::Webm => ("libopus", Sample::F32(Type::Packed), 160),
            Self::Mp4 | Self::Mkv | Self::Mov => ("aac", Sample::F32(Type::Planar), 192),
        };
        AudioSettings {
            encoder,
            sample,
            rate: 48_000,
            mono: false,
            bit_rate: Some(bit_rate),
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_string_lossy().to_lowercase();
        Self::ALL.into_iter().find(|f| f.extension() == extension)
    }
}

/// How faithful the pictures are; better ones make larger files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    #[default]
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSettings {
    pub format: VideoFormat,
    pub quality: Quality,
    /// Keep the pictures as they are instead of encoding them: fast and
    /// faithful, but the part starts on a key picture. `quality` is unused.
    pub copy: bool,
}

/// What the video output of a graph gives.
pub struct VideoJob {
    graph: Graph,
    clips: HashMap<u32, Arc<AudioBuffer>>,
    /// The video node whose pictures are written.
    node: u32,
    plan: Plan,
    source: PathBuf,
    /// Where the selected part begins in the source, in seconds.
    start: f64,
    sample_rate: u32,
}

impl VideoJob {
    /// `clips` gives the sound of the file and video nodes.
    pub fn new(
        graph: &Graph,
        clips: &HashMap<u32, Arc<AudioBuffer>>,
        sample_rate: u32,
    ) -> Result<Self, MediaError> {
        let (_, node) = graph.video_output().ok_or(MediaError::NoVideoOutput)?;
        let plan = Plan::new(graph, clips, sample_rate)?;
        let Some(NodeKind::Video { path, start, .. }) =
            graph.nodes.iter().find(|n| n.id == node).map(|n| &n.kind)
        else {
            return Err(MediaError::NoVideoOutput);
        };
        Ok(Self {
            node,
            plan,
            source: PathBuf::from(path),
            start: start.max(0.0),
            sample_rate,
            graph: graph.clone(),
            clips: clips.clone(),
        })
    }

    /// Nothing to export: no file chosen, or nothing selected.
    pub fn is_empty(&self) -> bool {
        self.plan.frames() == 0
    }

    /// Where the selected part begins, in seconds.
    pub fn start(&self) -> f64 {
        self.start
    }

    /// Where a copy of the pictures would begin: the last key picture not
    /// after the start.
    pub fn key_picture(&self) -> Result<f64, MediaError> {
        key_picture_before(&self.source, self.start, &Stop::default())
    }

    /// The same for another thread: gives up once asked to stop.
    pub fn find_key_picture(
        &self,
    ) -> impl FnOnce(&Stop) -> Result<f64, MediaError> + Send + 'static {
        let (source, start) = (self.source.clone(), self.start);
        move |stop| key_picture_before(&source, start, stop)
    }

    /// The containers that can take a copy of the pictures.
    pub fn copy_formats(&self) -> Vec<VideoFormat> {
        let same = match VideoFormat::from_path(&self.source) {
            None if self
                .source
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("m4v")) =>
            {
                Some(VideoFormat::Mp4)
            }
            found => found,
        };
        let mut formats: Vec<_> = same.into_iter().collect();
        if !formats.contains(&VideoFormat::Mkv) {
            formats.push(VideoFormat::Mkv);
        }
        formats
    }

    /// What is heard, rendered ahead, and changes with the start of the video:
    /// each node after those it depends on.
    fn moving_with_start(&self) -> Vec<u32> {
        let heard: HashSet<u32> = self
            .plan
            .sources()
            .flat_map(|id| self.graph.upstream(id).nodes)
            .map(|node| node.id)
            .collect();
        let from_video = |id| {
            let upstream = self.graph.upstream(id);
            upstream.nodes.iter().any(|node| node.id == self.node)
        };
        let mut nodes = self.graph.rendered_ahead();
        nodes.retain(|id| heard.contains(id) && from_video(*id));
        nodes
    }

    /// The same job starting on a key picture, so that the sound is mixed from
    /// the same moment as the copied pictures. `progress` is that of the export.
    fn starting_on_key_picture(
        &self,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<Self, MediaError> {
        let (source, start) = (&self.source, self.start);
        let key = watched(&mut |_| progress(0.0), |stop| {
            key_picture_before(source, start, stop)
        })?;
        let mut graph = self.graph.clone();
        for node in &mut graph.nodes {
            if node.id == self.node
                && let NodeKind::Video { start, .. } = &mut node.kind
            {
                *start = key;
            }
        }
        // The chapters stay on their pictures.
        for chapter in &mut graph.info.chapters {
            chapter.time += self.start - key;
        }
        // What is rendered ahead from this video starts elsewhere too.
        let mut clips = self.clips.clone();
        let nodes = self.moving_with_start();
        for (index, &node) in nodes.iter().enumerate() {
            let mut progress = |done| progress(AHEAD * (index as f32 + done) / nodes.len() as f32);
            let rendered = watched(&mut progress, |stop| {
                render_ahead(&graph, node, &clips, self.sample_rate, stop)
            })?;
            clips.insert(node, Arc::new(rendered.audio));
        }
        Self::new(&graph, &clips, self.sample_rate)
    }

    /// Whether the project has a cover image, which videos do not get.
    pub fn has_cover(&self) -> bool {
        !self.graph.info.cover.is_empty()
    }

    fn seconds(&self) -> f64 {
        self.plan.frames() as f64 / f64::from(self.sample_rate)
    }
}

/// Writes the video into `path`. `progress` receives the fraction done and
/// returns false to cancel. An existing file is only replaced on success.
pub fn export_video(
    job: &mut VideoJob,
    settings: VideoSettings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    if job.is_empty() {
        return Err(MediaError::Silent);
    }
    if uses(&job.graph, path) {
        return Err(MediaError::SameFile);
    }
    if settings.copy {
        let before = if job.moving_with_start().is_empty() {
            0.0
        } else {
            AHEAD
        };
        let mut job = job.starting_on_key_picture(progress)?;
        let mut progress = |done| progress(before + (1.0 - before) * done);
        replace(path, |partial, _| {
            copy(&mut job, settings.format, partial, &mut progress)
        })
    } else {
        replace(path, |partial, _| write(job, settings, partial, progress))
    }
}

/// The result of `work`, done in another thread: `progress` receives how far it
/// is from time to time, and returns false to have it stop.
fn watched<T: Send>(
    progress: &mut dyn FnMut(f32) -> bool,
    work: impl FnOnce(&Stop) -> Result<T, MediaError> + Send,
) -> Result<T, MediaError> {
    let stop = Stop::default();
    let result = thread::scope(|scope| {
        let (sender, ended) = channel::<()>();
        let asked = &stop;
        let worker = scope.spawn(move || {
            // Dropped at the end, even after a panic.
            let _sender = sender;
            work(asked)
        });
        // The sound of a node may be computed on several threads, which do not
        // tell quite the same.
        let mut most = 0.0f32;
        loop {
            most = most.max(stop.done());
            if !progress(most) {
                stop.ask();
            }
            if ended.recv_timeout(OFTEN) != Err(RecvTimeoutError::Timeout) {
                break;
            }
        }
        worker.join()
    });
    let result = result.unwrap_or_else(|panic| panic::resume_unwind(panic));
    if stop.asked() {
        return Err(MediaError::Cancelled);
    }
    result
}

/// The time of the last key picture not after `time`, in seconds from the
/// start of the video.
fn key_picture_before(source: &Path, time: f64, stop: &Stop) -> Result<f64, MediaError> {
    let mut file = Source::open(source)?.until(stop);
    let stream = video_stream(&file.input)?;
    let (index, tick, begin) = (
        stream.index(),
        f64::from(stream.time_base()),
        start_of(&stream),
    );
    // Seeking may land after the key picture wanted: try further back.
    let mut back = 0.0;
    loop {
        let from = (time - back).max(0.0);
        seek(&mut file.input, begin + from)?;
        let mut found = None;
        while let Some(packet) = file.next()? {
            if packet.stream() != index {
                continue;
            }
            let Some(pts) = packet.pts().or(packet.dts()) else {
                continue;
            };
            let seconds = |ticks: i64| ticks as f64 * tick - begin;
            if packet.is_key() && seconds(pts) <= time + TOLERANCE {
                found = Some(seconds(pts));
            }
            // Nothing decoded from here on is shown before `time`.
            if seconds(packet.dts().unwrap_or(pts)) > time + TOLERANCE {
                break;
            }
        }
        match found {
            Some(found) => return Ok(found.max(0.0)),
            None if from == 0.0 => return Ok(0.0),
            None => back = back * 2.0 + 1.0,
        }
    }
}

/// Goes to a key picture at or before `seconds`, as timed in the file.
fn seek(input: &mut format::context::Input, seconds: f64) -> Result<(), MediaError> {
    let target = (seconds * 1e6) as i64;
    if input.seek(target, ..target).is_err() {
        input.seek(0, ..)?;
    }
    Ok(())
}

/// Writes the pictures of the source unchanged, with the sound of the job.
/// The job starts on a key picture.
fn copy(
    job: &mut VideoJob,
    format: VideoFormat,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    let mut file = Source::open(&job.source)?;
    let stream = video_stream(&file.input)?;
    let index = stream.index();
    let time_base = stream.time_base();
    let tick = f64::from(time_base);
    let begin = start_of(&stream);
    let parameters = stream.parameters();
    let frame_rate = stream.avg_frame_rate();

    let url = format!("file:{}", path.to_str().ok_or(MediaError::Path)?);
    let mut output = format::output_as(&url, format.muxer())?;
    {
        let mut pictures = output.add_stream(encoder::find(codec::Id::None))?;
        pictures.set_parameters(parameters);
        pictures.set_time_base(time_base);
        pictures.set_avg_frame_rate(frame_rate);
    }
    let sound = AudioTrack::new(&mut output, &format.audio(), job.sample_rate)?;
    describe(
        &mut output,
        &job.graph.info,
        job.seconds(),
        Chapters::Native,
    )?;
    output.write_header()?;
    let written_base = output
        .stream(0)
        .ok_or(ffmpeg::Error::StreamNotFound)?
        .time_base();

    let duration = job.seconds();
    // Where the part begins and ends, in ticks of the source.
    let first = ((begin + job.start) / tick).round() as i64;
    let end = (duration / tick).round() as i64;
    seek(&mut file.input, begin + job.start)?;

    let mut copier = Copier {
        job,
        output,
        sound,
        mix: Mix::new(),
        heard: 0,
        source_base: time_base,
        written_base,
        end,
        duration,
        held: Vec::new(),
    };
    // Some containers give no decoding time to the first pictures of a group:
    // they are kept until one is known.
    let picture_ticks = match f64::from(frame_rate) {
        rate if rate > 0.0 => (1.0 / (rate * tick)).round().max(1.0) as i64,
        _ => 1,
    };
    let mut undated: Vec<(Packet, i64)> = Vec::new();
    let mut last_dts = None;
    let mut started = false;
    let mut done = false;
    while let Some(packet) = file.next()? {
        if packet.stream() != index {
            continue;
        }
        let pts = packet
            .pts()
            .or(packet.dts())
            .ok_or(MediaError::NoTimestamps)?;
        if !started {
            // Rounding may put the key picture a tick early.
            if !packet.is_key() || pts < first - 1 {
                continue;
            }
            started = true;
        }
        // Pictures shown before the first key one belong to what precedes.
        if pts < first - 1 {
            continue;
        }
        let pts = pts - first;
        let dts = match (packet.dts(), last_dts) {
            (Some(dts), _) => dts - first,
            (None, Some(last)) => last + 1,
            (None, None) => {
                undated.push((packet, pts));
                if undated.len() > MAX_REORDER {
                    return Err(MediaError::NoTimestamps);
                }
                continue;
            }
        };
        last_dts = Some(dts);
        let before = undated.len() as i64;
        for (early, (packet, pts)) in (0..).zip(undated.drain(..)) {
            let dts = dts - (before - early) * picture_ticks;
            copier.push(packet, pts, dts, progress)?;
        }
        if !copier.push(packet, pts, dts, progress)? {
            done = true;
            break;
        }
    }
    if !started {
        return Err(MediaError::Empty);
    }
    if !done {
        // Too few pictures for any to carry a decoding time.
        for (early, (packet, pts)) in (0..).zip(undated.drain(..)) {
            copier.push(packet, pts, early, progress)?;
        }
    }
    let mut report = copier.finish(progress)?;
    // The pictures themselves are not looked at.
    report.pictures_lost = !done && file.short().is_some();
    Ok(report)
}

/// The most pictures a codec may reorder, with a margin.
const MAX_REORDER: usize = 64;

/// Writes copied pictures and keeps the sound in step with them.
struct Copier<'a> {
    job: &'a mut VideoJob,
    output: format::context::Output,
    sound: AudioTrack,
    mix: Mix,
    heard: u64,
    source_base: Rational,
    written_base: Rational,
    /// End of the part, in ticks of the source from its beginning.
    end: i64,
    duration: f64,
    /// Pictures shown after the end: only needed if a wanted one follows them.
    held: Vec<Packet>,
}

impl Copier<'_> {
    /// Takes the next picture in decoding order, with its times from the
    /// beginning of the part. Returns false once past the end.
    fn push(
        &mut self,
        mut packet: Packet,
        pts: i64,
        dts: i64,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<bool, MediaError> {
        if dts >= self.end || (packet.is_key() && pts >= self.end) {
            return Ok(false);
        }
        packet.set_pts(Some(pts));
        packet.set_dts(Some(dts));
        packet.set_stream(0);
        packet.set_position(-1);
        packet.rescale_ts(self.source_base, self.written_base);
        if pts >= self.end {
            self.held.push(packet);
            return Ok(true);
        }
        for late in self.held.drain(..) {
            late.write_interleaved(&mut self.output)?;
        }
        packet.write_interleaved(&mut self.output)?;

        let at = dts.max(0) as f64 * f64::from(self.source_base);
        if !progress((at / self.duration) as f32) {
            return Err(MediaError::Cancelled);
        }
        // Keep the sound a little ahead of the pictures.
        let until = ((at + 0.5) * f64::from(self.job.sample_rate)) as u64;
        self.mix_until(until)?;
        Ok(true)
    }

    fn mix_until(&mut self, until: u64) -> Result<(), MediaError> {
        while self.heard < until.min(self.job.plan.frames()) {
            self.heard = self.mix.block(
                &mut self.job.plan,
                self.heard,
                &mut self.sound,
                &mut self.output,
            )?;
        }
        Ok(())
    }

    fn finish(mut self, progress: &mut dyn FnMut(f32) -> bool) -> Result<Report, MediaError> {
        self.mix_until(u64::MAX)?;
        self.sound.finish(&mut self.output)?;
        self.output.write_trailer()?;
        progress(1.0);
        Ok(Report {
            clipped: self.sound.clipped,
            decoded_peak: self.sound.decoded_peak(),
            pictures_lost: false,
        })
    }
}

fn write(
    job: &mut VideoJob,
    settings: VideoSettings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    let mut reader = Reader::open(&job.source)?;
    let turns = reader.info().quarter_turns;
    let frame_rate = reader.info().frame_rate;
    let time_base = reader.time_base();
    let tick = f64::from(time_base);
    let duration = job.seconds();

    // The picture shown when the part begins is the last one not after it.
    reader.seek(job.start)?;
    let mut first = reader.decode()?.ok_or(MediaError::Empty)?;
    let mut following = None;
    while let Some(next) = reader.decode()? {
        if next.time > job.start + TOLERANCE {
            following = Some(next);
            break;
        }
        first = next;
    }

    let url = format!("file:{}", path.to_str().ok_or(MediaError::Path)?);
    let mut output = format::output_as(&url, settings.format.muxer())?;
    let mut pictures = PictureTrack::new(
        &mut output,
        settings,
        &first.frame,
        turns,
        time_base,
        frame_rate,
    )?;
    let mut sound = AudioTrack::new(&mut output, &settings.format.audio(), job.sample_rate)?;
    describe(
        &mut output,
        &job.graph.info,
        job.seconds(),
        Chapters::Native,
    )?;
    output.write_header()?;

    let mut mix = Mix::new();
    let mut heard = 0;
    let mut current = Some(first);
    let mut last_tick = -1;
    while let Some(Decoded { time, frame }) = current {
        let at = (time - job.start).max(0.0);
        if at >= duration - TOLERANCE {
            break;
        }
        if !progress((at / duration) as f32) {
            return Err(MediaError::Cancelled);
        }
        // Timestamps must go up, even if those of the source do not.
        let pts = ((at / tick).round() as i64).max(last_tick + 1);
        last_tick = pts;
        pictures.push(&mut output, &frame, pts)?;
        // Keep the sound a little ahead of the pictures.
        let until = ((at + 0.5) * f64::from(job.sample_rate)) as u64;
        while heard < until.min(job.plan.frames()) {
            heard = mix.block(&mut job.plan, heard, &mut sound, &mut output)?;
        }
        current = match following.take() {
            Some(next) => Some(next),
            None => reader.decode()?,
        };
    }
    while heard < job.plan.frames() {
        heard = mix.block(&mut job.plan, heard, &mut sound, &mut output)?;
    }
    pictures.finish(&mut output)?;
    sound.finish(&mut output)?;
    output.write_trailer()?;
    progress(1.0);
    Ok(Report {
        clipped: sound.clipped,
        decoded_peak: sound.decoded_peak(),
        pictures_lost: reader.damaged(),
    })
}

/// Copies a plane of bytes turned clockwise by quarters. `to` is as large as
/// the turned `from`.
fn turn(
    from: &[u8],
    from_stride: usize,
    (width, height): (usize, usize),
    to: &mut [u8],
    to_stride: usize,
    quarters: u8,
) {
    let (to_width, to_height) = if quarters % 2 == 1 {
        (height, width)
    } else {
        (width, height)
    };
    for (y, line) in to.chunks_mut(to_stride).take(to_height).enumerate() {
        for (x, pixel) in line[..to_width].iter_mut().enumerate() {
            let (from_x, from_y) = match quarters % 4 {
                0 => (x, y),
                1 => (y, height - 1 - x),
                2 => (width - 1 - x, height - 1 - y),
                _ => (width - 1 - y, x),
            };
            *pixel = from[from_y * from_stride + from_x];
        }
    }
}

/// Encodes pictures into the first stream of a file.
/// How to read the colours of a picture once it is in 4:2:0. The scaler gives
/// the limited range for the formats that always use the full one, and turns red,
/// green and blue into the colours of standard definition.
fn converted_colours(picture: &frame::Video) -> (color::Space, color::Range) {
    let format = picture.format();
    let name = format.descriptor().map_or("", |known| known.name());
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    let rgb = has(&["rgb", "bgr", "gbr", "pal8", "mono"]);
    let full = rgb || has(&["yuvj", "gray", "ya8", "ya16"]);
    let space = match picture.color_space() {
        _ if rgb => color::Space::SMPTE170M,
        // Said of some grey pictures.
        color::Space::RGB => color::Space::SMPTE170M,
        space => space,
    };
    let range = if full {
        color::Range::MPEG
    } else {
        picture.color_range()
    };
    (space, range)
}

struct PictureTrack {
    encoder: encoder::Video,
    time_base: Rational,
    /// Usual duration of a picture, in ticks of the time base.
    picture_ticks: i64,
    quarter_turns: u8,
    /// Size before turning, even as 4:2:0 encoders want.
    size: (u32, u32),
    scaler: Option<((Pixel, u32, u32), scaling::Context)>,
}

impl PictureTrack {
    fn new(
        output: &mut format::context::Output,
        settings: VideoSettings,
        first: &frame::Video,
        quarter_turns: u8,
        time_base: Rational,
        frame_rate: f64,
    ) -> Result<Self, MediaError> {
        let even = |length: u32| (length & !1).max(2);
        let size = (even(first.width()), even(first.height()));
        let turned = quarter_turns % 2 == 1;
        let name = match settings.format {
            VideoFormat::Webm => "libvpx-vp9",
            VideoFormat::Mp4 | VideoFormat::Mkv | VideoFormat::Mov => "libx264",
        };
        let codec = encoder::find_by_name(name).ok_or(ffmpeg::Error::EncoderNotFound)?;
        let mut context = codec::context::Context::new_with_codec(codec)
            .encoder()
            .video()?;
        context.set_width(if turned { size.1 } else { size.0 });
        context.set_height(if turned { size.0 } else { size.1 });
        context.set_format(Pixel::YUV420P);
        context.set_time_base(time_base);
        if frame_rate > 0.0 {
            context.set_frame_rate(Some(Rational::from(frame_rate)));
        }
        let shape = first.aspect_ratio();
        if shape.numerator() > 0 && shape.denominator() > 0 {
            context.set_aspect_ratio(if turned { shape.invert() } else { shape });
        }
        // Tell players how the colours were meant to be read.
        let (space, range) = converted_colours(first);
        context.set_colorspace(space);
        context.set_color_range(range);
        context.set_color_primaries(first.color_primaries());
        context.set_color_transfer_characteristic(first.color_transfer_characteristic());
        if output
            .format()
            .flags()
            .contains(format::Flags::GLOBAL_HEADER)
        {
            context.set_flags(codec::Flags::GLOBAL_HEADER);
        }

        let mut options = Dictionary::new();
        let threads = thread::available_parallelism().map_or(1, |n| n.get().min(16));
        options.set("threads", &threads.to_string());
        let quality = |high, medium, low| match settings.quality {
            Quality::High => high,
            Quality::Medium => medium,
            Quality::Low => low,
        };
        match settings.format {
            VideoFormat::Mp4 | VideoFormat::Mkv | VideoFormat::Mov => {
                options.set("preset", "medium");
                options.set("crf", quality("18", "23", "28"));
            }
            VideoFormat::Webm => {
                options.set("crf", quality("24", "31", "38"));
                // Constant quality.
                options.set("b", "0");
                options.set("cpu-used", "4");
                options.set("row-mt", "1");
            }
        }
        let encoder = context.open_as_with(codec, options)?;
        let mut stream = output.add_stream(codec)?;
        stream.set_parameters(&encoder);
        stream.set_time_base(time_base);
        let picture_ticks = if frame_rate > 0.0 {
            (1.0 / (frame_rate * f64::from(time_base))).round() as i64
        } else {
            0
        };
        Ok(Self {
            encoder,
            time_base,
            picture_ticks,
            quarter_turns,
            size,
            scaler: None,
        })
    }

    fn push(
        &mut self,
        output: &mut format::context::Output,
        source: &frame::Video,
        pts: i64,
    ) -> Result<(), MediaError> {
        let (width, height) = self.size;
        // Pictures already in the right form are not converted.
        let converted;
        let planar = if source.format() == Pixel::YUV420P
            && (source.width() & !1, source.height() & !1) == self.size
        {
            source
        } else {
            let key = (source.format(), source.width(), source.height());
            if self.scaler.as_ref().is_none_or(|(k, _)| *k != key) {
                let scaler = scaling::Context::get(
                    source.format(),
                    source.width(),
                    source.height(),
                    Pixel::YUV420P,
                    width,
                    height,
                    scaling::Flags::BICUBIC,
                )?;
                self.scaler = Some((key, scaler));
            }
            let Some((_, scaler)) = &mut self.scaler else {
                unreachable!("set just above");
            };
            let mut scaled = frame::Video::empty();
            scaler.run(source, &mut scaled)?;
            converted = scaled;
            &converted
        };

        let mut picture =
            frame::Video::new(Pixel::YUV420P, self.encoder.width(), self.encoder.height());
        for plane in 0..3 {
            let divisor = if plane == 0 { 1 } else { 2 };
            let from = (width as usize / divisor, height as usize / divisor);
            let to_stride = picture.stride(plane);
            turn(
                planar.data(plane),
                planar.stride(plane),
                from,
                picture.data_mut(plane),
                to_stride,
                self.quarter_turns,
            );
        }
        picture.set_pts(Some(pts));
        self.encoder.send_frame(&picture)?;
        self.write_packets(output)
    }

    fn write_packets(&mut self, output: &mut format::context::Output) -> Result<(), MediaError> {
        let time_base = output
            .stream(0)
            .ok_or(ffmpeg::Error::StreamNotFound)?
            .time_base();
        let mut packet = Packet::empty();
        while self.encoder.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            // Without it, containers may leave out the last picture.
            if packet.duration() <= 0 {
                packet.set_duration(self.picture_ticks);
            }
            packet.rescale_ts(self.time_base, time_base);
            packet.write_interleaved(output)?;
        }
        Ok(())
    }

    fn finish(&mut self, output: &mut format::context::Output) -> Result<(), MediaError> {
        self.encoder.send_eof()?;
        self.write_packets(output)
    }
}
