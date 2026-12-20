//! Rendering a plan to an audio file.

use std::{ffi::OsString, fs, path::Path};

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout, Dictionary, Packet, codec, encoder, format,
    format::sample::{Sample, Type},
    frame,
    software::resampling,
};
use ns_core::{Plan, engine::MAX_BLOCK};

use crate::MediaError;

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
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Self::ALL
            .into_iter()
            .find(|f| f.extension() == extension || (*f == Self::Aiff && extension == "aif"))
            .ok_or_else(|| MediaError::UnknownFormat(format!("\"{extension}\"")))
    }

    pub fn lossy(self) -> bool {
        matches!(self, Self::Mp3 | Self::Ogg | Self::Opus | Self::M4a)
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

    fn check(&self) -> Result<(), MediaError> {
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

/// What happened during an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    /// Samples beyond full scale, which were cut off.
    pub clipped: u64,
}

/// Renders the whole plan into `path`. `progress` receives the fraction done
/// and returns false to cancel. An existing file is only replaced on success.
pub fn export(
    plan: &mut Plan,
    plan_rate: u32,
    settings: Settings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    settings.check()?;
    if plan.frames() == 0 {
        return Err(MediaError::Silent);
    }
    let mut partial = OsString::from(path);
    partial.push(".nodesound-part");
    let partial = Path::new(&partial);
    let result = write(plan, plan_rate, settings, partial, progress)
        .and_then(|report| Ok(fs::rename(partial, path).map(|()| report)?));
    if result.is_err() {
        // It may not have been created.
        let _ = fs::remove_file(partial);
    }
    result
}

fn write(
    plan: &mut Plan,
    plan_rate: u32,
    settings: Settings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Report, MediaError> {
    let mut writer = Writer::new(path, plan_rate, settings)?;
    let frames = plan.frames();
    let mut block = [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]];
    let mut clipped = 0;
    let mut position = 0;
    while position < frames {
        if !progress(position as f32 / frames as f32) {
            return Err(MediaError::Cancelled);
        }
        let length = (frames - position).min(MAX_BLOCK as u64) as usize;
        let [left, right] = &mut block;
        plan.render(position, &mut left[..length], &mut right[..length]);
        for sample in left[..length].iter_mut().chain(&mut right[..length]) {
            if sample.abs() > 1.0 {
                clipped += 1;
                *sample = sample.clamp(-1.0, 1.0);
            }
        }
        writer.push(&left[..length], &right[..length])?;
        position += length as u64;
    }
    writer.finish()?;
    progress(1.0);
    Ok(Report { clipped })
}

/// Encodes stereo `f32` blocks into a file.
struct Writer {
    output: format::context::Output,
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
}

const PLANAR_F32: Sample = Sample::F32(Type::Planar);

impl Writer {
    fn new(path: &Path, plan_rate: u32, settings: Settings) -> Result<Self, MediaError> {
        ffmpeg::init()?;
        ffmpeg::log::set_level(ffmpeg::log::Level::Quiet);
        let (container, name, sample) = settings.format.codec(settings.bits);
        let layout = if settings.mono {
            ChannelLayout::MONO
        } else {
            ChannelLayout::STEREO
        };
        let rate = settings.sample_rate;

        let url = format!("file:{}", path.to_str().ok_or(MediaError::Path)?);
        let mut output = format::output_as(&url, container)?;
        let codec = encoder::find_by_name(name).ok_or(ffmpeg::Error::EncoderNotFound)?;
        let mut context = codec::context::Context::new_with_codec(codec)
            .encoder()
            .audio()?;
        context.set_rate(rate as i32);
        context.set_channel_layout(layout);
        context.set_format(sample);
        context.set_time_base((1, rate as i32));
        if settings.format.lossy() {
            context.set_bit_rate(settings.bitrate as usize * 1000);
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
        output.write_header()?;

        let resampler =
            resampling::Context::get(PLANAR_F32, layout, plan_rate, PLANAR_F32, layout, rate)?;
        let converter = resampling::Context::get(PLANAR_F32, layout, rate, sample, layout, rate)?;
        // Zero means any number of samples can be given.
        let frame_size = match encoder.frame_size() {
            0 => 4096,
            size => size as usize,
        };
        Ok(Self {
            output,
            encoder,
            resampler,
            converter,
            layout,
            rate,
            plan_rate,
            pending: vec![Vec::new(); if settings.mono { 1 } else { 2 }],
            frame_size,
            samples_sent: 0,
        })
    }

    fn push(&mut self, left: &[f32], right: &[f32]) -> Result<(), MediaError> {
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
        let mut output = frame::Audio::new(PLANAR_F32, capacity, self.layout);
        self.resampler.run(&input, &mut output)?;
        self.queue(&output);
        while self.pending[0].len() >= self.frame_size {
            self.encode(self.frame_size)?;
        }
        Ok(())
    }

    fn queue(&mut self, audio: &frame::Audio) {
        for (index, channel) in self.pending.iter_mut().enumerate() {
            channel.extend_from_slice(&audio.plane::<f32>(index)[..audio.samples()]);
        }
    }

    /// Encodes the first `length` pending samples.
    fn encode(&mut self, length: usize) -> Result<(), MediaError> {
        let mut input = frame::Audio::new(PLANAR_F32, length, self.layout);
        input.set_rate(self.rate);
        for (index, channel) in self.pending.iter_mut().enumerate() {
            input
                .plane_mut::<f32>(index)
                .copy_from_slice(&channel[..length]);
            channel.drain(..length);
        }
        let mut converted = frame::Audio::new(self.encoder.format(), length, self.layout);
        self.converter.run(&input, &mut converted)?;
        converted.set_pts(Some(self.samples_sent));
        self.samples_sent += length as i64;
        self.encoder.send_frame(&converted)?;
        self.write_packets()
    }

    fn write_packets(&mut self) -> Result<(), MediaError> {
        let time_base = self
            .output
            .stream(0)
            .ok_or(ffmpeg::Error::StreamNotFound)?
            .time_base();
        let mut packet = Packet::empty();
        while self.encoder.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            packet.rescale_ts((1, self.rate as i32), time_base);
            packet.write_interleaved(&mut self.output)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), MediaError> {
        loop {
            let mut output = frame::Audio::new(PLANAR_F32, 4096, self.layout);
            self.resampler.flush(&mut output)?;
            if output.samples() == 0 {
                break;
            }
            self.queue(&output);
        }
        while !self.pending[0].is_empty() {
            self.encode(self.frame_size.min(self.pending[0].len()))?;
        }
        self.encoder.send_eof()?;
        self.write_packets()?;
        self.output.write_trailer()?;
        Ok(())
    }
}
