//! Rendering a plan to an audio file.

use std::path::Path;

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout, Dictionary, Packet, codec, encoder, format,
    format::sample::{Sample, Type},
    frame,
    software::resampling,
};
use ns_core::{Info, Plan, engine::MAX_BLOCK, replace};

use crate::{Cover, MediaError};

/// The file types that can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Wav,
    Flac,
    Mp3,
    Ogg,
    Opus,
    M4a,
    Aiff,
}

impl Format {
    pub const ALL: [Self; 7] = [
        Self::Wav,
        Self::Flac,
        Self::Mp3,
        Self::Ogg,
        Self::Opus,
        Self::M4a,
        Self::Aiff,
    ];

    /// Bit rates of lossy formats, in kbit/s. The Vorbis and Opus encoders
    /// refuse the highest ones in mono.
    pub fn bit_rates(self, mono: bool) -> &'static [u32] {
        match self {
            Self::Mp3 | Self::M4a => &[96, 128, 192, 256, 320],
            Self::Ogg | Self::Opus if mono => &[96, 128, 192],
            Self::Ogg | Self::Opus => &[96, 128, 192, 256, 320],
            Self::Wav | Self::Flac | Self::Aiff => &[],
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
            Self::M4a => "m4a",
            Self::Aiff => "aiff",
        }
    }

    pub fn from_path(path: &Path) -> Result<Self, MediaError> {
        let extension = path.extension().map(|e| e.to_string_lossy());
        Self::from_extension(&extension.unwrap_or_default())
    }

    pub fn from_extension(extension: &str) -> Result<Self, MediaError> {
        let extension = extension.to_lowercase();
        Self::ALL
            .into_iter()
            .find(|f| f.extension() == extension || (*f == Self::Aiff && extension == "aif"))
            .ok_or_else(|| MediaError::UnknownFormat(format!("\"{extension}\"")))
    }

    pub fn lossy(self) -> bool {
        matches!(self, Self::Mp3 | Self::Ogg | Self::Opus | Self::M4a)
    }

    /// Whether the chapters of the project can be written.
    pub fn keeps_chapters(self) -> bool {
        !matches!(self, Self::Wav | Self::Flac)
    }

    /// Whether the cover image of the project can be written.
    pub fn keeps_cover(self) -> bool {
        self != Self::Wav
    }

    pub fn sample_rates(self) -> &'static [u32] {
        match self {
            Self::Opus => &[48_000],
            Self::Mp3 => &[44_100, 48_000],
            // The Vorbis encoder refuses common bit rates at 96 kHz.
            Self::Ogg => &[44_100, 48_000],
            Self::M4a => &[44_100, 48_000, 96_000],
            Self::Wav | Self::Flac | Self::Aiff => &[44_100, 48_000, 88_200, 96_000],
        }
    }

    /// Sample sizes of lossless formats; 32 is floating point.
    pub fn bit_depths(self) -> &'static [u32] {
        match self {
            Self::Wav => &[16, 24, 32],
            Self::Flac | Self::Aiff => &[16, 24],
            _ => &[],
        }
    }

    /// FFmpeg names of the container and of the encoder, and what it takes.
    fn codec(self, bits: u32) -> (&'static str, &'static str, Sample) {
        let s16 = Sample::I16(Type::Packed);
        let s32 = Sample::I32(Type::Packed);
        let planar = Sample::F32(Type::Planar);
        match self {
            Self::Wav => match bits {
                16 => ("wav", "pcm_s16le", s16),
                24 => ("wav", "pcm_s24le", s32),
                _ => ("wav", "pcm_f32le", Sample::F32(Type::Packed)),
            },
            Self::Aiff if bits == 16 => ("aiff", "pcm_s16be", s16),
            Self::Aiff => ("aiff", "pcm_s24be", s32),
            // Given 32-bit samples, the FLAC encoder writes 24 bits.
            Self::Flac => ("flac", "flac", if bits == 16 { s16 } else { s32 }),
            Self::Mp3 => ("mp3", "libmp3lame", planar),
            Self::Ogg => ("ogg", "libvorbis", planar),
            Self::Opus => ("opus", "libopus", Sample::F32(Type::Packed)),
            Self::M4a => ("ipod", "aac", planar),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub format: Format,
    pub sample_rate: u32,
    pub mono: bool,
    /// For lossless formats.
    pub bits: u32,
    /// In kbit/s, for lossy formats.
    pub bitrate: u32,
}

impl Settings {
    pub fn new(format: Format) -> Self {
        Self {
            format,
            sample_rate: 48_000,
            mono: false,
            bits: 24,
            bitrate: 192,
        }
    }

    /// Whether the format takes these settings.
    pub fn check(&self) -> Result<(), MediaError> {
        let depths = self.format.bit_depths();
        if !self.format.sample_rates().contains(&self.sample_rate)
            || (!depths.is_empty() && !depths.contains(&self.bits))
            || (self.format.lossy() && !self.format.bit_rates(self.mono).contains(&self.bitrate))
        {
            return Err(MediaError::Settings);
        }
        Ok(())
    }
}

/// Whether `seconds` of sound make a file larger than 4 GB, which the sizes
/// written in WAV and AIFF files cannot tell.
fn huge(settings: Settings, seconds: f64) -> bool {
    let sides = if settings.mono { 1.0 } else { 2.0 };
    let bytes = f64::from(settings.bits / 8) * f64::from(settings.sample_rate) * sides * seconds;
    // Leaving room for what the file says of itself.
    bytes > f64::from(u32::MAX) - 1e7
}

/// What happened during an export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Report {
    /// Samples beyond full scale, which were cut off.
    pub clipped: u64,
    /// The loudest sample of a compressed sound as players will find it: 1 is
    /// full scale. Zero if the sound is not compressed with losses.
    pub decoded_peak: f32,
    /// Some pictures of the video are damaged or missing. If they are copied,
    /// only their end is checked.
    pub pictures_lost: bool,
}

/// Decibels above full scale that are not worth a word.
const TOLERATED: f32 = 0.5;

impl Report {
    /// By how many decibels a compressed sound goes beyond full scale once
    /// decoded, if it may be heard: compressing changes the peaks. None if some
    /// samples were cut off before, which is to be mended first.
    pub fn overshoot(&self) -> Option<f32> {
        let decibels = 20.0 * self.decoded_peak.log10();
        (self.clipped == 0 && decibels >= TOLERATED).then_some(decibels)
    }
}

/// Renders the whole plan into `path`, with what `info` says of it. `progress`
/// receives the fraction done and returns false to cancel. An existing file is only replaced on success.
pub fn export(
    plan: &mut Plan,
    plan_rate: u32,
    settings: Settings,
    info: &Info,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    settings.check()?;
    if plan.frames() == 0 {
        return Err(MediaError::Silent);
    }
    let seconds = plan.frames() as f64 / f64::from(plan_rate);
    if settings.format == Format::Aiff && huge(settings, seconds) {
        return Err(MediaError::Huge);
    }
    // Read first, not to find out at the end that it cannot be.
    let cover = Cover::wanted(settings.format, info)?;
    replace(path, |partial, _| {
        let report = write(plan, plan_rate, settings, info, partial, progress)?;
        if let Some(cover) = cover {
            cover.write(settings.format, partial)?;
        }
        Ok(report)
    })
}

fn write(
    plan: &mut Plan,
    plan_rate: u32,
    settings: Settings,
    info: &Info,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    ffmpeg::init()?;
    ffmpeg::log::set_level(ffmpeg::log::Level::Quiet);
    let (container, name, sample) = settings.format.codec(settings.bits);
    let url = format!("file:{}", path.to_str().ok_or(MediaError::Path)?);
    let mut output = format::output_as(&url, container)?;
    let mut track = AudioTrack::new(
        &mut output,
        &AudioSettings {
            encoder: name,
            sample,
            rate: settings.sample_rate,
            mono: settings.mono,
            bit_rate: settings.format.lossy().then_some(settings.bitrate),
        },
        plan_rate,
    )?;
    let frames = plan.frames();
    let chapters = match settings.format {
        Format::Wav | Format::Flac => Chapters::Left,
        Format::Ogg | Format::Opus => Chapters::Comments,
        Format::Mp3 | Format::M4a | Format::Aiff => Chapters::Native,
    };
    let seconds = frames as f64 / f64::from(plan_rate);
    describe(&mut output, info, seconds, chapters)?;
    let mut options = Dictionary::new();
    if settings.format == Format::Aiff && !info.is_empty() {
        // Else it only keeps the title and the comment.
        options.set("write_id3v2", "1");
    }
    if settings.format == Format::Wav && huge(settings, seconds) {
        // The same file with 64-bit sizes.
        options.set("rf64", "always");
    }
    output.write_header_with(options)?;

    let mut mix = Mix::new();
    let mut position = 0;
    while position < frames {
        if !progress(position as f32 / frames as f32) {
            return Err(MediaError::Cancelled);
        }
        position = mix.block(plan, position, &mut track, &mut output)?;
    }
    track.finish(&mut output)?;
    output.write_trailer()?;
    progress(1.0);
    Ok(Report {
        clipped: track.clipped,
        decoded_peak: track.decoded_peak(),
        pictures_lost: false,
    })
}

/// How the chapters are written in a kind of file.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Chapters {
    /// The file has no place for them.
    Left,
    /// As chapters of the container.
    Native,
    /// As comments, the way of Ogg files. FFmpeg writes none for Vorbis, and
    /// wrong times for Opus: it rounds the seconds up.
    Comments,
}

/// Writes `info` in a file that lasts `seconds`, before its header.
pub(crate) fn describe(
    output: &mut format::context::Output,
    info: &Info,
    seconds: f64,
    kind: Chapters,
) -> Result<(), MediaError> {
    if info.is_empty() {
        return Ok(());
    }
    // A zero byte would end the text.
    let clean = |text: &str| text.replace('\0', "").trim().to_owned();
    let mut texts = Dictionary::new();
    for (key, text) in [
        ("title", &info.title),
        ("artist", &info.artist),
        ("album", &info.album),
        ("date", &info.year),
        ("genre", &info.genre),
        ("comment", &info.comment),
    ] {
        let text = clean(text);
        if !text.is_empty() {
            texts.set(key, &text);
        }
    }
    let milliseconds = |seconds: f64| (seconds * 1000.0).round() as i64;
    let chapters = info.chapters_within(seconds);
    let ends = chapters
        .iter()
        .skip(1)
        .map(|next| next.time)
        .chain([seconds]);
    for ((number, chapter), end) in (1..).zip(&chapters).zip(ends) {
        let (start, title) = (milliseconds(chapter.time), clean(&chapter.title));
        match kind {
            Chapters::Left => {}
            Chapters::Native => {
                output.add_chapter(number, (1, 1000), start, milliseconds(end), title)?;
            }
            Chapters::Comments => {
                let (whole, part) = (start / 1000, start % 1000);
                let (hours, minutes) = (whole / 3600, whole / 60 % 60);
                let time = format!("{hours:02}:{minutes:02}:{:02}.{part:03}", whole % 60);
                texts.set(&format!("CHAPTER{number:03}"), &time);
                texts.set(&format!("CHAPTER{number:03}NAME"), &title);
            }
        }
    }
    output.set_metadata(texts);
    Ok(())
}

/// Renders a plan block by block into an audio track.
pub(crate) struct Mix {
    block: [Vec<f32>; 2],
}

impl Mix {
    pub(crate) fn new() -> Self {
        Self {
            block: [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]],
        }
    }

    /// Encodes the block of `plan` at `position`, which must be before its
    /// end, and returns the position of the next one.
    pub(crate) fn block(
        &mut self,
        plan: &mut Plan,
        position: u64,
        track: &mut AudioTrack,
        output: &mut format::context::Output,
    ) -> Result<u64, MediaError> {
        let length = (plan.frames() - position).min(MAX_BLOCK as u64) as usize;
        let [left, right] = &mut self.block;
        plan.render(position, &mut left[..length], &mut right[..length]);
        track.push(output, &left[..length], &right[..length])?;
        Ok(position + length as u64)
    }
}

/// How to encode an audio track.
pub(crate) struct AudioSettings {
    /// FFmpeg name of the encoder.
    pub(crate) encoder: &'static str,
    /// Sample type it takes.
    pub(crate) sample: Sample,
    pub(crate) rate: u32,
    pub(crate) mono: bool,
    /// In kbit/s, for lossy encoders.
    pub(crate) bit_rate: Option<u32>,
}

/// Encodes stereo `f32` blocks into a track of a file.
pub(crate) struct AudioTrack {
    /// Of the stream in the file.
    index: usize,
    encoder: encoder::Audio,
    /// Changes the sample rate.
    resampler: resampling::Context,
    /// Changes the sample type to the one the encoder takes.
    converter: resampling::Context,
    layout: ChannelLayout,
    rate: u32,
    plan_rate: u32,
    /// Resampled audio not yet encoded, one buffer per channel.
    pending: Vec<Vec<f32>>,
    frame_size: usize,
    samples_sent: i64,
    /// Samples beyond full scale so far, once at the rate of the file: changing
    /// the rate moves the peaks.
    pub(crate) clipped: u64,
    /// For 16 bits.
    dither: Option<Dither>,
    /// For encoders with losses.
    listener: Option<Listener>,
}

/// The least excess that counts as clipping, half a step of 16 bits: changing
/// the rate rounds the samples.
const EXCESS: f32 = 1.0 / 65_536.0;

/// Noise under the last step of 16 bits. Without it, rounding follows a very
/// quiet sound, such as the end of a fade, which is heard as a distortion, and
/// what is under half a step disappears.
struct Dither(u32);

impl Dither {
    /// The steps of 16 bits in a full scale.
    const STEPS: f32 = 32_768.0;

    fn new() -> Self {
        // Always the same, so that the same project makes the same file.
        Self(0x9E37_79B9)
    }

    /// Even, from 0 to 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    /// Adds up to one step on each side, values near zero being the most
    /// likely: the error then no longer depends on the sound. What 16 bits hold
    /// exactly stays as it is, such as silence or a 16-bit file left alone.
    fn add(&mut self, sample: f32) -> f32 {
        if (sample * Self::STEPS).fract() == 0.0 {
            return sample;
        }
        sample + (self.next() - self.next()) / Self::STEPS
    }
}

/// Decodes what was encoded, to know its peaks.
struct Listener {
    decoder: codec::decoder::Audio,
    decoded: frame::Audio,
    peak: f32,
}

impl Listener {
    /// None if it cannot be decoded here: nothing is then known.
    fn new(encoded: codec::Parameters) -> Option<Self> {
        let context = codec::context::Context::from_parameters(encoded).ok()?;
        Some(Self {
            decoder: context.decoder().audio().ok()?,
            decoded: frame::Audio::empty(),
            peak: 0.0,
        })
    }

    fn hear(&mut self, packet: &Packet) {
        // The file is written all the same if this fails.
        if self.decoder.send_packet(packet).is_ok() {
            self.receive();
        }
    }

    fn receive(&mut self) {
        while self.decoder.receive_frame(&mut self.decoded).is_ok() {
            // What all these decoders give.
            if self.decoded.format() != PLANAR_F32 {
                continue;
            }
            for plane in 0..self.decoded.planes() {
                let samples = self.decoded.plane::<f32>(plane).iter();
                self.peak = samples.fold(self.peak, |peak, s| peak.max(s.abs()));
            }
        }
    }

    fn finish(&mut self) {
        if self.decoder.send_eof().is_ok() {
            self.receive();
        }
    }
}

const PLANAR_F32: Sample = Sample::F32(Type::Planar);

impl AudioTrack {
    /// Adds a stream to `output`, before its header is written.
    pub(crate) fn new(
        output: &mut format::context::Output,
        settings: &AudioSettings,
        plan_rate: u32,
    ) -> Result<Self, MediaError> {
        let sample = settings.sample;
        let layout = if settings.mono {
            ChannelLayout::MONO
        } else {
            ChannelLayout::STEREO
        };
        let rate = settings.rate;

        let codec =
            encoder::find_by_name(settings.encoder).ok_or(ffmpeg::Error::EncoderNotFound)?;
        let mut context = codec::context::Context::new_with_codec(codec)
            .encoder()
            .audio()?;
        context.set_rate(rate as i32);
        context.set_channel_layout(layout);
        context.set_format(sample);
        context.set_time_base((1, rate as i32));
        if let Some(bit_rate) = settings.bit_rate {
            context.set_bit_rate(bit_rate as usize * 1000);
        }
        if output
            .format()
            .flags()
            .contains(format::Flags::GLOBAL_HEADER)
        {
            context.set_flags(codec::Flags::GLOBAL_HEADER);
        }
        let encoder = context.open_as_with(codec, Dictionary::new())?;
        let mut stream = output.add_stream(codec)?;
        stream.set_parameters(&encoder);
        stream.set_time_base((1, rate as i32));
        let index = stream.index();
        let lossy = settings.bit_rate.is_some();
        let listener = lossy.then(|| Listener::new(stream.parameters())).flatten();

        let resampler =
            resampling::Context::get(PLANAR_F32, layout, plan_rate, PLANAR_F32, layout, rate)?;
        let converter = resampling::Context::get(PLANAR_F32, layout, rate, sample, layout, rate)?;
        // Zero means any number of samples can be given.
        let frame_size = match encoder.frame_size() {
            0 => 4096,
            size => size as usize,
        };
        Ok(Self {
            index,
            encoder,
            resampler,
            converter,
            layout,
            rate,
            plan_rate,
            pending: vec![Vec::new(); if settings.mono { 1 } else { 2 }],
            frame_size,
            samples_sent: 0,
            clipped: 0,
            dither: matches!(sample, Sample::I16(_)).then(Dither::new),
            listener,
        })
    }

    fn push(
        &mut self,
        output: &mut format::context::Output,
        left: &[f32],
        right: &[f32],
    ) -> Result<(), MediaError> {
        let mut input = frame::Audio::new(PLANAR_F32, left.len(), self.layout);
        input.set_rate(self.plan_rate);
        if self.pending.len() == 1 {
            // Averaged here: FFmpeg's downmix would raise a centred sound by 3 dB.
            for (mono, (a, b)) in input
                .plane_mut::<f32>(0)
                .iter_mut()
                .zip(left.iter().zip(right))
            {
                *mono = (a + b) / 2.0;
            }
        } else {
            input.plane_mut::<f32>(0).copy_from_slice(left);
            input.plane_mut::<f32>(1).copy_from_slice(right);
        }
        let ratio = f64::from(self.rate) / f64::from(self.plan_rate);
        let held = self.resampler.delay().map_or(0, |d| d.output.max(0));
        let capacity = (left.len() as f64 * ratio).ceil() as usize + held as usize + 32;
        let mut resampled = frame::Audio::new(PLANAR_F32, capacity, self.layout);
        self.resampler.run(&input, &mut resampled)?;
        self.queue(&resampled);
        while self.pending[0].len() >= self.frame_size {
            self.encode(output, self.frame_size)?;
        }
        Ok(())
    }

    fn queue(&mut self, audio: &frame::Audio) {
        for (index, channel) in self.pending.iter_mut().enumerate() {
            channel.extend_from_slice(&audio.plane::<f32>(index)[..audio.samples()]);
        }
    }

    /// Encodes the first `length` pending samples.
    fn encode(
        &mut self,
        output: &mut format::context::Output,
        length: usize,
    ) -> Result<(), MediaError> {
        let mut input = frame::Audio::new(PLANAR_F32, length, self.layout);
        input.set_rate(self.rate);
        for (index, channel) in self.pending.iter_mut().enumerate() {
            for (sample, value) in input.plane_mut::<f32>(index).iter_mut().zip(&*channel) {
                if value.abs() > 1.0 + EXCESS {
                    self.clipped += 1;
                }
                let value = value.clamp(-1.0, 1.0);
                *sample = match &mut self.dither {
                    Some(dither) => dither.add(value),
                    None => value,
                };
            }
            channel.drain(..length);
        }
        let mut converted = frame::Audio::new(self.encoder.format(), length, self.layout);
        self.converter.run(&input, &mut converted)?;
        converted.set_pts(Some(self.samples_sent));
        self.samples_sent += length as i64;
        self.encoder.send_frame(&converted)?;
        self.write_packets(output)
    }

    fn write_packets(&mut self, output: &mut format::context::Output) -> Result<(), MediaError> {
        let time_base = output
            .stream(self.index)
            .ok_or(ffmpeg::Error::StreamNotFound)?
            .time_base();
        let mut packet = Packet::empty();
        while self.encoder.receive_packet(&mut packet).is_ok() {
            if let Some(listener) = &mut self.listener {
                listener.hear(&packet);
            }
            packet.set_stream(self.index);
            packet.rescale_ts((1, self.rate as i32), time_base);
            packet.write_interleaved(output)?;
        }
        Ok(())
    }

    /// Encodes what is left.
    pub(crate) fn finish(
        &mut self,
        output: &mut format::context::Output,
    ) -> Result<(), MediaError> {
        loop {
            let mut flushed = frame::Audio::new(PLANAR_F32, 4096, self.layout);
            self.resampler.flush(&mut flushed)?;
            if flushed.samples() == 0 {
                break;
            }
            self.queue(&flushed);
        }
        while !self.pending[0].is_empty() {
            self.encode(output, self.frame_size.min(self.pending[0].len()))?;
        }
        self.encoder.send_eof()?;
        self.write_packets(output)?;
        if let Some(listener) = &mut self.listener {
            listener.finish();
        }
        Ok(())
    }

    /// For [`Report::decoded_peak`], once finished.
    pub(crate) fn decoded_peak(&self) -> f32 {
        self.listener.as_ref().map_or(0.0, |listener| listener.peak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_files_over_4_gb() {
        let mut settings = Settings::new(Format::Wav);
        (settings.sample_rate, settings.bits) = (48_000, 32);
        // 384 kB a second.
        assert!(!huge(settings, 3.0 * 3600.0));
        assert!(huge(settings, 3.2 * 3600.0));
        settings.mono = true;
        assert!(!huge(settings, 6.0 * 3600.0));
    }
}
