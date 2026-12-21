//! Writing the selected part of a video with its mixed sound.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

use ffmpeg_next::{
    self as ffmpeg, Dictionary, Packet, Rational, codec, encoder, format,
    format::{
        Pixel,
        sample::{Sample, Type},
    },
    frame,
    software::scaling,
};
use ns_core::{AudioBuffer, Graph, NodeKind, Plan};

use crate::{
    MediaError, Report,
    export::{AudioSettings, AudioTrack, Mix, replace_on_success},
    video::{Decoded, Reader},
};

/// Half a millisecond forgives rounded times.
const TOLERANCE: f64 = 5e-4;

/// The video files that can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFormat {
    /// H.264 pictures and AAC sound.
    Mp4,
    /// VP9 pictures and Opus sound.
    Webm,
}

impl VideoFormat {
    pub const ALL: [Self; 2] = [Self::Mp4, Self::Webm];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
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
}

/// What the video output of a graph gives.
pub struct VideoJob {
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
            plan,
            source: PathBuf::from(path),
            start: start.max(0.0),
            sample_rate,
        })
    }

    /// Nothing to export: no file chosen, or nothing selected.
    pub fn is_empty(&self) -> bool {
        self.plan.frames() == 0
    }
}

/// Writes the video into `path`, re-encoding the pictures so that the cuts
/// fall where asked. `progress` receives the fraction done and returns false
/// to cancel. An existing file is only replaced on success.
pub fn export_video(
    job: &mut VideoJob,
    settings: VideoSettings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    if job.is_empty() {
        return Err(MediaError::Silent);
    }
    // Replacing the video being read would lose it.
    if let (Ok(a), Ok(b)) = (path.canonicalize(), job.source.canonicalize())
        && a == b
    {
        return Err(MediaError::SameFile);
    }
    replace_on_success(path, |partial| write(job, settings, partial, progress))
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
    let duration = job.plan.frames() as f64 / f64::from(job.sample_rate);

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
    let mut output = format::output_as(&url, settings.format.extension())?;
    let mut pictures = PictureTrack::new(
        &mut output,
        settings,
        &first.frame,
        turns,
        time_base,
        frame_rate,
    )?;
    let audio = match settings.format {
        VideoFormat::Mp4 => AudioSettings {
            encoder: "aac",
            sample: Sample::F32(Type::Planar),
            rate: 48_000,
            mono: false,
            bit_rate: Some(192),
        },
        VideoFormat::Webm => AudioSettings {
            encoder: "libopus",
            sample: Sample::F32(Type::Packed),
            rate: 48_000,
            mono: false,
            bit_rate: Some(160),
        },
    };
    let mut sound = AudioTrack::new(&mut output, &audio, job.sample_rate)?;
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
        clipped: mix.clipped,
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
            VideoFormat::Mp4 => "libx264",
            VideoFormat::Webm => "libvpx-vp9",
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
        context.set_colorspace(first.color_space());
        context.set_color_range(first.color_range());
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
            VideoFormat::Mp4 => {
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
