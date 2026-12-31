//! Video files: what they contain, their sound, and pictures for the editor.

use std::{path::Path, sync::Arc};

use ffmpeg_next::{
    self as ffmpeg, Rational, codec, format, format::Pixel, frame, media, software::scaling,
    threading, util::color,
};
use ns_core::{AudioBuffer, Stop};

use crate::{
    Clip, Faults, MAX_SAMPLES, MediaError, SourceInfo, decode_audio, memory, source::Source,
};

/// Seconds ahead for which decoding up to a picture beats seeking to it.
const SEEK_AHEAD: f64 = 2.0;
const MICROSECONDS: f64 = 1e6;
/// A video may be longer than what is in it: its last picture stays, or it was
/// cut short. Beyond this many times what was read, and this many seconds more,
/// the length it gives is wrong.
const TIMES: f64 = 2.0;
const MORE: f64 = 60.0;

/// What a video contains.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// In seconds.
    pub duration: f64,
    /// As shown, after rotation.
    pub width: u32,
    pub height: u32,
    /// Pictures per second, on average; zero if unknown.
    pub frame_rate: f64,
    /// Clockwise turns of a quarter needed to show the pictures upright.
    pub quarter_turns: u8,
    pub codec: String,
    pub has_audio: bool,
}

/// A picture, as rows of red, green and blue bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Picture {
    /// Turned clockwise by quarters.
    fn turned(self, quarters: u8) -> Self {
        let (w, h) = (self.width, self.height);
        let (width, height) = if quarters % 2 == 1 { (h, w) } else { (w, h) };
        if quarters.is_multiple_of(4) {
            return self;
        }
        let mut rgb = Vec::with_capacity(self.rgb.len());
        for y in 0..height {
            for x in 0..width {
                let (from_x, from_y) = match quarters % 4 {
                    1 => (y, h - 1 - x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (w - 1 - y, x),
                };
                let start = (from_y * w + from_x) * 3;
                rgb.extend_from_slice(&self.rgb[start..start + 3]);
            }
        }
        Self { width, height, rgb }
    }
}

/// Red, green and blue from the limited range of high definition (BT.709): the
/// scaler would take them for standard definition, with other greens and reds.
fn high_definition(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let y = (f32::from(y) - 16.0) * (255.0 / 219.0);
    let chroma = |value: u8| (f32::from(value) - 128.0) * (255.0 / 224.0);
    let (cb, cr) = (chroma(cb), chroma(cr));
    // `as` keeps them between 0 and 255.
    [
        y + 1.5748 * cr,
        y - 0.187_324 * cb - 0.468_124 * cr,
        y + 1.8556 * cb,
    ]
    .map(|value| value.round() as u8)
}

/// The video track of a file: not a cover picture attached to music.
pub(crate) fn video_stream(
    input: &format::context::Input,
) -> Result<format::stream::Stream<'_>, MediaError> {
    input
        .streams()
        .best(media::Type::Video)
        .filter(|s| {
            !s.disposition()
                .contains(format::stream::Disposition::ATTACHED_PIC)
        })
        .ok_or(MediaError::NoVideo)
}

/// When a stream starts, in seconds.
pub(crate) fn start_of(stream: &format::stream::Stream) -> f64 {
    match stream.start_time() {
        ffmpeg::ffi::AV_NOPTS_VALUE => 0.0,
        start => start as f64 * f64::from(stream.time_base()),
    }
}

/// The scaler only knows the full range by the format.
fn tell_full_range(picture: &mut frame::Video) {
    if picture.color_range() == color::Range::JPEG {
        // The same pictures under another name.
        picture.set_format(match picture.format() {
            Pixel::YUV420P => Pixel::YUVJ420P,
            Pixel::YUV422P => Pixel::YUVJ422P,
            Pixel::YUV444P => Pixel::YUVJ444P,
            Pixel::YUV440P => Pixel::YUVJ440P,
            other => other,
        });
    }
}

/// Clockwise quarter turns asked for by a display matrix: nine 16.16 numbers.
fn quarter_turns(matrix: &[u8]) -> u8 {
    let value = |index: usize| {
        matrix
            .get(index * 4..index * 4 + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0.0, |bytes| f64::from(i32::from_ne_bytes(bytes)))
    };
    let degrees = value(1).atan2(value(0)).to_degrees();
    ((degrees / 90.0).round() as i32).rem_euclid(4) as u8
}

pub(crate) struct Decoded {
    /// In seconds from the start of the video.
    pub(crate) time: f64,
    pub(crate) frame: frame::Video,
}

/// The pixel formats and sizes a scaler was built for.
type Scaling = (Pixel, Pixel, u32, u32, u32, u32);

/// Reads pictures of a video at chosen times.
pub struct Reader {
    file: Source,
    decoder: codec::decoder::Video,
    faults: Faults,
    index: usize,
    time_base: f64,
    start: f64,
    info: VideoInfo,
    /// The last picture not after the time asked, and the one after it.
    current: Option<Decoded>,
    next: Option<Decoded>,
    /// No more packets to read.
    ended: bool,
    /// Of the picture decoded last, for those that carry none.
    last_time: f64,
    scaler: Option<(Scaling, scaling::Context)>,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let file = Source::open(path)?;
        let input = &file.input;
        let stream = video_stream(input)?;
        let mut context = codec::context::Context::from_parameters(stream.parameters())?;
        context.set_threading(threading::Config {
            kind: threading::Type::Frame,
            ..Default::default()
        });
        let decoder = context.decoder().video()?;
        let index = stream.index();
        let time_base = f64::from(stream.time_base());
        let start = start_of(&stream);
        let duration = match stream.duration() {
            ticks if ticks > 0 => ticks as f64 * time_base,
            // Some containers only know the length of the whole file, where the
            // sound may be longer: see `load`.
            _ => input.duration().max(0) as f64 / MICROSECONDS,
        };
        let frame_rate = stream.avg_frame_rate();
        let frame_rate = if frame_rate.denominator() == 0 {
            0.0
        } else {
            f64::from(frame_rate)
        };
        let turns = stream
            .side_data()
            .find(|d| d.kind() == codec::packet::side_data::Type::DisplayMatrix)
            .map(|d| quarter_turns(d.data()));
        let info = VideoInfo {
            duration,
            width: decoder.width(),
            height: decoder.height(),
            frame_rate,
            quarter_turns: turns.unwrap_or(0),
            codec: decoder.id().name().to_owned(),
            has_audio: input.streams().best(media::Type::Audio).is_some(),
        };
        let mut reader = Self {
            file,
            decoder,
            faults: Faults::default(),
            index,
            time_base,
            start,
            info,
            current: None,
            next: None,
            ended: false,
            last_time: 0.0,
            scaler: None,
        };
        // Depending on the FFmpeg version, only pictures carry the rotation.
        let first = reader.decode()?.ok_or(MediaError::NoVideo)?;
        if turns.is_none()
            && let Some(data) = first.frame.side_data(frame::side_data::Type::DisplayMatrix)
        {
            reader.info.quarter_turns = quarter_turns(data.data());
        }
        if reader.info.quarter_turns % 2 == 1 {
            std::mem::swap(&mut reader.info.width, &mut reader.info.height);
        }
        reader.next = Some(first);
        Ok(reader)
    }

    /// Seconds per tick of the timestamps of the file.
    pub(crate) fn time_base(&self) -> Rational {
        self.file
            .input
            .stream(self.index)
            .map_or(Rational::new(1, 1000), |s| s.time_base())
    }

    /// Whether some pictures could not be decoded, or are missing at the end if
    /// it was reached.
    pub(crate) fn damaged(&self) -> bool {
        self.faults.inside || (self.ended && self.file.short().is_some())
    }

    pub fn info(&self) -> &VideoInfo {
        &self.info
    }

    /// The picture shown `time` seconds after the start, shrunk to fit in
    /// `width` by `height`.
    pub fn picture(&mut self, time: f64, width: u32, height: u32) -> Result<Picture, MediaError> {
        let time = time.max(0.0);
        let behind = self.current.as_ref().is_some_and(|c| time < c.time);
        let far = self
            .current
            .as_ref()
            .is_some_and(|c| time > c.time + SEEK_AHEAD);
        if behind || far {
            self.seek(time)?;
        }
        // Half a millisecond forgives rounded times.
        loop {
            if self.next.is_none() {
                self.next = self.decode()?;
            }
            match self.next.take() {
                Some(next) if next.time <= time + 5e-4 || self.current.is_none() => {
                    self.current = Some(next);
                }
                later => {
                    self.next = later;
                    break;
                }
            }
        }
        self.scaled(width, height)
    }

    /// Goes to the key picture at or before `time`.
    pub(crate) fn seek(&mut self, time: f64) -> Result<(), MediaError> {
        let target = ((self.start + time) * MICROSECONDS) as i64;
        // Before the first key picture, there is only the start to go to.
        if self.file.input.seek(target, ..target).is_err() {
            self.file.input.seek(0, ..)?;
        }
        self.decoder.flush();
        self.faults.restart();
        self.current = None;
        self.next = None;
        self.ended = false;
        self.last_time = time;
        Ok(())
    }

    /// The next picture, or none at the end.
    pub(crate) fn decode(&mut self) -> Result<Option<Decoded>, MediaError> {
        let mut frame = frame::Video::empty();
        loop {
            if self.faults.see(self.decoder.receive_frame(&mut frame))? {
                self.faults.decoded(frame.is_corrupt());
                let next = self.last_time + 1.0 / self.info.frame_rate.max(1.0);
                let time = frame
                    .timestamp()
                    .map_or(next, |ticks| ticks as f64 * self.time_base - self.start);
                self.last_time = time;
                return Ok(Some(Decoded { time, frame }));
            }
            if self.ended {
                return Ok(None);
            }
            match self.file.next()? {
                Some(packet) if packet.stream() != self.index => {}
                // A damaged packet is skipped.
                Some(packet) => {
                    self.faults.see(self.decoder.send_packet(&packet))?;
                }
                None => {
                    self.decoder.send_eof()?;
                    self.ended = true;
                }
            }
        }
    }

    fn scaled(&mut self, width: u32, height: u32) -> Result<Picture, MediaError> {
        let Some(current) = &mut self.current else {
            return Err(MediaError::Empty);
        };
        tell_full_range(&mut current.frame);
        let frame = &current.frame;
        let turns = self.info.quarter_turns;
        // The box to fit in, before turning.
        let (width, height) = if turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        };
        let ratio = (f64::from(width) / f64::from(frame.width().max(1)))
            .min(f64::from(height) / f64::from(frame.height().max(1)))
            .min(1.0);
        let size = |length: u32| ((f64::from(length) * ratio).round() as u32).max(1);
        let (to_width, to_height) = (size(frame.width()), size(frame.height()));
        let high = frame.color_space() == color::Space::BT709;
        let to = if high { Pixel::YUV444P } else { Pixel::RGB24 };
        let key = (
            frame.format(),
            to,
            frame.width(),
            frame.height(),
            to_width,
            to_height,
        );
        if self.scaler.as_ref().is_none_or(|(k, _)| *k != key) {
            let scaler = scaling::Context::get(
                frame.format(),
                frame.width(),
                frame.height(),
                to,
                to_width,
                to_height,
                scaling::Flags::BILINEAR,
            )?;
            self.scaler = Some((key, scaler));
        }
        let Some((_, scaler)) = &mut self.scaler else {
            unreachable!("set just above");
        };
        let mut output = frame::Video::empty();
        scaler.run(frame, &mut output)?;
        let (columns, rows) = (to_width as usize, to_height as usize);
        let lines = |plane: usize, length: usize| {
            let lines = output.data(plane).chunks(output.stride(plane));
            lines.take(rows).flat_map(move |line| &line[..length])
        };
        let rgb = if high {
            let planes = lines(0, columns).zip(lines(1, columns).zip(lines(2, columns)));
            planes
                .flat_map(|(&y, (&cb, &cr))| high_definition(y, cb, cr))
                .collect()
        } else {
            lines(0, columns * 3).copied().collect()
        };
        let picture = Picture {
            width: columns,
            height: rows,
            rgb,
        };
        Ok(picture.turned(turns))
    }
}

/// How long a video lasts: what it `says`, unless this is nothing, as in files
/// written live, or makes no sense for what was `read` of it. In seconds.
fn believed(says: f64, read: Option<f64>) -> f64 {
    match read {
        Some(read) if read > 0.0 && (says <= 0.0 || says > read * TIMES + MORE) => read,
        _ => says,
    }
}

/// The information and the sound of a video. The sound lasts exactly as long
/// as the pictures and starts with them; it is silent if there is none.
pub(crate) fn load(path: &Path, sample_rate: u32, stop: &Stop) -> Result<Clip, MediaError> {
    let mut info = Reader::open(path)?.info;
    let mut file = Source::open(path)?.until(stop);
    let pictures = video_stream(&file.input)?;
    let (index, video_start) = (pictures.index(), start_of(&pictures));
    let known = pictures.duration() > 0;
    let audio_start = file
        .input
        .streams()
        .best(media::Type::Audio)
        .map(|s| start_of(&s));
    let (mut audio, source, damage) = match decode_audio(&mut file, sample_rate) {
        Ok(decoded) => decoded,
        Err(MediaError::NoAudio) => (
            AudioBuffer {
                sample_rate,
                channels: vec![Vec::new()],
            },
            SourceInfo {
                codec: String::new(),
                sample_rate: 0,
                channels: 0,
            },
            file.finish()?,
        ),
        Err(error) => return Err(error),
    };
    let since_start = |end: f64| end - video_start;
    let read = file.read_until().map(since_start);
    info.duration = believed(info.duration, read);
    // What the file says is that of its longest stream. If some is missing, it
    // is all there is to know.
    if !known
        && damage.is_none()
        && let Some(end) = file.pictures_until(index).map(since_start)
    {
        info.duration = info.duration.min(end);
    }
    let frames = (info.duration * f64::from(sample_rate)).round() as usize;
    if frames == 0 {
        return Err(MediaError::Empty);
    }
    if frames.saturating_mul(audio.channels.len()) > MAX_SAMPLES {
        return Err(MediaError::TooLong);
    }
    // Where the sound begins, relative to the pictures.
    let delay =
        ((audio_start.unwrap_or(video_start) - video_start) * f64::from(sample_rate)).round();
    for channel in &mut audio.channels {
        memory::room(frames.saturating_sub(channel.len()))?;
        if delay > 0.0 {
            let silence = (delay as usize).min(frames);
            channel.splice(0..0, std::iter::repeat_n(0.0, silence));
        } else {
            channel.drain(..(-delay as usize).min(channel.len()));
        }
        channel.resize(frames, 0.0);
    }
    Ok(Clip {
        audio: Arc::new(audio),
        source,
        video: Some(info),
        damage,
    })
}
