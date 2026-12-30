//! Reads the packets of a file to its end, and tells whether that is really the
//! end: a disk may be gone, and a file cut short.

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use ffmpeg_next::{self as ffmpeg, Packet, format};

use ns_core::Stop;

use crate::{MediaError, open};

/// Containers that store their length. That of the others is only guessed from
/// their size.
const EXACT: [&str; 11] = [
    "aiff", "ape", "asf", "au", "caf", "flac", "flv", "matroska", "mov", "ogg", "wv",
];
/// What may be missing at the end without a word, in seconds: the last picture
/// may last, and lengths are rounded. It is a part of the length, between these.
const PART: f64 = 0.01;
const LEAST: f64 = 1.0;
const MOST: f64 = 5.0;
/// Errors in a row after which a file is given up. Each one passes over some
/// bytes.
const TRIES: u32 = 1_000_000;
/// How much is read again to see if the disk still answers.
const AGAIN: u64 = 64 << 20;

/// A part of a file that could not be read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Damage {
    /// About how much is missing, in seconds. None if this is not known.
    pub seconds: Option<f64>,
}

pub(crate) struct Source {
    pub input: format::context::Input,
    path: PathBuf,
    /// Seconds per tick of each stream.
    ticks: Vec<f64>,
    /// How long the file says it is, if it can be believed.
    length: Option<f64>,
    start: f64,
    /// Where the packets read so far end, in seconds from the start.
    end: f64,
    /// The place in the file of the last packet.
    position: u64,
    /// The disk was seen to answer.
    checked: bool,
    /// Whoever reads may be asked to stop.
    stop: Stop,
}

impl Source {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let input = open(path)?;
        let ticks: Vec<f64> = input
            .streams()
            .map(|stream| f64::from(stream.time_base()))
            .collect();
        let seconds = |ticks: i64| ticks as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
        // That of the first stream to start.
        let start = input
            .streams()
            .filter(|stream| stream.start_time() != ffmpeg::ffi::AV_NOPTS_VALUE)
            .map(|stream| stream.start_time() as f64 * f64::from(stream.time_base()))
            .reduce(f64::min)
            .unwrap_or(0.0);
        let length = Some(input.duration())
            .filter(|&ticks| ticks > 0)
            .map(seconds)
            .filter(|_| exact(&input, path));
        Ok(Self {
            ticks,
            path: path.to_owned(),
            length,
            start,
            end: 0.0,
            position: 0,
            checked: false,
            stop: Stop::default(),
            input,
        })
    }

    /// Has [`Self::next`] fail once `stop` is asked.
    pub fn until(mut self, stop: &Stop) -> Self {
        self.stop = stop.clone();
        self
    }

    /// The next packet, or none at the end. What is damaged is passed over.
    /// Fails if the file can no longer be read, or if asked to stop.
    pub fn next(&mut self) -> Result<Option<Packet>, MediaError> {
        if self.stop.asked() {
            return Err(MediaError::Cancelled);
        }
        let mut packet = Packet::empty();
        let mut tries = 0;
        let ended = loop {
            match packet.read(&mut self.input) {
                Ok(()) => break false,
                Err(ffmpeg::Error::Eof) => break true,
                Err(error) => {
                    // Some containers give any error for a file cut short.
                    let goes_on = matches!(error, ffmpeg::Error::InvalidData) || again(error);
                    tries += 1;
                    if !goes_on || tries > TRIES {
                        self.check()?;
                        break true;
                    }
                }
            }
        };
        if ended {
            // Some containers take an error of the disk for the end.
            self.check()?;
            return Ok(None);
        }
        if let Some(time) = packet.pts().or(packet.dts()) {
            let tick = self.ticks.get(packet.stream()).copied().unwrap_or(0.0);
            let end = time.saturating_add(packet.duration().max(0)) as f64 * tick - self.start;
            self.end = self.end.max(end);
        }
        if let Ok(position) = u64::try_from(packet.position()) {
            self.position = position;
        }
        Ok(Some(packet))
    }

    /// Reads what is left, and returns what is missing at the end.
    pub fn finish(&mut self) -> Result<Option<Damage>, MediaError> {
        while self.next()?.is_some() {}
        Ok(self.short().map(|seconds| Damage {
            seconds: Some(seconds),
        }))
    }

    /// When the packets read so far end, as timed in the file. None if they have
    /// no times.
    pub fn read_until(&self) -> Option<f64> {
        (self.end > 0.0).then_some(self.start + self.end)
    }

    /// How much is missing at the end, once everything was read.
    pub fn short(&self) -> Option<f64> {
        if let Some(length) = self.length {
            let missing = length - self.end;
            if missing > (length * PART).clamp(LEAST, MOST) {
                return Some(missing);
            }
        }
        // Their length is that of what is there, not of what there should be.
        if named(&self.input, "wav") || named(&self.input, "avi") {
            let there = fs::metadata(&self.path).ok()?.len();
            let missing = riff_size(&self.path)?.checked_sub(there)?;
            let missing = missing as f64 / there.max(1) as f64 * self.end;
            return (missing > 0.1).then_some(missing);
        }
        None
    }

    /// Fails if the disk no longer gives what follows the last packet.
    fn check(&mut self) -> Result<(), MediaError> {
        if self.checked {
            return Ok(());
        }
        let read = || {
            let mut file = File::open(&self.path)?;
            file.seek(SeekFrom::Start(self.position))?;
            let mut buffer = vec![0; 1 << 20];
            let mut read = 0;
            while read < AGAIN {
                match file.read(&mut buffer)? {
                    0 => break,
                    count => read += count as u64,
                }
            }
            Ok(())
        };
        read().map_err(MediaError::Interrupted)?;
        self.checked = true;
        Ok(())
    }
}

/// There may be more later.
fn again(error: ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other { errno } if errno == ffmpeg::error::EAGAIN)
}

fn named(input: &format::context::Input, name: &str) -> bool {
    input.format().name().split(',').any(|known| known == name)
}

/// Whether the length that a file gives is the one it was written with.
fn exact(input: &format::context::Input, path: &Path) -> bool {
    if named(input, "avi") {
        return riff_size(path).is_some();
    }
    if named(input, "mp3") {
        return counted(path).unwrap_or(false);
    }
    EXACT.iter().any(|name| named(input, name))
}

/// The size of a WAV or AVI file as written in it. None if it was not known, as
/// when the file was sent while being made.
fn riff_size(path: &Path) -> Option<u64> {
    let mut header = [0; 8];
    File::open(path).ok()?.read_exact(&mut header).ok()?;
    let (name, size) = header.split_at(4);
    let size = u32::from_le_bytes(size.try_into().ok()?);
    (name == b"RIFF" && size > 0 && size < 0x7fff_0000).then_some(u64::from(size) + 8)
}

/// Whether an MP3 file starts with the number of its frames.
fn counted(path: &Path) -> Option<bool> {
    let mut file = File::open(path).ok()?;
    let mut header = [0; 10];
    file.read_exact(&mut header).ok()?;
    let mut start = 0;
    if header.starts_with(b"ID3") {
        // Seven bits per byte.
        let size = header[6..].iter();
        start = 10 + size.fold(0, |size, &byte| size << 7 | u64::from(byte & 0x7f));
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut first = Vec::new();
    file.take(4096).read_to_end(&mut first).ok()?;
    let mut words = first.windows(4);
    Some(words.any(|word| [b"Xing", b"Info", b"VBRI"].iter().any(|name| word == *name)))
}
